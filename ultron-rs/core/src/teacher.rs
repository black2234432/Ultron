//! Training mode and habits: what Ultron does with learn.rs. (A part of `Ultron`, see ultron.rs.)
use super::{err, from_phone_now, ok, Ultron};
use crate::i18n::{t, ts};
use crate::learn::{self, Learn, Moment, SUBJECTS};
use crate::{docs, router, storage::now};
use chrono::{Duration as Days, Local, TimeZone};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The action shown on an answer drawn from the owner's files: such a message never goes to an AI on the internet.
pub const FROM_FILES: &str = "from your files";
/// Pages read in one training, so that a slow internet doesn't take the whole night.
const PAGES: usize = 40;

type Picker = Box<dyn Fn(bool) -> Vec<PathBuf> + Send + Sync>;
type Fetcher = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

#[derive(Clone, Default)]
struct Now {
    step: String,
    pages: usize,
    notes: usize,
    drawn: usize,
    until: f64,
}

pub struct Teacher {
    pub learn: Learn,
    on: AtomicBool,
    stop: AtomicBool,
    now: Mutex<Now>,
    /// the window that chooses files (false) or a folder (true); set by the desktop app
    picker: Mutex<Option<Picker>>,
    fetcher: Mutex<Arc<Fetcher>>,
    /// the last thing done by itself: (when, routine)
    last: Mutex<Option<(f64, i64)>>,
    ticked: Mutex<(f64, f64)>,
    /// when the owner last said something
    pub spoke: Mutex<f64>,
}

impl Teacher {
    pub fn new(root: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            learn: Learn::open(&root.join("data").join("learn.db"))?, on: AtomicBool::new(false), stop: AtomicBool::new(false), now: Mutex::default(),
            picker: Mutex::new(None), fetcher: Mutex::new(Arc::new(Box::new(learn::fetch))), last: Mutex::new(None), ticked: Mutex::new((0.0, 0.0)), spoke: Mutex::new(0.0),
        })
    }
}

impl Teacher {
    /// Training ends at the next step.
    pub fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
    pub fn studying(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
}

/// What the PC says about the owner: seconds since the last key or click, and the program in front (name, file).
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub idle: f64,
    pub app: Option<(String, String)>,
}

fn made_after(said: String, made: &str) -> String {
    said + made
}

/// The program files Ultron can offer to open: not Windows itself, not Store apps (they can't be opened by their file).
fn app_name(path: &str) -> Option<String> {
    if path.starts_with('/') { return unix_app_name(path) }
    let low = path.to_lowercase().replace('/', "\\");
    let stem = low.rsplit('\\').next()?.strip_suffix(".exe")?.to_string();
    if low.contains("\\windows\\") || low.contains("\\windowsapps\\") || low.contains("\\temp\\") || stem.contains("ultron") || stem.contains("setup") || stem.contains("install") || stem.contains("update") {
        return None;
    }
    Some(match stem.as_str() {
        "code" => "VS Code".into(), "winword" => "Word".into(), "powerpnt" => "PowerPoint".into(), "msedge" => "Edge".into(), "blender-launcher" => "Blender".into(),
        _ => { let mut c = stem.chars(); c.next()?.to_uppercase().collect::<String>() + c.as_str() }
    })
}

/// The same on a Mac (/Applications/Safari.app) and on Linux (/usr/bin/gimp): not the desktop, not what runs scripts.
fn unix_app_name(path: &str) -> Option<String> {
    let stem = path.rsplit('/').next()?.to_string();
    if let Some(name) = stem.strip_suffix(".app") {
        return (!path.contains("/CoreServices/") && !path.starts_with("/Volumes/") && !["Ultron", "Finder", "Dock"].contains(&name)).then(|| name.into());
    }
    let low = stem.to_lowercase();
    let not = ["python", "gjs", "java", "electron", "node", "perl", "ruby", "bash", "sh", "bwrap", "gnome-shell", "plasmashell", "kwin", "xfdesktop", "xfce4-panel", "cinnamon", "nautilus",
               "dolphin", "nemo", "thunar", "caja", "pcmanfm", "ultron", "zenity", "kdialog", "x-terminal-emulator"];
    if !["/usr/", "/opt/", "/snap/bin/", "/home/"].iter().any(|d| path.starts_with(d)) || path.contains("/.mount_") || not.iter().any(|n| low == *n || low.starts_with(&format!("{n}-")) || low.starts_with("python")) || low.contains("install") || low.contains("update") {
        return None;
    }
    let low = low.strip_suffix("-bin").or_else(|| low.strip_suffix(".bin")).unwrap_or(&low);
    Some(match low {
        "code" => "VS Code".into(), "soffice" => "LibreOffice".into(),
        _ => { let mut c = low.chars(); c.next()?.to_uppercase().collect::<String>() + c.as_str() }
    })
}

impl Ultron {
    pub fn teacher(&self) -> &Teacher {
        &self.teacher
    }
    pub fn set_picker(&self, f: Picker) {
        *self.teacher.picker.lock() = Some(f);
    }
    /// Tests put a fake internet here.
    pub fn set_fetcher(&self, f: Fetcher) {
        *self.teacher.fetcher.lock() = Arc::new(f);
    }

    pub(super) fn learn_state(&self) -> Value {
        let n = self.teacher.now.lock().clone();
        json!({"on": self.teacher.on.load(Ordering::SeqCst), "step": n.step, "pages": n.pages, "notes": n.notes, "left": (n.until - now()).max(0.0).round()})
    }

    /// The dashboard's calls (see `call` in ultron.rs). None: not one of these.
    pub(super) fn learn_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let id = args.first().and_then(Value::as_i64).unwrap_or(0);
        let l = &self.teacher.learn;
        let view = |mut r: Value| {
            r["learn"] = l.view();
            r["learn"]["now"] = self.learn_state();
            r["learn"]["settings"] = Value::Object(self.prefs.all());
            if matches!(method, "learn_made" | "learn_like" | "learn_drop" | "learn_add" | "learn_wipe" | "learn_undo") { r["learn"]["made"] = self.studio().view(); }
            r
        };
        Some(view(match method {
            "learn_get" | "learn_made" => ok(),
            "learn_like" => { self.studio().like(id, args.get(1).and_then(Value::as_i64).unwrap_or(0)); ok() }
            "learn_drop" => { self.studio().forget(id); ok() }
            "learn_start" => if self.train(self.study_minutes()) { ok() } else { err("busy") },
            "learn_stop" => { self.teacher.stop.store(true, Ordering::SeqCst); ok() }
            "learn_add" => self.learn_add(args.first().and_then(Value::as_bool).unwrap_or(false)),
            "learn_forget" => { l.forget_doc(id); ok() }
            // (not while a training is writing)
            "learn_undo" | "learn_wipe" if self.teacher.on.load(Ordering::SeqCst) => err("busy"),
            "learn_undo" => json!({"ok": self.undo_training()}),
            "learn_wipe" => { l.wipe(); self.studio().wipe(); ok() }
            "learn_subject" => {
                let name: String = text(0).chars().take(60).collect();
                if !name.is_empty() { l.set_subject(&name, args.get(1).and_then(Value::as_bool)); }
                ok()
            }
            "learn_routine" => { l.set_routine(id, args.get(1).and_then(Value::as_bool)); ok() }
            _ => return None,
        }))
    }

    fn undo_training(&self) -> bool {
        let id = self.teacher.learn.undo_with(self.studio().last_session());
        if let Some(id) = id { self.studio().undo(id) }
        id.is_some()
    }

    /// The owner chooses files, or a folder, and Ultron reads them. They can be used at once; training makes notes about them.
    fn learn_add(&self, folder: bool) -> Value {
        let Some(paths) = self.teacher.picker.lock().as_ref().map(|p| p(folder)) else { return err("windows_only") };
        let (mut added, mut bad) = (0, vec![]);
        let photos = self.studio_photos(&crate::studio::photos(&paths));
        for p in docs::expand(&paths).into_iter().filter(|p| !crate::studio::is_photo(p)) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match docs::read(&p) {
                Ok(text) => { self.teacher.learn.add("file", "", &name, &p.to_string_lossy(), &text, 0); added += 1; }
                Err(why) => bad.push(json!({"name": name, "why": why.code()})),
            }
        }
        if added > 0 {
            self.store.log("learn", &format!("{added} file{} added to learn from", if added > 1 { "s" } else { "" }));
        }
        json!({"ok": true, "added": added, "photos": photos, "bad": bad})
    }

    fn study_minutes(&self) -> i64 {
        self.prefs.get("study_minutes").as_i64().unwrap_or(60).clamp(10, 480)
    }

    // --------------------------------------------------------------------------------------------- training mode

    /// Starts studying in the background. false: already on.
    pub fn train(&self, minutes: i64) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        if self.teacher.on.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.teacher.stop.store(false, Ordering::SeqCst);
        *self.teacher.now.lock() = Now { step: "Getting ready".into(), until: now() + minutes as f64 * 60.0, ..Default::default() };
        std::thread::Builder::new().name("training".into()).spawn(move || me.study()).is_ok()
    }

    fn step(&self, s: impl Into<String>) {
        self.teacher.now.lock().step = s.into();
    }
    /// Why to stop now, if so.
    fn enough(&self) -> Option<&'static str> {
        if self.teacher.stop.load(Ordering::SeqCst) { return Some("stopped") }
        if now() > self.teacher.now.lock().until { return Some("time") }
        if crate::platform::battery_low() { return Some("battery") }
        None
    }

    fn study(&self) {
        crate::platform::keep_awake(true);
        let session = self.teacher.learn.start();
        // whatever happens, training mode ends and says so
        let why = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // a third of the time for the pictures at most
            let end = now() + (self.teacher.now.lock().until - now()) / 3.0;
            let drawn = self.practise(session, end, &|| self.enough().is_some(), &|s| self.step(s));
            self.teacher.now.lock().drawn = drawn;
            if self.prefs.get_bool("study_web") { self.read_pages(session); }
            self.write_notes(session)
        })).unwrap_or("error");
        crate::platform::keep_awake(false);
        let n = self.teacher.now.lock().clone();
        self.teacher.learn.stop(session, n.pages, n.notes, why);
        let what = format!("{} new page{} read, {} note{} written", n.pages, if n.pages == 1 { "" } else { "s" }, n.notes, if n.notes == 1 { "" } else { "s" });
        let what = if n.drawn > 0 { format!("{what}, {} pictures drawn to practise", n.drawn) } else { what };
        self.store.log("learn", &format!("Training: {what}"));
        self.store.add_message("ultron", &format!("My training is over, sir: {what}.{}", match why {
            "stopped" | "time" => "",
            "done" => " I have studied everything I have.",
            "battery" => " I stopped because the battery is low.",
            "no_brain" => " I couldn't write notes: the brain on this PC isn't ready.",
            _ => " Something went wrong, so I stopped early.",
        }), "system", Some("training"), "en");
        self.teacher.on.store(false, Ordering::SeqCst);
        // the brain has other things in mind now: read the usual instructions again, so the next answer is quick
        self.brain.warm();
    }

    /// Reads the public pages of each subject, once.
    fn read_pages(&self, session: i64) {
        let l = &self.teacher.learn;
        let fetch = self.teacher.fetcher.lock().clone();
        let mut failed = 0;
        for (id, _) in l.subjects().into_iter().filter(|s| s.1) {
            let known = SUBJECTS.iter().find(|s| s.id == id);
            let (name, pages): (String, Vec<String>) = match known {
                Some(s) => (s.name.into(), s.pages.iter().map(|p| learn::address(p)).collect()),
                // one of the owner's own subjects: found with a web search, by its name
                None if l.view()["docs"].as_array().is_some_and(|d| d.iter().any(|d| d["title"].as_str().is_some_and(|t| t.starts_with(&format!("{id} · "))))) => continue,
                None => {
                    self.step(format!("Searching: {id}"));
                    let found = self.web.read().search(&format!("{id} guide"), "en").map(|r| r["results"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
                    (id.clone(), found.iter().filter_map(|r| r["url"].as_str().map(String::from)).take(4).collect())
                }
            };
            for url in pages {
                if self.enough().is_some() || failed >= 4 || self.teacher.now.lock().pages >= PAGES {
                    return; // (four pages failed one after the other: no internet)
                }
                if l.known(&url) { continue }
                let end = url.trim_end_matches('/').trim_end_matches("/index.md").rsplit('/').next().unwrap_or("").to_string();
                let title = format!("{name} · {}", end.split('.').next().unwrap_or("").replace(['-', '_'], " "));
                self.step(format!("Reading: {title}"));
                match fetch(&url) {
                    Ok(text) => {
                        failed = 0;
                        let text: String = text.chars().take(learn::PAGE_CHARS).collect();
                        if l.add("web", &id, &title, &url, &text, session) > 0 { self.teacher.now.lock().pages += 1; }
                    }
                    Err(e) => { failed += 1; eprintln!("[learn] {url}: {e}"); }
                }
            }
        }
    }

    /// The brain on this PC reads piece after piece and writes a note about each, until the time is up. Linked PCs that lend
    /// their power take pieces too (home.rs): each its own, all at the same time.
    fn write_notes(&self, session: i64) -> &'static str {
        // pieces that somebody is on, and pieces that didn't work
        let (taken, failed) = (Mutex::new(HashSet::new()), std::sync::atomic::AtomicUsize::new(0));
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            for p in self.home_students() {
                let (taken, over) = (&taken, &over);
                s.spawn(move || while !over.load(Ordering::SeqCst) && self.enough().is_none() {
                    if crate::calm::working() || self.playing() {
                self.step("Waiting while you work on the PC");
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let Some((bit, title, text)) = self.next_piece(taken) else { return };
                    match self.home_study_on(&p, &learn::note_messages(&title, &text)) {
                        Some(note) => {
                            self.teacher.learn.note(bit, note.trim(), session);
                            self.teacher.now.lock().notes += 1;
                        }
                        None => {
                            // it is off, or its own owner needs it: somebody else can take this piece
                            taken.lock().remove(&bit);
                            for _ in 0..25 {
                                if over.load(Ordering::SeqCst) || self.enough().is_some() { return }
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                    }
                });
            }
            let why = self.write_notes_here(session, &taken, &failed);
            over.store(true, Ordering::SeqCst);
            why
        })
    }
    fn next_piece(&self, taken: &Mutex<HashSet<i64>>) -> Option<(i64, String, String)> {
        let mut t = taken.lock();
        let p = self.teacher.learn.next_bit(&t)?;
        t.insert(p.0);
        Some(p)
    }

    fn write_notes_here(&self, session: i64, taken: &Mutex<HashSet<i64>>, failed: &std::sync::atomic::AtomicUsize) -> &'static str {
        let pause = || std::thread::sleep(Duration::from_millis(200));
        let ended = || if failed.load(Ordering::SeqCst) == 0 { "done" } else { "time" };
        loop {
            if let Some(why) = self.enough() { return why }
            match self.brain.status() {
                "ready" => {}
                "asleep" => { self.brain.rouse(); continue }
                // (it can also be asleep, while a linked PC does the thinking)
                "loading" => {
                    if self.teacher.learn.next_bit(&HashSet::new()).is_none() { return ended() }
                    pause();
                    continue;
                }
                _ => return "no_brain",
            }
            // the owner is talking to Ultron: wait half a minute after the last message
            if now() - *self.teacher.spoke.lock() < 30.0 {
                self.step("Waiting while you use me");
                pause();
                continue;
            }
            let Some((bit, title, text)) = self.next_piece(taken) else { return ended() };
            self.step(format!("Studying: {title}"));
            match self.brain.study(&learn::note_messages(&title, &text)) {
                Some(Ok(note)) if !note.trim().is_empty() => {
                    self.teacher.learn.note(bit, note.trim(), session);
                    self.teacher.now.lock().notes += 1;
                }
                Some(_) => if failed.fetch_add(1, Ordering::SeqCst) >= 50 { return "error" },
                None => { taken.lock().remove(&bit); pause() } // interrupted by a question: this piece again, later
            }
        }
    }

    // --------------------------------------------------------------------------------------------- habits

    /// Called every 2 seconds; looks around every 20.
    pub(super) fn learn_tick(&self) {
        let t = now();
        {
            let mut last = self.teacher.ticked.lock();
            if t - last.0 < 20.0 { return }
            last.0 = t;
        }
        let seen = Seen { idle: crate::platform::idle_seconds(), app: crate::platform::front_app() };
        self.look(t, &seen);
    }

    /// One look at the clock and at what the owner is doing.
    pub fn look(&self, t: f64, seen: &Seen) {
        self.scheduled_training(t);
        if !self.prefs.get_bool("watch") {
            return;
        }
        let (l, m) = (&self.teacher.learn, Moment::at(t));
        if seen.idle < 120.0 {
            l.active(m);
            if let Some((name, path)) = seen.app.as_ref().and_then(|(_, p)| Some((app_name(p)?, p))) {
                l.did(m, &format!("app {name}"), path, self.last_lang());
            }
        }
        let every = { let mut k = self.teacher.ticked.lock(); let go = (t - k.1).abs() > 600.0; if go { k.1 = t; } go };
        if every {
            for r in l.habits(m.day) {
                let app = r.key.trim_start_matches("app ").to_string();
                let when = learn::clock(r.minute);
                self.store.add_message("ultron", &if r.anchor == "clock" {
                    format!("You open {app} every day around {when}, sir. If you want me to open it for you, switch it on in Training.")
                } else {
                    format!("You open {app} every day when you start, sir. If you want me to open it for you, switch it on in Training.")
                }, "system", Some("habit"), "en");
            }
        }
        // nobody in front of the PC, or locked: not now (it may still come within its 20 minutes)
        if seen.idle < 300.0 && !self.barred() && !self.hands.running() {
            for r in l.due(m) {
                self.do_routine(&r);
            }
        }
    }

    fn do_routine(&self, r: &learn::Routine) {
        let lang = if r.lang == "fr" { "fr" } else { "en" };
        let said = if let Some(app) = r.key.strip_prefix("app ") {
            if !Path::new(&r.say).exists() { return }
            self.open(&r.say);
            ts(lang, format!("{app} is open, sir."), format!("{app} est ouvert, monsieur."))
        } else {
            let Some(done) = router::route(&r.say, self) else { return };
            done.reply
        };
        *self.teacher.last.lock() = Some((now(), r.id));
        // the first times, he says why
        let msg = if r.times < 2 {
            ts(lang, format!("{said} You do this every day, so I did it for you. Say \"stop doing that\" and I won't do it again."),
               format!("{said} Vous le faites chaque jour, je l'ai donc fait pour vous. Dites « arrête de faire ça » et je ne le ferai plus."))
        } else { said };
        self.store.add_message("ultron", &msg, "system", Some("your habit"), lang);
        self.store.log("habit", &format!("By habit: {}", r.key));
        self.push_event(json!({"type": "habit", "text": msg, "lang": lang}));
    }

    /// Training mode starts by itself at the chosen time (up to 3 hours late, when the PC was off or asleep).
    fn scheduled_training(&self, t: f64) {
        if !self.prefs.get_bool("study_on") || self.playing() {
            return; // (after the game, if it is still time)
        }
        if let Some(day) = self.study_slot(t).filter(|d| self.prefs.get_str("last_study").as_deref() != Some(d)) {
            self.prefs.mark("last_study", json!(day));
            self.train(self.study_minutes());
        }
    }
    /// The day of the training that should be going on now, if any.
    fn study_slot(&self, t: f64) -> Option<String> {
        let at = self.prefs.get_str("study_time")?;
        let (h, m) = at.split_once(':')?;
        let at: i64 = h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?;
        let n = Local.timestamp_opt(t as i64, 0).single()?;
        let min: i64 = n.format("%H").to_string().parse::<i64>().ok()? * 60 + n.format("%M").to_string().parse::<i64>().ok()?;
        let late = (min - at).rem_euclid(1440);
        (late < 180).then(|| (n - Days::minutes(late)).format("%Y-%m-%d").to_string())
    }
    /// The time was just chosen: if today's has passed, the first training is tomorrow.
    pub(super) fn study_changed(&self) {
        let t = now();
        if let (Some(a), None) = (self.study_slot(t), self.study_slot(t - 120.0)) {
            // chosen for this very minute: it starts now
            self.prefs.mark("last_study", json!(format!("not {a}")));
        } else if let Some(d) = self.study_slot(t) {
            self.prefs.mark("last_study", json!(d));
        }
    }

    /// The owner did something himself: is it a habit?
    pub(super) fn noticed(&self, text: &str, action: Option<&str>, lang: &str) {
        if !self.prefs.get_bool("watch") {
            return;
        }
        let m = Moment::at(now());
        self.teacher.learn.active(m);
        if let Some(key) = action.and_then(|a| learn::habit_of(a, text)).filter(|_| !from_phone_now()) {
            self.teacher.learn.did(m, &key, text, lang);
        }
    }

    // --------------------------------------------------------------------------------------------- the chat

    /// "start training mode", "what have you learned", "stop doing that"... (reply, action)
    pub(super) fn learn_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        let l = &self.teacher.learn;
        let on = self.teacher.on.load(Ordering::SeqCst);
        Some((match learn::parse(text)? {
            learn::Ask::Start => {
                if !self.train(self.study_minutes()) { return Some((say("I'm already training, sir.", "Je m'entraîne déjà, monsieur."), "training")) }
                let n = self.study_minutes();
                ts(lang, format!("Training mode is on for {n} minutes, sir. I study on this PC; you can still talk to me."),
                   format!("Mode entraînement activé pour {n} minutes, monsieur. J'étudie sur ce PC ; vous pouvez toujours me parler."))
            }
            learn::Ask::Stop => {
                if !on { return Some((say("I'm not training now, sir.", "Je ne m'entraîne pas en ce moment, monsieur."), "training")) }
                self.teacher.stop.store(true, Ordering::SeqCst);
                say("Very well, sir. I'm stopping my training; what I learned is kept.", "Très bien, monsieur. J'arrête l'entraînement ; ce que j'ai appris est conservé.")
            }
            learn::Ask::At(time) => {
                self.prefs.set("study_time", json!(time));
                self.prefs.set("study_on", json!(true));
                self.study_changed();
                let n = self.study_minutes();
                ts(lang, format!("I'll train every day at {time}, for {n} minutes, sir. Leave the PC on and plugged in."),
                   format!("Je m'entraînerai chaque jour à {time}, pendant {n} minutes, monsieur. Laissez le PC allumé et branché."))
            }
            learn::Ask::Never => {
                self.prefs.set("study_on", json!(false));
                self.teacher.stop.store(true, Ordering::SeqCst);
                say("I won't train by myself any more, sir.", "Je ne m'entraînerai plus tout seul, monsieur.")
            }
            learn::Ask::Subject(s) => {
                let known = SUBJECTS.iter().find(|k| k.name.eq_ignore_ascii_case(&s) || k.id.eq_ignore_ascii_case(&s));
                l.set_subject(known.map_or(s.as_str(), |k| k.id), Some(true));
                let web = self.prefs.get_bool("study_web");
                ts(lang, format!("Noted, sir: I'll study {s} at my next training.{}", if web { " I'll search for that name on the internet." } else { " Reading on the internet is off, so add files about it in Training." }),
                   format!("C'est noté, monsieur : j'étudierai {s} à mon prochain entraînement.{}", if web { " Je chercherai ce nom sur internet." } else { " La lecture sur internet est désactivée ; ajoutez des fichiers dans Training." }))
            }
            learn::Ask::Report => {
                let v = l.view();
                let docs = v["docs"].as_array().cloned().unwrap_or_default();
                let own = docs.iter().filter(|d| d["own"] == true).count();
                let habits: Vec<String> = v["routines"].as_array().into_iter().flatten().filter(|r| r["state"] == "on")
                    .map(|r| format!("\"{}\"", r["what"].as_str().unwrap_or(""))).take(4).collect();
                let c = self.studio().counts();
                let made = if c[0] + c[1] == 0 { String::new() } else {
                    ts(lang, format!(" I have made {} 3D models and kept {} of your photos; you liked {}, and I drew {} pictures to practise.", c[0], c[1], c[2], c[3]),
                       format!(" J'ai fait {} modèles 3D et gardé {} de vos photos ; vous en avez aimé {}, et j'ai dessiné {} images pour m'entraîner.", c[0], c[1], c[2], c[3]))
                };
                let (web, notes, n) = (docs.len() - own, v["notes"].as_i64().unwrap_or(0), habits.len());
                made_after(ts(lang, format!("I know {own} of your files and {web} guides, sir, with {notes} notes of my own. {}",
                                 if n == 0 { "I haven't found a daily habit yet: I need to see it three days.".into() } else { format!("I do this for you every day: {}.", habits.join(", ")) }),
                   format!("Je connais {own} de vos fichiers et {web} guides, monsieur, avec {notes} notes personnelles. {}",
                           if n == 0 { "Je n'ai pas encore trouvé d'habitude : il me faut la voir trois jours.".into() } else { format!("Je fais ceci pour vous chaque jour : {}.", habits.join(", ")) })), &made)
            }
            learn::Ask::NotAgain => {
                // only about something he did by himself in the last 12 hours; otherwise it's about something else
                let (_, id) = self.teacher.last.lock().take().filter(|(when, _)| now() - when < 43200.0)?;
                l.set_routine(id, Some(false));
                say("Understood, sir. I won't do it by myself again.", "Entendu, monsieur. Je ne le ferai plus de moi-même.")
            }
            learn::Ask::Undo => {
                if on { return Some((say("Stop my training first, sir.", "Arrêtez d'abord mon entraînement, monsieur."), "training")) }
                if self.undo_training() { say("My last training is forgotten, sir. Your files are still here.", "Mon dernier entraînement est oublié, monsieur. Vos fichiers sont toujours là.") }
                else { say("There is no training to take back, sir.", "Il n'y a aucun entraînement à annuler, monsieur.") }
            }
        }, "training"))
    }
}

#[cfg(test)]
mod tests {
    use super::app_name;
    #[test]
    fn apps_worth_opening() {
        assert_eq!(app_name("C:\\Program Files\\Blender Foundation\\Blender 4.5\\blender.exe").as_deref(), Some("Blender"));
        assert_eq!(app_name("C:\\Users\\y\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe").as_deref(), Some("VS Code"));
        for p in ["C:\\Windows\\explorer.exe", "C:\\Ultron\\Ultron.exe", "C:\\Program Files\\WindowsApps\\Spotify\\Spotify.exe", "?", "C:\\x\\.exe", "C:\\x\\Setup.exe"] {
            assert_eq!(app_name(p), None, "{p}");
        }
        for (p, n) in [("/usr/bin/gimp", "Gimp"), ("/usr/lib/firefox/firefox-bin", "Firefox"), ("/snap/bin/spotify", "Spotify"), ("/Applications/Visual Studio Code.app", "Visual Studio Code")] {
            assert_eq!(app_name(p).as_deref(), Some(n), "{p}");
        }
        for p in ["/usr/bin/python3.12", "/usr/bin/gnome-shell", "/app/bin/gimp", "/tmp/.mount_x/usr/bin/y", "/System/Library/CoreServices/Finder.app", "/usr/bin/nautilus", "/usr/bin/"] {
            assert_eq!(app_name(p), None, "{p}");
        }
    }
}
