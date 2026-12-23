use std::{sync::mpsc::{Receiver, Sender}, time::Instant};
use crate::{config::{self, ModelProfile, RuntimePaths}, memory::{Memory, StoredMessage}};

#[derive(Clone, Debug)]
pub enum Event { Ready(ModelProfile, crate::model_info::RuntimeInfo), ModelMissing(ModelProfile), Loading(ModelProfile), Error(String), Delta(String), Done, History(Vec<StoredMessage>), Phase(&'static str), Stats(u64) }
pub enum Command { Prompt(String, bool), SelectProfile(ModelProfile), Clear, ModelReady, Stop }

pub fn run(paths: RuntimePaths, rx: Receiver<Command>, tx: Sender<Event>) {
    let mut memory = Memory::load(paths.memory());
    let _ = tx.send(Event::History(memory.messages.clone()));
    let mut profile = ModelProfile::Alpha;
    loop {
        if !paths.model_for(profile).is_file() {
            let _ = tx.send(Event::ModelMissing(profile));
        } else {
            let _ = tx.send(Event::Loading(profile));
            // Each session owns its model; unwinding or switching drops the context
            // before the model and backend. No self-references or leaked allocations.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine(&paths, profile, &rx, &tx, &mut memory)
            }));
            match result {
                Ok(Ok(Some(next))) => { profile = next; continue; }
                Ok(Ok(None)) => return,
                Ok(Err(msg)) => { let _ = tx.send(Event::Error(msg)); }
                Err(e) => {
                    let msg = e.downcast_ref::<String>().map(String::as_str)
                        .or_else(|| e.downcast_ref::<&str>().copied()).unwrap_or("fallo interno");
                    let _ = tx.send(Event::Error(format!("{}: fallo del motor: {msg}", profile.label())));
                }
            }
        }
        // Missing files and recoverable loading failures never end the command loop.
        match wait_for_model(profile, &rx, &tx, &mut memory) {
            Some(next) => profile = next,
            None => return,
        }
    }
}

fn wait_for_model(profile: ModelProfile, rx: &Receiver<Command>, tx: &Sender<Event>, memory: &mut Memory) -> Option<ModelProfile> {
    loop {
        match rx.recv() {
            Ok(Command::SelectProfile(next)) => return Some(next),
            Ok(Command::ModelReady) => return Some(profile),
            Ok(Command::Stop) | Err(_) => return None,
            Ok(Command::Clear) => { memory.clear(); let _ = tx.send(Event::History(Vec::new())); }
            Ok(Command::Prompt(_, _)) => {
                let _ = tx.send(Event::Error(format!("{} no está disponible; selecciona un perfil o reintenta con ModelReady", profile.label())));
            }
        }
    }
}

fn context_params(info: &crate::model_info::RuntimeInfo) -> llama_cpp_2::context::params::LlamaContextParams {
    use llama_cpp_2::context::params::{KvCacheType, LlamaContextParams, RopeScalingType};
    let params = LlamaContextParams::default()
        .with_n_ctx(std::num::NonZeroU32::new(info.context_tokens))
        .with_n_batch(config::N_BATCH).with_n_ubatch(config::N_UBATCH)
        .with_rope_scaling_type(RopeScalingType::None).with_rope_freq_scale(1.0)
        .with_type_k(KvCacheType::Q4_0).with_type_v(KvCacheType::Q4_0)
        .with_offload_kqv(true).with_op_offload(true)
        .with_flash_attention_policy(llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_ENABLED);
    if info.is_moe {
        let threads = num_cpus::get_physical().max(1).min(i32::MAX as usize) as i32;
        params.with_n_threads(threads).with_n_threads_batch(threads)
    } else { params }
}

// Do not ban ordinary words such as "pro", "program" or "alpha" globally.
// Only suppress tokens containing the other complete product name.
fn blocked_identity_piece(profile: ModelProfile, piece: &str) -> bool {
    let lower = piece.to_lowercase();
    let trimmed = lower.trim();
    config::IDENTITY_BLOCKLIST.iter().any(|name| lower.contains(name))
        || match profile {
            ModelProfile::Alpha => lower.contains("rune pro") || lower.contains("rune-pro"),
            ModelProfile::Pro => lower.contains("rune alpha") || lower.contains("rune-alpha") || trimmed == "alpha",
        }
}

fn engine(paths: &RuntimePaths, profile: ModelProfile, rx: &Receiver<Command>, tx: &Sender<Event>, memory: &mut Memory) -> Result<Option<ModelProfile>, String> {
    use llama_cpp_2::{
        llama_backend::LlamaBackend, llama_batch::LlamaBatch,
        model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel, params::LlamaModelParams},
        sampling::LlamaSampler,
        token::{LlamaToken, logit_bias::LlamaLogitBias},
    };
    let info = crate::model_info::RuntimeInfo::inspect(&paths.model_for(profile), profile.context_tokens())?;
    paths.log_line(&format!("GGUF {}: architecture={}, MoE={}, context={}, GPU layers requested={}",
        profile.label(), info.architecture, info.is_moe, info.context_tokens, info.gpu_layers));
    let mut backend = LlamaBackend::init().map_err(|e| format!("No se pudo inicializar Vulkan: {e}"))?;
    backend.void_logs();
    // add_cpu_moe_override stores pointers into the parameters: pin before
    // adding overrides and keep the allocation alive throughout model loading.
    let mut model_params = Box::pin(LlamaModelParams::default().with_n_gpu_layers(info.gpu_layers));
    if info.is_moe { model_params.as_mut().add_cpu_moe_override(); }
    let model = LlamaModel::load_from_file(&backend, paths.model_for(profile), model_params.as_ref().get_ref())
        .map_err(|e| format!("No se pudo cargar {} ({}): {e}", profile.label(), profile.model_rel()))?;
    let mut ctx = model.new_context(&backend, context_params(&info))
        .map_err(|e| format!("No se pudo reservar el contexto Vulkan para {}: {e}", profile.label()))?;
    let template = model.chat_template(None).unwrap_or_else(|_| LlamaChatTemplate::new("chatml").expect("plantilla chatml"));
    let vocab = model.vocab();
    let biases: Vec<_> = (0..vocab.n_tokens()).filter_map(|id| {
        let token = LlamaToken::new(id);
        if vocab.is_eog(token) || vocab.is_control(token) { return None; }
        let bytes = vocab.token_to_piece(token, false, None);
        blocked_identity_piece(profile, &String::from_utf8_lossy(&bytes))
            .then(|| LlamaLogitBias::new(token, config::LOGIT_BIAS_BLOCK))
    }).collect();
    let _ = tx.send(Event::Ready(profile, info.clone()));

    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Stop => return Ok(None),
            Command::SelectProfile(next) if next != profile => return Ok(Some(next)),
            Command::SelectProfile(_) | Command::ModelReady => { let _ = tx.send(Event::Ready(profile, info.clone())); },
            Command::Clear => { memory.clear(); ctx.clear_kv_cache(); let _ = tx.send(Event::History(Vec::new())); }
            Command::Prompt(user, english) => {
                let _ = tx.send(Event::Phase("PREPARANDO CONTEXTO"));
                memory.push("user", &user);
                memory.save();
                let mut chat = Vec::new();
                chat.push(LlamaChatMessage::new("system".into(), config::system_prompt_now(profile, english)).expect("system message"));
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
                    LlamaSampler::logit_bias(vocab.n_tokens(), &biases),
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
    Ok(None)
}
fn rand_seed() -> u32 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos() }
