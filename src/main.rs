#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod config;
mod memory;
mod tools;
mod brain;
mod ui;
mod model_setup;
mod model_manifest;
mod model_info;

use std::sync::mpsc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = config::RuntimePaths::discover();
    paths.ensure_dirs()?;
    let (ct, cr) = mpsc::channel();
    let (et, er) = mpsc::channel();
    std::thread::Builder::new().name("rune-brain".into()).spawn(move || brain::run(paths, cr, et))?;
    let result = ui::run(er, ct.clone(), config::RuntimePaths::discover());
    let _ = ct.send(brain::Command::Stop);
    result?;
    Ok(())
}
