//! Ultron's local model, run with llama.cpp: the same .gguf file and settings as the Python version
//! (llama-cpp-python). `load` is handed to `ultron_core::brain::Brain::set_loader`.
use anyhow::{bail, Context as _};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use ultron_core::brain::{chatml, Brain, Engine, Gen, Msg, CHAT, INTERRUPTED, WAITING};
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
    /// Leaked on load so the context can borrow it; given back in `drop`, after the context.
    model: &'static LlamaModel,
    template: Option<LlamaChatTemplate>,
    ctx: u32,
    threads: usize,
    batch_threads: usize,
    /// the threads the session was made with (0: the usual ones)
    lent: usize,
    /// Kept between answers: what the model has already read (the system prompt, the conversation so far)
    /// is not read again, only what is new.
    session: Option<LlamaContext<'static>>,
    read: Vec<LlamaToken>,
}

impl Drop for Llama {
    fn drop(&mut self) {
        self.session = None; // the context goes first: it points into the model
        // SAFETY: `model` came from Box::leak in `load` and nothing borrows it any more.
        unsafe { drop(Box::from_raw(self.model as *const LlamaModel as *mut LlamaModel)) };
    }
}

/// Written for models that think before they answer, or with marks of their own: llama.cpp's simple reader gets these wrong.
fn newer(template: &str) -> bool {
    ["enable_thinking", "<|turn>", "[SYSTEM_PROMPT]", "raise_exception"].iter().any(|m| template.contains(m)) && !template.contains("You are Qwen, created by Alibaba Cloud")
}

/// The model's own template, without thinking (too slow on a laptop).
fn render(template: &str, messages: &[Msg]) -> Option<String> {
    let mut env = minijinja::Environment::new();
    env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
    env.add_function("raise_exception", |why: String| -> Result<String, minijinja::Error> { Err(minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, why)) });
    env.add_function("strftime_now", |f: String| chrono::Local::now().format(&f).to_string());
    env.set_trim_blocks(true);
    env.set_lstrip_blocks(true);
    env.add_template("chat", template).ok()?;
    let chat: Vec<_> = messages.iter().map(|m| minijinja::context! { role => m.role, content => m.content }).collect();
    env.get_template("chat").ok()?.render(minijinja::context! { messages => chat, add_generation_prompt => true, enable_thinking => false, bos_token => "", eos_token => "" }).ok()
}

/// Some templates want one system message, the first: the later ones go with the owner's words.
fn simpler(messages: &[Msg]) -> Vec<Msg> {
    let (mut out, mut held): (Vec<Msg>, String) = (vec![], String::new());
    for (i, m) in messages.iter().enumerate() {
        if m.role == "system" && i > 0 {
            held += &m.content;
            held += "\n\n";
        } else {
            out.push(Msg { role: m.role, content: std::mem::take(&mut held) + &m.content });
        }
    }
    out
}

/// How many tokens at the start of `a` and `b` are the same.
pub fn shared(a: &[LlamaToken], b: &[LlamaToken]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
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
    let model: &'static LlamaModel = Box::leak(Box::new(model));
    Ok(Box::new(Llama { model, template, ctx, threads, batch_threads: cpus.max(threads), lent: 0, session: None, read: Vec::new() }))
}

impl Llama {
    /// The prompt in the model's own chat format (Qwen: ChatML), ending where the assistant speaks.
    pub fn prompt(&self, messages: &[Msg]) -> String {
        let source = self.template.as_ref().and_then(|t| t.to_str().ok()).unwrap_or("");
        if newer(source) {
            if let Some(p) = render(source, messages).or_else(|| render(source, &simpler(messages))) {
                return p;
            }
        }
        let built = self.template.as_ref().and_then(|tmpl| {
            let chat: Vec<LlamaChatMessage> = messages.iter()
                .filter_map(|m| LlamaChatMessage::new(m.role.into(), m.content.clone()).ok()).collect();
            self.model.apply_chat_template(tmpl, &chat, true).ok()
        });
        built.unwrap_or_else(|| chatml(messages))
    }
}

impl Llama {
    fn answer(&mut self, tokens: &[LlamaToken], gen: &Gen) -> anyhow::Result<String> {
        if self.session.is_none() || self.lent != gen.threads {
            self.session = None;
            self.lent = gen.threads;
            let (one, many) = if gen.threads > 0 { (gen.threads, gen.threads) } else { (self.threads, self.batch_threads) };
            let params = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(self.ctx))
                .with_n_batch(self.ctx)
                .with_n_threads(one as i32)
                .with_n_threads_batch(many as i32);
            self.session = Some(self.model.new_context(backend()?, params).context("no memory for the model")?);
            self.read.clear();
        }
        let model = self.model;
        let ctx = self.session.as_mut().expect("just made");
        let vocab = model.vocab();

        // what the model already read stays; at least the last token is read again, for its next-word guess
        let mut keep = shared(&self.read, tokens).min(tokens.len() - 1);
        if !ctx.clear_kv_cache_seq(Some(0), Some(keep as u32), None)? {
            ctx.clear_kv_cache();
            keep = 0;
        }
        self.read.truncate(keep);
        let new = &tokens[keep..];
        // study gives way to the owner's questions: it reads in small bites and looks up after each
        let gives_way = || gen.background && WAITING.load(Ordering::SeqCst) > 0;
        let bite = if gen.background { 64 } else { new.len().max(1) };
        let mut last = 0;
        for (b, part) in new.chunks(bite).enumerate() {
            if gives_way() {
                bail!(INTERRUPTED);
            }
            let mut batch = LlamaBatch::new(part.len(), 1);
            last = part.len() - 1;
            for (i, tok) in part.iter().enumerate() {
                batch.add(*tok, (keep + b * bite + i) as i32, &[0], b * bite + i + 1 == new.len())?;
            }
            ctx.decode(&mut batch).context("the model couldn't read the question")?;
            self.read.extend_from_slice(part);
        }

        // llama-cpp-python's defaults around the given settings: top_k 40, min_p 0.05, last 64 tokens penalised
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(42);
        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::penalties(model.n_vocab(), 64, gen.repeat_penalty, 0.0, 0.0),
            LlamaSampler::top_k(40),
            LlamaSampler::top_p(gen.top_p, 1),
            LlamaSampler::min_p(0.05, 1),
            LlamaSampler::temp(gen.temperature),
            LlamaSampler::dist(seed),
        ]);

        let mut out: Vec<u8> = Vec::new();
        let mut batch = LlamaBatch::new(1, 1);
        let mut idx = last as i32;
        for _ in 0..gen.max_tokens {
            if gives_way() {
                bail!(INTERRUPTED);
            }
            let tok = sampler.sample(ctx, idx); // also accepts it (repeat penalty)
            if vocab.is_eog(tok) {
                break;
            }
            out.extend(vocab.token_to_piece(tok, false, None));
            batch.clear();
            batch.add(tok, self.read.len() as i32, &[0], true)?;
            ctx.decode(&mut batch).context("the model stopped mid-sentence")?;
            self.read.push(tok);
            idx = 0;
        }
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }
}

impl Engine for Llama {
    fn chat(&mut self, messages: &[Msg], gen: &Gen) -> anyhow::Result<String> {
        let prompt = self.prompt(messages);
        let tokens = self.model.vocab().tokenize(prompt.as_bytes(), true, true);
        if tokens.is_empty() || tokens.len() + gen.max_tokens as usize > self.ctx as usize {
            bail!("the conversation is {} ({} tokens)", ultron_core::brain::TOO_LONG, tokens.len());
        }
        let answer = self.answer(&tokens, gen);
        if answer.as_ref().is_err_and(|e| e.to_string() != INTERRUPTED) {
            self.session = None; // start clean next time
            self.read.clear();
        }
        answer
    }

    fn warm(&mut self, messages: &[Msg]) {
        let _ = self.chat(messages, &Gen { max_tokens: 0, ..CHAT });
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
    let messages = Brain::messages("Hello, who are you?", "en", &[], &[], &chrono::Local::now());
    let t = Instant::now();
    engine.chat(&messages, &Gen { max_tokens: 1, ..CHAT })?;
    let read = t.elapsed().as_secs_f32();
    say(&format!("prompt read in {read:.1}s"));
    let t = Instant::now();
    let reply = engine.chat(&messages, &Gen { max_tokens: 17, ..CHAT })?;
    // the prompt is already read (kept from the first call): this is only the writing
    let speed = 17.0 / t.elapsed().as_secs_f32().max(0.01);
    say(&format!("writes {speed:.1} tokens/s (a full answer is up to {} tokens)", CHAT.max_tokens));
    say(&format!("reply:   {reply}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk() -> Vec<Msg> {
        [("system", "You are Ultron."), ("user", "Hi"), ("assistant", "Good evening, sir."), ("system", "It is 18:05."), ("user", "And now?")]
            .into_iter().map(|(role, c)| Msg { role, content: c.into() }).collect()
    }

    #[test]
    fn newer_templates() {
        // thinking is switched off, and nothing is escaped
        let t = "{% for m in messages %}<{{ m.role }}>{{ m.content.strip() }}{% endfor %}{% if enable_thinking is defined and enable_thinking is false %}<no thinking>{% endif %}";
        assert!(newer(t));
        assert!(render(t, &talk()).unwrap().ends_with("<user>And now?<no thinking>"));
        // one that refuses a second system message gets it with the owner's words
        let strict = "{% for m in messages %}{% if m.role == 'system' and not loop.first %}{{ raise_exception('only first') }}{% endif %}<{{ m.role }}>{{ m.content }}{% endfor %}";
        assert!(render(strict, &talk()).is_none());
        assert!(render(strict, &simpler(&talk())).unwrap().ends_with("<user>It is 18:05.\n\nAnd now?"));
        // the brain Ultron has now is read as before
        assert!(!newer("{{ 'You are Qwen, created by Alibaba Cloud' }}{{ raise_exception('x') }}"));
    }
}
