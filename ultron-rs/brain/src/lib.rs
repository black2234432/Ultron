//! Ultron's local model, run with llama.cpp: the same .gguf file and settings as the Python version
//! (llama-cpp-python). `load` is handed to `ultron_core::brain::Brain::set_loader`.
pub mod card;

use anyhow::{bail, Context as _};
use llama_cpp_2::context::params::{LlamaContextParams, LlamaContextType};
use llama_cpp_2::context::session::{LlamaStateSeqFlags, SeqState};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::speculative::{MtpSpeculative, MtpSpeculativeParams};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use ultron_core::brain::{chatml, Brain, Engine, Gen, Msg, Note, stopped, CHAT, INTERRUPTED, STOPPED, WAITING};
use std::time::{Duration, Instant};
use ultron_core::calm;

static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();

/// llama.cpp starts once per run, even when two threads ask at the same moment.
fn backend() -> anyhow::Result<&'static LlamaBackend> {
    BACKEND.get_or_init(|| LlamaBackend::init().map(|mut b| {
        b.void_logs(); // llama.cpp is chatty: keep data\ultron.log readable
        b
    }).map_err(|e| e.to_string()))
        .as_ref().map_err(|e| anyhow::anyhow!("llama.cpp didn't start: {e}"))
}

/// The model's working memory, alone or with its helper.
enum Session {
    Alone(LlamaContext<'static>),
    /// The helper guesses a few words, the model checks them all in one go: reading several is hardly slower than
    /// writing one. Only words the model would have said itself are kept, so the answers don't change.
    Helped(Box<MtpSpeculative<'static>>),
}

impl Session {
    fn ctx(&mut self) -> &mut LlamaContext<'static> {
        match self {
            Session::Alone(c) => c,
            Session::Helped(h) => h.target_context_mut(),
        }
    }
}

/// How many words the helper guesses at once, and how sure it must be of each.
const GUESSES: (i32, f32) = (3, 0.6);

pub struct Llama {
    /// Leaked on load so the context can borrow it; given back in `drop`, after the context.
    model: &'static LlamaModel,
    /// A very small model made to guess what `model` says next (leaked and given back the same way).
    helper: Option<&'static LlamaModel>,
    path: std::path::PathBuf,
    template: Option<LlamaChatTemplate>,
    ctx: u32,
    threads: usize,
    batch_threads: usize,
    /// the threads the session was made with (0: the usual ones)
    lent: usize,
    /// Kept between answers: what the model has already read (the system prompt, the conversation so far)
    /// is not read again, only what is new.
    session: Option<Session>,
    read: Vec<LlamaToken>,
    /// on the graphics card: where that is written down (card.rs)
    card: Option<std::path::PathBuf>,
    on_card: bool,
}

/// What the model has read, taken out of its working memory: tens of megabytes at most, and put back in a moment.
struct Read {
    tokens: Vec<LlamaToken>,
    main: SeqState,
    helper: Option<SeqState>,
}

impl Drop for Llama {
    fn drop(&mut self) {
        self.session = None; // the context goes first: it points into the model
        // SAFETY: they came from Box::leak in `load` and nothing borrows it any more.
        for m in self.helper.take().into_iter().chain([self.model]) {
            unsafe { drop(Box::from_raw(m as *const LlamaModel as *mut LlamaModel)) };
        }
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

/// A file cut short by a power cut, or a damaged one, isn't given to llama.cpp.
fn sums(file: &Path) -> Option<String> {
    let of = |p: &Path| std::fs::read(p).ok().map(|b| {
        // FNV-1a, eight bytes at a time
        let one = b.chunks(8).fold(0xcbf29ce484222325u64, |h, c| {
            let mut w = [0; 8];
            w[..c.len()].copy_from_slice(c);
            (h ^ u64::from_le_bytes(w)).wrapping_mul(0x100000001b3).rotate_left(23)
        });
        format!("{} {one:x}", b.len())
    });
    let first = of(file)?;
    Some(format!("{first} {}", of(&file.with_extension("read2")).unwrap_or_default()))
}

/// The helper of a model: `<name>.helper` next to it.
pub fn helper_of(path: &Path) -> std::path::PathBuf {
    path.with_extension("helper")
}

/// Loads a .gguf model (a few seconds for the 3B model on an i5).
pub fn load(path: &Path, threads: usize, ctx: u32) -> anyhow::Result<Box<dyn Engine>> {
    if !path.exists() {
        bail!("{} is missing", path.display());
    }
    // (the card is the game's while there is one)
    if let Some(notes) = if calm::game() { None } else { card::wanted(path, threads, ctx) } {
        card::answering(&notes, true);
        match load_on(path, threads, ctx, true) {
            Ok(mut brain) => {
                eprintln!("[brain] on the graphics card");
                brain.card = Some(notes);
                return Ok(Box::new(brain));
            }
            Err(e) => {
                card::answering(&notes, false);
                eprintln!("[brain] not on the graphics card this time: {e:#}");
            }
        }
    }
    card::switch(BACKEND.get().is_some());
    Ok(Box::new(load_on(path, threads, ctx, false)?))
}

fn load_on(path: &Path, threads: usize, ctx: u32, on_card: bool) -> anyhow::Result<Llama> {
    backend()?;
    let params = || -> anyhow::Result<_> {
        // (no device at all: a Mac's graphics part would otherwise still help itself to some of the work)
        if !on_card { return Ok(LlamaModelParams::default().with_devices(&[])?.with_n_gpu_layers(0)) }
        let card = card::device().context("llama.cpp doesn't see the card")?;
        Ok(LlamaModelParams::default().with_devices(&[card])?.with_n_gpu_layers(999))
    };
    let model = LlamaModel::load_from_file(backend()?, path, &params()?)
        .with_context(|| format!("couldn't read {}", path.file_name().unwrap_or_default().to_string_lossy()))?;
    let template = model.chat_template(None).ok();
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(threads);
    let model: &'static LlamaModel = Box::leak(Box::new(model));
    let side = helper_of(path);
    // without its helper a model says the same things, only slower
    let helper = side.is_file().then(|| LlamaModel::load_from_file(backend()?, &side, &params()?).map_err(anyhow::Error::from)
        .map(|m| &*Box::leak(Box::new(m)))).and_then(|h| h.map_err(|e| eprintln!("[brain] the helper didn't load: {e}")).ok());
    Ok(Llama { path: path.into(), model, helper, template, ctx, threads, batch_threads: cpus.max(threads), lent: 0, session: None, read: Vec::new(), card: None, on_card })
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
    /// With the helper when there is one and it fits; otherwise the model writes alone.
    fn with_helper(&self, main: LlamaContext<'static>, params: LlamaContextParams) -> anyhow::Result<Session> {
        let Some(helper) = self.helper else { return Ok(Session::Alone(main)) };
        let made = helper.new_context_with_ctx_other(backend()?, params.clone().with_context_type(LlamaContextType::Mtp), &main);
        match made {
            Ok(side) => {
                let how = MtpSpeculativeParams { n_max: GUESSES.0, n_min: 0, p_min: GUESSES.1 };
                match MtpSpeculative::new(main, side, how) {
                    Ok(h) => Ok(Session::Helped(Box::new(h))),
                    Err(e) => {
                        eprintln!("[brain] without the helper: {e}");
                        Ok(Session::Alone(self.model.new_context(backend()?, params).context("no memory for the model")?))
                    }
                }
            }
            Err(e) => {
                eprintln!("[brain] without the helper: {e}");
                Ok(Session::Alone(main))
            }
        }
    }

    /// What the kept instructions were read with: this Ultron, this model, this memory. Anything else reads them again.
    fn mark(&self) -> String {
        let file = |p: &Path| std::fs::metadata(p).map(|m| format!("{} {:?}", m.len(), m.modified().ok())).unwrap_or_default();
        format!("{}\n{}\n{}\n{} {} {}", std::env::current_exe().map(|p| file(&p)).unwrap_or_default(), file(&self.path), file(&helper_of(&self.path)),
                self.ctx, self.on_card, self.helper.is_some())
    }
    /// The instructions, read and kept on the disk (never the conversation or the memories). The mark goes last.
    fn keep(&mut self, to: &Path) {
        let (mark, read, text) = (self.mark(), self.read.clone(), to.with_extension("read.txt"));
        let side = to.with_extension("read2");
        let _ = (std::fs::remove_file(&text), std::fs::remove_file(&side));
        let done = match self.session.as_mut() {
            Some(Session::Alone(c)) => c.state_seq_save_file(to, 0, &read).is_ok(),
            Some(Session::Helped(h)) => h.target_context_mut().state_seq_save_file(to, 0, &read).is_ok()
                // (a helper that looks into the model's own memory has nothing of its own to keep, only the 8 bytes that say so)
                && (h.draft_context_mut().state_seq_get_size_ext(0, LlamaStateSeqFlags::empty()) <= 8
                    || h.draft_context_mut().state_seq_save_file(&side, 0, &read).is_ok()),
            None => false,
        };
        let sum = if done { sums(to) } else { None };
        if let Some(sum) = sum { let _ = std::fs::write(text, format!("{mark}\n{sum}")); }
    }
    fn recall(&mut self, from: &Path) -> bool {
        let Ok(said) = std::fs::read_to_string(from.with_extension("read.txt")) else { return false };
        if sums(from).is_none_or(|sum| said != format!("{}\n{sum}", self.mark())) { return false }
        let (room, side) = (self.ctx as usize, from.with_extension("read2"));
        let read = match self.session.as_mut() {
            Some(Session::Alone(c)) => c.state_seq_load_file(from, 0, room).ok(),
            Some(Session::Helped(h)) => h.target_context_mut().state_seq_load_file(from, 0, room).ok()
                .filter(|_| !side.exists() || h.draft_context_mut().state_seq_load_file(&side, 0, room).is_ok()),
            None => None,
        };
        match read {
            Some((tokens, _)) => { self.read = tokens; true }
            None => { self.forget(); false }
        }
    }

    /// The next answer reads everything again.
    fn forget(&mut self) {
        self.session = None;
        self.read.clear();
    }

    fn take_out(&mut self) -> Option<Read> {
        let all = LlamaStateSeqFlags::empty();
        let (main, helper) = match self.session.as_mut()? {
            _ if self.read.is_empty() => return None,
            Session::Alone(c) => (c.state_seq_get(0, all).ok()?, None),
            Session::Helped(h) => (h.target_context_mut().state_seq_get(0, all).ok()?, Some(h.draft_context_mut().state_seq_get(0, all).ok()?)),
        };
        Some(Read { tokens: std::mem::take(&mut self.read), main, helper })
    }
    fn put_back(&mut self, r: &Read) -> bool {
        let done = match (self.session.as_mut(), &r.helper) {
            (Some(Session::Alone(c)), None) => c.state_seq_set(&r.main, 0).is_ok(),
            (Some(Session::Helped(h)), Some(side)) => h.target_context_mut().state_seq_set(&r.main, 0).is_ok() && h.draft_context_mut().state_seq_set(side, 0).is_ok(),
            _ => false,
        };
        if done { self.read.clone_from(&r.tokens) } else { self.forget() }
        done
    }

    /// Half the cores while the owner works in another program, and only a few during a game.
    fn lent_now(&self, gen: &Gen) -> usize {
        if gen.threads > 0 { gen.threads } else if calm::working() || calm::saving() || calm::game() { calm::threads(self.threads) } else { 0 }
    }

    fn open(&mut self, lent: usize) -> anyhow::Result<()> {
        if self.session.is_none() || self.lent != lent {
            // (the number of threads can't be changed in a session: a new one, that needn't read everything again)
            let read = self.take_out();
            self.session = None;
            self.lent = lent;
            let (one, many) = if lent > 0 { (lent, lent) } else { (self.threads, self.batch_threads) };
            let params = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(self.ctx))
                // (when llama.cpp knows a card but this model isn't on it, nothing goes there)
                .with_offload_kqv(self.on_card)
                .with_op_offload(self.on_card)
                .with_n_batch(self.ctx)
                .with_n_threads(one as i32)
                .with_n_threads_batch(many as i32);
            let main = self.model.new_context(backend()?, params.clone()).context("no memory for the model")?;
            self.session = Some(self.with_helper(main, params)?);
            self.read.clear();
            if let Some(r) = read { self.put_back(&r); }
        }
        Ok(())
    }

    fn answer(&mut self, tokens: &[LlamaToken], gen: &Gen) -> anyhow::Result<String> {
        self.open(self.lent_now(gen))?;
        let on_card = self.on_card;
        let rest = |since: Instant| if on_card {
            let pause = calm::card_pause(since.elapsed(), gen.background);
            if pause > Duration::ZERO { std::thread::sleep(pause) }
        };
        let model = self.model;
        let session = self.session.as_mut().expect("just made");
        let vocab = model.vocab();

        // what the model already read stays; at least the last token is read again, for its next-word guess
        let mut keep = shared(&self.read, tokens).min(tokens.len() - 1);
        if !session.ctx().clear_kv_cache_seq(Some(0), Some(keep as u32), None)? {
            session.ctx().clear_kv_cache();
            keep = 0;
        }
        self.read.truncate(keep);
        let new = &tokens[keep..];
        // study gives way to the owner's questions: it reads in small bites and looks up after each
        let gives_way = || if gen.background && WAITING.load(Ordering::SeqCst) > 0 { bail!(INTERRUPTED) } else if stopped() { bail!(STOPPED) } else { Ok(()) };
        // (512: what llama.cpp reads at once anyway, so looking up in between costs nothing)
        let bite = if gen.background { 64 } else if on_card && calm::working() { 128 } else { 512 };
        let mut last = 0;
        for (b, part) in new.chunks(bite).enumerate() {
            gives_way()?;
            let mut batch = LlamaBatch::new(part.len(), 1);
            last = part.len() - 1;
            for (i, tok) in part.iter().enumerate() {
                batch.add(*tok, (keep + b * bite + i) as i32, &[0], b * bite + i + 1 == new.len())?;
            }
            let since = Instant::now();
            session.ctx().decode(&mut batch).context("the model couldn't read the question")?;
            if let Session::Helped(h) = session { h.process(&batch)? }
            if on_card { session.ctx().synchronize() }
            rest(since);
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
        let mut batch = LlamaBatch::new(1 + GUESSES.0 as usize, 1);
        if let Session::Helped(h) = session { h.begin(&self.read)? }
        let mut left = gen.max_tokens;
        if left == 0 {
            return Ok(String::new());
        }
        let mut tok = sampler.sample(session.ctx(), last as i32); // also accepts it (repeat penalty)
        'talk: loop {
            gives_way()?;
            if vocab.is_eog(tok) {
                break;
            }
            out.extend(vocab.token_to_piece(tok, false, None));
            left -= 1;
            if left == 0 {
                break;
            }
            let mut guess = match session {
                Session::Helped(h) => h.draft(self.read.len() as i32, tok, &self.read)?,
                Session::Alone(_) => vec![],
            };
            let guessed = !guess.is_empty();
            guess.truncate((left as usize).min((self.ctx as usize).saturating_sub(self.read.len() + 2)));
            batch.clear();
            for (i, t) in [tok].iter().chain(&guess).enumerate() {
                batch.add(*t, (self.read.len() + i) as i32, &[0], true)?;
            }
            let since = Instant::now();
            session.ctx().decode(&mut batch).context("the model stopped mid-sentence")?;
            if let Session::Helped(h) = session { h.process(&batch)? }
            self.read.push(tok);
            // the guesses that are what the model says itself are kept, up to the first that isn't
            let mut right = 0;
            for i in 0..=guess.len() {
                tok = sampler.sample(session.ctx(), i as i32);
                if guess.get(i) != Some(&tok) {
                    break;
                }
                right += 1;
                self.read.push(tok);
                if vocab.is_eog(tok) {
                    break 'talk;
                }
                out.extend(vocab.token_to_piece(tok, false, None));
                left -= 1;
                if left == 0 {
                    break 'talk;
                }
            }
            if let Session::Helped(h) = session {
                if guessed { h.accept(right as u16)? }
                if right < guess.len() {
                    h.target_context_mut().clear_kv_cache_seq(Some(0), Some(self.read.len() as u32), None)?;
                }
            }
            rest(since);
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
        if let Some(c) = &self.card { card::answering(c, true) }
        let answer = self.answer(&tokens, gen);
        if let Some(c) = &self.card { card::answering(c, false) }
        if answer.as_ref().is_err_and(|e| ![INTERRUPTED, STOPPED].contains(&e.to_string().as_str())) {
            self.forget(); // start clean next time
        }
        answer
    }

    fn warm(&mut self, messages: &[Msg]) {
        // (a question asked meanwhile goes first, and keeps what was read)
        let _ = self.chat(messages, &Gen { max_tokens: 0, background: true, ..CHAT });
    }
    fn learn(&mut self, instructions: &[Msg]) {
        let kept = self.path.with_extension("read");
        if self.open(self.lent_now(&CHAT)).is_err() || (self.recall(&kept) && !self.read.is_empty()) { return }
        if self.chat(instructions, &Gen { max_tokens: 0, ..CHAT }).is_ok() { self.keep(&kept); }
    }

    fn note(&mut self) -> Option<Note> {
        self.take_out().map(|r| Box::new(r) as Note)
    }
    fn remind(&mut self, note: Note) -> bool {
        note.downcast::<Read>().is_ok_and(|r| self.open(self.lent_now(&CHAT)).is_ok() && self.put_back(&r))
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
    let t = Instant::now();
    let mut engine = load(path, threads, ctx)?;
    // only now: asking llama.cpp anything before `load` has chosen would make it look for a graphics card
    say(&format!("cpu:     {}", system_info()));
    say(&format!("loaded in {:.1}s", t.elapsed().as_secs_f32()));
    say(&match ultron_core::specs::card() {
        Some(c) => format!("card:    {} ({:.1} GB): {}", c.name, c.gb, ultron_core::specs::card_says(path)),
        None => "card:    none with memory of its own".into(),
    });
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
