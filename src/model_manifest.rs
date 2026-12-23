//! Notebook manifest validation. Remote hashes are trusted via the controlled HF
//! repository over TLS; they are not independent cryptographic signatures.
use std::{fs::File, io::{self, Read, Write}, path::Path};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use crate::config::ModelProfile;

pub(crate) const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
pub(crate) const MAX_MODEL_BYTES: u64 = 100 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub profile: String,
    pub filename: String,
    pub sha256: String,
    pub size: u64,
    pub base_model: String,
    pub architecture: String,
    pub quantization: String,
    pub trained_context: u32,
}

impl Manifest {
    /// Parse bounded notebook JSON; optional created_at (and other unknown
    /// descriptive fields) are ignored by serde, never used for paths or URLs.
    pub fn parse(bytes: &[u8], profile: ModelProfile) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err("Manifest exceeds 64 KiB / El manifiesto supera 64 KiB".into());
        }
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|e| format!("Invalid manifest JSON / JSON de manifiesto inválido: {e}"))?;
        let (label, filename) = match profile {
            ModelProfile::Alpha => ("ALPHA", "rune-alpha.gguf"),
            ModelProfile::Pro => ("PRO", "rune-pro.gguf"),
        };
        if manifest.schema_version != 1 { return Err("Unsupported manifest schema_version / Versión de manifiesto no admitida".into()); }
        if manifest.profile != label { return Err("Manifest profile mismatch / El perfil del manifiesto no coincide".into()); }
        if manifest.filename != filename { return Err("Invalid manifest filename / Nombre de archivo del manifiesto inválido".into()); }
        if !hex_digest(&manifest.sha256, 64) { return Err("Invalid manifest SHA-256 / SHA-256 del manifiesto inválido".into()); }
        if !(8..=MAX_MODEL_BYTES).contains(&manifest.size) { return Err("Invalid manifest model size / Tamaño de modelo inválido".into()); }
        if !matches!(manifest.architecture.as_str(), "qwen3" | "qwen35" | "qwen35moe") {
            return Err("Unsupported model architecture / Arquitectura de modelo no admitida".into());
        }
        if !(2048..=262_144).contains(&manifest.trained_context) {
            return Err("Invalid trained_context / Contexto de entrenamiento inválido".into());
        }
        if !sensible_text(&manifest.base_model, 256) || !sensible_text(&manifest.quantization, 64) {
            return Err("Invalid base_model or quantization / Modelo base o cuantización inválidos".into());
        }
        Ok(manifest)
    }

    /// Stream the file, checking exact length, GGUF magic and SHA-256.
    pub fn verify_file(&self, path: &Path) -> Result<(), String> {
        let mut file = File::open(path).map_err(|e| format!("Cannot open GGUF / No se pudo abrir GGUF: {e}"))?;
        if file.metadata().map_err(|e| e.to_string())?.len() != self.size {
            return Err("GGUF size mismatch / El tamaño GGUF no coincide".into());
        }
        transfer(&mut file, &mut io::sink(), self.size, Some(&self.sha256), |_| {})
    }
}

fn sensible_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

pub(crate) fn hex_digest(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Read at most limit+1 bytes, including for chunked HTTP and growing files.
/// The extra byte distinguishes an exact-limit body from an oversized one.
pub(crate) fn read_bounded(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("Read failed / Error de lectura: {e}"))?;
    if bytes.len() as u64 > limit { return Err("Body exceeds allowed size / El contenido supera el límite".into()); }
    Ok(bytes)
}

/// Shared copy/verification path: reject an over-limit chunk BEFORE writing it.
/// No unchecked bytes reach the published file, even if Content-Length lies.
pub(crate) fn transfer(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    expected_size: u64,
    expected_hash: Option<&str>,
    mut progress: impl FnMut(u64),
) -> Result<(), String> {
    if !(8..=MAX_MODEL_BYTES).contains(&expected_size) {
        return Err("Invalid GGUF size / Tamaño GGUF inválido".into());
    }
    let mut buf = vec![0u8; 1024 * 1024];
    let mut magic = Vec::with_capacity(4);
    let mut hash = Sha256::new();
    let mut written = 0u64;
    loop {
        // At EOF probe just one extra byte; never read an unbounded suffix.
        let cap = (expected_size - written + 1).min(buf.len() as u64) as usize;
        let n = reader.read(&mut buf[..cap]).map_err(|e| format!("Could not read GGUF / No se pudo leer GGUF: {e}"))?;
        if n == 0 { break; }
        if n as u64 > expected_size - written {
            return Err("GGUF exceeds expected size / El GGUF supera el tamaño esperado".into());
        }
        if magic.len() < 4 {
            let k = (4 - magic.len()).min(n);
            magic.extend_from_slice(&buf[..k]);
            if magic.len() == 4 && magic != b"GGUF" {
                return Err("Invalid GGUF header / Cabecera GGUF inválida".into());
            }
        }
        hash.update(&buf[..n]);
        writer.write_all(&buf[..n]).map_err(|e| format!("Could not save GGUF / No se pudo guardar GGUF: {e}"))?;
        written += n as u64;
        progress(written);
    }
    if written != expected_size || magic != b"GGUF" {
        return Err("Incomplete GGUF transfer / Transferencia GGUF incompleta".into());
    }
    if expected_hash.is_some_and(|expected| !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected)) {
        return Err("GGUF SHA-256 mismatch; not installed / SHA-256 GGUF incorrecto; no se instaló".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> serde_json::Value {
        serde_json::json!({"schema_version":1,"profile":"ALPHA","filename":"rune-alpha.gguf",
            "sha256":format!("{:x}", Sha256::digest(b"GGUFfake")),"size":8,
            "base_model":"Qwen/base","architecture":"qwen35","quantization":"Q4_K_M","trained_context":2048,
            "created_at":"ignored"})
    }
    fn parse(value: &serde_json::Value) -> Result<Manifest, String> {
        Manifest::parse(&serde_json::to_vec(value).unwrap(), ModelProfile::Alpha)
    }
    #[test]
    fn valid_manifest_and_roundtrip() {
        let m = parse(&fixture()).unwrap();
        assert!(Manifest::parse(&serde_json::to_vec(&m).unwrap(), ModelProfile::Alpha).is_ok());
        for architecture in ["qwen3", "qwen35", "qwen35moe"] {
            let mut v = fixture(); v["architecture"] = architecture.into(); assert!(parse(&v).is_ok());
        }
        let mut v = fixture(); v["profile"] = "PRO".into(); v["filename"] = "rune-pro.gguf".into();
        assert!(Manifest::parse(&serde_json::to_vec(&v).unwrap(), ModelProfile::Pro).is_ok());
    }
    #[test]
    fn rejects_invalid_manifest_fields() {
        for (field, invalid) in [
            ("schema_version", serde_json::json!(2)), ("profile", serde_json::json!("PRO")),
            ("filename", serde_json::json!("../rune-alpha.gguf")),
            ("filename", serde_json::json!("https://evil/model.gguf")),
            ("sha256", serde_json::json!("g".repeat(64))), ("sha256", serde_json::json!("0".repeat(63))),
            ("architecture", serde_json::json!("arbitrary")),
            ("trained_context", serde_json::json!(2047)), ("trained_context", serde_json::json!(262145)),
            ("size", serde_json::json!(7)), ("size", serde_json::json!(MAX_MODEL_BYTES + 1)),
            ("base_model", serde_json::json!(" ")), ("base_model", serde_json::json!("a".repeat(257))),
            ("quantization", serde_json::json!("")),
        ] {
            let mut v = fixture(); v[field] = invalid; assert!(parse(&v).is_err(), "{field}: {v}");
        }
        assert!(Manifest::parse(&vec![b' '; 65537], ModelProfile::Alpha).is_err());
        assert!(Manifest::parse(b"{}", ModelProfile::Alpha).is_err());
        assert!(Manifest::parse(b"not json", ModelProfile::Alpha).is_err());
        for context in [2048, 262144] {
            let mut v = fixture(); v["trained_context"] = context.into(); assert!(parse(&v).is_ok());
        }
    }
    #[test]
    fn bounded_reader_and_transfer_never_write_over_limit() {
        assert_eq!(read_bounded(&b"1234"[..], 4).unwrap(), b"1234");
        let mut reader = io::Cursor::new(vec![0u8; 100]);
        assert!(read_bounded(&mut reader, 4).is_err());
        assert_eq!(reader.position(), 5);
        let mut out = Vec::new();
        assert!(transfer(&mut &b"GGUFfakeEXTRA"[..], &mut out, 8, None, |_| {}).is_err());
        assert!(out.len() <= 8);
        assert!(transfer(&mut &b"GGUF"[..], &mut io::sink(), 8, None, |_| {}).is_err());
        assert!(transfer(&mut &b"BAD!fake"[..], &mut io::sink(), 8, None, |_| {}).is_err());
    }
    #[test]
    fn verifies_fake_gguf_and_rejects_mismatches() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("rune-manifest-test-{}-{stamp}", std::process::id()));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        f.write_all(b"GGUFfake").unwrap(); drop(f);
        let m = parse(&fixture()).unwrap();
        assert!(m.verify_file(&path).is_ok());
        let mut bad = m.clone(); bad.size += 1; assert!(bad.verify_file(&path).is_err());
        bad = m.clone(); bad.sha256 = "0".repeat(64); assert!(bad.verify_file(&path).is_err());
        std::fs::write(&path, b"BAD!fake").unwrap(); assert!(m.verify_file(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
