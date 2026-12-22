//! Instalación opcional del modelo, ejecutada fuera del hilo gráfico.
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::Path, sync::mpsc::Sender, time::{Duration, SystemTime, UNIX_EPOCH}};
use sha2::{Digest, Sha256};
use crate::config::RuntimePaths;

/// URL de descarga del GGUF de RUNE ALPHA.
/// Enlace directo al archivo GGUF publicado, no a la página del repositorio.
const MODEL_DOWNLOAD_URL: &str = "https://huggingface.co/Zuz2/RUNE-ALPHA-GGUF/resolve/main/rune-alpha.gguf";
const HASH: &str = "25dc6b1ab9efcbd2ab27a4ae990f08186e35a26cf76c7eb4fe4622845d6b1e96";
const SIZE: u64 = 2_912_109_856;

pub enum Update { Progress(u64, Option<u64>), Finished(Result<bool, String>) }
pub enum Source { Download, Local }

fn t(english: bool, es: &'static str, en: &'static str) -> &'static str { if english { en } else { es } }

pub fn start(paths: RuntimePaths, source: Source, english: bool, tx: Sender<Update>) {
    std::thread::spawn(move || {
        let result = install(&paths, source, english, &tx);
        let _ = tx.send(Update::Finished(result));
    });
}

fn install(paths: &RuntimePaths, source: Source, english: bool, tx: &Sender<Update>) -> Result<bool, String> {
    let chosen = match source {
        Source::Local => match rfd::FileDialog::new().add_filter(t(english, "Modelo GGUF", "GGUF model"), &["gguf"]).pick_file() {
            Some(path) => Some(path), None => return Ok(false),
        },
        Source::Download => None,
    };
    let dest = paths.model();
    if dest.exists() { return Err(t(english, "Ya existe un modelo en la carpeta de destino; no se reemplazó.", "A model already exists in the destination folder; it was not replaced.").into()); }
    let dir = dest.parent().ok_or_else(|| t(english, "Ruta de modelo inválida", "Invalid model path"))?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", t(english, "No se pudo crear models/", "Could not create models/")))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temp = dir.join(format!(".rune-model-{}-{stamp}.part", std::process::id()));
    let mut out = OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e| format!("{}: {e}", t(english, "No se pudo crear el archivo temporal", "Could not create the temporary file")))?;
    let result = (|| -> Result<(), String> {
        let mut reader: Box<dyn Read>;
        let total;
        let download = chosen.is_none();
        if let Some(path) = chosen {
            let file = File::open(&path).map_err(|e| format!("{}: {e}", t(english, "No se pudo abrir el GGUF elegido", "Could not open the selected GGUF")))?;
            total = file.metadata().ok().map(|m| m.len());
            reader = Box::new(file);
        } else {
            let client = reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(30)).timeout(Duration::from_secs(24 * 3600)).build().map_err(|e| e.to_string())?;
            let response = client.get(MODEL_DOWNLOAD_URL).send().and_then(|r| r.error_for_status()).map_err(|e| format!("{}: {e}", t(english, "Falló la descarga", "Download failed")))?;
            total = response.content_length();
            if total.is_some_and(|n| n != SIZE) { return Err(t(english, "El servidor devolvió un tamaño de modelo inesperado.", "The server returned an unexpected model size.").into()); }
            reader = Box::new(response);
        }
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1024 * 1024];
        let mut written = 0u64;
        let mut magic = Vec::new();
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("{}: {e}", t(english, "No se pudo leer el modelo", "Could not read the model")))?;
            if n == 0 { break; }
            if magic.len() < 4 { let k = (4 - magic.len()).min(n); magic.extend_from_slice(&buf[..k]); }
            out.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", t(english, "No se pudo guardar el modelo", "Could not save the model")))?;
            if download { hasher.update(&buf[..n]); }
            written += n as u64;
            let _ = tx.send(Update::Progress(written, total));
        }
        if magic != b"GGUF" { return Err(t(english, "El archivo elegido no tiene la cabecera GGUF válida.", "The selected file does not have a valid GGUF header.").into()); }
        if total.is_some_and(|n| n != written) { return Err(t(english, "La transferencia quedó incompleta.", "The transfer was incomplete.").into()); }
        if download && (written != SIZE || format!("{:x}", hasher.finalize()) != HASH) { return Err(t(english, "El tamaño o SHA-256 del modelo descargado no coincide; no se instaló.", "The downloaded model's size or SHA-256 does not match; it was not installed.").into()); }
        out.sync_all().map_err(|e| format!("{}: {e}", t(english, "No se pudo finalizar la escritura", "Could not finish writing")))?;
        Ok(())
    })();
    drop(out);
    let result = result.and_then(|()| publish(&temp, &dest, english));
    let _ = fs::remove_file(&temp);
    result.map(|()| true)
}

// hard_link crea el destino atómicamente y falla si ya existe: nunca lo sustituye.
fn publish(temp: &Path, dest: &Path, english: bool) -> Result<(), String> {
    fs::hard_link(temp, dest).map_err(|e| format!("{}: {e}", t(english, "No se pudo publicar el modelo sin sobrescribir", "Could not publish the model without overwriting")))
}
