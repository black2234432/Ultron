//! The coding brain (Settings > Coding brain): Gemma 4 E2B, the best of the small brains in the coding exam
//! (brain/tests/code.rs), better than one made only for code. It answers the questions about programs (coder.rs), and the
//! usual brain comes back for everything else. Downloaded at the first coding question, once, and checked. Until it is there,
//! or on a PC too small for it, the usual brain writes the code. On an 8 GB PC it is also the usual brain (gemma.rs), and then nothing has to be swapped.
use super::*;
use crate::coder;
use gemma::FILE;

/// Set while it wakes up for the first time: still there at the next start means that it may have stopped Ultron.
const TRYING: &str = "coder_trying";
/// After this long without a coding question, the usual brain comes back by itself.
const STAYS: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Default)]
pub struct Coding {
    busy: AtomicBool,
    percent: Mutex<Option<u64>>,
    /// counts the coding answers, to know if one came since
    turn: std::sync::atomic::AtomicU64,
    /// since when he writes code, for his avatar
    pub(super) since: Mutex<Option<f64>>,
}

/// Enough memory and cores for it here? (The tests' coding brain is a pretend one: it fits everywhere.)
fn fits_here() -> bool {
    cfg!(test) || gemma::fits(&Specs::detect())
}

impl Ultron {
    fn coder_file(&self) -> PathBuf {
        self.root.join("models").join(FILE)
    }
    /// The coding brain, for a linked PC that asks for a program (home.rs).
    pub(super) fn home_coder(&self) -> Option<PathBuf> {
        Some(self.coder_file()).filter(|f| self.coder_on() && f.is_file())
    }
    fn coder_on(&self) -> bool {
        self.prefs.get_bool("coder")
    }
    /// For the dashboard.
    pub fn coder_state(&self) -> Value {
        json!({"on": self.coder_on(), "downloaded": self.coder_file().is_file(), "percent": *self.coding.percent.lock(), "using": self.brain.coding()})
    }
    fn coder_say(&self, en: &str, fr: &str, lang: &str) {
        self.store.add_message("ultron", t(lang, en, fr), "system", Some("coding brain"), lang);
    }

    pub fn coder_start(&self) {
        if self.prefs.get_bool(TRYING) {
            self.prefs.mark(TRYING, json!(false));
            self.prefs.mark("coder", json!(false));
            self.coder_say("I was closed while the coding brain was waking up, sir, so my usual brain writes the code. You can turn the coding brain on again in Settings.",
                           "J'ai été fermé pendant le réveil du cerveau de code, monsieur : mon cerveau habituel écrit donc le code. Vous pouvez le réactiver dans les réglages.", "en");
        }
    }

    /// Downloads the coding brain in the background, if it is wanted and not there yet.
    pub fn coder_get(&self, lang: &'static str) {
        if !self.coder_on() || self.coder_file().is_file() || !fits_here() || self.coding.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(me) = self.me.upgrade() else { return };
        std::thread::Builder::new().name("coder".into()).spawn(move || {
            me.coder_fetch(gemma::files(&me.root), lang);
            me.coding.busy.store(false, Ordering::SeqCst);
        }).ok();
    }

    fn coder_fetch(&self, files: Vec<setup::Part>, lang: &str) {
        *self.coding.percent.lock() = Some(0);
        self.coder_say("I'm downloading my coding brain, sir (2.6 GB, once). My usual brain writes the code meanwhile. You can stop this in Settings.",
                       "Je télécharge mon cerveau de code, monsieur (2,6 Go, une seule fois). Mon cerveau habituel écrit le code en attendant. Vous pouvez l'arrêter dans les réglages.", lang);
        let got = gemma::download(&files, &mut |done, all| {
            *self.coding.percent.lock() = Some(done * 100 / all.max(1));
            self.coder_on()
        });
        *self.coding.percent.lock() = None;
        match got {
            Ok(()) => self.coder_say("My coding brain is ready, sir. It answers from your next coding question.",
                                     "Mon cerveau de code est prêt, monsieur. Il répond dès votre prochaine question de code.", lang),
            Err(e) if e == setup::STOPPED => {}
            Err(e) => {
                self.store.log("setup", &format!("Coding brain: {e}"));
                self.coder_say("I couldn't download my coding brain, sir. I'll go on from where I stopped at your next coding question.",
                               "Je n'ai pas pu télécharger mon cerveau de code, monsieur. Je reprendrai où j'en étais à votre prochaine question de code.", lang);
            }
        }
    }

    /// A question about programs. `after`: only if it follows an answer about code. (reply, action)
    pub(super) fn code_reply(&self, text: &str, lang: &'static str, after: bool) -> Option<(String, &'static str)> {
        let history = self.store.recent_dialogue(9);
        let before = &history[..history.len().saturating_sub(1)]; // the last one is this question
        let follows = after && before.last().is_some_and(|m| m["action"] == coder::ACTION || m["action"] == coder::FROM_MINE);
        if !coder::asks(text, follows) {
            return None;
        }
        let coder = Some(self.coder_file()).filter(|f| self.coder_on() && f.is_file() && fits_here());
        // the owner's code, if it was given to Ultron in Training, and the question is about it
        let files: Vec<_> = if coder::mine(text) { self.teacher.learn.find(text, 3).into_iter().filter(|f| f.own).collect() } else { vec![] };
        let first = coder.is_some() && !self.brain.coding();
        if first { self.prefs.mark(TRYING, json!(true)); }
        *self.coding.since.lock() = Some(super::now());
        let reply = self.brain.code(text, lang, before, &files, coder.as_deref());
        *self.coding.since.lock() = None;
        if first { self.prefs.mark(TRYING, json!(false)); }
        if self.brain.last_source() == crate::cloud::LOCAL && self.brain.helped().is_none() { self.coder_get(lang); }
        let turn = self.coding.turn.fetch_add(1, Ordering::SeqCst) + 1;
        if let (true, Some(me)) = (self.brain.coding(), self.me.upgrade()) {
            std::thread::Builder::new().name("coder-back".into()).spawn(move || {
                std::thread::sleep(STAYS);
                if me.coding.turn.load(Ordering::SeqCst) == turn && me.brain.coding() { me.brain.warm(); }
            }).ok();
        }
        Some((reply.unwrap_or_else(|e| ts(lang, format!("Something went wrong in my brain, sir: {e}"), format!("Un problème est survenu dans mon cerveau, monsieur : {e}"))), if files.is_empty() { coder::ACTION } else { coder::FROM_MINE }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{Engine, Gen, Msg};

    /// Says which brain it is, and what it was asked.
    struct Named(String, u32);
    impl Engine for Named {
        fn chat(&mut self, m: &[Msg], g: &Gen) -> anyhow::Result<String> { Ok(format!("{} {} {} {}", self.0, self.1, g.max_tokens, m.len())) }
    }
    fn named(p: &Path, _: usize, ctx: u32) -> anyhow::Result<Box<dyn Engine>> {
        anyhow::ensure!(std::fs::read(p)? != b"broken", "no memory for the model");
        Ok(Box::new(Named(p.file_stem().unwrap().to_string_lossy().into(), ctx)))
    }

    #[test]
    fn the_right_brain_for_each_question() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["models", "config"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
        std::fs::write(dir.path().join("config/settings.yaml"), "brain:\n  auto: false\n  model_file: usual.gguf\n").unwrap();
        std::fs::write(dir.path().join("models/usual.gguf"), "x").unwrap();
        let u = Ultron::new(dir.path(), &dir.path().join("ultron.exe")).unwrap();
        u.brain.set_waker(named);
        u.brain.load(Box::new(named));
        let ask = |q: &str| { let r = u.send_message(q, "typed"); (r["reply"].as_str().unwrap().to_string(), r["action"].clone()) };
        // it isn't wanted: the usual brain writes the code, with room for half of its memory
        u.prefs.set("coder", json!(false));
        assert_eq!(ask("Write a Rust function that adds two numbers"), ("usual 2048 1024 2".into(), json!("code")));
        assert!(!u.brain.coding() && !u.coder_file().exists());
        // it is there: it takes the place of the usual one, remembers the code, and leaves for anything else
        std::fs::write(u.coder_file(), "x").unwrap();
        u.prefs.set("coder", json!(true));
        assert_eq!(ask("now make it faster").0, "gemma-4-E2B-it-qat-UD-Q4_K_XL 4096 1400 4");
        assert_eq!(u.coder_state(), json!({"on": true, "downloaded": true, "percent": null, "using": true}));
        assert!(ask("Who was Napoleon?").0.starts_with("usual 2048 220"));
        assert!(!u.brain.coding() && !u.prefs.get_bool(TRYING));
        assert_eq!(ask("open Spotify").1 == json!("code"), false);
        // Gemma is the brain for everything: it only gets more room, and keeps it
        u.brain.switch(u.coder_file());
        assert!(ask("Write a Rust function that adds two numbers").0.starts_with("gemma-4-E2B-it-qat-UD-Q4_K_XL 4096 1400") && !u.brain.coding());
        assert!(ask("Who was Napoleon?").0.starts_with("gemma-4-E2B-it-qat-UD-Q4_K_XL 4096 220"));
        u.brain.switch(dir.path().join("models/usual.gguf"));
        // the owner's own code is read, and that stays on this PC
        u.teacher.learn.add("file", "", "main.rs", "main.rs", "fn load_all(folder: &Path) -> Vec<Song> { reads every song of the folder }", 0);
        assert_eq!(ask("In Rust, what does load_all do with the folder?"), ("gemma-4-E2B-it-qat-UD-Q4_K_XL 4096 1400 5".into(), json!("code · from your files")));
        // it can't start: the usual one answers
        std::fs::write(u.coder_file(), "broken").unwrap();
        u.brain.warm();
        assert!(ask("Explain this Python code: print(1)").0.starts_with("usual 2048 1024"));
        assert_eq!(u.brain.status(), "ready");
        // Ultron fell while it woke up: it stays off
        u.prefs.mark(TRYING, json!(true));
        u.coder_start();
        assert!(!u.coder_on());
    }
}
