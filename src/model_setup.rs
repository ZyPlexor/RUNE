//! Instalación opcional del modelo, ejecutada fuera del hilo gráfico.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicU64, Ordering}, mpsc::Sender},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use crate::{
    config::{ModelProfile, RuntimePaths},
    model_manifest::{Manifest, hex_digest, read_bounded, transfer, MAX_MANIFEST_BYTES},
};

// Legacy estimates and pinned integrity values are used ONLY when the immutable
// repository revision genuinely has no manifest (HTTP 404 from that exact URL).
struct DownloadSpec { url: &'static str, hash: &'static str, size: u64 }
const ALPHA: DownloadSpec = DownloadSpec {
    url: "https://huggingface.co/Zuz2/RUNE-ALPHA-GGUF/resolve/main/rune-alpha.gguf",
    hash: "25dc6b1ab9efcbd2ab27a4ae990f08186e35a26cf76c7eb4fe4622845d6b1e96",
    size: 2_912_109_856,
};
const PRO: DownloadSpec = DownloadSpec {
    url: "https://huggingface.co/Zuz2/RUNE-PRO-GGUF/resolve/main/rune-pro.gguf",
    hash: "f29345938c947e3bae1b66881439926579fd8697d94af588073550603950147b",
    size: 16_845_511_776,
};
fn spec(profile: ModelProfile) -> &'static DownloadSpec {
    match profile { ModelProfile::Alpha => &ALPHA, ModelProfile::Pro => &PRO }
}
/// Legacy estimate for the UI, not an assertion about a notebook release.
pub fn download_size(profile: ModelProfile) -> u64 { spec(profile).size }

pub enum Update { Progress(u64, Option<u64>), Finished(Result<bool, String>) }
pub enum Source { Download, Local }

fn t(english: bool, es: &'static str, en: &'static str) -> &'static str { if english { en } else { es } }

pub fn start(paths: RuntimePaths, profile: ModelProfile, source: Source, english: bool, tx: Sender<Update>) {
    std::thread::spawn(move || {
        let result = install(&paths, profile, source, english, &tx);
        let _ = tx.send(Update::Finished(result));
    });
}

const MAX_METADATA_BYTES: u64 = 1024 * 1024;
const METADATA_TIMEOUT: Duration = Duration::from_secs(60);

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(10))
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(24 * 3600))
        .build().map_err(|e| format!("Could not create HTTPS client / No se pudo crear cliente HTTPS: {e}"))
}

fn request(client: &reqwest::blocking::Client, url: &str, metadata: bool) -> Result<reqwest::blocking::Response, String> {
    let mut request = client.get(url).header(reqwest::header::ACCEPT_ENCODING, "identity");
    if metadata { request = request.timeout(METADATA_TIMEOUT); }
    request.send().map_err(|e| format!("HTTPS request failed / Falló la solicitud HTTPS: {e}"))
}

fn response_bytes(response: reqwest::blocking::Response, limit: u64) -> Result<Vec<u8>, String> {
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("Unexpected HTTP status / Estado HTTP inesperado: {}", response.status()));
    }
    if response.content_length().is_some_and(|n| n > limit) {
        return Err("HTTP body exceeds limit / El contenido HTTP supera el límite".into());
    }
    read_bounded(response, limit)
}

fn repository(profile: ModelProfile) -> &'static str {
    match profile {
        ModelProfile::Alpha => "https://huggingface.co/Zuz2/RUNE-ALPHA-GGUF",
        ModelProfile::Pro => "https://huggingface.co/Zuz2/RUNE-PRO-GGUF",
    }
}

fn parse_revision(bytes: &[u8]) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Metadata { sha: String }
    let metadata: Metadata = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid HF metadata / Metadatos HF inválidos: {e}"))?;
    if !hex_digest(&metadata.sha, 40) {
        return Err("Invalid HF Git revision / Revisión Git HF inválida".into());
    }
    Ok(metadata.sha)
}

fn missing_manifest(status: reqwest::StatusCode, final_url: &str, requested_url: &str) -> bool {
    // A redirected/CDN 404 must not silently downgrade integrity policy.
    status == reqwest::StatusCode::NOT_FOUND && final_url == requested_url
}

fn remote_release(client: &reqwest::blocking::Client, profile: ModelProfile) -> Result<(String, Option<Manifest>), String> {
    let repo = repository(profile);
    let name = match profile { ModelProfile::Alpha => "RUNE-ALPHA-GGUF", ModelProfile::Pro => "RUNE-PRO-GGUF" };
    let metadata_url = format!("https://huggingface.co/api/models/Zuz2/{name}");
    let sha = parse_revision(&response_bytes(request(client, &metadata_url, true)?, MAX_METADATA_BYTES)?)?;
    // Both resources are pinned to the same immutable commit, never main.
    let model_url = spec(profile).url.replace("/resolve/main/", &format!("/resolve/{sha}/"));
    let filename = match profile { ModelProfile::Alpha => "rune-alpha.manifest.json", ModelProfile::Pro => "rune-pro.manifest.json" };
    let manifest_url = format!("{repo}/resolve/{sha}/{filename}");
    let response = request(client, &manifest_url, true)?;
    if missing_manifest(response.status(), response.url().as_str(), &manifest_url) {
        return Ok((model_url, None));
    }
    let bytes = response_bytes(response, MAX_MANIFEST_BYTES)?;
    Ok((model_url, Some(Manifest::parse(&bytes, profile)?)))
}

fn path_absent(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false), // Includes dangling symlinks: never adopt/replace them.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(format!("Cannot inspect destination / No se pudo comprobar el destino: {e}")),
    }
}

fn ensure_destinations_absent(dest: &Path, sidecar: &Path, english: bool) -> Result<(), String> {
    if !path_absent(dest)? {
        return Err(t(english, "Ya existe un modelo en el destino; no se reemplazó.", "A model already exists at the destination; it was not replaced.").into());
    }
    if !path_absent(sidecar)? {
        return Err(t(english,
            "Ya existe un manifiesto de destino sin modelo. Revísalo y muévelo manualmente antes de instalar; no se reemplazó.",
            "A destination manifest already exists without a model. Review and move it manually before installing; it was not replaced.").into());
    }
    Ok(())
}

/// Own only paths created successfully with create_new; Drop cannot remove
/// another installer's .part files (including on creation failure).
struct StagedFile { path: PathBuf, file: Option<File> }
impl StagedFile {
    fn new(dir: &Path) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        for _ in 0..16 {
            let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!(".rune-model-{}-{stamp}-{id}.part", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok(Self { path, file: Some(file) }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Cannot create staging file / No se pudo crear archivo temporal: {e}")),
            }
        }
        Err("Temporary file collision / Colisión de archivos temporales".into())
    }
    fn finish(&mut self) -> Result<(), String> {
        self.file.as_ref().unwrap().sync_all().map_err(|e| format!("Cannot sync staging file / No se pudo finalizar la escritura: {e}"))?;
        self.file.take();
        Ok(())
    }
}
impl Drop for StagedFile {
    fn drop(&mut self) {
        self.file.take(); // Close first, also on Windows.
        let _ = fs::remove_file(&self.path);
    }
}

fn local_manifest(path: &Path, profile: ModelProfile) -> Result<Option<Manifest>, String> {
    let sidecar = path.with_extension("manifest.json");
    match File::open(&sidecar) {
        Ok(file) => Ok(Some(Manifest::parse(&read_bounded(file, MAX_MANIFEST_BYTES)?, profile)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling sidecar is not an absent manifest.
            if path_absent(&sidecar)? { Ok(None) }
            else { Err("Cannot read adjacent manifest / No se pudo leer el manifiesto adyacente".into()) }
        }
        Err(e) => Err(format!("Cannot read adjacent manifest / No se pudo leer el manifiesto adyacente: {e}")),
    }
}

fn install(paths: &RuntimePaths, profile: ModelProfile, source: Source, english: bool, tx: &Sender<Update>) -> Result<bool, String> {
    let chosen = match source {
        Source::Local => match rfd::FileDialog::new().add_filter(t(english, "Modelo GGUF", "GGUF model"), &["gguf"]).pick_file() {
            Some(path) => Some(path), None => return Ok(false),
        },
        Source::Download => None,
    };
    let dest = paths.model_for(profile);
    let sidecar = dest.with_extension("manifest.json");
    ensure_destinations_absent(&dest, &sidecar, english)?;
    let dir = dest.parent().ok_or_else(|| t(english, "Ruta de modelo inválida", "Invalid model path"))?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", t(english, "No se pudo crear models/", "Could not create models/")))?;

    let mut reader: Box<dyn Read>;
    let manifest;
    let size;
    let hash: Option<String>;
    if let Some(path) = chosen {
        if !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("gguf")) {
            return Err(t(english, "Elige un archivo .gguf", "Choose a .gguf file").into());
        }
        manifest = local_manifest(&path, profile)?;
        let file = File::open(&path).map_err(|e| format!("Cannot open GGUF / No se pudo abrir GGUF: {e}"))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() { return Err("GGUF must be a regular file / GGUF debe ser un archivo regular".into()); }
        size = manifest.as_ref().map_or(metadata.len(), |m| m.size);
        if metadata.len() != size { return Err("Local GGUF size mismatch / El tamaño GGUF local no coincide".into()); }
        hash = manifest.as_ref().map(|m| m.sha256.clone());
        reader = Box::new(file);
    } else {
        let client = http_client()?;
        let (url, release) = remote_release(&client, profile)?;
        manifest = release;
        let legacy = spec(profile);
        size = manifest.as_ref().map_or(legacy.size, |m| m.size);
        hash = Some(manifest.as_ref().map_or_else(|| legacy.hash.to_owned(), |m| m.sha256.clone()));
        let response = request(&client, &url, false)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(format!("Download failed / Falló la descarga: HTTP {}", response.status()));
        }
        if response.content_length().is_some_and(|n| n != size) {
            return Err(t(english, "El servidor devolvió un tamaño de modelo inesperado.", "The server returned an unexpected model size.").into());
        }
        reader = Box::new(response);
    }
    // Replace the UI's legacy estimate as soon as the actual size is known.
    let _ = tx.send(Update::Progress(0, Some(size)));
    let mut staged = StagedFile::new(dir)?;
    transfer(reader.as_mut(), staged.file.as_mut().unwrap(), size, hash.as_deref(), |written| {
        let _ = tx.send(Update::Progress(written, Some(size)));
    })?;
    staged.finish()?;
    // Verify the copied bytes on disk, not a possibly changing local source.
    if let Some(m) = &manifest { m.verify_file(&staged.path)?; }

    let mut staged_manifest = if let Some(m) = &manifest {
        let bytes = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
        let mut temp = StagedFile::new(dir)?;
        temp.file.as_mut().unwrap().write_all(&bytes).map_err(|e| e.to_string())?;
        temp.finish()?;
        Some(temp)
    } else { None };
    publish_pair(&staged.path, staged_manifest.as_mut().map(|m| m.path.as_path()), &dest, &sidecar, english)?;
    Ok(true)
}

// hard_link creates each destination atomically and fails if it already exists.
// Sidecar first: the runtime must never see a manifest-backed model without its
// manifest. If model publication fails, remove ONLY the sidecar we just linked.
fn publish_pair(temp: &Path, manifest_temp: Option<&Path>, dest: &Path, sidecar: &Path, english: bool) -> Result<(), String> {
    ensure_destinations_absent(dest, sidecar, english)?;
    if let Some(source) = manifest_temp { publish(source, sidecar, english)?; }
    if let Err(error) = publish(temp, dest, english) {
        if manifest_temp.is_some() {
            if let Err(cleanup) = fs::remove_file(sidecar) {
                return Err(format!("{error}; cannot remove our manifest / no se pudo retirar nuestro manifiesto {}: {cleanup}", sidecar.display()));
            }
        }
        return Err(error);
    }
    Ok(())
}

fn publish(temp: &Path, dest: &Path, english: bool) -> Result<(), String> {
    fs::hard_link(temp, dest).map_err(|e| format!("{}: {e}", t(english, "No se pudo publicar sin sobrescribir", "Could not publish without overwriting")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_manifest_404_allows_fallback() {
        let url = "https://huggingface.co/repo/resolve/commit/model.manifest.json";
        assert!(missing_manifest(reqwest::StatusCode::NOT_FOUND, url, url));
        for code in [200, 206, 401, 403, 429, 500, 503] {
            assert!(!missing_manifest(reqwest::StatusCode::from_u16(code).unwrap(), url, url));
        }
        assert!(!missing_manifest(reqwest::StatusCode::NOT_FOUND, "https://cdn.example/missing", url));
    }
    // Real HTTP decoding, but bound to loopback only: never contacts HF.
    fn mock_response(body: &[u8], status: u16, chunked: bool) -> reqwest::blocking::Response {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = body.to_vec();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buffer = [0u8; 2048];
            let _ = socket.read(&mut buffer);
            let mut reply = if chunked {
                format!("HTTP/1.1 {status} Test\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n", body.len()).into_bytes()
            } else {
                format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes()
            };
            reply.extend_from_slice(&body);
            if chunked { reply.extend_from_slice(b"\r\n0\r\n\r\n"); }
            let _ = socket.write_all(&reply);
        });
        let client = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
        let response = request(&client, &format!("http://{address}/manifest.json"), true).unwrap();
        server.join().unwrap();
        response
    }
    #[test]
    fn http_bodies_are_bounded_and_errors_do_not_become_missing_manifests() {
        assert_eq!(response_bytes(mock_response(b"1234", 200, false), 4).unwrap(), b"1234");
        assert!(response_bytes(mock_response(b"12345", 200, false), 4).is_err());
        assert!(response_bytes(mock_response(b"12345", 200, true), 4).is_err());
        for status in [401, 403, 429, 500, 503] {
            assert!(response_bytes(mock_response(b"error", status, false), 100).is_err());
        }
        let bytes = response_bytes(mock_response(b"invalid JSON", 200, true), MAX_MANIFEST_BYTES).unwrap();
        assert!(Manifest::parse(&bytes, ModelProfile::Alpha).is_err());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap(); drop(listener);
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        assert!(request(&client, &format!("http://{address}/missing"), true).is_err());
    }
    #[test]
    fn metadata_revision_is_strict() {
        assert_eq!(parse_revision(format!(r#"{{"sha":"{}"}}"#, "a".repeat(40)).as_bytes()).unwrap(), "a".repeat(40));
        for sha in ["main".to_owned(), "a".repeat(39), "g".repeat(40), "../bad".to_owned()] {
            assert!(parse_revision(format!(r#"{{"sha":"{sha}"}}"#).as_bytes()).is_err());
        }
        assert!(parse_revision(b"{}").is_err());
        assert!(parse_revision(b"not json").is_err());
    }
    #[test]
    fn local_sidecar_is_optional_but_never_ignored_when_invalid() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("rune-local-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let model = dir.join("renamed.gguf");
        let sidecar = model.with_extension("manifest.json");
        fs::write(&model, b"GGUFfake").unwrap();
        assert!(local_manifest(&model, ModelProfile::Alpha).unwrap().is_none());
        fs::write(&sidecar, b"not JSON").unwrap();
        assert!(local_manifest(&model, ModelProfile::Alpha).is_err());
        let json = serde_json::json!({"schema_version":1,"profile":"ALPHA","filename":"rune-alpha.gguf",
            "sha256":"0".repeat(64),"size":8,"base_model":"Qwen/base","architecture":"qwen3",
            "quantization":"Q4_K_M","trained_context":2048});
        fs::write(&sidecar, serde_json::to_vec(&json).unwrap()).unwrap();
        let manifest = local_manifest(&model, ModelProfile::Alpha).unwrap().unwrap();
        assert!(manifest.verify_file(&model).is_err());
        assert!(local_manifest(&model, ModelProfile::Pro).is_err());
        fs::remove_file(sidecar).unwrap(); fs::remove_file(model).unwrap(); fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn publication_and_owned_temp_cleanup() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("rune-setup-test-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dest = dir.join("model.gguf"); let sidecar = dir.join("model.manifest.json");
        let mut model = StagedFile::new(&dir).unwrap();
        model.file.as_mut().unwrap().write_all(b"GGUFfake").unwrap(); model.finish().unwrap();
        let mut manifest = StagedFile::new(&dir).unwrap();
        manifest.file.as_mut().unwrap().write_all(b"{}").unwrap(); manifest.finish().unwrap();
        // Force model link failure after the sidecar link to exercise rollback.
        assert!(publish_pair(&dir.join("missing"), Some(&manifest.path), &dest, &sidecar, true).is_err());
        assert!(!dest.exists()); assert!(!sidecar.exists());
        publish_pair(&model.path, Some(&manifest.path), &dest, &sidecar, true).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"GGUFfake");
        assert!(publish_pair(&model.path, None, &dest, &sidecar, true).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), b"{}");
        fs::remove_file(&dest).unwrap();
        // Even a legacy import must reject a stale destination sidecar.
        assert!(publish_pair(&model.path, None, &dest, &sidecar, true).is_err());
        fs::remove_file(&sidecar).unwrap();
        let model_temp = model.path.clone(); let manifest_temp = manifest.path.clone();
        drop(model); drop(manifest);
        assert!(!model_temp.exists()); assert!(!manifest_temp.exists());
        fs::remove_dir(&dir).unwrap();
    }
}
