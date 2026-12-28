//! Part of Ultron (ultron.rs): "wake up Ultron, daddy's home, open Spotify, Steam and Discord". One app after the other: the next
//! one waits until the last has settled, and one that this PC's memory can't take isn't opened: Ultron says so, aloud.
use super::*;
use crate::hands::{is_stop, yes_or_no};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! rx {
    ($name:ident, $($p:expr),+ $(,)?) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(&[$($p),+].concat()).unwrap());
    };
}
const HOME: &str = r"(?:dadd?y|papa)(?:['’]?s| is| est)? (?:home|back|here|là|rentré|de retour|à la maison)|i(?:['’]m| am) (?:home|back)|je suis (?:rentrée?|de retour)|wake up|wakey wakey|réveille[- ]toi|debout";
rx!(GREET_RE, r"(?i)^(?:(?:", HOME, r"|hey|hi|hello|ok(?:ay)?|good (?:morning|evening|afternoon)|bonjour|salut|bonsoir|ultron|buddy|please)(?:$|[\s,.!;:-]+))+");
rx!(STRONG_RE, r"(?i)\b(?:", HOME, ")");
rx!(COMING_RE, r"(?i)dadd?y|papa|home|back|rentré|retour");
const VERBS: &str = r"open(?: up)?|launch|start(?: up)?|run|ouvre(?:[- ]moi)?|ouvrir|lance(?:[- ]moi)?|lancer|démarre";
rx!(OPEN_RE, r"(?i)^(?:(?:can|could|will) you |please |peux[- ]tu |tu peux |i want you to )*(?:", VERBS, r")\s+(.+)$");
rx!(AGAIN_OPEN, r"(?i)^(?:please |then |also |now |puis |ensuite |aussi )*(?:(?:", VERBS, r")\s+)?(?:the |my |le |la |les |mon |ma |mes |l['’])?");
rx!(TAIL_RE, r"(?i)[\s,]*(?:\b(?:app|application|please|for me|too|as well|also|sir|now|one by one|s'il te pla[iî]t|pour moi|aussi|stp)\b[\s.!?]*)+$");
rx!(SEP_RE, r"(?i)\s*(?:[,;&+]|\.(?:\s|$)|\b(?:and|et|then|puis|ensuite|plus)\b)\s*");
// Another order, to do once the apps are open.
rx!(ORDER_RE, r"(?i)^(?:(?:like|just|then|also|please|now|juste|genre|puis|maintenant)[\s,]+)*(?:play|put|set|write|type|search|look|find|tell|show|turn|close|remind|create|make|build|check|read|send|give|what|how|dim|mets|joue|cherche|écris|dis|montre|éteins|allume|ferme|rappelle|crée|fais|lis|envoie|donne|quel|quelle)\b");
rx!(ANYWAY_RE, r"(?i)^(?:(?:yes|oui)[ ,]*)?(?:open|launch|do|ouvre|lance|fais)[- ]?(?:it|them|that|le|la|les)?[- ]?(?:anyway|quand même|quand meme)[ .!]*$");

/// The greeting taken off: (what is left, the owner just came home or woke him up).
pub(super) fn greeted(text: &str) -> (&str, bool) {
    match GREET_RE.find(text) {
        Some(m) if STRONG_RE.is_match(m.as_str()) => (text[m.end()..].trim(), true),
        _ => (text, false),
    }
}

/// "Spotify, Steam and Discord and play some jazz" -> the three names, and "play some jazz".
fn list(text: &str) -> Option<(Vec<String>, String)> {
    let all = OPEN_RE.captures(text.trim())?.get(1)?.as_str();
    let (mut names, mut from) = (vec![], 0);
    let ends = SEP_RE.find_iter(all).map(|m| (m.start(), m.end())).chain([(all.len(), all.len())]);
    for (end, next) in ends {
        if end < from { continue }
        let part = &all[from..end];
        if !names.is_empty() && ORDER_RE.is_match(part.trim()) { return Some((names, all[from..].trim().to_string())) }
        let part = AGAIN_OPEN.replace(part.trim(), "");
        let part = TAIL_RE.replace(&part, "").trim_matches(|c: char| " .!?\"“”«»".contains(c)).to_string();
        if !part.is_empty() { names.push(part) }
        from = next;
    }
    Some((names, String::new()))
}

/// (what the owner may call it, how its programs' names begin, the memory it usually takes in MB). Only a first idea: what
/// each app really takes on this PC is measured and kept in data\apps.json.
const KNOWN: &[(&str, &str, f64)] = &[
    ("spotify", "spotify", 400.0), ("steam", "steam", 650.0), ("discord", "discord", 500.0), ("chrome", "chrome", 800.0), ("edge", "msedge", 700.0), ("firefox", "firefox", 700.0),
    ("opera", "opera", 700.0), ("brave", "brave", 700.0), ("blender", "blender", 900.0), ("vs code|visual studio code|code", "code", 900.0), ("visual studio", "devenv", 1800.0),
    ("photoshop", "photoshop", 2200.0), ("premiere", "adobe premiere", 3000.0), ("after effects", "afterfx", 3000.0), ("obs", "obs", 450.0), ("teams", "ms-teams", 900.0), ("slack", "slack", 500.0),
    ("whatsapp", "whatsapp", 350.0), ("telegram", "telegram", 250.0), ("word", "winword", 300.0), ("excel", "excel", 300.0), ("powerpoint", "powerpnt", 300.0), ("epic games", "epicgames", 600.0),
    ("minecraft", "minecraft", 2500.0), ("roblox", "roblox", 1300.0), ("fortnite", "fortnite", 5500.0), ("valorant", "valorant", 3500.0), ("gta", "gta", 6000.0), ("unity", "unity", 2500.0),
    ("unreal", "unreal", 6000.0), ("android studio", "studio64", 3000.0), ("notepad", "notepad", 60.0), ("calculator", "calc", 80.0), ("vlc", "vlc", 150.0), ("capcut", "capcut", 1200.0),
];
const OTHER: f64 = 350.0;
const PAGE: f64 = 250.0;

fn known(name: &str) -> Option<&'static (&'static str, &'static str, f64)> {
    let n = format!(" {} ", router::norm(name));
    KNOWN.iter().filter_map(|k| k.0.split('|').filter(|a| n.contains(&format!(" {a} "))).map(str::len).max().map(|l| (l, k))).max_by_key(|k| k.0).map(|k| k.1)
}

/// What stays free for Windows and Ultron: below that a PC starts to freeze.
fn reserve(total: f64) -> f64 {
    (total * 0.08).clamp(500.0, 1500.0)
}

/// How this PC is doing. Tests: a pretend one.
pub trait Machine: Send + Sync {
    /// (all of it, free), in MB
    fn memory(&self) -> (f64, f64);
    /// 0 to 100, since the last look
    fn cpu(&self) -> f64;
    /// the programs that run and their memory in MB
    fn programs(&self) -> Vec<(String, f64)>;
    fn wait(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}
struct Real(Mutex<Option<sysinfo::System>>);
impl Machine for Real {
    fn memory(&self) -> (f64, f64) {
        let mut s = self.0.lock();
        let Some(s) = s.as_mut() else { return (8192.0, 8192.0) }; // can't tell: nothing is held back
        s.refresh_memory();
        (s.total_memory() as f64 / 1048576.0, s.available_memory() as f64 / 1048576.0)
    }
    fn cpu(&self) -> f64 {
        self.0.lock().as_mut().map_or(0.0, |s| { s.refresh_cpu_usage(); s.global_cpu_usage() as f64 })
    }
    fn programs(&self) -> Vec<(String, f64)> {
        let mut s = self.0.lock();
        let Some(s) = s.as_mut() else { return vec![] };
        s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().with_memory());
        s.processes().values().filter(|p| p.thread_kind().is_none() && p.status() != sysinfo::ProcessStatus::Zombie)
            .map(|p| (p.name().to_string_lossy().to_lowercase(), p.memory() as f64 / 1048576.0)).collect()
    }
}

#[derive(Clone, Debug)]
struct App {
    name: String,
    target: String,
    /// how its programs' names begin; empty: nobody knows
    runs: Vec<String>,
    page: bool,
}
impl App {
    fn running(&self, now: &[(String, f64)]) -> bool {
        now.iter().any(|p| self.runs.iter().any(|r| p.0.starts_with(r.as_str())))
    }
}

pub(super) struct Opening {
    machine: Mutex<Arc<dyn Machine>>,
    busy: AtomicBool,
    cancel: AtomicBool,
    /// the app he is on, for the bar
    now: Mutex<String>,
    /// what didn't fit: "yes" opens it all the same
    left: Mutex<Option<(f64, Vec<App>, String)>>,
    file: PathBuf,
}
impl Opening {
    pub fn new(root: &Path) -> Self {
        Self { machine: Mutex::new(Arc::new(Real(Mutex::new(sysinfo::System::new().ok())))), busy: AtomicBool::new(false), cancel: AtomicBool::new(false), now: Mutex::new(String::new()),
               left: Mutex::new(None), file: root.join("data").join("apps.json") }
    }
    pub fn doing(&self) -> Option<String> {
        self.busy.load(Ordering::SeqCst).then(|| self.now.lock().clone())
    }
    fn sizes(&self) -> serde_json::Map<String, Value> {
        std::fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn needs(&self, a: &App) -> f64 {
        self.sizes().get(&a.name.to_lowercase()).and_then(Value::as_f64).unwrap_or_else(|| if a.page { PAGE } else { known(&a.name).map_or(OTHER, |k| k.2) })
    }
    /// What it really took this time counts for the next.
    fn learn(&self, a: &App, took: f64) {
        if a.page || took < 30.0 { return }
        let mut all = self.sizes();
        let k = a.name.to_lowercase();
        let new = all.get(&k).and_then(Value::as_f64).map_or(took, |old| (old + took) / 2.0);
        all.insert(k, json!(new.round()));
        let _ = self.file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(&self.file, Value::Object(all).to_string());
    }
}

enum Settled {
    Yes,
    /// it works on, but it isn't quiet yet
    Slowly,
    NotThere,
    /// the memory is running out
    Full,
}

fn and(l: &[String], lang: &str) -> String {
    match l {
        [] => String::new(),
        [a] => a.clone(),
        [a @ .., z] => format!("{} {} {z}", a.join(", "), t(lang, "and", "et")),
    }
}
/// "650 megabytes", "2.1 gigabytes": it is read aloud.
fn size(mb: f64, lang: &str) -> String {
    if mb < 1000.0 { return format!("{:.0} {}", (mb / 50.0).round().max(1.0) * 50.0, t(lang, "megabytes", "mégaoctets")) }
    let gb = format!("{:.1}", mb / 1024.0);
    format!("{} {}", if lang == "fr" { gb.replace('.', ",") } else { gb }, t(lang, "gigabytes", "gigaoctets"))
}

impl Ultron {
    /// Tests put a pretend PC here.
    pub fn set_machine(&self, m: Arc<dyn Machine>) {
        *self.opening.machine.lock() = m;
    }

    fn app_named(&self, name: &str) -> Option<App> {
        if let Some((app, shown)) = self.find_app(name) {
            // "steam deck guide" isn't "steam" for sure, but "spotify app" is Spotify: the config decides
            let get = |k: &str| app.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let page = get("url").is_some();
            let target = get("url").or_else(|| get("open"))?;
            let mut runs: Vec<String> = match app.get("process") {
                Some(serde_yaml::Value::String(p)) => vec![p.to_lowercase()],
                Some(serde_yaml::Value::Sequence(v)) => v.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect(),
                _ => vec![],
            };
            if let Some(k) = known(&shown).filter(|_| !page) { runs.push(k.1.into()) }
            return Some(App { name: shown, target, runs, page });
        }
        let (shown, link) = start_menu(name)?;
        let runs = known(&shown).map(|k| k.1.to_string()).into_iter().collect();
        // the shortcut may be called "Discord Inc" or "Steam Client": his own word is what he wants to hear
        Some(App { name: if known(name).is_some() { title_case(&name.to_lowercase()) } else { shown }, target: link.to_string_lossy().into_owned(), runs, page: false })
    }

    /// The apps in one part of the list. "Spotify Steam", heard without a comma, are two.
    fn apps_in(&self, part: &str) -> Vec<App> {
        if let Some(a) = self.app_named(part).filter(|a| part.split_whitespace().count() < 2 || !self.words_are_apps(part, a)) { return vec![a] }
        let words: Vec<&str> = part.split_whitespace().collect();
        let (mut out, mut i) = (vec![], 0);
        while i < words.len() {
            let Some((a, n)) = (1..=(words.len() - i).min(3)).rev().find_map(|n| {
                let w = words[i..i + n].join(" ");
                let a = self.app_named(&w)?;
                (n == 1 || !self.words_are_apps(&w, &a)).then_some((a, n))
            }) else { return vec![] };
            out.push(a);
            i += n;
        }
        out
    }
    /// The config also takes "spotify steam" for "spotify": is each word an app of its own?
    fn words_are_apps(&self, part: &str, whole: &App) -> bool {
        let l: Vec<Option<App>> = part.split_whitespace().map(|w| self.app_named(w)).collect();
        l.iter().all(Option::is_some) && l.iter().flatten().any(|a| a.name != whole.name)
    }

    /// (reply, action). `home`: greeted first.
    pub(super) fn opening_reply(&self, text: &str, home: Option<&str>, lang: &'static str) -> Option<(String, &'static str)> {
        let o = &self.opening;
        if o.busy.load(Ordering::SeqCst) && is_stop(text) {
            o.cancel.store(true, Ordering::SeqCst);
            return Some((t(lang, "I'll open nothing more, sir.", "Je n'ouvre plus rien, monsieur.").into(), "opening"));
        }
        let left = o.left.lock().take().filter(|l| now() - l.0 < 180.0);
        if let Some((_, apps, after)) = left {
            if ANYWAY_RE.is_match(text) || yes_or_no(text) == Some(true) {
                return Some(self.opening_go(apps, vec![], after, true, String::new(), lang));
            }
            if yes_or_no(text) == Some(false) {
                return Some((t(lang, "A wise choice, sir.", "Sage décision, monsieur.").into(), "opening"));
            }
        }
        let hello = home.map(|h| if COMING_RE.is_match(h) { t(lang, "Welcome home, sir. ", "Bon retour, monsieur. ") } else { t(lang, "At your service, sir. ", "À votre service, monsieur. ") }).unwrap_or("");
        if text.is_empty() && home.is_some() {
            return Some((hello.trim().into(), "dashboard"));
        }
        let (names, after) = list(text)?;
        let (mut apps, mut unknown): (Vec<App>, Vec<String>) = (vec![], vec![]);
        for n in &names {
            let found = self.apps_in(n);
            if found.is_empty() { unknown.push(n.clone()) }
            for a in found { if !apps.iter().any(|b| b.name == a.name) { apps.push(a) } }
        }
        let first = apps.first()?;
        if apps.len() == 1 {
            // Blender has its own way (modeler.rs); an app or a page from the config opens at once, if there is room for it
            let from_config = self.find_app(&names[0]).is_some();
            let m = o.machine.lock().clone();
            let blender = first.name.eq_ignore_ascii_case("blender");
            let fits = first.page || { let (total, free) = m.memory(); free - o.needs(first) > reserve(total) || first.running(&m.programs()) };
            if blender && fits { return None }
            if from_config && !blender && home.is_none() && (fits || !after.is_empty()) || !unknown.is_empty() && home.is_none() { return None }
        }
        if o.busy.load(Ordering::SeqCst) {
            return Some((t(lang, "I'm still opening the others, sir. Say stop to cancel.", "J'ouvre encore les autres, monsieur. Dites stop pour annuler.").into(), "opening"));
        }
        Some(self.opening_go(apps, unknown, after, false, hello.into(), lang))
    }

    fn opening_go(&self, apps: Vec<App>, unknown: Vec<String>, after: String, anyway: bool, hello: String, lang: &'static str) -> (String, &'static str) {
        let names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
        let list = and(&names, lang);
        let mut said = hello + &if anyway { ts(lang, format!("As you wish, sir. Opening {list}; the PC may slow down."), format!("Comme vous voudrez, monsieur. J'ouvre {list} ; le PC risque de ralentir.")) }
            else if apps.len() > 1 { ts(lang, format!("Opening {list}, one by one."), format!("J'ouvre {list}, l'un après l'autre.")) }
            else { ts(lang, format!("Opening {list}."), format!("J'ouvre {list}.")) };
        if !unknown.is_empty() {
            let u = and(&unknown, lang);
            said += &ts(lang, format!(" I don't find {u} on this PC."), format!(" Je ne trouve pas {u} sur ce PC."));
        }
        let Some(me) = self.me.upgrade() else { return (said, "opening") };
        self.opening.busy.store(true, Ordering::SeqCst);
        self.opening.cancel.store(false, Ordering::SeqCst);
        let turn = from_phone_now().then(|| self.phone.this_turn());
        let spawned = std::thread::Builder::new().name("opening".into()).spawn(move || {
            struct Free(Arc<Ultron>);
            impl Drop for Free { fn drop(&mut self) { self.0.opening.busy.store(false, Ordering::SeqCst) } }
            let tell = |msg: &str| {
                me.store.add_message("ultron", msg, "system", Some("opening"), lang);
                if let Some(turn) = turn { me.phone.wait_for_reply(turn); me.phone.notify(msg) } else { me.push_event(json!({"type": "pc", "text": msg, "lang": lang})) }
            };
            let done = {
                let _free = Free(me.clone());
                me.open_each(&apps, anyway, lang, &tell)
            };
            // "open Spotify and Blender and create me a dragon"
            let after = if apps.last().is_some_and(|a| a.name.eq_ignore_ascii_case("blender")) && !after.is_empty() { format!("{} Blender {} {after}", t(lang, "open", "ouvre"), t(lang, "and", "et")) } else { after };
            // "open it anyway": then what came after it too
            if let Some(l) = me.opening.left.lock().as_mut() { l.2 = after.clone() }
            if done && !after.is_empty() && !me.barred() {
                FROM_PHONE.with(|f| f.set(turn.is_some()));
                let r = me.send_message(&after, "system");
                FROM_PHONE.with(|f| f.set(false));
                if let Some(s) = r["reply"].as_str() {
                    if turn.is_some() { me.phone.notify(s) } else { me.push_event(json!({"type": "pc", "text": s, "lang": lang})) }
                }
            }
            me.brain_back();
        });
        if spawned.is_err() { self.opening.busy.store(false, Ordering::SeqCst) }
        (said, "opening")
    }

    /// true: nothing went wrong.
    fn open_each(&self, apps: &[App], anyway: bool, lang: &'static str, tell: &dyn Fn(&str)) -> bool {
        let o = &self.opening;
        let m = o.machine.lock().clone();
        let stopped = || o.cancel.load(Ordering::SeqCst) || self.barred();
        let (mut open, mut left, mut failed, mut full): (Vec<String>, Vec<App>, Vec<String>, bool) = (vec![], vec![], vec![], false);
        m.wait(1500); // "Opening Spotify, Steam and Discord" is said first
        for (i, a) in apps.iter().enumerate() {
            if stopped() { return false }
            *o.now.lock() = a.name.clone();
            let was = a.running(&m.programs());
            let (total, mut free) = m.memory();
            let need = if was { 0.0 } else { o.needs(a) };
            if !anyway && !was {
                // his own brain is what he can give up first, when another AI answers meanwhile
                if free - need < reserve(total) && self.brain.next_cloud().is_some() && self.brain.rest() {
                    self.store.log("system", "My local brain sleeps to make room");
                    m.wait(1500);
                    free = m.memory().1;
                }
                if full || free - need < reserve(total) {
                    left.push(a.clone());
                    continue;
                }
            }
            if a.name.eq_ignore_ascii_case("blender") {
                // connected to him, so that he can work in it
                self.blender_where();
                if self.blender().start().is_err() { failed.push(a.name.clone()); continue }
            } else {
                self.open(&a.target);
            }
            self.store.log("app", &format!("Opened {}", a.name));
            let more = i + 1 < apps.len();
            match self.settle(a, &*m, was || a.page, &stopped) {
                Settled::NotThere => { failed.push(a.name.clone()); continue }
                Settled::Full if !anyway => full = true,
                Settled::Slowly if more => tell(&ts(lang, format!("{} is still loading, sir, but there is room. I go on.", a.name), format!("{} charge encore, monsieur, mais il y a de la place. Je continue.", a.name))),
                Settled::Yes if more && !stopped() => tell(&ts(lang, format!("{} is ready. Next, {}.", a.name, apps[i + 1].name), format!("{} est prêt. Ensuite, {}.", a.name, apps[i + 1].name))),
                _ => {}
            }
            if !was { o.learn(a, free - m.memory().1) }
            open.push(a.name.clone());
        }
        if stopped() { return false }
        let mut said = vec![];
        if !open.is_empty() {
            let (l, many) = (and(&open, lang), open.len() > 1);
            said.push(if left.is_empty() && failed.is_empty() && many { ts(lang, format!("Everything is open, sir: {l}."), format!("Tout est ouvert, monsieur : {l}.")) }
                else { ts(lang, format!("{l} {} open, sir.", if many { "are" } else { "is" }), format!("{l} {}, monsieur.", if many { "sont ouverts" } else { "est ouvert" })) });
        }
        if !failed.is_empty() {
            let l = and(&failed, lang);
            said.push(ts(lang, format!("{l} didn't start."), format!("{l} n'a pas démarré.")));
        }
        let ok = left.is_empty() && failed.is_empty();
        if !left.is_empty() {
            let (total, free) = m.memory();
            let l = and(&left.iter().map(|a| a.name.clone()).collect::<Vec<_>>(), lang);
            let need: f64 = left.iter().map(|a| o.needs(a)).sum();
            said.push(ts(lang, format!("{l} would be too much for your PC, sir: it needs about {}, and only {} of your {:.0} gigabytes are free. It could freeze Windows, so I left it closed.", size(need, lang), size(free, lang), (total / 1024.0).ceil()),
                format!("{l}, ce serait trop pour votre PC, monsieur : il faut environ {}, et il ne reste que {} sur vos {:.0} gigaoctets. Windows pourrait se bloquer, je ne l'ai donc pas ouvert.", size(need, lang), size(free, lang), (total / 1024.0).ceil())));
            if let Some((name, mb)) = self.heaviest(&m.programs()) {
                said.push(ts(lang, format!("{name} takes {}: you can tell me to close it.", size(mb, lang)), format!("{name} prend {} : vous pouvez me dire de le fermer.", size(mb, lang))));
            }
            said.push(t(lang, "Shall I open it anyway?", "Je l'ouvre quand même ?").into());
            *o.left.lock() = Some((now(), left, String::new()));
        }
        tell(&said.join(" "));
        ok
    }

    /// Waits until the app has started and the PC is calm again.
    fn settle(&self, a: &App, m: &dyn Machine, quick: bool, stopped: &dyn Fn() -> bool) -> Settled {
        let (mut calm, mut last) = (0, m.memory().1);
        m.cpu();
        let (least, most) = if quick { (2, 10) } else { (4, 75) };
        for s in 1..=most {
            m.wait(1000);
            if stopped() { return Settled::Slowly }
            let (total, free) = m.memory();
            if free < reserve(total) / 2.0 { return Settled::Full }
            let there = a.runs.is_empty() || a.running(&m.programs());
            if !there && s >= 30 { return Settled::NotThere }
            calm = if there && m.cpu() < 60.0 && (free - last).abs() < 60.0 { calm + 1 } else { 0 };
            last = free;
            if s >= least && calm >= 3.min(least) { return Settled::Yes }
        }
        if quick { Settled::Yes } else { Settled::Slowly }
    }

    /// The app that takes the most memory, if it is one he can close.
    fn heaviest(&self, programs: &[(String, f64)]) -> Option<(String, f64)> {
        self.apps.iter().filter(|(_, a)| !a.get("protected").and_then(|p| p.as_bool()).unwrap_or(false)).filter_map(|(k, a)| {
            let names: Vec<String> = match a.get("process")? {
                serde_yaml::Value::String(p) => vec![p.to_lowercase()],
                serde_yaml::Value::Sequence(v) => v.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect(),
                _ => return None,
            };
            let mb = programs.iter().filter(|p| names.contains(&p.0)).map(|p| p.1).sum::<f64>();
            Some((a.get("name").and_then(|n| n.as_str()).map_or_else(|| title_case(k), str::to_string), mb))
        }).filter(|a| a.1 > 400.0).max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The brain that made room comes back once there is room for it again.
    fn brain_back(&self) {
        if self.brain.status() != "loading" { return }
        let needs = std::fs::metadata(self.brain.path()).map_or(2500.0, |f| f.len() as f64 / 1048576.0) + 600.0;
        let m = self.opening.machine.lock().clone();
        for _ in 0..2880 {
            let (total, free) = m.memory();
            if self.brain.status() != "loading" { return }
            // (without another AI he would be silent)
            if free - needs > reserve(total) || self.brain.next_cloud().is_none() { return self.brain.wake() }
            m.wait(15_000);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_the_list() {
        let l = |s: &str| list(greeted(s).0).map(|(n, a)| (n.join("|"), a));
        let some = |n: &str, a: &str| Some((n.to_string(), a.to_string()));
        for s in ["wake up Ultron, daddy's home, open Spotify, Steam, Discord", "Wake up, Ultron. Daddy's home. Open Spotify, Steam, and Discord.", "open Spotify, open Steam and then open Discord please",
                  "Can you launch Spotify, Steam and Discord for me?", "réveille-toi Ultron, papa est rentré, ouvre Spotify, Steam et Discord", "I'm home, open Spotify; Steam & Discord one by one"] {
            assert_eq!(l(s), some("Spotify|Steam|Discord", ""), "{s}");
        }
        assert_eq!(l("open Steam and Discord and play Daft Punk and dim the lights"), some("Steam|Discord", "play Daft Punk and dim the lights"));
        assert_eq!((l("what is Steam"), l("daddy's home")), (None, None));
        assert_eq!(greeted("wake up Ultron, what's the weather"), ("what's the weather", true));
        assert_eq!(greeted("wake up ultron"), ("", true));
        for s in ["hello", "good morning", "hey there", "homework: open the book", "wake me up at 7"] { assert_eq!(greeted(s), (s, false)) }
    }
    #[test]
    fn what_apps_take() {
        assert_eq!((known("Visual Studio Code").unwrap().1, known("Visual Studio 2022").unwrap().1, known("Google Chrome").unwrap().1), ("code", "devenv", "chrome"));
        assert!(known("Barcode").is_none());
        assert_eq!((size(620.0, "en"), size(2150.0, "fr")), ("600 megabytes".into(), "2,1 gigaoctets".into()));
        assert_eq!((reserve(8192.0).round(), reserve(4096.0)), (655.0, 500.0));
    }
}
