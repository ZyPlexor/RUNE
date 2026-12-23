//! Inspect the real GGUF before deciding whether CPU expert overrides apply.
//! Header reads are bounded; model names/profile labels are not architecture hints.
use std::{fs::File, io::{self, BufReader, Read, Seek, SeekFrom}, path::Path};

const HEADER_LIMIT: u64 = 128 * 1024 * 1024;
const MAX_CONTEXT: u32 = 262_144;

#[derive(Clone, Debug)]
pub struct RuntimeInfo {
    pub architecture: String,
    pub is_moe: bool,
    pub context_tokens: u32,
    pub gpu_layers: u32,
}

impl RuntimeInfo {
    pub fn inspect(path: &Path, default_context: u32) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("GGUF: {e}"))?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let mut reader = HeaderReader { input: BufReader::new(file), end: size.min(HEADER_LIMIT) };
        let header = read_header(&mut reader).map_err(|e| format!("Cabecera GGUF inválida / Invalid GGUF header: {e}"))?;
        let context = std::env::var("RUNE_CONTEXT_TOKENS").ok();
        let layers = std::env::var("RUNE_GPU_LAYERS").ok();
        runtime_info(header, default_context, context.as_deref(), layers.as_deref())
    }
}

struct Header { architecture: String, native_context: u32, experts: u32 }
struct HeaderReader<R> { input: R, end: u64 }
impl<R: Read + Seek> HeaderReader<R> {
    fn exact<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        if self.input.stream_position()?.checked_add(N as u64).is_none_or(|end| end > self.end) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "header exceeds file/budget"));
        }
        self.input.read_exact(&mut bytes)?;
        Ok(bytes)
    }
    fn u32(&mut self) -> io::Result<u32> { Ok(u32::from_le_bytes(self.exact()?)) }
    fn u64(&mut self) -> io::Result<u64> { Ok(u64::from_le_bytes(self.exact()?)) }
    fn skip(&mut self, count: u64) -> io::Result<()> {
        let end = self.input.stream_position()?.checked_add(count)
            .filter(|end| *end <= self.end)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "metadata outside bounded header"))?;
        self.input.seek(SeekFrom::Start(end))?;
        Ok(())
    }
    fn string(&mut self) -> io::Result<String> {
        let length = self.u64()?;
        if length > 4096 { return Err(invalid("metadata string/key too long")); }
        let mut text = Vec::with_capacity(length as usize);
        for _ in 0..length { text.push(self.exact::<1>()?[0]); }
        String::from_utf8(text).map_err(|_| invalid("invalid UTF-8"))
    }
    fn skip_value(&mut self, kind: u32) -> io::Result<()> {
        if let Some(bytes) = scalar_size(kind) { return self.skip(bytes); }
        match kind {
            8 => { let length = self.u64()?; self.skip(length) }
            9 => {
                let element = self.u32()?;
                let count = self.u64()?;
                if count > 2_000_000 { return Err(invalid("metadata array too large")); }
                if let Some(bytes) = scalar_size(element) {
                    self.skip(count.checked_mul(bytes).ok_or_else(|| invalid("array overflow"))?)
                } else if element == 8 {
                    for _ in 0..count { let length = self.u64()?; self.skip(length)?; }
                    Ok(())
                } else { Err(invalid("invalid metadata array type")) }
            }
            _ => Err(invalid("unknown metadata type")),
        }
    }
}
fn invalid(message: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, message) }
fn scalar_size(kind: u32) -> Option<u64> {
    match kind { 0 | 1 | 7 => Some(1), 2 | 3 => Some(2), 4 | 5 | 6 => Some(4), 10 | 11 | 12 => Some(8), _ => None }
}
fn read_header<R: Read + Seek>(reader: &mut HeaderReader<R>) -> io::Result<Header> {
    if reader.exact::<4>()? != *b"GGUF" || reader.u32()? != 3 { return Err(invalid("expected little-endian GGUF v3")); }
    if reader.u64()? == 0 { return Err(invalid("no tensors")); }
    let count = reader.u64()?;
    if count > 100_000 { return Err(invalid("too many metadata entries")); }
    let mut architecture = None;
    let mut contexts = std::collections::HashMap::new();
    let mut experts = std::collections::HashMap::new();
    let mut names = std::collections::HashSet::new();
    for _ in 0..count {
        let key = reader.string()?;
        if !names.insert(key.clone()) { return Err(invalid("duplicate metadata key")); }
        let kind = reader.u32()?;
        if key == "general.architecture" {
            if kind != 8 { return Err(invalid("architecture must be STRING")); }
            architecture = Some(reader.string()?);
        } else if key.ends_with(".context_length") || key.ends_with(".expert_count") {
            if kind != 4 { return Err(invalid("context/expert count must be UINT32")); }
            let value = reader.u32()?;
            if key.ends_with(".context_length") { contexts.insert(key, value); }
            else { experts.insert(key, value); }
        } else { reader.skip_value(kind)?; }
    }
    let architecture = architecture.ok_or_else(|| invalid("missing architecture"))?;
    if !matches!(architecture.as_str(), "qwen3" | "qwen35" | "qwen35moe") {
        return Err(invalid("supported architectures: qwen3, qwen35, qwen35moe"));
    }
    let native_context = contexts.get(&format!("{architecture}.context_length")).copied()
        .filter(|n| *n >= 2048).ok_or_else(|| invalid("missing/invalid native context"))?;
    let experts = experts.get(&format!("{architecture}.expert_count")).copied().unwrap_or(0);
    Ok(Header { architecture, native_context, experts })
}
fn runtime_info(header: Header, default_context: u32, context: Option<&str>, layers: Option<&str>) -> Result<RuntimeInfo, String> {
    let limit = header.native_context.min(MAX_CONTEXT);
    let context_tokens = match context {
        Some(value) => value.parse::<u32>().ok().filter(|n| *n >= 2048 && *n <= limit)
            .ok_or_else(|| format!("RUNE_CONTEXT_TOKENS: usa / use 2048..={limit}"))?,
        None => default_context.clamp(2048, limit),
    };
    let gpu_layers = match layers {
        Some(value) => value.parse::<u32>().ok().filter(|n| *n <= 999)
            .ok_or_else(|| "RUNE_GPU_LAYERS: usa / use 0..=999".to_string())?,
        None => crate::config::N_GPU_LAYERS,
    };
    Ok(RuntimeInfo { is_moe: header.architecture == "qwen35moe" || header.experts > 0,
                     architecture: header.architecture, context_tokens, gpu_layers })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn text(bytes: &mut Vec<u8>, s: &str) { bytes.extend((s.len() as u64).to_le_bytes()); bytes.extend(s.as_bytes()); }
    fn fixture(arch: &str) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes()); bytes.extend(1u64.to_le_bytes()); bytes.extend(3u64.to_le_bytes());
        // Deliberately context before architecture: field ordering must not matter.
        text(&mut bytes, &format!("{arch}.context_length")); bytes.extend(4u32.to_le_bytes()); bytes.extend(131_072u32.to_le_bytes());
        text(&mut bytes, "general.architecture"); bytes.extend(8u32.to_le_bytes()); text(&mut bytes, arch);
        text(&mut bytes, "tokenizer.example"); bytes.extend(9u32.to_le_bytes()); bytes.extend(8u32.to_le_bytes()); bytes.extend(2u64.to_le_bytes());
        text(&mut bytes, "preserve"); text(&mut bytes, "skip correctly");
        bytes
    }
    #[test]
    fn detects_real_dense_and_moe_not_product_name() {
        for arch in ["qwen3", "qwen35", "qwen35moe"] {
            let data = fixture(arch);
            let mut reader = HeaderReader { end: data.len() as u64, input: Cursor::new(data) };
            let info = runtime_info(read_header(&mut reader).unwrap(), 4096, None, None).unwrap();
            assert_eq!(info.architecture, arch); assert_eq!(info.is_moe, arch == "qwen35moe");
            assert_eq!(info.context_tokens, 4096);
        }
    }
    #[test]
    fn rejects_truncated_and_unsupported_headers() {
        let data = fixture("qwen3");
        for length in 0..data.len() {
            let mut reader = HeaderReader { end: length as u64, input: Cursor::new(&data[..length]) };
            assert!(read_header(&mut reader).is_err());
        }
        let data = fixture("not-supported");
        let mut reader = HeaderReader { end: data.len() as u64, input: Cursor::new(data) };
        assert!(read_header(&mut reader).is_err());
    }
    #[test]
    fn bounds_runtime_overrides() {
        fn header() -> Header { Header { architecture: "qwen3".into(), native_context: 8192, experts: 0 } }
        assert_eq!(runtime_info(header(), 4096, Some("8192"), Some("0")).unwrap().gpu_layers, 0);
        for value in ["0", "1024", "9000", "-1", "abc"] { assert!(runtime_info(header(), 4096, Some(value), None).is_err()); }
        assert!(runtime_info(header(), 4096, None, Some("1000")).is_err());
    }
    #[test]
    fn alpha_defaults_to_200k_and_pro_to_128k() {
        let header = || Header { architecture: "qwen35".into(), native_context: 262_144, experts: 0 };
        let alpha = runtime_info(header(), crate::config::ModelProfile::Alpha.context_tokens(), None, None).unwrap();
        let pro = runtime_info(header(), crate::config::ModelProfile::Pro.context_tokens(), None, None).unwrap();
        assert_eq!(alpha.context_tokens, 204_800);
        assert_eq!(pro.context_tokens, 131_072);
        assert_eq!(runtime_info(header(), 204_800, Some("8192"), None).unwrap().context_tokens, 8192);
        let small = Header { architecture: "qwen3".into(), native_context: 8192, experts: 0 };
        assert_eq!(runtime_info(small, 204_800, None, None).unwrap().context_tokens, 8192);
    }
}
