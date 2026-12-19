//! Ultron's local model, run with llama.cpp: the same .gguf file and settings as the Python version
//! (llama-cpp-python). `load` is handed to `ultron_core::brain::Brain::set_loader`.
use anyhow::{bail, Context as _};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::OnceLock;
use ultron_core::brain::{chatml, Brain, Engine, Gen, Msg, CHAT};
use std::time::Instant;

static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();

/// llama.cpp starts once per run, even when two threads ask at the same moment.
fn backend() -> anyhow::Result<&'static LlamaBackend> {
    BACKEND.get_or_init(|| LlamaBackend::init().map(|mut b| {
        b.void_logs(); // llama.cpp is chatty: keep data\ultron.log readable
        b
    }).map_err(|e| e.to_string()))
        .as_ref().map_err(|e| anyhow::anyhow!("llama.cpp didn't start: {e}"))
}

pub struct Llama {
    model: LlamaModel,
    template: Option<LlamaChatTemplate>,
    ctx: u32,
    threads: usize,
    batch_threads: usize,
}

/// Loads a .gguf model (a few seconds for the 3B model on an i5).
pub fn load(path: &Path, threads: usize, ctx: u32) -> anyhow::Result<Box<dyn Engine>> {
    if !path.exists() {
        bail!("{} is missing", path.display());
    }
    let model = LlamaModel::load_from_file(backend()?, path, &LlamaModelParams::default())
        .with_context(|| format!("couldn't read {}", path.file_name().unwrap_or_default().to_string_lossy()))?;
    let template = model.chat_template(None).ok();
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(threads);
    Ok(Box::new(Llama { model, template, ctx, threads, batch_threads: cpus.max(threads) }))
}

impl Llama {
    /// The prompt in the model's own chat format (Qwen: ChatML), ending where the assistant speaks.
    pub fn prompt(&self, messages: &[Msg]) -> String {
        let built = self.template.as_ref().and_then(|tmpl| {
            let chat: Vec<LlamaChatMessage> = messages.iter()
                .filter_map(|m| LlamaChatMessage::new(m.role.into(), m.content.clone()).ok()).collect();
            self.model.apply_chat_template(tmpl, &chat, true).ok()
        });
        built.unwrap_or_else(|| chatml(messages))
    }
}

impl Engine for Llama {
    fn chat(&mut self, messages: &[Msg], gen: &Gen) -> anyhow::Result<String> {
        let prompt = self.prompt(messages);
        let vocab = self.model.vocab();
        let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
        let room = self.ctx as usize;
        if tokens.is_empty() || tokens.len() + gen.max_tokens as usize > room {
            bail!("the conversation is {} ({} tokens)", ultron_core::brain::TOO_LONG, tokens.len());
        }
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.ctx))
            .with_n_batch(self.ctx)
            .with_n_threads(self.threads as i32)
            .with_n_threads_batch(self.batch_threads as i32);
        let mut ctx = self.model.new_context(backend()?, params).context("no memory for the model")?;

        let mut batch = LlamaBatch::new(tokens.len().max(1), 1);
        let last = tokens.len() as i32 - 1;
        for (i, tok) in tokens.iter().enumerate() {
            batch.add(*tok, i as i32, &[0], i as i32 == last)?;
        }
        ctx.decode(&mut batch).context("the model couldn't read the question")?;

        // llama-cpp-python's defaults around the given settings: top_k 40, min_p 0.05, last 64 tokens penalised
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(42);
        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::penalties(self.model.n_vocab(), 64, gen.repeat_penalty, 0.0, 0.0),
            LlamaSampler::top_k(40),
            LlamaSampler::top_p(gen.top_p, 1),
            LlamaSampler::min_p(0.05, 1),
            LlamaSampler::temp(gen.temperature),
            LlamaSampler::dist(seed),
        ]);

        let mut out: Vec<u8> = Vec::new();
        let mut pos = tokens.len() as i32;
        let mut batch = LlamaBatch::new(1, 1);
        let mut idx = last;
        for _ in 0..gen.max_tokens {
            let tok = sampler.sample(&ctx, idx); // also accepts it (repeat penalty)
            if vocab.is_eog(tok) {
                break;
            }
            out.extend(vocab.token_to_piece(tok, false, None));
            batch.clear();
            batch.add(tok, pos, &[0], true)?;
            ctx.decode(&mut batch).context("the model stopped mid-sentence")?;
            pos += 1;
            idx = 0;
        }
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }
}

/// What llama.cpp was built with for this CPU (AVX2, FMA, ...).
pub fn system_info() -> String {
    let p = unsafe { llama_cpp_sys_2::llama_print_system_info() };
    if p.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().trim().to_string()
}

/// `Ultron.exe --check-brain`: loads the model, times one short answer and says how fast it is.
/// Each line goes to `say` as soon as it is known, so a slow machine still shows how far it got.
pub fn check(path: &Path, threads: usize, ctx: u32, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    say(&format!("model:   {}", path.display()));
    say(&format!("threads: {threads}, context: {ctx}"));
    backend()?;
    say(&format!("cpu:     {}", system_info()));
    let t = Instant::now();
    let mut engine = load(path, threads, ctx)?;
    say(&format!("loaded in {:.1}s", t.elapsed().as_secs_f32()));
    let messages = Brain::messages("Hello, who are you?", &[], &[], &chrono::Local::now());
    let t = Instant::now();
    engine.chat(&messages, &Gen { max_tokens: 1, ..CHAT })?;
    let read = t.elapsed().as_secs_f32();
    say(&format!("prompt read in {read:.1}s"));
    let t = Instant::now();
    let reply = engine.chat(&messages, &Gen { max_tokens: 17, ..CHAT })?;
    let speed = 16.0 / (t.elapsed().as_secs_f32() - read).max(0.01);
    say(&format!("writes {speed:.1} tokens/s (a full answer is up to {} tokens)", CHAT.max_tokens));
    say(&format!("reply:   {reply}"));
    Ok(())
}
