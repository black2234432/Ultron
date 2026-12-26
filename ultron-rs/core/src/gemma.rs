//! The main brain of an 8 GB PC (Settings > Gemma brain): Gemma 4 E2B, Apache 2.0. Google trained it to work in 4 bits, and a small
//! helper guesses the next words for it to check (brain/src/lib.rs): better answers than the 3B in the exams, and quicker.
//! A PC that has another brain keeps it until this one is downloaded and checked. Turned off, or if it doesn't start:
//! the best of the other brains is back. The files stay. It runs on this PC, like the others.
use super::*;
use crate::setup::Part;

pub const FILE: &str = "gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf";
/// The one before (3.1 GB), which nothing uses any more.
const BEFORE: &str = "gemma-4-E2B-it-Q4_K_M.gguf";
/// Set while it wakes up: still there at the next start means Ultron was closed, or fell, in the middle.
const TRYING: &str = "gemma_trying";

#[derive(Default)]
pub struct Gemma {
    busy: AtomicBool,
    /// how far the download is, while it runs
    percent: Mutex<Option<u64>>,
}

/// 8 GB of memory ("7.9" in Windows) and a processor from after 2013.
pub fn fits(s: &Specs) -> bool {
    s.avx2 && s.ram_gb.round() >= 8.0
}

/// When Ultron starts: wake up with it? If the last try never ended, no: it may be what stopped Ultron.
pub fn at_start(root: &Path, prefs: &Prefs) -> bool {
    if prefs.get_bool(TRYING) {
        prefs.mark("gemma", json!(false));
    }
    prefs.get_bool("gemma") && files(root).iter().all(Part::done)
}

pub fn files(root: &Path) -> Vec<Part> {
    specs::MODELS.iter().filter(|m| m.key == specs::GEMMA).flat_map(|m| setup::brain_parts(&root.join("models"), m)).collect()
}

/// Downloads what isn't there yet; a file is only used if it is the right one.
pub fn download(files: &[Part], tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    // the coding brain (coding.rs) is the same one: one download at a time, and the second finds it there
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    let all: u64 = files.iter().filter(|p| !p.done()).map(|p| p.mb << 20).sum();
    let mut before = 0;
    for p in files {
        if !p.done() {
            setup::fetch(p, &mut |done, _| tick((before + done).min(all), all))?;
            before += p.mb << 20;
        }
    }
    Ok(())
}

impl Ultron {
    fn gemma_file(&self) -> PathBuf {
        self.root.join("models").join(FILE)
    }
    pub(super) fn gemma_on(&self) -> bool {
        self.prefs.get_bool("gemma")
    }

    fn gemma_there(&self) -> bool {
        files(&self.root).iter().all(Part::done)
    }

    /// For the dashboard: is it on, is it there, how far is the download.
    pub fn gemma_state(&self) -> Value {
        let using = self.brain.path() == self.gemma_file();
        json!({"on": self.gemma_on(), "downloaded": self.gemma_there(), "percent": *self.gemma.percent.lock(),
               "using": using && self.brain.status() == "ready"})
    }

    /// The brain Ultron uses without Gemma.
    fn usual_brain(&self) -> PathBuf {
        let configured = self.settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
        let models = self.root.join("models");
        models.join(if self.settings.bool("brain.auto", true) { specs::pick_model(&models, &configured, &specs::choose(&Specs::detect(), false)).0 } else { configured })
    }

    fn gemma_say(&self, text: &str) {
        self.store.add_message("ultron", text, "system", Some("gemma"), "en");
    }

    /// Once the window is there: say what happened last time, and go on with it.
    pub fn gemma_start(&self) {
        if self.prefs.get_bool(TRYING) {
            self.prefs.mark(TRYING, json!(false));
            self.gemma_say("I was closed while the Gemma brain was waking up, sir, so I'm back on my usual brain. You can turn Gemma on again in Settings.");
        }
        // not there yet: downloaded here, unless it comes with the setup's downloads (which then call gemma_changed), or nothing
        // may be downloaded by itself (setup: {auto: false})
        let here = || self.settings.bool("setup.auto", true) && !setup::missing(&self.root, &self.settings, &self.plan).iter().any(|p| p.group == "brain");
        if self.gemma_on() && (self.gemma_there() || here()) {
            self.gemma_changed();
        }
    }

    /// The switch in Settings moved (or Ultron started with it on). The work is done on its own thread, one at a time.
    pub fn gemma_changed(&self) {
        let Some(me) = self.me.upgrade() else { return };
        if self.gemma.busy.swap(true, Ordering::SeqCst) {
            return; // the thread that runs looks at the switch again before it ends
        }
        std::thread::Builder::new().name("gemma".into()).spawn(move || {
            loop {
                let on = me.gemma_on();
                if on { me.gemma_use(files(&me.root)) } else { me.brain.switch(me.usual_brain()) }
                if on == me.gemma_on() {
                    me.gemma.busy.store(false, Ordering::SeqCst);
                    // moved between the two lines above: once more
                    if on == me.gemma_on() || me.gemma.busy.swap(true, Ordering::SeqCst) { return }
                }
            }
        }).ok();
    }

    /// Downloads it if it isn't there, then wakes it up. Anything wrong: the usual brain again, and the owner is told.
    fn gemma_use(&self, files: Vec<Part>) {
        let already = self.brain.path() == self.gemma_file();
        if !files.iter().all(Part::done) {
            *self.gemma.percent.lock() = Some(0);
            self.gemma_say("I'm downloading a better brain, sir: Gemma 4 (2.6 GB, once). I keep answering with my usual one meanwhile.");
            let got = download(&files, &mut |done, all| {
                *self.gemma.percent.lock() = Some(done * 100 / all.max(1));
                self.gemma_on()
            });
            *self.gemma.percent.lock() = None;
            match got {
                Ok(()) => {}
                Err(e) if e == setup::STOPPED => return,
                Err(e) => {
                    self.store.log("setup", &format!("Gemma: {e}"));
                    if e != setup::DAMAGED {
                        // no internet, a full disk...: it stays wanted
                        return self.gemma_say(&format!("I couldn't download the Gemma brain, sir: {e}. I'll go on from where I stopped at my next start."));
                    }
                    self.prefs.mark("gemma", json!(false));
                    return self.gemma_say(&format!("I couldn't download the Gemma brain, sir: {e}. Turn it on again in Settings and I'll try once more."));
                }
            }
        }
        if !self.gemma_on() {
            return;
        }
        self.prefs.mark(TRYING, json!(true));
        self.brain.switch(self.gemma_file());
        while matches!(self.brain.status(), "idle" | "loading") && self.gemma_on() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.prefs.mark(TRYING, json!(false));
        if !self.gemma_on() {
            return;
        }
        if self.brain.status() == "ready" {
            if !already {
                let old = if self.root.join("models").join(BEFORE).is_file() { format!(" I don't use models\\{BEFORE} any more: you can delete it (3.1 GB).") } else { String::new() };
                self.gemma_say(&format!("The Gemma brain is awake, sir. If the PC feels slow, turn it off in Settings: my usual brain comes back.{old}"));
            }
            return;
        }
        let why = self.brain.error().unwrap_or_default();
        self.store.log("setup", &format!("Gemma: {why}"));
        self.prefs.mark("gemma", json!(false));
        self.gemma_say(&format!("The Gemma brain couldn't start, sir ({why}). I'm back on my usual brain."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{Engine, Gen, Msg};
    use crate::setup::Kind;
    use std::io::{Read, Write};

    struct Named(String);
    impl Engine for Named {
        fn chat(&mut self, _: &[Msg], _: &Gen) -> anyhow::Result<String> { Ok(self.0.clone()) }
    }
    fn named(p: &Path, _: usize, _: u32) -> anyhow::Result<Box<dyn Engine>> {
        anyhow::ensure!(std::fs::read(p)? != b"broken", "no memory for the model");
        Ok(Box::new(Named(p.file_stem().unwrap().to_string_lossy().into())))
    }
    fn ultron(dir: &Path) -> Arc<Ultron> {
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/settings.yaml"), "brain:\n  auto: false\n  model_file: usual.gguf\n").unwrap();
        std::fs::write(dir.join("models/usual.gguf"), "x").unwrap();
        let u = Ultron::new(dir, &dir.join("ultron.exe")).unwrap();
        u.brain.set_loader(Box::new(named));
        u.brain.set_waker(named);
        u
    }
    fn there(u: &Ultron, what: &str) {
        for p in files(&u.root) { std::fs::write(p.dest, what).unwrap(); }
    }
    fn wait(what: impl Fn() -> bool) {
        let t = std::time::Instant::now();
        while !what() { assert!(t.elapsed().as_secs() < 10, "too long"); std::thread::sleep(std::time::Duration::from_millis(10)) }
    }
    fn said(u: &Ultron, what: &str) -> bool {
        u.store.messages_after(0, 100).iter().any(|m| m["text"].as_str().unwrap_or("").contains(what))
    }
    /// A little web server with one file.
    fn serve(body: &'static [u8]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/g", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 2048]);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body);
        });
        at
    }

    #[test]
    fn on_and_off() {
        let dir = tempfile::tempdir().unwrap();
        let u = ultron(dir.path());
        u.brain.load_async();
        there(&u, "x");
        u.prefs.set("gemma", json!(true));
        u.gemma_changed();
        wait(|| said(&u, "Gemma brain is awake") && !u.gemma.busy.load(Ordering::SeqCst));
        assert_eq!(u.gemma_state(), json!({"on": true, "downloaded": true, "percent": null, "using": true}));
        assert!(!u.prefs.get_bool(TRYING));
        u.prefs.set("gemma", json!(false));
        u.gemma_changed();
        wait(|| u.brain.model_name() == "usual" && u.brain.status() == "ready" && !u.gemma.busy.load(Ordering::SeqCst));
        // kept on: it is the brain of the next start
        u.prefs.set("gemma", json!(true));
        assert_eq!(ultron(dir.path()).brain.path(), u.gemma_file());
        // closed while it woke up: the usual one, and he says why
        u.prefs.mark(TRYING, json!(true));
        let v = ultron(dir.path());
        assert!(v.brain.model_name() == "usual" && !v.gemma_on());
        v.gemma_start();
        assert!(said(&v, "back on my usual brain") && !v.prefs.get_bool(TRYING));
    }

    #[test]
    fn one_that_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let u = ultron(dir.path());
        u.brain.load_async();
        there(&u, "broken");
        u.prefs.set("gemma", json!(true));
        u.gemma_changed();
        wait(|| said(&u, "couldn't start") && u.brain.model_name() == "usual" && u.brain.status() == "ready");
        assert!(!u.gemma_on());
    }

    #[test]
    fn only_the_right_file_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let u = ultron(dir.path());
        u.brain.load_async();
        let url = serve(b"the brain");
        // the fingerprints of "the brain" and of something else
        let file = |sha| { let p = files(&u.root).remove(0); vec![Part { url: url.clone(), kind: Kind::Checked(sha), ..p }] };
        const RIGHT: &str = "2eb51631257258fe17ace1a8bac25572cb5e9e126d222c5f14e431e45ddbf84d";
        u.prefs.set("gemma", json!(true));
        u.gemma_use(file("00"));
        assert!(said(&u, "arrived damaged") && !u.gemma_on() && !u.gemma_file().exists());
        // turned off during the download: it stops, without a word
        assert_eq!(download(&file(RIGHT), &mut |_, _| false), Err(setup::STOPPED.into()));
        // no internet: he goes on at the next start
        u.prefs.set("gemma", json!(true));
        u.gemma_use(vec![Part { url: "http://127.0.0.1:9/g".into(), ..file(RIGHT).remove(0) }]);
        assert!(said(&u, "at my next start") && u.gemma_on());
        u.gemma_use(file(RIGHT));
        assert!(said(&u, "is awake") && u.brain.path() == u.gemma_file());
        assert!(fits(&Specs { ram_gb: 7.9, avx2: true, ..Specs::detect() }) && !fits(&Specs { ram_gb: 5.9, avx2: true, ..Specs::detect() }));
    }
}
