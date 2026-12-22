use std::{sync::mpsc::{Receiver, Sender}, time::Instant};
use crate::{config::{self, RuntimePaths}, memory::{Memory, StoredMessage}};

#[derive(Clone, Debug)]
pub enum Event { Ready, ModelMissing, Error(String), Delta(String), Done, History(Vec<StoredMessage>), Phase(&'static str), Stats(u64) }
pub enum Command { Prompt(String, bool), Clear, ModelReady, Stop }

pub fn run(paths: RuntimePaths, rx: Receiver<Command>, tx: Sender<Event>) {
    let mut memory = Memory::load(paths.memory());
    let _ = tx.send(Event::History(memory.messages.clone()));
    if !paths.model().is_file() {
        let _ = tx.send(Event::ModelMissing);
        loop {
            match rx.recv() {
                Ok(Command::ModelReady) if paths.model().is_file() => break,
                Ok(Command::Stop) | Err(_) => return,
                _ => {}
            }
        }
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine(&paths, rx, tx.clone(), &mut memory)));
    if let Err(e) = result {
        let msg = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied()).unwrap_or("fallo interno");
        let _ = tx.send(Event::Error(format!("No se pudo iniciar el motor: {msg}")));
    }
}

fn engine(paths: &RuntimePaths, rx: Receiver<Command>, tx: Sender<Event>, memory: &mut Memory) {
    use llama_cpp_2::{
        context::params::{KvCacheType, LlamaContextParams, RopeScalingType},
        llama_backend::LlamaBackend, llama_batch::LlamaBatch,
        model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel, params::LlamaModelParams},
        sampling::LlamaSampler,
    };
    let mut backend = LlamaBackend::init().expect("No se pudo inicializar Vulkan");
    backend.void_logs();
    let model = LlamaModel::load_from_file(&backend, paths.model(), &LlamaModelParams::default().with_n_gpu_layers(config::N_GPU_LAYERS))
        .expect("No se pudo cargar models/rune-alpha.gguf");
    let model: &'static LlamaModel = Box::leak(Box::new(model));
    let params = LlamaContextParams::default()
        .with_n_ctx(std::num::NonZeroU32::new(config::CONTEXT_TOKENS))
        .with_n_batch(config::N_BATCH).with_n_ubatch(config::N_UBATCH)
        .with_rope_scaling_type(RopeScalingType::None).with_rope_freq_scale(1.0)
        .with_type_k(KvCacheType::Q4_0).with_type_v(KvCacheType::Q4_0)
        .with_flash_attention_policy(llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_ENABLED);
    let mut ctx = model.new_context(&backend, params).expect("No se pudo reservar el contexto Vulkan");
    let template = model.chat_template(None).unwrap_or_else(|_| LlamaChatTemplate::new("chatml").expect("plantilla chatml"));
    let _ = tx.send(Event::Ready);

    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Stop => break,
            Command::ModelReady => {},
            Command::Clear => { memory.clear(); ctx.clear_kv_cache(); let _ = tx.send(Event::History(Vec::new())); }
            Command::Prompt(user, english) => {
                let _ = tx.send(Event::Phase("PREPARANDO CONTEXTO"));
                memory.push("user", &user);
                memory.save();
                let mut chat = Vec::new();
                chat.push(LlamaChatMessage::new("system".into(), config::system_prompt_now(english)).expect("system message"));
                // Use recent turns only: bounded prompt size and no accidental replay of the current message.
                let start = memory.messages.len().saturating_sub(13);
                for msg in memory.messages.iter().skip(start) {
                    let content: String = msg.content.chars().take(2400).collect();
                    chat.push(LlamaChatMessage::new(msg.role.clone(), content).expect("chat message"));
                }
                let prompt = match model.apply_chat_template(&template, &chat, true) {
                    Ok(p) => p,
                    Err(e) => { let _ = tx.send(Event::Error(format!("Falló la plantilla de conversación: {e}"))); continue; }
                };
                let vocab = model.vocab();
                let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
                if tokens.len() + config::MAX_OUTPUT_TOKENS >= ctx.n_ctx() as usize {
                    let _ = tx.send(Event::Error("El prompt excede el contexto disponible; usa /limpiar para empezar de nuevo".into())); continue;
                }
                ctx.clear_kv_cache();
                // Prefill in supported batch-sized chunks. Only the final prompt token needs logits.
                let batch_size = ctx.n_batch().max(1) as usize;
                let mut failed = false;
                for (chunk_no, chunk) in tokens.chunks(batch_size).enumerate() {
                    let base = chunk_no * batch_size;
                    let mut batch = LlamaBatch::new(chunk.len(), 1);
                    for (i, token) in chunk.iter().enumerate() {
                        if batch.add(*token, (base + i) as i32, &[0], base + i + 1 == tokens.len()).is_err() { failed = true; break; }
                    }
                    if failed || ctx.decode(&mut batch).is_err() { failed = true; break; }
                }
                if failed { let _ = tx.send(Event::Error("Falló la codificación del prompt".into())); continue; }
                let _ = tx.send(Event::Phase("RAZONANDO"));

                let mut sampler = LlamaSampler::chain_simple([
                    LlamaSampler::top_k(config::TOP_K), LlamaSampler::top_p(config::TOP_P, 1),
                    LlamaSampler::temp(config::TEMPERATURE), LlamaSampler::dist(rand_seed()),
                ]);
                let mut output = String::new();
                let started = Instant::now();
                let mut in_think = false;
                let mut held = String::new();
                for i in 0..config::MAX_OUTPUT_TOKENS {
                    let token = sampler.sample(&ctx, -1);
                    sampler.accept(token);
                    if vocab.is_eog(token) { break; }
                    let piece = String::from_utf8_lossy(&vocab.token_to_piece(token, false, None)).into_owned();
                    held.push_str(&piece);
                    // Carry a short suffix to handle markers split across token boundaries.
                    let lower = held.to_lowercase();
                    loop {
                        let open = lower.find("<think>").or_else(|| lower.find("<|think|>"));
                        let close = lower.find("</think>").or_else(|| lower.find("<|/think|>"));
                        match (in_think, open, close) {
                            (false, Some(a), _) => { let pre = held[..a].to_string(); if !pre.is_empty() { output.push_str(&pre); let _ = tx.send(Event::Delta(pre)); } let marker = if lower[a..].starts_with("<think>") { 7 } else { 9 }; held.drain(..a + marker); in_think = true; }
                            (true, _, Some(a)) => { let marker = if lower[a..].starts_with("</think>") { 8 } else { 10 }; held.drain(..a + marker); in_think = false; let _ = tx.send(Event::Phase("RESPONDIENDO")); }
                            _ => { if !in_think && held.len() > 16 { let n = held.floor_char_boundary(held.len() - 12); let safe = held.drain(..n).collect::<String>(); output.push_str(&safe); let _ = tx.send(Event::Delta(safe)); } break; }
                        }
                    }
                    if output.len() > 40_000 { break; }
                    let mut batch = LlamaBatch::new(1, 1);
                    if batch.add(token, (tokens.len() + i) as i32, &[0], true).is_err() || ctx.decode(&mut batch).is_err() { break; }
                    if i % 4 == 0 { let rate = (i as u64 + 1) * 1000 / started.elapsed().as_millis().max(1) as u64; let _ = tx.send(Event::Stats(rate)); }
                }
                if !in_think && !held.is_empty() { output.push_str(&held); let _ = tx.send(Event::Delta(held)); }
                memory.push("assistant", &output);
                memory.save();
                let _ = tx.send(Event::Done);
                let _ = tx.send(Event::History(memory.messages.clone()));
            }
        }
    }
}
fn rand_seed() -> u32 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos() }
