//! The optional brain (Settings > Gemma): Gemma 4 E2B, Apache 2.0. It scored better than the usual one in the exam
//! (brain/tests/exam.rs), and it writes the best code (coding.rs), but it takes about 0.8 GB more memory, so the owner chooses. Turned on: downloaded once, checked,
//! then used. Turned off: the usual brain is back; the file stays, for the next time. It runs on this PC like the other.
use super::*;
use crate::setup::{Kind, Part};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const FILE: &str = "gemma-4-E2B-it-Q4_K_M.gguf";
/// This exact file, always the same: a fixed version, and its fingerprint.
pub const URL: &str = "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/0314792d7f1f7e229411f620751375812bb9faf2/gemma-4-E2B-it-Q4_K_M.gguf";
pub const SHA256: &str = "740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8";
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
    prefs.get_bool("gemma") && root.join("models").join(FILE).is_file()
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut buf) = (std::fs::File::open(path)?, Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&buf[..n]),
        }
    }
}

/// Downloads the file next to its place, and puts it there only if it is the right one.
pub fn download(models: &Path, url: &str, sha: &str, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    // the coding brain (coding.rs) is the same file: one download at a time, and the second finds it there
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    if models.join(FILE).is_file() {
        return Ok(());
    }
    let new = models.join(format!("{FILE}.new"));
    let part = Part { group: "gemma", label: "Gemma".into(), url: url.into(), dest: new.clone(), mb: 2963, kind: Kind::File, done_when: vec![new.clone()] };
    if !new.is_file() {
        setup::fetch(&part, tick)?;
    }
    if sha256(&new).map_err(|e| e.to_string())? != sha {
        let _ = std::fs::remove_file(&new);
        return Err("the file arrived damaged".into());
    }
    std::fs::rename(&new, models.join(FILE)).map_err(|e| e.to_string())
}

impl Ultron {
    fn gemma_file(&self) -> PathBuf {
        self.root.join("models").join(FILE)
    }
    fn gemma_on(&self) -> bool {
        self.prefs.get_bool("gemma")
    }

    /// For the dashboard: is it on, is it there, how far is the download.
    pub fn gemma_state(&self) -> Value {
        let using = self.brain.path() == self.gemma_file();
        json!({"on": self.gemma_on(), "downloaded": self.gemma_file().is_file(), "percent": *self.gemma.percent.lock(),
               "using": using && self.brain.status() == "ready"})
    }

    /// The brain Ultron uses without Gemma.
    fn usual_brain(&self) -> PathBuf {
        let configured = self.settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
        let models = self.root.join("models");
        models.join(if self.settings.bool("brain.auto", true) { specs::pick_model(&models, &configured, &self.plan).0 } else { configured })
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
        if self.gemma_on() {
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
                if on { me.gemma_use(URL, SHA256) } else { me.brain.switch(me.usual_brain()) }
                if on == me.gemma_on() {
                    me.gemma.busy.store(false, Ordering::SeqCst);
                    // moved between the two lines above: once more
                    if on == me.gemma_on() || me.gemma.busy.swap(true, Ordering::SeqCst) { return }
                }
            }
        }).ok();
    }

    /// Downloads it if it isn't there, then wakes it up. Anything wrong: the usual brain again, and the owner is told.
    fn gemma_use(&self, url: &str, sha: &str) {
        let already = self.brain.path() == self.gemma_file();
        if !self.gemma_file().is_file() {
            *self.gemma.percent.lock() = Some(0);
            self.gemma_say("I'm downloading the Gemma brain, sir (3.1 GB, once). I keep answering with my usual brain meanwhile.");
            let got = download(&self.root.join("models"), url, sha, &mut |done, all| {
                *self.gemma.percent.lock() = Some(done * 100 / all.max(1));
                self.gemma_on()
            });
            *self.gemma.percent.lock() = None;
            match got {
                Ok(()) => {}
                Err(e) if e == setup::STOPPED => return,
                Err(e) => {
                    self.store.log("setup", &format!("Gemma: {e}"));
                    self.prefs.mark("gemma", json!(false));
                    return self.gemma_say(&format!("I couldn't download the Gemma brain, sir: {e}. Turn it on again in Settings and I'll go on from where I stopped."));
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
                self.gemma_say("The Gemma brain is awake, sir. If the PC feels slow, turn it off in Settings: my usual brain comes back.");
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
    use std::io::Write;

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
        std::fs::write(u.gemma_file(), "x").unwrap();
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
        std::fs::write(u.gemma_file(), "broken").unwrap();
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
        u.prefs.set("gemma", json!(true));
        u.gemma_use(&url, SHA256);
        assert!(said(&u, "arrived damaged") && !u.gemma_on() && !u.gemma_file().exists());
        // turned off during the download: it stops, without a word
        assert_eq!(download(&dir.path().join("models"), &url, "", &mut |_, _| false), Err(setup::STOPPED.into()));
        u.prefs.set("gemma", json!(true));
        u.gemma_use(&url, &Sha256::digest(b"the brain").iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert!(said(&u, "is awake") && u.brain.path() == u.gemma_file());
        assert!(fits(&Specs { ram_gb: 7.9, avx2: true, ..Specs::detect() }) && !fits(&Specs { ram_gb: 5.9, avx2: true, ..Specs::detect() }));
    }
}
