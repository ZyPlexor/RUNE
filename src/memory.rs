use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::PathBuf};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredMessage { pub role: String, pub content: String, pub timestamp: String }
#[derive(Default, Serialize, Deserialize)] struct MemoryData { version: u32, messages: Vec<StoredMessage> }
pub struct Memory { path: PathBuf, pub messages: Vec<StoredMessage> }
impl Memory {
 pub fn load(path: PathBuf) -> Self { let messages=fs::read(&path).ok().and_then(|b|serde_json::from_slice::<MemoryData>(&b).ok()).map(|d|d.messages).unwrap_or_default(); Self{path,messages} }
 pub fn push(&mut self, role:&str, content:&str) { self.messages.push(StoredMessage{role:role.into(),content:content.into(),timestamp:chrono::Local::now().to_rfc3339()}); }
 pub fn save(&self) { if let Some(p)=self.path.parent(){let _=fs::create_dir_all(p);} let tmp=self.path.with_extension("json.tmp"); if let Ok(mut f)=fs::File::create(&tmp){if serde_json::to_writer_pretty(&mut f,&MemoryData{version:1,messages:self.messages.clone()}).is_ok(){let _=f.flush();let _=fs::rename(tmp,&self.path);}} }
 pub fn clear(&mut self){self.messages.clear();self.save();}
}
