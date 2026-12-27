//! "Watch me": the owner does something on the PC and explains it, Ultron writes the steps down in words, and goes on with it
//! or does it again (hands.rs does the work, with all its rules).
//!
//! What is written down: which button, field, menu... was clicked, by the name the system gives to screen readers; what a field
//! says once the owner stopped typing in it; and shortcuts like ctrl+S. No picture is taken. Which letters are pressed is never
//! looked at, and password, code and bank card fields are left out. Everything stays in data/shown.json on this PC, until the
//! owner asks Ultron to continue with an AI.
use crate::hands::{describe, is_secret, keys_of, short, Act, Click, Item, Maker, Screen, View};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const MAX_STEPS: usize = 120;
const MAX_LESSONS: usize = 60;
const MAX_TEXT: usize = 2000;
const MAX_TIME: Duration = Duration::from_secs(30 * 60);

// ------------------------------------------------------------------------------------------------- a step and a lesson

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    /// click, double, right, type, keys, open, note
    pub kind: String,
    pub app: String,
    pub title: String,
    /// what was clicked or written in
    pub role: String,
    pub name: String,
    /// which one, when several have the same name
    pub nth: usize,
    /// what was typed, the shortcut, or the owner's explanation
    pub text: String,
}

impl Step {
    /// For the list on the dashboard and for the AI.
    pub fn words(&self) -> String {
        let what = || if self.name.is_empty() { if self.role.is_empty() { "something without a name".into() } else { format!("the {}", self.role) } } else { format!("{} \"{}\"", self.role, short(&self.name, 80)) };
        match self.kind.as_str() {
            "open" => format!("went to {} \"{}\"", self.app, short(&self.title, 80)),
            "click" => format!("clicked {}", what()),
            "double" => format!("double-clicked {}", what()),
            "right" => format!("right-clicked {}", what()),
            "type" => format!("wrote \"{}\" in {}", short(&self.text, 300), what()),
            "keys" => format!("pressed {}", self.text),
            _ => format!("explained: \"{}\"", short(&self.text, 500)),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lesson {
    pub id: i64,
    pub name: String,
    /// the owner's own words: what to do, exactly
    pub how: String,
    pub steps: Vec<Step>,
    pub ts: f64,
}

/// What the AI reads: everything the owner showed.
pub fn story(steps: &[Step]) -> String {
    steps.iter().enumerate().map(|(i, s)| {
        let place = if s.kind == "open" || s.kind == "note" { String::new() } else { format!(" (in {} \"{}\")", s.app, short(&s.title, 60)) };
        format!("{}. {}{place}\n", i + 1, s.words())
    }).collect()
}

/// The step as something to do in this window. None: what it needs isn't there (yet).
pub fn redo(s: &Step, view: &View) -> Option<Act> {
    let find = || {
        let same = |loose: bool| view.items.iter().enumerate().filter(|(_, i)| i.role == s.role && if loose { i.name.trim().eq_ignore_ascii_case(s.name.trim()) } else { i.name == s.name }).map(|(n, _)| n).collect::<Vec<_>>();
        let all = Some(same(false)).filter(|l| !l.is_empty()).unwrap_or_else(|| same(true));
        // a name that isn't there twice any more is still the right one; the third of two isn't
        if all.len() == 1 && !s.name.trim().is_empty() { Some(all[0]) } else { all.get(s.nth).copied() }
    };
    if s.kind != "open" && s.kind != "keys" && !same_app(&s.app, &view.app) { return None }
    Some(match s.kind.as_str() {
        "open" => Act::Open(app_name(&s.app)),
        "click" => Act::Click(find()?, Click::Left),
        "double" => Act::Click(find()?, Click::Double),
        "right" => Act::Click(find()?, Click::Right),
        "type" => {
            let n = find()?;
            // a document keeps what it says: only what the owner added at its end is written
            let (text, replace) = match s.role.as_str() { "document" => (s.text.clone(), false), _ => (s.text.clone(), true) };
            Act::Type { n: Some(n), text, replace, enter: false }
        }
        "keys" => Act::Keys(s.text.clone(), keys_of(&s.text)?),
        _ => Act::Wait,
    })
}
pub fn same_app(a: &str, b: &str) -> bool {
    app_name(a).eq_ignore_ascii_case(&app_name(b))
}
fn app_name(a: &str) -> String {
    let l = a.to_lowercase();
    l.strip_suffix(".exe").unwrap_or(&l).to_string()
}

/// "Watch me", "let me show you", "regarde-moi faire: ..." -> what the owner says about it (often nothing).
pub fn asks(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^(?:please |now |ok(?:ay)?,? )*(?:(?:watch|look at) (?:me|what i(?:'m| am)? do(?:ing)?|my (?:pc|screen|computer))(?: (?:do|doing) (?:it|this|that))?|(?:let me|i(?:'ll| will| want to|'m going to)?) show you(?: (?:how(?: to do (?:it|this|that))?|what to do|something))?|learn from me|regarde[- ]?(?:moi(?: faire)?|ce que je fais|mon (?:écran|pc|ordi(?:nateur)?))|je (?:vais )?te montrer?(?: (?:comment(?: faire)?|quoi faire|ce qu'il faut faire))?|laisse[- ]moi te montrer)(?:\s*[:,]\s*(.+))?[ .!]*$").unwrap());
    RE.captures(text).map(|c| c.get(1).map_or(String::new(), |m| m.as_str().trim().into()))
}

// ------------------------------------------------------------------------------------------------- watching

/// The mouse and the keys that aren't letters, now. The systems fill it in (hands_win.rs, hands_mac.rs, hands_linux.rs).
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub x: i32,
    pub y: i32,
    pub left: bool,
    pub right: bool,
    /// only looked up while a button is down: the window under the mouse, its program, and if that is Ultron himself
    pub window: u64,
    pub pid: u32,
    pub own: bool,
    /// Enter, Esc, F5..., and letters only together with ctrl, alt, win or cmd. As in `keys_of`, the held ones first.
    pub keys: Vec<u8>,
    /// some letter is down (which one isn't kept)
    pub typing: bool,
}
/// Looks at the mouse and the keys each time it's called. Made and used on one thread.
pub type Eyes = Box<dyn FnMut() -> Input>;

/// Keys worth writing down by themselves.
pub const ALONE: [u8; 17] = [0x0D, 0x1B, 0x2E, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x7B, 0x21, 0x22];
/// ctrl, alt, win or cmd (Shift alone only makes capitals)
pub const HELD: [u8; 3] = [0x11, 0x12, 0x5B];

/// The keys down now, as `Input` wants them. `down` tells about one key; letters are only asked about with ctrl, alt or win held,
/// and the answer to "is any letter down" isn't kept key by key.
pub fn keys_down(mut down: impl FnMut(u8) -> bool) -> (Vec<u8>, bool) {
    let held: Vec<u8> = HELD.into_iter().filter(|k| down(*k)).collect();
    let mut keys: Vec<u8> = held.clone();
    // ctrl+alt is AltGr, which writes signs like @ and €
    let altgr = held.contains(&0x11) && held.contains(&0x12);
    let letters = (b'0'..=b'9').chain(b'A'..=b'Z');
    let mut typing = false;
    if held.is_empty() || altgr {
        keys.clear();
        typing = letters.chain([0x20, 0x08, 0xBC, 0xBE, 0xBF, 0xBA, 0xDE, 0xBD]).any(&mut down);
        keys.extend(ALONE.into_iter().filter(|k| down(*k)));
    } else {
        if down(0x10) { keys.push(0x10) }
        let n = keys.len();
        keys.extend(letters.chain(ALONE).chain([0x25, 0x26, 0x27, 0x28, 0x09]).filter(|k| down(*k)));
        if keys.len() == n { keys.clear() } // ctrl alone does nothing
    }
    (keys, typing)
}

fn combo(keys: &[u8]) -> String {
    let mac = cfg!(target_os = "macos");
    keys.iter().map(|k| match k {
        0x11 => "ctrl".into(), 0x10 => "shift".into(), 0x12 => "alt".into(), 0x5B => if mac { "cmd".into() } else { "win".into() },
        0x0D => "enter".into(), 0x1B => "esc".into(), 0x2E => "delete".into(), 0x09 => "tab".into(), 0x21 => "pageup".into(), 0x22 => "pagedown".into(),
        0x25 => "left".into(), 0x26 => "up".into(), 0x27 => "right".into(), 0x28 => "down".into(),
        0x70..=0x7B => format!("f{}", k - 0x6F),
        k => (*k as char).to_lowercase().to_string(),
    }).collect::<Vec<_>>().join("+")
}

#[derive(Debug, Clone)]
enum Event {
    Press { right: bool, i: Input, at: Instant },
    Keys(Vec<u8>),
    Typing,
}

/// The item under a place of the screen: the smallest, or the button around a label.
fn under(items: &[Item], places: &[[i32; 4]], x: i32, y: i32) -> Option<usize> {
    let mut hit: Vec<(i64, usize)> = places.iter().enumerate().take(items.len()).filter(|(_, r)| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3])
        .map(|(n, r)| (r[2] as i64 * r[3] as i64, n)).collect();
    hit.sort_unstable();
    let passive = |n: usize| ["text", "image"].contains(&items[n].role.as_str());
    let acts = |n: usize| ["button", "link", "list item", "menu item", "tab", "tree item", "checkbox", "radio button", "row"].contains(&items[n].role.as_str());
    let first = hit.first()?.1;
    Some(if passive(first) { hit.iter().map(|h| h.1).find(|n| acts(*n)).unwrap_or(first) } else { first })
}

struct Shot {
    view: View,
    places: Vec<[i32; 4]>,
    window: (u64, u32),
}
fn shoot(s: &mut dyn Screen) -> Option<Shot> {
    let view = s.look().ok()?;
    Some(Shot { places: s.places(), window: s.window(), view })
}

/// Turns what happens into steps.
#[derive(Default)]
struct Notes {
    steps: Vec<Step>,
    shot: Option<Shot>,
    last_press: Option<(Instant, i32, i32)>,
    /// the field being written in: its step, what it said before, what it says now
    field: Option<(Step, String, String)>,
    /// fields just left, whose last letters may not have been read yet: the step, what they said before and at the end, when
    left: Vec<(usize, String, String, Instant)>,
}
/// What was written: in a document what was added at its end, else it can't be done again exactly.
fn written(role: &str, before: &str, now: &str) -> String {
    if role == "document" { now.strip_prefix(before).unwrap_or(now) } else { now }.chars().take(MAX_TEXT).collect()
}

impl Notes {
    fn add(&mut self, s: Step) {
        if self.steps.len() < MAX_STEPS { self.steps.push(s) }
    }
    fn step(&self, kind: &str) -> Step {
        let v = self.shot.as_ref().map(|s| (s.view.app.clone(), s.view.title.clone())).unwrap_or_default();
        Step { kind: kind.into(), app: v.0, title: v.1, ..Default::default() }
    }
    /// Says where we are, if that isn't where the last step was.
    fn place(&mut self) {
        let here = self.step("open");
        if here.app.is_empty() || self.steps.iter().rev().find(|s| s.kind != "note").is_some_and(|s| same_app(&s.app, &here.app)) { return }
        self.add(here);
    }
    /// The owner finished with a field.
    fn close_field(&mut self) {
        let Some((mut s, before, now)) = self.field.take() else { return };
        if now == before || now.trim().is_empty() { return }
        // from here on that is what the field says: still being in it isn't writing it again
        if let Some(items) = self.shot.as_mut().map(|x| &mut x.view.items) {
            let same = |i: &Item| i.role == s.role && i.name == s.name;
            if let Some(n) = items.iter().position(|i| i.focused && same(i)).or_else(|| items.iter().position(same)) { items[n].value = now.clone() }
        }
        // what was pasted is in the text already
        if self.steps.last().is_some_and(|s| s.kind == "keys" && ["ctrl+v", "cmd+v"].contains(&s.text.as_str())) { self.steps.pop(); }
        s.text = written(&s.role, &before, &now);
        self.place();
        let (n, steps) = (self.steps.len(), &self.steps);
        self.left.retain(|l| (&steps[l.0].role, &steps[l.0].name, steps[l.0].nth) != (&s.role, &s.name, s.nth));
        self.add(s);
        if self.steps.len() > n { self.left.push((n, before, now, Instant::now())) }
    }
    /// A new look at the window: a field left right after its last letter says now how it really ended.
    fn see(&mut self, new: Shot) {
        for (n, before, now, at) in std::mem::take(&mut self.left) {
            let s = &mut self.steps[n];
            if !same_app(&s.app, &new.view.app) {
                self.left.push((n, before, now, at));
                continue;
            }
            // being written in again, or changed much later: that is another step
            if at.elapsed() > Duration::from_secs(5) || self.field.as_ref().is_some_and(|f| (&f.0.role, &f.0.name, f.0.nth) == (&s.role, &s.name, s.nth)) { continue }
            let ended = new.view.items.iter().filter(|i| i.role == s.role && i.name == s.name).nth(s.nth);
            if let Some(i) = ended.filter(|i| !is_secret(i) && i.value.len() > now.len() && i.value.starts_with(&now)) { s.text = written(&s.role, &before, &i.value) }
        }
        self.shot = Some(new);
    }
    fn look_at_field(&mut self, f: Option<Item>) {
        let Some(f) = f.filter(|f| ["edit", "document", "combo box"].contains(&f.role.as_str()) && !is_secret(f)) else { return };
        if let Some((s, _, now)) = &mut self.field {
            if s.role == f.role && s.name == f.name {
                // a search box empties itself when it's sent
                if !f.value.trim().is_empty() { *now = f.value }
                return;
            }
        }
        self.close_field();
        let before = self.known(&f);
        let mut s = self.step("type");
        (s.role, s.name) = (f.role.clone(), f.name.clone());
        s.nth = self.nth(&f);
        self.field = Some((s, before, f.value));
    }
    /// What the field said the last time the window was read.
    fn known(&self, f: &Item) -> String {
        self.shot.iter().flat_map(|s| &s.view.items).find(|i| i.role == f.role && i.name == f.name && i.focused)
            .or_else(|| self.shot.iter().flat_map(|s| &s.view.items).find(|i| i.role == f.role && i.name == f.name)).map(|i| i.value.clone()).unwrap_or_default()
    }
    fn nth(&self, f: &Item) -> usize {
        let Some(s) = &self.shot else { return 0 };
        let mut same = s.view.items.iter().filter(|i| i.role == f.role && i.name == f.name);
        same.position(|i| i.focused).unwrap_or(0)
    }
    fn press(&mut self, right: bool, i: &Input, at: Instant) {
        self.close_field();
        let again = self.last_press.replace((at, i.x, i.y)).is_some_and(|(t, x, y)| at.duration_since(t) < Duration::from_millis(450) && (x - i.x).abs() < 6 && (y - i.y).abs() < 6);
        if again && !right {
            if let Some(l) = self.steps.last_mut().filter(|s| s.kind == "click") { l.kind = "double".into() }
            self.last_press = None;
            return;
        }
        self.place();
        let mut s = self.step(if right { "right" } else { "click" });
        if let Some((n, shot)) = self.shot.as_ref().and_then(|s| Some((under(&s.view.items, &s.places, i.x, i.y)?, s))) {
            let it = &shot.view.items[n];
            (s.role, s.name) = (it.role.clone(), it.name.clone());
            s.nth = shot.view.items[..n].iter().filter(|o| o.role == it.role && o.name == it.name).count();
        }
        self.add(s);
    }
    fn keys(&mut self, k: &[u8]) {
        self.close_field();
        self.place();
        let mut s = self.step("keys");
        s.text = combo(k);
        self.add(s);
    }
}

#[derive(Default)]
pub struct Show {
    on: AtomicBool,
    stop: AtomicBool,
    /// the steps so far, for the dashboard
    now: Mutex<Vec<Step>>,
    /// what the owner said meanwhile, and after how many steps
    said: Mutex<Vec<String>>,
    pub problem: Mutex<String>,
    file: PathBuf,
    book: Mutex<Vec<Lesson>>,
    /// the lesson on the table, and when it was shown
    pub fresh: Mutex<Option<(i64, f64)>>,
}

impl Show {
    pub fn new(root: &Path) -> Self {
        let file = root.join("data").join("shown.json");
        let book = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, book: Mutex::new(book), ..Default::default() }
    }
    pub fn watching(&self) -> bool {
        self.on.load(SeqCst)
    }
    pub fn take(&self) -> bool {
        if self.on.swap(true, SeqCst) { return false }
        self.stop.store(false, SeqCst);
        self.now.lock().clear();
        self.said.lock().clear();
        self.problem.lock().clear();
        true
    }
    pub fn stop(&self) {
        self.stop.store(true, SeqCst);
    }
    /// The owner explains while showing.
    pub fn explain(&self, words: &str) {
        self.said.lock().push(words.chars().take(500).collect());
    }

    /// Watches on this thread, after `take`, until `stop` (or `over`). The steps, or why it can't.
    pub fn watch(&self, maker: &Arc<Maker>, over: &(dyn Fn() -> bool + Sync)) -> Result<Vec<Step>, String> {
        let (quit, blind) = (AtomicBool::new(false), AtomicBool::new(false));
        let out = std::thread::scope(|sc| {
            let (tx, rx) = mpsc::channel();
            sc.spawn(|| {
                let tx = tx; // ends with this thread
                let Some(mut eyes) = (maker.eyes)() else { return blind.store(true, SeqCst) };
                let mut was = eyes(); // what is down already doesn't count
                while !quit.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                    let i = eyes();
                    for (down, before, right) in [(i.left, was.left, false), (i.right, was.right, true)] {
                        if down && !before { let _ = tx.send(Event::Press { right, i: i.clone(), at: Instant::now() }); }
                    }
                    if !i.keys.is_empty() && i.keys != was.keys && i.keys.len() >= was.keys.len() { let _ = tx.send(Event::Keys(i.keys.clone())); }
                    if i.typing && !was.typing { let _ = tx.send(Event::Typing); }
                    was = i;
                }
            });
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (maker.screen)().map(|mut s| self.follow(&mut *s, &rx, &|| over() || blind.load(SeqCst)))))
                .unwrap_or_else(|_| Err("something broke while I was watching".into()));
            quit.store(true, SeqCst);
            out
        });
        self.on.store(false, SeqCst);
        if blind.load(SeqCst) { return Err("the mouse and the keyboard can't be followed right now".into()) }
        out
    }

    fn follow(&self, screen: &mut dyn Screen, rx: &mpsc::Receiver<Event>, over: &dyn Fn() -> bool) -> Vec<Step> {
        let start = Instant::now();
        let mut n = Notes::default();
        let (mut looked, mut typed): (Option<Instant>, Option<Instant>) = (None, None);
        let mut waiting: Vec<Event> = vec![];
        loop {
            let ending = self.stop.load(SeqCst) || over() || start.elapsed() > MAX_TIME || n.steps.len() >= MAX_STEPS;
            waiting.extend(rx.try_iter());
            let said = std::mem::take(&mut *self.said.lock());
            if !said.is_empty() {
                if waiting.iter().any(|e| matches!(e, Event::Typing)) { typed = Some(Instant::now()) }
                n.look_at_typed(typed, screen);
            }
            for w in said {
                n.close_field();
                n.add(Step { kind: "note".into(), text: w, ..Default::default() });
            }
            let busy = !waiting.is_empty();
            for e in std::mem::take(&mut waiting) {
                match e {
                    Event::Typing => typed = Some(Instant::now()),
                    Event::Keys(k) => {
                        n.look_at_typed(typed, screen);
                        n.keys(&k);
                        typed = (k.last() == Some(&b'V')).then(Instant::now); // a paste is like typing
                    }
                    Event::Press { i, .. } if i.own => {} // Ultron's own bar and buttons
                    Event::Press { right, i, at } => {
                        // the window as it was before the click; if it's another one, it is read now
                        if i.pid != 0 && n.shot.as_ref().is_none_or(|s| s.window.0 != i.window && s.window != (0, 0)) {
                            if let Some(new) = shoot(screen) {
                                if new.window.0 == i.window || new.window.1 == i.pid { n.close_field(); n.see(new) }
                            }
                        }
                        n.press(right, &i, at);
                        typed = None;
                        looked = None;
                    }
                }
            }
            if ending {
                n.look_at_typed(typed, screen);
                n.close_field();
                if !n.left.is_empty() {
                    if let Some(new) = shoot(screen) { n.see(new) }
                }
                return n.steps;
            }
            if typed.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
                n.look_at_field(screen.field());
            } else if !busy && looked.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
                if let Some(new) = shoot(screen) {
                    // what was clicked while it was being read is judged by the window before
                    waiting.extend(rx.try_iter());
                    if waiting.is_empty() {
                        if n.shot.as_ref().is_some_and(|s| s.window != new.window) { n.close_field() }
                        // filled without a key: pasted with the mouse, dictated, chosen from a list
                        else if let Some(f) = new.view.items.iter().find(|i| i.focused && i.role != "document" && i.value != n.known(i)) {
                            if n.shot.as_ref().is_some_and(|s| s.view.items.iter().any(|o| o.focused && o.role == f.role && o.name == f.name)) { n.look_at_field(Some(f.clone())) }
                        }
                        n.see(new);
                    }
                }
                looked = Some(Instant::now());
            }
            let mut shown = n.steps.clone();
            if let Some((s, before, now)) = n.field.as_ref().filter(|f| f.1 != f.2) {
                shown.push(Step { text: now.strip_prefix(before.as_str()).unwrap_or(now).chars().take(MAX_TEXT).collect(), ..s.clone() });
            }
            *self.now.lock() = shown;
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    // ---------------------------------------------------------------------------------------------- the lessons kept

    fn save(&self, book: &[Lesson]) {
        let _ = std::fs::create_dir_all(self.file.parent().unwrap_or(Path::new(".")));
        let tmp = self.file.with_extension("tmp");
        if serde_json::to_vec_pretty(book).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_some() { let _ = std::fs::rename(&tmp, &self.file); }
    }
    pub fn lesson(&self, id: i64) -> Option<Lesson> {
        self.book.lock().iter().find(|l| l.id == id).cloned()
    }
    /// By its name, as the owner says it.
    pub fn named(&self, name: &str) -> Option<Lesson> {
        let n = name.trim().to_lowercase();
        self.book.lock().iter().find(|l| !n.is_empty() && l.name.trim().to_lowercase() == n).cloned()
    }
    pub fn latest(&self) -> Option<Lesson> {
        self.book.lock().iter().max_by(|a, b| a.ts.total_cmp(&b.ts)).cloned()
    }
    /// A new lesson, or steps added at the end of one. Its number.
    pub fn keep(&self, id: Option<i64>, how: &str, steps: Vec<Step>, now: f64) -> i64 {
        let mut b = self.book.lock();
        let at = id.and_then(|id| b.iter().position(|l| l.id == id));
        let id = match at {
            Some(i) => {
                b[i].steps.extend(steps);
                b[i].steps.truncate(MAX_STEPS);
                b[i].ts = now;
                b[i].id
            }
            None => {
                let id = b.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                let first = steps.iter().find(|s| s.kind == "open").map(|s| format!("In {}", app_name(&s.app)));
                let name = if how.trim().is_empty() { first.unwrap_or_else(|| "What you showed me".into()) } else { short(how, 48) };
                b.push(Lesson { id, name, how: how.trim().chars().take(4000).collect(), steps, ts: now });
                if b.len() > MAX_LESSONS { b.remove(0); }
                id
            }
        };
        self.save(&b);
        *self.fresh.lock() = Some((id, now));
        id
    }
    /// The owner corrects a lesson: its name, the explanation, a step's text, or a step to leave out.
    pub fn edit(&self, id: i64, what: &str, n: usize, text: &str) -> bool {
        let mut b = self.book.lock();
        let Some(l) = b.iter_mut().find(|l| l.id == id) else { return false };
        let text: String = text.chars().take(4000).collect();
        match what {
            "name" if !text.trim().is_empty() => l.name = short(&text, 80),
            "how" => l.how = text,
            "text" => match l.steps.get_mut(n) {
                Some(s) if s.kind == "type" || s.kind == "note" => s.text = text.chars().take(MAX_TEXT).collect(),
                _ => return false,
            },
            "drop" if n < l.steps.len() => { l.steps.remove(n); }
            _ => return false,
        }
        self.save(&b);
        true
    }
    pub fn forget(&self, id: i64) -> bool {
        let mut b = self.book.lock();
        let n = b.len();
        b.retain(|l| l.id != id);
        if b.len() == n { return false }
        self.save(&b);
        true
    }
    pub fn state(&self) -> Value {
        json!({"on": self.watching(), "steps": self.now.lock().len()})
    }
    pub fn all(&self) -> Value {
        let steps = |l: &[Step]| l.iter().map(|s| { let mut v = json!(s); v["words"] = json!(s.words()); v }).collect::<Vec<_>>();
        let mut book: Vec<Value> = self.book.lock().iter().map(|l| json!({"id": l.id, "name": l.name, "how": l.how, "ts": l.ts, "steps": steps(&l.steps)})).collect();
        book.sort_by(|a, b| b["ts"].as_f64().unwrap_or(0.0).total_cmp(&a["ts"].as_f64().unwrap_or(0.0)));
        json!({"on": self.watching(), "now": steps(&self.now.lock()), "lessons": book, "fresh": self.fresh.lock().map(|f| f.0), "problem": *self.problem.lock()})
    }
}

impl Notes {
    /// The field once more, before what comes after the typing.
    fn look_at_typed(&mut self, typed: Option<Instant>, screen: &mut dyn Screen) {
        if typed.is_some() { self.look_at_field(screen.field()) }
    }
}

/// For the bar while a lesson is done again.
pub fn telling(s: &Step, view: &View) -> String {
    redo(s, view).map(|a| describe(&a, view)).unwrap_or_else(|| s.words())
}

/// The second half of `ultron --check-hands`: he watches while the text window (already in front) is clicked and written in.
pub fn try_watch(say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let maker = Arc::new(crate::hands::system().ok_or("not on this system")?);
    if (maker.eyes)().is_none() { return Err("he can't see the mouse here".into()) }
    let show = Show::default();
    show.take();
    let steps = std::thread::scope(|sc| -> Result<Vec<Step>, String> {
        let watching = sc.spawn(|| show.watch(&maker, &|| false));
        let done = (|| {
            let mut s = (maker.screen)()?;
            s.settle(2500);
            let v = s.look()?;
            let n = v.items.iter().position(|i| i.role == "document" || i.role == "edit").ok_or("no place to write")?;
            s.click(n, Click::Left)?;
            s.settle(600);
            for k in b"HELLO" {
                s.keys(&[*k])?;
                s.settle(60);
            }
            s.settle(2000);
            Ok(())
        })();
        show.stop();
        let steps = watching.join().map_err(|_| "he crashed")??;
        done.map(|_| steps)
    })?;
    for s in &steps { say(&format!("he saw: {}", s.words())) }
    let has = |f: &dyn Fn(&Step) -> bool| steps.iter().any(f);
    let field = |s: &Step| s.role == "document" || s.role == "edit";
    if !has(&|s| s.kind == "click" && field(s)) { return Err("he didn't see the click".into()) }
    if !has(&|s| s.kind == "type" && field(s) && s.text.to_lowercase().contains("hello")) { return Err("he didn't see what was written".into()) }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(role: &str, name: &str) -> Item {
        Item { role: role.into(), name: name.into(), enabled: true, ..Default::default() }
    }

    #[test]
    fn letters_are_never_kept() {
        let with = |down: &[u8]| { let d = down.to_vec(); keys_down(move |k| d.contains(&k)) };
        assert_eq!(with(b"H"), (vec![], true));
        assert_eq!(with(&[0x10, b'H']), (vec![], true)); // a capital
        assert_eq!(with(&[0x11, 0x12, b'0']), (vec![], true)); // AltGr
        assert_eq!(with(&[0x11]), (vec![], false));
        assert_eq!(with(&[0x11, 0x10, b'S']), (vec![0x11, 0x10, b'S'], false));
        assert_eq!(with(&[0x0D]), (vec![0x0D], false));
        for k in [&[0x11, 0x10, b'S'][..], &[0x74], &[0x0D], &[0x12, 0x25]] { assert_eq!(keys_of(&combo(k)).as_deref(), Some(k)) }
    }

    #[test]
    fn finds_what_is_under_the_mouse() {
        let items = [item("document", "Page"), item("button", "Save"), item("text", "Save it"), item("text", "Hello")];
        let places = [[0, 0, 500, 500], [10, 10, 80, 30], [20, 15, 40, 20], [10, 100, 80, 20]];
        assert_eq!((under(&items, &places, 30, 20), under(&items, &places, 12, 12), under(&items, &places, 20, 110), under(&items, &places, 600, 0)), (Some(1), Some(1), Some(3), None));
    }

    #[test]
    fn does_a_step_again_only_where_it_belongs() {
        let v = View { app: "notepad.exe".into(), title: "x".into(), items: vec![item("button", "Row"), item("button", "Row"), item("edit", "Name")] };
        let s = |kind: &str, role: &str, name: &str, nth| Step { kind: kind.into(), app: "Notepad".into(), role: role.into(), name: name.into(), nth, text: "Ali".into(), ..Default::default() };
        assert_eq!(redo(&s("click", "button", "Row", 1), &v), Some(Act::Click(1, Click::Left)));
        assert_eq!(redo(&s("click", "button", "Row", 2), &v), None);
        assert_eq!(redo(&s("type", "edit", "name", 0), &v), Some(Act::Type { n: Some(2), text: "Ali".into(), replace: true, enter: false }));
        assert_eq!(redo(&Step { app: "word".into(), ..s("click", "button", "Row", 0) }, &v), None);
        assert_eq!(redo(&s("click", "", "", 0), &v), None);
    }
}
