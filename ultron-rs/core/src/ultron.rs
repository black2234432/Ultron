//! The bridge the dashboard talks to: every `api.method(...)` call in the dashboard (ultron-rs/ui) lands in `Ultron::call`.
//! Port of app/api.py. Parts not rebuilt in Rust yet answer "not connected / off" so the dashboard stays calm.
use crate::brain::Brain;
use crate::cloud::Clouds;
use crate::guard::{Gatekeeper, Wake};
use crate::hands::{self, End, Hands};
use crate::listen::{Listener, SR};
use crate::net::{Http, RealHttp};
use crate::pc::Pc;
use crate::spotify::Spotify;
use crate::specs::{self, Plan, Specs};
use crate::setup::{self, Progress};
use crate::skin::{self, Skin};
use crate::gcal::GoogleCalendar;
use crate::telegram::Telegram;
use std::cell::Cell;
use std::collections::HashSet;
use crate::web::{self, Searcher, WebSearch};
use crate::voice::Voice;
use crate::briefing;
use crate::i18n::{detect_lang, t, ts};
use crate::prefs::Prefs;
use crate::router::{self, Context, Volume};
use crate::settings::Settings;
use crate::storage::{now, Storage};
use crate::weather::{City, Weather};
use crate::autostart;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{Duration as Days, Local, NaiveDateTime, TimeZone};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

/// What the dashboard may still call while Ultron is locked.
const LOCKED_OK: &[&str] = &[
    "get_state", "ui_timing", "greeting", "send_message", "lock", "unlock", "set_pin", "has_pin", "expand", "collapse", "quit",
    "say", "stop_speaking", "voice_level", "start_listening", "stop_listening", "cancel_listening", "listen_status",
    "media_button", "volume_set", "volume_mute", "face_check", "face_frame", "face_cancel",
];

pub use crate::router::{is_briefing, strip_wake};

#[path = "faceguard.rs"]
mod faceguard;
#[path = "modeler.rs"]
mod modeler;
#[path = "coding.rs"]
pub mod coding;
#[path = "around.rs"]
pub mod around;
#[path = "games.rs"]
pub mod games;
#[path = "gemma.rs"]
pub mod gemma;
#[path = "carver.rs"]
mod carver;
#[path = "librarian.rs"]
mod librarian;
#[path = "easel.rs"]
mod easel;
#[path = "teacher.rs"]
mod teacher;
#[path = "showing.rs"]
mod showing;
#[path = "live.rs"]
mod live;
#[path = "opening.rs"]
pub mod opening;
#[path = "tooling.rs"]
mod tooling;
#[path = "home.rs"]
mod home;
#[path = "coaching.rs"]
mod coaching;
pub use coaching::FROM_COACH;
pub use teacher::{Seen, Teacher, FROM_FILES};
pub use tooling::{FROM_TOOLS, WITH_TOOLS};

#[derive(Clone)]
struct Timer {
    label: String,
    total: f64,
    end: f64,
    lang: String,
    /// set from the phone: its end is sent to the phone too
    phone: bool,
}

thread_local! {
    /// where the message being handled comes from: HERE, PHONE or WATCH
    static ASKED_FROM: Cell<u8> = const { Cell::new(HERE) };
}
const HERE: u8 = 0;
const PHONE: u8 = 1;
const WATCH: u8 = 2;

fn as_asked_from<T>(place: u8, f: impl FnOnce() -> T) -> T {
    struct Back(u8);
    impl Drop for Back { fn drop(&mut self) { ASKED_FROM.with(|a| a.set(self.0)) } }
    let _back = Back(ASKED_FROM.with(|a| a.replace(place)));
    f()
}
/// Asked from away: the phone or a watch.
fn from_phone_now() -> bool {
    ASKED_FROM.with(Cell::get) != HERE
}
fn from_watch_now() -> bool {
    ASKED_FROM.with(Cell::get) == WATCH
}

/// Who waits for the result of a longer job.
enum Asker {
    Here,
    /// the message it answers
    Phone(u64),
    /// its page shows what comes in the chat as long as this is held
    Watch(#[allow(dead_code)] home::watch::Count),
}
impl Asker {
    fn place(&self) -> u8 {
        match self { Asker::Here => HERE, Asker::Phone(_) => PHONE, Asker::Watch(_) => WATCH }
    }
}

#[derive(Default)]
struct Live {
    mode: String,
    locked: bool,
    lock_reason: Option<String>,
    pin_fail: i64,
    pin_block_until: f64,
    timers: BTreeMap<i64, Timer>,
    next_timer: i64,
    events: Vec<Value>,
    /// unknown voices in a row (step 5): at max_strikes only the PIN unlocks
    strikes: u32,
    /// times in a row he wasn't sure it was the owner: the third counts as an unknown voice
    unsure: u32,
    /// "Ultron" heard on its own, waiting for the command: (when, audio)
    pending_wake: Option<(f64, Arc<Vec<f32>>)>,
    /// the last push-to-talk result, checked against your voice once
    vetted: Option<Value>,
    last_spoke: f64,
}

pub struct Ultron {
    root: PathBuf,
    exe: PathBuf,
    settings: Settings,
    store: Storage,
    prefs: Prefs,
    weather: Arc<Weather>,
    live: Mutex<Live>,
    due: Mutex<()>,
    sys: Mutex<Option<sysinfo::System>>,
    /// what the spec detector found and picked (see specs.rs)
    specs: Value,
    plan: Plan,
    /// R6: what ultron.exe is downloading by itself
    setup: Arc<Progress>,
    setup_busy: AtomicBool,
    /// the optional brain's download (gemma.rs)
    gemma: gemma::Gemma,
    /// the coding brain (coding.rs)
    coding: coding::Coding,
    /// when Ultron started, and when the dashboard first asked for its state (ms after the start)
    born: std::time::Instant,
    ui_ready: std::sync::OnceLock<f64>,
    /// when the dashboard last asked for its data (ms after the start)
    ui_seen: std::sync::atomic::AtomicU64,
    /// When Ultron started (ms since 1970), and what the dashboard said about its own start: see `ui_timing`.
    born_epoch: f64,
    ui_timing: std::sync::OnceLock<(f64, f64, f64)>,
    brain: Arc<Brain>,
    voice: Arc<Voice>,
    /// the ears: speech to text (listen:), the wake word and voice ID (wake:, voice_id:)
    listener: Arc<Listener>,
    gate: Arc<Gatekeeper>,
    wake_busy: AtomicBool,
    /// How the app tells the dashboard something right away (window.ultron.<name>(payload)).
    notify: Mutex<Option<Box<dyn Fn(&str, &Value) + Send + Sync>>>,
    /// config/apps.yaml: what "open …" and "close …" know
    apps: Vec<(String, serde_yaml::Value)>,
    /// How the app opens a file, folder or web page (set by the desktop app; tests record the calls).
    opener: RwLock<Box<dyn Fn(&str) + Send + Sync>>,
    /// itself, for work that carries on in the background (web searches)
    me: Weak<Ultron>,
    /// volume, media keys, lock, screenshots, closing apps (step 6)
    pc: RwLock<Pc>,
    vol_cache: Mutex<(f64, Value)>,
    /// hides the window for a screenshot (true) and brings it back (false); set by the desktop app
    hider: Mutex<Option<Box<dyn Fn(bool) + Send + Sync>>>,
    /// web search read aloud (step 7)
    web: RwLock<WebSearch>,
    /// the internet for Spotify, Telegram and Google Calendar (a fake in tests)
    /// Spotify Premium through its Web API (step 6)
    spotify: Arc<Spotify>,
    spotify_logged: AtomicBool,
    /// your phone through your own Telegram bot (step 8)
    phone: Arc<Telegram>,
    phone_logged: AtomicBool,
    /// what also goes to the phone: reminders, calendar, timers (settings telegram.notify)
    notify_phone: Vec<String>,
    /// Google Calendar (step 8)
    cal: Arc<GoogleCalendar>,
    cal_logged: AtomicBool,
    alerted: Mutex<HashSet<String>>,
    /// watching what the owner does (show.rs), and if he goes on with it at once
    show: Arc<crate::show::Show>,
    show_after: AtomicBool,
    /// the owner's MCP tools, and the answer that waits for a yes to use one (tooling.rs)
    mcp: Arc<crate::mcp::Mcp>,
    tool_talk: Mutex<Option<tooling::Talk>>,
    /// using the PC for you (hands.rs), and the task waiting for your first "yes"
    hands: Arc<Hands>,
    opening: opening::Opening,
    first_yes: Mutex<Option<(f64, hands::Job, bool)>>,
    /// the dashboard's own look (skin.rs)
    skin: Skin,
    designing: AtomicBool,
    /// "I'm drawing it, sir" is in the chat (the result comes after it, even from a very quick AI)
    design_said: AtomicBool,
    /// questions being answered right now, whose reply isn't in the chat yet
    saying: AtomicUsize,
    modeler: modeler::Modeler,
    /// 3D models from words and photos (carver.rs, sculptor.rs)
    carver: carver::Carver,
    /// 3D models made by artists (librarian.rs, library.rs)
    shelf: librarian::Shelf,
    /// pictures and videos (easel.rs, picture.rs)
    easel: easel::Easel,
    /// training mode, what he studied and the owner's habits (teacher.rs, learn.rs)
    teacher: Teacher,
    /// linked PCs and home devices (home.rs)
    home: home::Home,
    coaching: coaching::Coaching,
    /// Face ID (faceguard.rs, faceid.rs)
    face: faceguard::FaceGuard,
    games: games::Games,
    pub(super) around: around::Around,
    /// when `calm_tick` last looked
    calmed: Mutex<f64>,
}

fn arg_str(args: &[Value], i: usize) -> String {
    match args.get(i) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}
fn arg_f64(args: &[Value], i: usize) -> f64 {
    args.get(i).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0.0)
}

fn ok() -> Value {
    json!({"ok": true})
}
fn err(e: &str) -> Value {
    json!({"ok": false, "error": e})
}

/// A component pasted for the dashboard would fill the whole memory of the brain on this PC.
fn shorten(history: &mut [Value]) {
    for h in history {
        if let Some(s) = h["text"].as_str().filter(|s| s.len() > 1500) {
            h["text"] = json!(s.chars().take(500).collect::<String>() + "…");
        }
    }
}

impl Ultron {
    pub fn new(root: &Path, exe: &Path) -> anyhow::Result<Arc<Self>> {
        Self::with_http(root, exe, Arc::new(RealHttp))
    }

    /// Like `new`, with another way to reach Spotify, Telegram and Google (tests: a fake internet).
    pub fn with_http(root: &Path, exe: &Path, http: Arc<dyn Http>) -> anyhow::Result<Arc<Self>> {
        let settings = Settings::load(root)?;
        let specs = Specs::detect();
        let auto = settings.bool("brain.auto", true);
        let defaults: Map<String, Value> = json!({
            "speak": settings.bool("ui.speak_replies", true), "sounds": true, "briefing": true,
            "phone_briefing": false, "brief_time": "07:30", "use_pc": false, "face_again": "5", "camera": "", "faceid": false,
            "home_on": false, "home_sync": true, "home_think": true, "home_lend": "off", "game_close": true, "game_share": true, "calm": true, "adapt": true,
            "local_only": true, "chat_ai": "auto", "effort": 1, "gemma": auto && specs::recommend(&specs).model.key == specs::GEMMA, "coder": true, "library": false, "watch": true, "study_on": false, "study_time": "02:00", "study_minutes": 60, "study_web": true, "lock_on_start": settings.bool("security.lock_on_start", false),
        }).as_object().unwrap().clone();
        let prefs = Prefs::new(root.join("data").join("prefs.json"), defaults);
        let store = Storage::open(&root.join("data").join("ultron.db"))?;
        let coaching = coaching::Coaching::new(root)?;
        let cities = settings.get("weather.cities").as_sequence().map(|s| s.iter().filter_map(|c| Some(City {
            name: c.get("name")?.as_str()?.to_string(),
            lat: c.get("lat")?.as_f64()?,
            lon: c.get("lon")?.as_f64()?,
        })).collect()).unwrap_or_default();
        let weather = Weather::new(cities, settings.i64("weather.refresh_minutes", 15) as u64);
        let has_pin = store.get_setting("pin_hash").is_some();
        let face = prefs.get_bool("faceid") && has_pin;
        let locked = face || prefs.get_bool("lock_on_start") && has_pin;
        let configured = settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
        let mut threads = settings.get("brain.threads").as_u64().map(|n| n as usize);
        let mut context = settings.i64("brain.context", 2048) as u32;
        // brain.auto (default on): the spec detector picks the brain and its settings for this PC
        let gemma = gemma::at_start(root, &prefs);
        let plan = specs::choose(&specs, prefs.get_bool("gemma"));
        let mut model = configured.clone();
        let mut note = None;
        if auto {
            (model, note) = specs::pick_model(&root.join("models"), &configured, &plan);
            threads = Some(plan.threads);
            context = plan.context;
        }
        // Gemma, if it is wanted and there (gemma.rs), also on a PC that could have a bigger one
        if gemma {
            (model, note) = (gemma::FILE.into(), None);
        }
        let brain = Brain::new(root.join("models").join(&model), threads, context);
        // the deep voice: models\voices\*.onnx, settings under voice: in settings.yaml
        let voice_cfg = serde_json::to_value(settings.get("voice")).unwrap_or(Value::Null);
        let voice = Voice::new(&root.join("models").join("voices"), &voice_cfg);
        let cfg = |k: &str| serde_json::to_value(settings.get(k)).unwrap_or(Value::Null);
        let listener = Listener::new(&root.join("models").join("whisper"), &cfg("listen"));
        let gate = Gatekeeper::new(root, &cfg("wake"), &cfg("voice_id"));
        let apps = load_apps(root);
        let live = Live { mode: "bar".into(), locked, lock_reason: locked.then(|| if face { "face" } else { "start" }.into()), next_timer: 1, ..Default::default() };
        let web = WebSearch::new(&cfg("search"), None);
        let spotify = Spotify::new(&root.join("secrets"), &cfg("spotify"), http.clone());
        let tg = cfg("telegram");
        let phone = Telegram::new(&root.join("secrets"), &tg, http.clone());
        let notify_phone: Vec<String> = match tg.get("notify") {
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            Some(Value::Null) => vec![],
            _ => vec!["reminders".into(), "calendar".into()],
        };
        let cal = GoogleCalendar::new(&root.join("secrets"), &cfg("calendar"), http.clone());
        // ChatGPT first, then Claude when ChatGPT's credit is used up, then the brain on this PC (ai: in settings.yaml)
        let clouds = Clouds::new(root, &cfg("ai"), http.clone());
        brain.set_clouds(clouds.clone());
        brain.set_local_only(prefs.get_bool("local_only"));
        brain.set_pick(&prefs.get_str("chat_ai").unwrap_or_default());
        brain.set_effort(prefs.get("effort").as_u64().map_or(crate::brain::USUAL, |n| n as usize));
        let teacher = Teacher::new(root)?;
        let carver = carver::Carver::new(root)?;
        Ok(Arc::new_cyclic(|me: &Weak<Ultron>| {
            let w = me.clone();
            brain.set_ahead(Box::new(move || {
                let Some(u) = w.upgrade() else { return Default::default() };
                let mut history = u.store.dialogue(1);
                shorten(&mut history);
                (u.store.memories(30), history)
            }));
            let w0 = me.clone();
            clouds.on_notice(Box::new(move |_, sentence| if let Some(u) = w0.upgrade() {
                let next = u.brain.next_source();
                let who = u.ai_label(&next);
                let who = who.get(..1).map(|f| f.to_uppercase() + &who[1..]).unwrap_or(who);
                let then = format!("{sentence} {who} answers from now on.");
                u.store.add_message("ultron", &then, "system", None, "en");
                u.store.log("ai", &then);
            }));
            let (w1, w2) = (me.clone(), me.clone());
            spotify.set_hooks(Box::new(move |url| if let Some(u) = w1.upgrade() { u.open(url) }),
                              Box::new(move || if let Some(u) = w2.upgrade() { u.open("spotify:") }));
            let (w3, w4, w5) = (me.clone(), me.clone(), me.clone());
            phone.set_handlers(Box::new(move |text| w3.upgrade().and_then(|u| u.from_phone(text))),
                               Box::new(move |name| if let Some(u) = w4.upgrade() { u.store.log("security", &format!("Telegram: {name} ignored (not you)")) }));
            cal.set_open_url(Box::new(move |url| if let Some(u) = w5.upgrade() { u.open(url) }));
            Self {
            root: root.to_path_buf(), exe: exe.to_path_buf(), settings, store, prefs, weather,
            specs: json!({"pc": specs.to_json(), "best": plan.to_json(), "using": model, "note": note}),
            plan, setup: Arc::new(Progress::default()), setup_busy: AtomicBool::new(false), gemma: Default::default(), coding: Default::default(),
            born: std::time::Instant::now(), ui_ready: std::sync::OnceLock::new(), ui_seen: std::sync::atomic::AtomicU64::new(0),
            born_epoch: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0),
            ui_timing: std::sync::OnceLock::new(),
            live: Mutex::new(live), due: Mutex::new(()), sys: Mutex::new(sysinfo::System::new().ok()),
            brain, voice, listener, gate, wake_busy: AtomicBool::new(false), notify: Mutex::new(None), apps, opener: RwLock::new(Box::new(open_with_os)),
            me: me.clone(), pc: RwLock::new(Pc::system()), vol_cache: Mutex::new((0.0, json!({"level": null, "muted": null}))),
            hider: Mutex::new(None), web: RwLock::new(web),
            spotify, spotify_logged: AtomicBool::new(false),
            phone, phone_logged: AtomicBool::new(false), notify_phone,
            cal, cal_logged: AtomicBool::new(false), alerted: Mutex::new(HashSet::new()),
            show: Arc::new(crate::show::Show::new(root)), show_after: AtomicBool::new(false), mcp: Arc::new(crate::mcp::Mcp::new(root)), tool_talk: Mutex::new(None), opening: opening::Opening::new(root), hands: Arc::new(Hands::new()), first_yes: Mutex::new(None), skin: Skin::new(root), designing: AtomicBool::new(false), design_said: AtomicBool::new(true), saying: AtomicUsize::new(0), modeler: modeler::Modeler::new(root), carver, shelf: Default::default(), easel: Default::default(), teacher, home: home::Home::new(root), coaching, face: faceguard::FaceGuard::new(root), games: Default::default(), around: Default::default(), calmed: Mutex::new(0.0),
        }}))
    }

    /// Weather refresh and the timers / reminders loop (they fire even when the window is hidden).
    pub fn start_background(self: &Arc<Self>) {
        // the brain, the voice and the ears take the CPU and the disk for seconds: on a 4-core laptop that
        // made the dashboard wait, so they start once it has loaded (or after 5 s, whatever happens first)
        let me = self.clone();
        std::thread::Builder::new().name("wake".into()).spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while me.ui_ready.get().is_none() && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            me.brain.load_async();
            me.gemma_start();
            me.coder_start();
            me.voice.start();
            me.start_ears();
        }).ok();
        self.weather.start();
        self.phone.start();
        self.home_changed();
        let me = self.clone();
        std::thread::Builder::new().name("due".into()).spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            me.check_due();
            me.learn_tick();
            me.calm_tick();
            me.read_ahead();
            me.around_tick();
            me.coach_tick();
        }).ok();
        crate::calm::set_on(self.prefs.get_bool("calm"));
        self.back_from_game();
        let me = self.clone();
        std::thread::Builder::new().name("games".into()).spawn(move || me.watch_games()).ok();
        if self.store.messages_after(0, 1).is_empty() {
            let hello = briefing::salute("en", &Local::now()).trim_end_matches('.').to_string();
            self.store.add_message("ultron", &format!("{hello}. Ultron is online. Type below or press Ctrl+Space."), "system", None, "en");
        }
        self.switch_autostart();
        self.start_setup();
    }

    /// After an answer, when he has finished speaking: the brain reads the conversation, so that the next question
    /// only needs its own words read.
    fn read_ahead(&self) {
        let quiet = !self.voice.speaking() && self.listener.state() == "idle" && !crate::calm::saving() && !self.playing() && !self.teacher.studying();
        if quiet && now() - *self.teacher.spoke.lock() > 2.0 { self.brain.read_ahead(); }
    }

    /// Every 4 seconds: is the owner working in another program, how warm is the graphics card, is the brain still needed?
    fn calm_tick(&self) {
        {
            let mut last = self.calmed.lock();
            if now() - *last < 3.9 { return }
            *last = now();
        }
        if !self.prefs.get_bool("calm") { return }
        self.look_who_works();
        crate::calm::feel_card();
        // an AI on the internet answers first: the one on this PC is only there for when it can't
        let minutes = if self.brain.next_source() == crate::cloud::LOCAL { 10 } else { 3 };
        if !self.teacher.studying() { self.brain.doze(std::time::Duration::from_secs(minutes * 60)); }
        self.listener.doze(std::time::Duration::from_secs(600));
    }
    fn look_who_works(&self) {
        if !crate::calm::on() { return }
        let front = crate::platform::front_app().map(|f| f.0);
        let yes = front.is_some() && crate::calm::busy_elsewhere(front.as_deref(), crate::platform::idle_seconds());
        crate::calm::set_working(yes);
    }

    // ------------------------------------------------------------------ R6: ultron.exe sets itself up

    /// Downloads what is missing (the brain that fits this PC, the voices, the ears) on its own thread,
    /// then uses it. Off with `setup: {auto: false}` in settings.yaml. Returns false if there is nothing to do.
    pub fn start_setup(self: &Arc<Self>) -> bool {
        if !self.settings.bool("setup.auto", true) {
            return false;
        }
        let todo = setup::missing(&self.root, &self.settings, &self.plan);
        if todo.is_empty() || self.setup_busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let me = self.clone();
        self.setup_started(&todo);
        std::thread::Builder::new().name("setup".into()).spawn(move || {
            let result = setup::run(&todo, &me.setup);
            me.setup_finished(&todo, result);
            me.setup_busy.store(false, Ordering::SeqCst);
        }).ok();
        true
    }

    /// Before the downloads start: say what is coming, and let the brain tell how far its own download is.
    fn setup_started(&self, todo: &[setup::Part]) {
        let mb: u64 = todo.iter().map(|p| p.mb).sum();
        let mut labels: Vec<&str> = vec![];
        for p in todo {
            if !labels.contains(&p.label.as_str()) {
                labels.push(&p.label);
            }
        }
        self.store.add_message("ultron", &format!(
            "I'm downloading what I'm still missing, sir (about {mb} MB): {}. I'll tell you when it's done.", labels.join(", ")),
            "system", Some("setup"), "en");
        if todo.iter().any(|p| p.group == "brain") {
            self.brain.set_download(Some(0));
            let brain = Arc::downgrade(&self.brain);
            self.setup.on_change(Box::new(move |v| if let Some(b) = brain.upgrade() {
                if v["group"] == "brain" && v["stage"] == "downloading" {
                    b.set_download(v["group_percent"].as_u64());
                }
            }));
        }
    }

    /// After the downloads: wake the new brain, and say what happened.
    pub fn setup_finished(&self, todo: &[setup::Part], result: Result<Vec<&'static str>, String>) {
        match result {
            Ok(groups) => {
                if groups.contains(&"brain") {
                    let configured = self.settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
                    let (model, _) = specs::pick_model(&self.root.join("models"), &configured, &self.plan);
                    self.brain.installed(self.root.join("models").join(model));
                    if self.gemma_on() { self.gemma_changed(); }
                }
                let ears = groups.iter().any(|g| *g != "brain");
                let msg = match (groups.contains(&"brain"), ears) {
                    (true, true) => "Everything is downloaded, sir. My brain is waking up; restart me once to use my voice and ears.",
                    (true, false) => "My brain is downloaded, sir. It's waking up now.",
                    _ => "Everything is downloaded, sir. Restart me once to use my voice and ears.",
                };
                self.store.add_message("ultron", msg, "system", Some("setup"), "en");
            }
            Err(e) => {
                self.brain.set_download(None);
                let what = self.setup.get()["label"].as_str().map(str::to_string)
                    .unwrap_or_else(|| todo.first().map(|p| p.label.clone()).unwrap_or_default());
                self.store.log("setup", &format!("download failed: {what}: {e}"));
                self.store.add_message("ultron", &format!(
                    "I couldn't download {what}, sir: {e}. I'll pick up where I stopped next time I start."),
                    "system", Some("setup"), "en");
            }
        }
    }

    /// The Python version's "start with Windows" launcher is switched to ultron.exe (never two Ultrons).
    fn switch_autostart(&self) {
        if cfg!(windows) && autostart::is_old() {
            autostart::enable(&self.exe, &self.root);
        }
        if !cfg!(windows) || !setup::autostart_is_python() {
            return;
        }
        if autostart::enable(&self.exe, &self.root) {
            self.store.log("settings", "start with Windows: switched from the Python version to ultron.exe");
            self.store.add_message("ultron", "Start with Windows now opens this version of me (ultron.exe), sir, not the Python one.",
                                   "system", Some("autostart"), "en");
        }
    }

    /// How long since the dashboard last asked for its data (it does every second while it is on the screen).
    pub fn ui_silent_ms(&self) -> u64 {
        (self.born.elapsed().as_millis() as u64).saturating_sub(self.ui_seen.load(Ordering::SeqCst))
    }

    /// A page in the browser, before the dashboard is there.
    pub fn open_page(&self, url: &str) {
        self.open(url);
    }
    /// How long after the start the dashboard was up and talking to Ultron (ms), once it is.
    pub fn ui_ready_ms(&self) -> Option<f64> {
        self.ui_ready.get().copied()
    }

    /// Where the dashboard's start went, in ms after Ultron started: (the page began loading, the page was read,
    /// the dashboard ran). Before the first: WebView2 starting; then the HTML, CSS and scripts.
    pub fn ui_timing_ms(&self) -> Option<(f64, f64, f64)> {
        self.ui_timing.get().map(|&(origin, dom, boot)| {
            let at = origin - self.born_epoch;
            (at, at + dom, at + boot)
        })
    }

    /// The downloads, for the dashboard.
    pub fn setup_progress(&self) -> Value {
        self.setup.get()
    }

    pub fn set_mode(&self, mode: &str) {
        let before = std::mem::replace(&mut self.live.lock().mode, mode.into());
        if mode == "full" && before != "full" {
            self.brain.rouse_soon();
        }
        if before == "full" && mode != "full" {
            self.face_closed();
        }
    }
    /// "bar", "full", or "face" (the camera, at the top of the screen)
    pub fn mode(&self) -> String {
        self.live.lock().mode.clone()
    }
    pub fn weather(&self) -> &Weather {
        &self.weather
    }
    pub fn store(&self) -> &Storage {
        &self.store
    }
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }
    /// The desktop app hands llama.cpp to the brain through this.
    /// This PC and the brain picked for it.
    pub fn specs(&self) -> &Value {
        &self.specs
    }

    pub fn brain(&self) -> &Arc<Brain> {
        &self.brain
    }

    /// The desktop app hands the Piper voices and the speakers to the voice through this.
    pub fn voice(&self) -> &Arc<Voice> {
        &self.voice
    }

    /// The desktop app hands the microphone and Whisper to the ears through this.
    pub fn listener(&self) -> &Arc<Listener> {
        &self.listener
    }

    /// The desktop app hands the microphone, the keyword spotter and the speaker model through this.
    pub fn gate(&self) -> &Arc<Gatekeeper> {
        &self.gate
    }

    /// Loads Whisper and starts the always-on "Ultron" ear (once the app has handed over the models).
    pub fn start_ears(self: &Arc<Self>) {
        self.listener.load_async();
        let ears = self.listener.clone();
        self.gate.set_heard(Arc::new(move || ears.rouse()));
        let (w1, w2) = (Arc::downgrade(self), Arc::downgrade(self));
        self.gate.start(
            Arc::new(move |w| if let Some(me) = Weak::upgrade(&w1) { me.on_wake(w) }),
            Arc::new(move || Weak::upgrade(&w2).is_none_or(|me| me.wake_paused())),
        );
    }

    /// How to run window.ultron.<name>(payload) in the dashboard (the wake word and intruder alerts).
    pub fn set_notifier(&self, f: Box<dyn Fn(&str, &Value) + Send + Sync>) {
        *self.notify.lock() = Some(f);
    }

    /// How a file, folder, link or app is opened (tests record the calls instead).
    pub fn set_opener(&self, f: Box<dyn Fn(&str) + Send + Sync>) {
        *self.opener.write() = f;
    }

    fn open(&self, target: &str) {
        (self.opener.read())(target);
    }

    /// Spotify (tests set how long to wait for the app to appear).
    pub fn spotify(&self) -> &Arc<Spotify> {
        &self.spotify
    }

    /// Your phone (Telegram).
    pub fn phone(&self) -> &Arc<Telegram> {
        &self.phone
    }

    /// Google Calendar.
    pub fn calendar(&self) -> &Arc<GoogleCalendar> {
        &self.cal
    }

    /// Tests (and other systems) put their own PC control here.
    pub fn set_pc(&self, pc: Pc) {
        *self.pc.write() = pc;
        *self.vol_cache.lock() = (0.0, json!({"level": null, "muted": null}));
    }

    /// Tests put a fake search engine here (no real internet).
    pub fn set_searcher(&self, s: Box<dyn Searcher>) {
        self.web.write().set_searcher(s);
    }

    /// How to hide the window for a screenshot (true) and show it again (false).
    pub fn set_window_hider(&self, f: Box<dyn Fn(bool) + Send + Sync>) {
        *self.hider.lock() = Some(f);
    }

    /// One entry point for the whole dashboard: `api.method(args...)` in the dashboard (ultron-rs/ui).
    pub fn call(&self, method: &str, args: &[Value]) -> Result<Value, String> {
        let s = |i| arg_str(args, i);
        let id = |i| arg_f64(args, i) as i64;
        // locked: only what it takes to unlock (PIN, your voice) and harmless controls; the rest waits for the PIN
        if self.live.lock().locked && !LOCKED_OK.contains(&method) {
            return Ok(err("locked"));
        }
        self.face_used(method);
        if let Some(v) = method.starts_with("face_").then(|| self.face_call(method, args)).flatten() {
            return Ok(v);
        }
        if let Some(v) = method.starts_with("learn_").then(|| self.learn_call(method, args)).flatten() {
            return Ok(v);
        }
        if let Some(v) = method.starts_with("mcp_").then(|| self.tools_call(method, args)).flatten() {
            return Ok(v);
        }
        if let Some(v) = method.starts_with("show_").then(|| self.show_call(method, args)).flatten() {
            return Ok(v);
        }
        if let Some(v) = method.starts_with("coach_").then(|| self.coach_call(method, args)).flatten() {
            return Ok(v);
        }
        if let Some(v) = method.starts_with("home_").then(|| self.home_call(method, args)).flatten() {
            return Ok(v);
        }
        Ok(match method {
            "get_state" => {
                self.ui_ready.get_or_init(|| self.born.elapsed().as_secs_f64() * 1000.0);
                self.ui_seen.store(self.born.elapsed().as_millis() as u64, Ordering::SeqCst);
                self.get_state(id(0))
            }
            "ui_timing" => {
                self.ui_timing.get_or_init(|| (arg_f64(args, 0), arg_f64(args, 1), arg_f64(args, 2)));
                Value::Null
            }
            "greeting" => self.greeting(),
            "send_message" => self.send_message(&s(0), args.get(1).and_then(|v| v.as_str()).unwrap_or("typed")),
            // the stop button of the chat bar
            "stop_answer" => { crate::brain::stop_answer(); Value::Null }
            // lock and PIN
            "lock" => { self.lock(); Value::Null }
            "unlock" => self.unlock(&s(0)),
            "set_pin" => self.set_pin(&s(0)),
            "has_pin" => json!(self.has_pin()),
            // timers, objectives, reminders
            "quick_timer" => { let m = arg_f64(args, 0); self.add_timer(m * 60.0, &format!("{} min timer", m as i64), "en"); Value::Null }
            "cancel_timer" => { self.live.lock().timers.remove(&id(0)); Value::Null }
            "add_objective" => { if !s(0).trim().is_empty() { self.store.add_objective(&s(0)); } Value::Null }
            "toggle_objective" => { self.store.toggle_objective(id(0)); Value::Null }
            "delete_objective" => { self.store.delete_objective(id(0)); Value::Null }
            "delete_reminder" => { self.store.delete_reminder(id(0)); Value::Null }
            // settings (gear button)
            "settings_get" => self.settings_get(),
            "settings_set" => self.settings_set(&s(0), args.get(1).cloned().unwrap_or(Value::Null)),
            "open_data_folder" => { let d = self.root.join("data"); let _ = std::fs::create_dir_all(&d); self.open(&d.to_string_lossy()); Value::Null }
            "open_link" => {
                let u = if s(0) == "bot" {
                    let pair = self.phone.status()["pair"]["link"].as_str().unwrap_or("").to_string();
                    if !pair.is_empty() { pair } else if !self.phone.bot().is_empty() { format!("https://t.me/{}", self.phone.bot()) } else { String::new() }
                } else {
                    link(&s(0)).unwrap_or("").to_string()
                };
                if !u.is_empty() { self.open(&u); }
                Value::Null
            }
            "open_source" => { let u = s(0); if u.starts_with("https://") || u.starts_with("http://") { self.open(&u); } Value::Null }
            // window: handled by the desktop app before it reaches here
            "expand" | "collapse" | "quit" => Value::Null,
            // the deep voice: false = not available, the dashboard then uses the browser's voice
            "say" => { let lang = s(1); self.set_loudness(chrono::Timelike::hour(&Local::now())); json!(self.voice.say(&s(0), if lang.is_empty() { "en" } else { &lang })) }
            "stop_speaking" => { self.voice.stop(); Value::Null }
            "voice_level" => json!({"speaking": self.voice.speaking(), "level": (self.voice.level() as f64 * 1000.0).round() / 1000.0}),
            // the ears (step 4) and voice ID (step 5)
            "start_listening" => self.start_listening(),
            "stop_listening" => { self.listener.stop(); Value::Null }
            "cancel_listening" => { self.listener.cancel(); Value::Null }
            "listen_status" => self.listen_status(),
            "voiceid_begin" => self.voiceid_begin(&s(0)),
            "voiceid_record" => { self.voice.stop(); self.gate.enroll_record(id(0)) }
            "voiceid_status" => self.gate.enroll_status(),
            "voiceid_finish" => self.voiceid_finish(),
            "voiceid_cancel" => { self.gate.enroll_cancel(); Value::Null }
            "voiceid_forget" => self.voiceid_forget(&s(0)),
            // the music strip and the volume slider
            "media_button" => {
                let cmd = s(0);
                if ["toggle", "next", "prev", "like"].contains(&cmd.as_str()) { self.music(&cmd, None) } else { json!({"ok": false}) }
            }
            "volume_set" => self.set_volume(Volume::Level(arg_f64(args, 0) as i64)),
            "volume_mute" => self.set_volume(Volume::Mute(args.first().is_some_and(truthy))),
            // Spotify (step 6): the set-up window
            "spotify_status" => self.spotify.status(),
            "spotify_connect" => if self.live.lock().locked { err("locked") } else { self.spotify.begin_connect(&s(0)) },
            "spotify_connect_status" => {
                let st = self.spotify.connect_status();
                if st["stage"] == "done" && !self.spotify_logged.swap(true, Ordering::SeqCst) {
                    self.store.log("music", "Spotify connected");
                }
                st
            }
            "spotify_cancel" => { self.spotify.cancel_connect(); Value::Null }
            "spotify_disconnect" => {
                self.spotify.disconnect();
                self.spotify_logged.store(false, Ordering::SeqCst);
                self.store.log("music", "Spotify disconnected");
                ok()
            }
            "open_spotify_dashboard" => { self.open("https://developer.spotify.com/dashboard"); Value::Null }
            // your phone (step 8): the set-up window
            "phone_status" => self.phone.status(),
            "phone_connect" => if self.live.lock().locked { err("locked") } else { self.phone.begin_pair(&s(0)) },
            "phone_pair_status" => {
                let st = self.phone.pair_status();
                if st["stage"] == "done" && !self.phone_logged.swap(true, Ordering::SeqCst) {
                    self.store.log("phone", "Phone connected (Telegram)");
                }
                st
            }
            "phone_cancel" => { self.phone.cancel_pair(); Value::Null }
            "phone_disconnect" => {
                self.phone.disconnect();
                self.phone_logged.store(false, Ordering::SeqCst);
                self.store.log("phone", "Phone disconnected");
                ok()
            }
            // ChatGPT, Claude, then the brain on this PC
            "ai_status" => self.ai_status(),
            "ai_set_key" => match self.brain.clouds().map(|c| c.set_key(&s(0), &s(1))) {
                Some(Ok(())) => json!({"ok": true, "ai": self.ai_status()}),
                Some(Err(e)) => err(&e),
                None => err("unknown"),
            },
            "ai_test" => self.ai_test(&s(0)),
            // the dashboard's own look
            "skin_get" => self.skin.get(),
            "skin_undo" => json!({"ok": self.skin.undo()}),
            "skin_reset" => json!({"ok": self.skin.reset()}),
            // using the PC
            "hands_stop" => { self.hands.stop(); Value::Null }
            "phone_test" => json!({"ok": self.phone.send("Ultron here, sir. This is a test. · Ultron, monsieur. Ceci est un test.")}),
            // Google Calendar (step 8): the set-up window
            "calendar_status" => self.cal.status(),
            "calendar_connect" => if self.live.lock().locked { err("locked") } else { self.cal.begin_connect(&s(0), &s(1)) },
            "calendar_connect_status" => {
                let st = self.cal.connect_status();
                if st["stage"] == "done" && !self.cal_logged.swap(true, Ordering::SeqCst) {
                    self.store.log("calendar", "Google Calendar connected");
                }
                st
            }
            "calendar_cancel" => { self.cal.cancel_connect(); Value::Null }
            "calendar_disconnect" => {
                self.cal.disconnect();
                self.cal_logged.store(false, Ordering::SeqCst);
                self.store.log("calendar", "Google Calendar disconnected");
                ok()
            }
            _ => return Err(format!("unknown method: {method}")),
        })
    }

    // ------------------------------------------------------------------ state
    pub fn get_state(&self, after: i64) -> Value {
        self.check_due();
        self.face_idle();
        let t_now = now();
        let (locked, mode, lock_reason, block, timers, events) = {
            let mut l = self.live.lock();
            let timers: Vec<Value> = {
                let mut v: Vec<(&i64, &Timer)> = l.timers.iter().collect();
                v.sort_by(|a, b| a.1.end.total_cmp(&b.1.end));
                v.into_iter().map(|(id, tm)| json!({"id": id, "label": tm.label, "total": tm.total, "remaining": (tm.end - t_now).max(0.0)})).collect()
            };
            let mut events = std::mem::take(&mut l.events);
            if l.locked {
                // closed: that something is due, not what (it is in the chat, for the owner)
                for e in events.iter_mut().filter(|e| e["type"] != "timer_done") {
                    let lang = if e["lang"] == "fr" { "fr" } else { "en" };
                    e["text"] = json!(t(lang, "I have a reminder for you, sir.", "J'ai un rappel pour vous, monsieur."));
                }
            }
            (l.locked, l.mode.clone(), l.lock_reason.clone(), l.pin_block_until, timers, events)
        };
        let system = {
            let mut guard = self.sys.lock();
            match guard.as_mut() {
                Some(sys) => {
                    sys.refresh_cpu_usage();
                    sys.refresh_memory();
                    let gb = |b: u64| (b as f64 / 1024f64.powi(3) * 10.0).round() / 10.0;
                    json!({"calm": crate::calm::working() || self.playing(), "game": self.playing(), "around": self.around_view(), "cpu": sys.global_cpu_usage(), "ram_used": gb(sys.used_memory()), "ram_total": gb(sys.total_memory())})
                }
                None => json!({}),
            }
        };
        json!({
            "now": t_now, "mode": mode, "locked": locked,
            "lock_reason": if locked { json!(lock_reason) } else { Value::Null },
            "strikes": self.live.lock().strikes, "max_strikes": self.gate.max_strikes(), "voice_unlock": self.voice_can_unlock(),
            "guard": self.gate.snapshot(), "face": self.face_state(),
            "has_pin": self.has_pin(),
            "pin_blocked_for": (block - t_now).max(0.0).round(),
            "timers": timers,
            "objectives": if locked { json!([]) } else { json!(self.store.objectives_today()) },
            "reminders": if locked { json!([]) } else { json!(self.store.upcoming_reminders(8)) },
            "messages": if locked { json!([]) } else { json!(self.store.messages_after(after, 60)) },
            "events": events,
            "weather": self.weather.snapshot(),
            "searches": if locked { json!([]) } else { json!(self.store.recent_searches(4)) },
            "activity": if locked { json!([]) } else {
                json!(self.store.recent_activity(&["app", "system", "phone", "security", "music", "pc", "calendar"], 5)) },
            "calendar": {"connected": self.cal.connected(), "problem": self.cal.problem(),
                         "events": if locked { json!([]) } else { json!(self.cal.cached()) }},
            "phone": {"connected": self.phone.connected(), "problem": self.phone.status()["problem"]},
            "music": if locked { json!({}) } else {
                let mut m = self.spotify.cached_now(5.0);
                m["connected"] = json!(self.spotify.connected());
                m
            },
            "volume": self.volume_snapshot(),
            "brain": {"status": self.brain.status(), "model": self.brain.model_name(), "note": self.specs["note"],
                      "source": self.brain.last_source(), "next": self.brain.next_source(), "pick": self.brain.pick(), "effort": self.brain.effort(), "local_only": self.brain.local_set(), "gemma": self.gemma_state(), "coder": self.coder_state()},
            "setup": self.setup.get(),
            "voice": self.voice.snapshot(),
            "listen": self.listener.snapshot(),
            "memory_count": self.store.memory_count(),
            "system": system,
            "speak": self.prefs.get_bool("speak"),
            "sounds": self.prefs.get_bool("sounds"),
            "training": if locked { json!({"on": false}) } else { self.learn_state() },
            "home": if locked { json!({"on": false}) } else { self.home_state() },
            "skin": self.skin.rev(),
            "designing": self.designing.load(Ordering::SeqCst),
            "working": if locked { Value::Null } else { self.working() },
            "show": if locked { json!({"on": false}) } else { self.show.state() },
            "hands": {"on": self.hands.running(), "asking": self.hands.asking(), "step": if locked { String::new() } else { self.hands.step() }},
        })
    }

    /// The name said to the owner for an AI: "ChatGPT", "Claude", "the brain on this PC".
    pub fn ai_label(&self, id: &str) -> String {
        self.brain.clouds().map(|c| c.label(id)).unwrap_or_else(|| "the brain on this PC".into())
    }

    /// Each AI in the order they're asked, with what state it is in; and who answered last.
    pub fn ai_status(&self) -> Value {
        let mut list = self.brain.clouds().map(|c| c.status()).unwrap_or_else(|| json!([{"id": "local", "label": "This PC"}]));
        if let Some(a) = list.as_array_mut() {
            for v in a.iter_mut().filter(|v| v["id"] == "local") {
                v["state"] = json!(match self.brain.status() { "ready" | "asleep" => "ready", "not_installed" => "not_installed",
                                                              "error" => "error", _ => "loading" });
                v["model"] = json!(self.brain.model_name());
            }
        }
        json!({"order": list, "source": self.brain.last_source(), "next": self.brain.next_source(), "pick": self.brain.pick(), "effort": self.brain.effort(), "local_only": self.brain.local_set()})
    }

    /// One short question to one AI, now, even if it was skipped for a while: does its key work, is there credit?
    fn ai_test(&self, id: &str) -> Value {
        let Some(c) = self.brain.clouds() else { return err("unknown") };
        let messages = [crate::brain::Msg { role: "user", content: "Reply with the single word: ready".into() }];
        match c.test(id, &messages) {
            Ok(text) => json!({"ok": true, "text": text, "ai": self.ai_status()}),
            Err((why, detail)) => json!({"ok": false, "error": why, "detail": detail, "ai": self.ai_status()}),
        }
    }

    /// The speakers' level for the dashboard, read at most every 2 seconds.
    fn volume_snapshot(&self) -> Value {
        let mut c = self.vol_cache.lock();
        if now() - c.0 > 2.0 {
            *c = (now(), self.pc.read().volume());
        }
        c.1.clone()
    }

    // ------------------------------------------------------------------ web search (step 7)
    /// Runs on its own thread: search, let the brain read the snippets, then say the answer.
    fn run_search(&self, sid: i64, query: &str, lang: &str, asker: Asker) {
        let t0 = now();
        let mut sources: Vec<Value> = Vec::new();
        let found = self.web.read().search(query, lang);
        let (status, answer) = match found {
            Ok(found) => {
                let results = found["results"].as_array().cloned().unwrap_or_default();
                sources = results.iter().map(|r| json!({"title": r["title"], "url": r["url"], "source": r["source"], "date": r["date"]})).collect();
                self.store.update_search(sid, "reading", None, Some(&json!(sources)));
                let answer = self.brain.summarize(query, &WebSearch::context(&results, 1800), lang);
                ("done", match answer {
                    Some(a) => web::tidy_answer(&a),
                    None => web::fallback_answer(query, &results, lang),
                })
            }
            Err(e) => ("error", match e.code.as_str() {
                "no_results" => ts(lang, format!("I found nothing about {query}, sir."), format!("Je n'ai rien trouvé sur « {query} », monsieur.")),
                "missing" => ts(lang, format!("Web search isn't installed yet, sir. Please run {} --setup.", crate::platform::COMMAND),
                               format!("La recherche web n'est pas encore installée, monsieur. Lancez {} --setup.", crate::platform::COMMAND)),
                _ => t(lang, "I can't reach the internet right now, sir.", "Je n'arrive pas à joindre Internet pour le moment, monsieur.").into(),
            }),
        };
        let action = if status == "done" { format!("web · {} sources", sources.len()) } else { "web search".into() };
        // a very quick search can be done before "One moment, sir" is in the chat: that comes first
        for _ in 0..100 {
            if self.saying.load(Ordering::SeqCst) == 0 { break }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.store.add_message("ultron", &answer, "system", Some(&action), lang);
        self.store.log("search", query);
        self.tell(&asker, &answer, || json!({"type": "search_done", "text": answer, "lang": lang, "id": sid,
                                             "ok": status == "done", "seconds": ((now() - t0) * 10.0).round() / 10.0}));
        self.store.update_search(sid, status, Some(&answer), Some(&json!(sources))); // last: marks it finished
    }

    /// Hide Ultron for a moment so the picture shows what's behind it.
    fn screenshot(&self) -> Option<PathBuf> {
        let hider = self.hider.lock();
        let hider = hider.as_ref().filter(|_| !self.playing()); // (behind the game anyway)
        if let Some(h) = hider {
            h(true);
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
        let out = self.pc.read().screenshot();
        if let Some(h) = hider {
            h(false);
        }
        out
    }

    fn asker(&self) -> Asker {
        match ASKED_FROM.with(Cell::get) {
            HERE => Asker::Here,
            PHONE => Asker::Phone(self.phone.this_turn()),
            _ => Asker::Watch(self.watch_count()),
        }
    }
    /// The result of a longer job, already in the chat: to the phone after "One moment, sir", or aloud on this PC.
    /// What was asked from away leaves the laptop quiet.
    fn tell(&self, asker: &Asker, msg: &str, event: impl FnOnce() -> Value) {
        match asker {
            Asker::Here => self.push_event(event()),
            Asker::Phone(turn) => { self.phone.wait_for_reply(*turn); self.phone.notify(msg) }
            Asker::Watch(_) => {}
        }
    }
    fn push_event(&self, ev: Value) {
        self.live.lock().events.push(ev);
    }

    pub fn add_timer(&self, seconds: f64, label: &str, lang: &str) -> i64 {
        let mut l = self.live.lock();
        let id = l.next_timer;
        l.next_timer += 1;
        l.timers.insert(id, Timer { label: label.into(), total: seconds, end: now() + seconds, lang: lang.into(), phone: from_phone_now() });
        id
    }

    pub fn check_due(&self) {
        let Some(_g) = self.due.try_lock() else { return }; // the other caller is already on it
        let t_now = now();
        let done: Vec<Timer> = {
            let mut l = self.live.lock();
            let ids: Vec<i64> = l.timers.iter().filter(|(_, tm)| tm.end <= t_now).map(|(id, _)| *id).collect();
            ids.into_iter().filter_map(|id| l.timers.remove(&id)).collect()
        };
        for tm in done {
            let label = tm.label.to_lowercase();
            let msg = ts(&tm.lang, format!("Sir, your {label} is done."), format!("Monsieur, votre {label} est terminé."));
            self.store.add_message("ultron", &msg, "system", Some("timer finished"), &tm.lang);
            self.push_event(json!({"type": "timer_done", "text": msg, "lang": tm.lang}));
            if tm.phone || self.notifies("timers") {
                self.phone.notify(&format!("⏱ {msg}"));
            }
        }
        for r in if self.home_settling() { vec![] } else { self.store.pop_due_reminders() } {
            if self.home_rings_elsewhere(&r) {
                continue; // on the PC where it was made
            }
            let lang = r["lang"].as_str().unwrap_or("en").to_string();
            let text = r["text"].as_str().unwrap_or("");
            let msg = ts(&lang, format!("Reminder, sir: {text}."), format!("Rappel, monsieur : {text}."));
            self.store.add_message("ultron", &msg, "system", Some("reminder"), &lang);
            self.push_event(json!({"type": "reminder", "text": msg, "lang": lang}));
            if self.notifies("reminders") {
                self.phone.notify(&format!("⏰ {msg}"));
            }
        }
        self.calendar_alerts(t_now);
        self.phone_briefing(Local::now());
        self.mcp.rest();
    }

    fn notifies(&self, what: &str) -> bool {
        self.notify_phone.iter().any(|n| n == what)
    }

    /// "Sir, the dentist starts in 10 minutes."
    fn calendar_alerts(&self, t_now: f64) {
        let lead = (self.cal.alert_minutes * 60) as f64;
        for e in self.cal.cached() {
            let start = e["start"].as_f64().unwrap_or(0.0);
            let key = format!("{}@{}", e["id"].as_str().unwrap_or(""), start);
            if e["all_day"].as_bool().unwrap_or(false) || !(t_now <= start && start <= t_now + lead) || !self.alerted.lock().insert(key) {
                continue;
            }
            let mins = (((start - t_now) / 60.0).round() as i64).max(1);
            let plural = if mins > 1 { "s" } else { "" };
            let at = Local.timestamp_opt(start as i64, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
            let title = e["title"].as_str().unwrap_or("");
            let lang = self.last_lang();
            let msg = ts(lang, format!("Sir, {title} starts in {mins} minute{plural}, at {at}."),
                         format!("Monsieur, {title} commence dans {mins} minute{plural}, à {at}."));
            self.store.add_message("ultron", &msg, "system", Some("calendar"), lang);
            self.push_event(json!({"type": "calendar", "text": msg, "lang": lang}));
            if self.notifies("calendar") {
                self.phone.notify(&format!("📅 {msg}"));
            }
        }
    }

    /// The morning briefing on your phone, once a day at brief_time (up to 3 hours late if the PC was off).
    fn phone_briefing(&self, at_now: chrono::DateTime<Local>) {
        if !self.prefs.get_bool("phone_briefing") || !self.phone.connected() {
            return;
        }
        let today = at_now.format("%Y-%m-%d").to_string();
        if self.prefs.get_str("last_phone_brief").as_deref() == Some(&today) {
            return;
        }
        let Some(at) = self.brief_at(at_now) else { return };
        if !(at <= at_now && at_now <= at + chrono::Duration::hours(3)) {
            return;
        }
        self.prefs.mark("last_phone_brief", json!(today));
        let lang = self.last_lang();
        self.phone.notify(&format!("☀️ {}", self.briefing(lang, Some(at_now))));
    }

    /// Today's brief_time ("07:30") on the given day.
    fn brief_at(&self, day: chrono::DateTime<Local>) -> Option<chrono::DateTime<Local>> {
        let bt = self.prefs.get_str("brief_time").unwrap_or_else(|| "07:30".into());
        let (h, m) = bt.split_once(':')?;
        let naive = day.date_naive().and_hms_opt(h.trim().parse().ok()?, m.trim().parse().ok()?, 0)?;
        Local.from_local_datetime(&naive).earliest()
    }

    /// A message you wrote to your Telegram bot: handled like a typed command, answered in the chat.
    fn from_phone(&self, text: &str) -> Option<String> {
        let bare = strip_wake(text);
        let lang = detect_lang(if bare.is_empty() { text } else { &bare });
        if self.barred() {
            return Some(t(lang, "Ultron is locked, sir. Unlock it on the laptop with your PIN.",
                          "Ultron est verrouillé, monsieur. Déverrouillez-le sur l'ordinateur avec votre code PIN.").into());
        }
        let res = as_asked_from(PHONE, || self.send_message(text, "phone"));
        let short: String = text.chars().take(48).collect();
        self.store.log("phone", &format!("From your phone: {short}"));
        if res["ok"] == true { res["reply"].as_str().map(str::to_string) } else { None }
    }

    // ------------------------------------------------------------------ chat: the command router, then the brain
    fn last_lang(&self) -> &'static str {
        match self.store.recent_dialogue(1).first() {
            Some(m) if m["role"] == "user" => detect_lang(m["text"].as_str().unwrap_or("")),
            _ => "en",
        }
    }

    pub fn send_message(&self, text: &str, source: &str) -> Value {
        let text = text.trim();
        if self.live.lock().locked && !(from_phone_now() && !self.barred()) {
            return err("locked");
        }
        if text.is_empty() {
            return json!({"ok": false});
        }
        struct Saying<'a>(&'a AtomicUsize);
        impl Drop for Saying<'_> { fn drop(&mut self) { self.0.fetch_sub(1, Ordering::SeqCst); } }
        self.saying.fetch_add(1, Ordering::SeqCst);
        let _saying = Saying(&self.saying);
        let bare = strip_wake(text);
        // "wake up Ultron, daddy's home, ...": what comes after is the order
        let whole = bare.clone();
        let (rest, home) = opening::greeted(&whole);
        let (bare, home) = (rest.to_string(), home.then(|| &whole[..whole.len() - rest.len()]));
        let mut lang = detect_lang(if home.is_some() { &whole } else if bare.is_empty() { text } else { &bare });
        self.store.add_message("user", text, source, None, lang);
        let answering = (!from_phone_now()).then(crate::brain::Answering::start);
        *self.teacher.spoke.lock() = now();
        self.carver.pause.0.store(true, Ordering::SeqCst); // no practice while the owner is here
        let own = self.show_reply(&bare, lang).or_else(|| self.opening_reply(&bare, home, lang)).or_else(|| self.hands_reply(&bare, lang)).or_else(|| if from_watch_now() { None } else { self.tools_answer(&bare) }).or_else(|| self.home_reply(&bare, lang)).or_else(|| self.coach_reply(&bare, lang)).or_else(|| self.live_reply(&bare, lang)).or_else(|| self.library_reply(&bare, lang)).or_else(|| self.picture_reply(&bare, lang)).or_else(|| self.sculpt_reply(&bare, lang)).or_else(|| self.blender_reply(&bare, lang)).or_else(|| self.draw_reply(&bare, lang)).or_else(|| self.skin_reply(&bare, lang)).or_else(|| self.learn_reply(&bare, lang)).or_else(|| self.code_reply(&bare, lang, false));
        let routed = if own.is_some() { None } else { router::route(if home.is_some() { &bare } else { text }, self) };
        let own = if routed.is_none() { own.or_else(|| self.code_reply(&bare, lang, true)).or_else(|| self.sculpt_guess(&bare, lang)) } else { own };
        let (reply, action, silent) = match (own, routed) {
            (Some((reply, action)), _) => (reply, Some(action.to_string()), false),
            (_, Some(r)) => {
                lang = r.lang;
                (r.reply.clone(), r.action(), r.silent)
            }
            _ => {
                let mut history = self.store.dialogue(0);
                let before = history.len().saturating_sub(1);
                shorten(&mut history[..before]);
                let studied = self.teacher.learn.find(&bare, 2);
                // a question about the owner's own files is answered from them
                let tools = if studied.iter().any(|f| f.own) || from_watch_now() { None } else { self.tools_reply(&bare, lang, &history) };
                if let Some((reply, action)) = tools { (reply, Some(action.to_string()).filter(|a| !a.is_empty()), false) } else {
                let reply = self.brain.reply_with(&bare, lang, &history, &self.store.memories(30), &studied).unwrap_or_else(|e| ts(lang,
                    format!("Something went wrong in my brain, sir: {e}"), format!("Un problème est survenu dans mon cerveau, monsieur : {e}")));
                let from = if studied.iter().any(|f| f.own) { Some(FROM_FILES) } else if !studied.is_empty() && self.brain.last_source() == "local" { Some("from my studies") } else { None };
                (reply, from.map(String::from), false)
                }
            }
        };
        if answering.is_some_and(|a| a.cut()) {
            let reply = t(lang, "Stopped, sir.", "Arrêté, monsieur.");
            let id = self.store.add_message("ultron", reply, "typed", Some("stopped"), lang);
            return json!({"ok": true, "id": id, "reply": reply, "lang": lang, "action": "stopped", "silent": true});
        }
        let id = self.store.add_message("ultron", &reply, "typed", action.as_deref(), lang);
        if action.as_deref() == Some("designing") {
            self.design_said.store(true, Ordering::SeqCst);
        }
        self.modeler.follows(action.as_deref());
        self.noticed(&bare, action.as_deref(), lang);
        json!({"ok": true, "id": id, "reply": reply, "lang": lang, "action": action, "silent": silent})
    }

    // ------------------------------------------------------------------ using the PC for you (hands.rs)
    /// Tests put a fake screen here.
    pub fn hands(&self) -> &Arc<Hands> {
        &self.hands
    }

    /// "use my PC to ...", and "yes", "no" or "stop" while it works or waits. (reply, action)
    fn hands_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        // the line to a watch isn't encrypted: from there he can be stopped, nothing more
        if from_watch_now() {
            if self.hands.running() && hands::is_stop(text) {
                self.hands.stop();
                return Some((say("Stopping, sir.", "J'arrête, monsieur."), "pc stopped"));
            }
            return hands::parse(text).map(|_| (Self::not_from_a_watch(lang), "pc"));
        }
        if self.hands.running() {
            if hands::is_stop(text) && !(self.hands.asking() && hands::yes_or_no(text) == Some(false)) {
                self.hands.stop();
                return Some((say("Stopping, sir.", "J'arrête, monsieur."), "pc stopped"));
            }
            if self.hands.asking() {
                if let Some(yes) = hands::yes_or_no(text) {
                    self.hands.answer(yes);
                    return Some((if yes { say("Very well, sir.", "Très bien, monsieur.") } else { say("I won't do it, sir.", "Je ne le ferai pas, monsieur.") }, "answered"));
                }
            }
        }
        let waiting = self.first_yes.lock().take().filter(|w| now() - w.0 < 180.0);
        if let Some((_, task, phone)) = waiting {
            match hands::yes_or_no(text) {
                Some(true) => {
                    self.prefs.mark("use_pc", json!(true));
                    self.store.log("security", "Ultron may use this PC when asked");
                    return Some(self.hands_start(task, lang, phone || from_phone_now()));
                }
                Some(false) => return Some((say("Very well, sir. I won't touch the PC.", "Très bien, monsieur. Je ne toucherai pas au PC."), "answered")),
                None => {} // about something else: the question is dropped
            }
        }
        let task = hands::parse(text)?;
        if task.is_empty() {
            return Some((say("What should I do on your PC, sir? For example: use my PC to write a note in Notepad.",
                             "Que dois-je faire sur votre PC, monsieur ? Par exemple : utilise mon PC pour écrire une note dans le Bloc-notes."), "pc"));
        }
        Some(self.hands_ask(hands::Job { task, ..Default::default() }, lang))
    }

    fn not_from_a_watch(lang: &str) -> String {
        t(lang, "I only use the mouse and the keyboard when you ask me on the PC or from your phone, sir.",
          "Je n'utilise la souris et le clavier que si vous me le demandez sur le PC ou depuis votre téléphone, monsieur.").into()
    }

    /// Starts, or asks first: once for ever before the first time, and always for what is needed.
    pub(crate) fn hands_ask(&self, job: hands::Job, lang: &'static str) -> (String, &'static str) {
        if from_watch_now() { return (Self::not_from_a_watch(lang), "pc") }
        if !self.hands.available() {
            return (t(lang, "I can't use this computer, sir.", "Je ne peux pas utiliser cet ordinateur, monsieur.").into(), "pc");
        }
        if job.again.is_some() {
            // the owner's own steps, without any AI: nothing leaves this PC
            return self.hands_start(job, lang, from_phone_now());
        }
        let Some(ai) = self.brain.next_cloud() else { return (self.needs_cloud(lang), "pc") };
        if !self.prefs.get_bool("use_pc") {
            let ai = self.ai_label(&ai);
            *self.first_yes.lock() = Some((now(), job, from_phone_now()));
            return (ts(lang,
                format!("To do that I will move the mouse and type for you, sir. The names and the text shown in the window in front go to {ai}, never pictures or passwords, \
                         so close what is private first. I ask before I send, buy, delete or install anything, and Esc stops me. Do you allow it? Say yes or no."),
                format!("Pour cela, je vais bouger la souris et écrire à votre place, monsieur. Les noms et le texte de la fenêtre au premier plan sont envoyés à {ai}, jamais d'images \
                         ni de mots de passe ; fermez d'abord ce qui est privé. Je demande avant d'envoyer, d'acheter, de supprimer ou d'installer quoi que ce soit, et Échap m'arrête. \
                         M'y autorisez-vous ? Dites oui ou non.")), "pc");
        }
        self.hands_start(job, lang, from_phone_now())
    }

    fn needs_cloud(&self, lang: &str) -> String {
        if self.brain.local_only() && !self.brain.local_set() {
            return t(lang, "That needs an AI on the internet, sir, and the chat bar is set to \"This PC\". Choose Automatic or another AI there.",
                     "Il faut une IA en ligne pour cela, monsieur, et la barre de discussion est réglée sur « This PC ». Choisissez-y Automatic ou une autre IA.").into();
        }
        if self.brain.local_only() {
            return t(lang, "That needs an AI on the internet, sir, and \"Local only\" is on so that nothing leaves this PC. You can turn it off in the settings.",
                     "Il faut une IA en ligne pour cela, monsieur, et « Local only » est activé pour que rien ne quitte ce PC. Vous pouvez le désactiver dans les réglages.").into();
        }
        t(lang, "I need one of my internet AIs for that, sir, and none can answer now. Add a key or check them with the AI button at the top.",
          "Il me faut une de mes IA en ligne pour cela, monsieur, et aucune ne peut répondre. Ajoutez une clé ou vérifiez-les avec le bouton IA en haut.").into()
    }

    fn hands_start(&self, job: hands::Job, lang: &'static str, phone: bool) -> (String, &'static str) {
        let busy = || (t(lang, "I'm already using the PC, sir. Say stop first.", "J'utilise déjà le PC, monsieur. Dites d'abord stop.").to_string(), "pc");
        if self.show.watching() { return busy() }
        let Some(me) = self.me.upgrade() else { return busy() };
        if !self.hands.take() {
            return busy();
        }
        self.store.log("pc", &format!("Using the PC: {}", if job.again.is_some() { "doing it again" } else { &job.task }.chars().take(80).collect::<String>()));
        let asker = if phone { Asker::Phone(self.phone.this_turn()) } else { Asker::Here };
        let _ = std::thread::Builder::new().name("hands".into()).spawn(move || me.hands_work(&job, lang, asker));
        (t(lang, "Right away, sir. Press Escape to stop me.", "Tout de suite, monsieur. Appuyez sur Échap pour m'arrêter.").into(), "using the pc")
    }

    fn hands_work(&self, job: &hands::Job, lang: &str, asker: Asker) {
        let tell = |msg: &str, action: &str| {
            self.store.add_message("ultron", msg, "system", Some(action), lang);
            self.tell(&asker, msg, || json!({"type": "pc", "text": msg, "lang": lang}));
        };
        let end = self.hands.run(job, lang, &hands::Helpers {
            think: &|m| self.brain.ask_clouds(m, hands::STEP_TOKENS).ok_or_else(|| self.needs_cloud(lang)),
            open: &|name| Context::open_target(self, name).or_else(|| {
                // "prompt" would find the Command Prompt without the question that belongs to it
                let (name, link) = start_menu(name).filter(|(found, _)| !hands::is_shell(found) || hands::is_shell(name))?;
                self.open(&link.to_string_lossy());
                Some(name)
            }),
            web: &|u| self.open(u),
            question: &|q| tell(q, "yes or no?"),
            locked: &|| self.barred(),
        });
        let (msg, action) = match end {
            End::Done(s) => (s, "pc · done"),
            End::Failed(s) => (s, "pc · not done"),
            End::Stopped => (t(lang, "I stopped, sir. The PC is yours.", "Je me suis arrêté, monsieur. Le PC est à vous.").to_string(), "pc · stopped"),
        };
        self.store.log("pc", action);
        tell(&msg, action);
    }

    // ------------------------------------------------------------------ the dashboard's own look (skin.rs)
    /// "make the dashboard blue", "hide the weather card", "add a widget ...", "undo". (reply, action)
    fn skin_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        let done = |r: Result<(), String>, ok: String| match r {
            Ok(()) => (ok, "dashboard changed"),
            Err(e) => (ts(lang, format!("I couldn't save the new design, sir: {e}"), format!("Je n'ai pas pu enregistrer le nouveau design, monsieur : {e}")), "dashboard"),
        };
        let card = |id: &str| skin::CARDS.iter().find(|c| c.0 == id).map(|c| t(lang, c.1, c.2)).unwrap_or("");
        Some(match skin::parse(text)? {
            skin::Ask::Undo => if self.skin.undo() {
                (say("The previous design is back, sir.", "Le design précédent est de retour, monsieur."), "dashboard changed")
            } else {
                (say("There is no dashboard change to undo, sir.", "Il n'y a aucun changement du tableau de bord à annuler, monsieur."), "dashboard")
            },
            skin::Ask::Reset => {
                self.skin.reset();
                (say("The original dashboard is back, sir. Say undo to get your design again.", "Le tableau de bord d'origine est de retour, monsieur. Dites annule pour retrouver votre design."), "dashboard changed")
            }
            skin::Ask::Colour(c) => done(self.skin.colour(&c), say("Done, sir. Say undo if you prefer the old colour.", "C'est fait, monsieur. Dites annule si vous préférez l'ancienne couleur.")),
            skin::Ask::Hide(id) => done(self.skin.hide(id, true), ts(lang, format!("The {} is hidden, sir.", card(id)), format!("La {} est masquée, monsieur.", card(id)))),
            skin::Ask::Show(id) => done(self.skin.hide(id, false), ts(lang, format!("The {} is back, sir.", card(id)), format!("La {} est de retour, monsieur.", card(id)))),
            skin::Ask::Design => {
                if self.brain.next_cloud().is_none() {
                    if self.brain.local_only() { return Some((self.needs_cloud(lang), "dashboard")) }
                    return Some((say("Designing needs one of my internet AIs, sir, and none can answer now. By myself I can change the colour, hide or show a card, and undo.",
                                     "Pour créer un design, il me faut une de mes IA en ligne, monsieur, et aucune ne peut répondre. Seul, je peux changer la couleur, masquer ou afficher une carte, et annuler."), "dashboard"));
                }
                let me = self.me.upgrade()?;
                if self.designing.swap(true, Ordering::SeqCst) {
                    return Some((say("I'm still working on the last design, sir.", "Je travaille encore sur le dernier design, monsieur."), "dashboard"));
                }
                self.design_said.store(false, Ordering::SeqCst);
                let (text, asker) = (text.to_string(), self.asker());
                let _ = std::thread::Builder::new().name("design".into()).spawn(move || me.design(&text, lang, asker));
                (say("I'm drawing it, sir. It takes a minute or two.", "Je le dessine, monsieur. Cela prend une minute ou deux."), "designing")
            }
        })
    }

    /// Runs on its own thread: an AI writes the design, it is checked, and shown. One second try if it can't be used.
    fn design(&self, request: &str, lang: &str, asker: Asker) {
        let before = self.skin.now();
        let mut retry: Option<(String, String)> = None;
        let mut msg = None;
        for _ in 0..2 {
            let ask = skin::messages(request, lang, &before, retry.as_ref().map(|(a, w)| (a.as_str(), w.as_str())));
            let Some(answer) = self.brain.ask_clouds(&ask, skin::DESIGN_TOKENS) else {
                msg = Some((self.needs_cloud(lang), "dashboard"));
                break;
            };
            match skin::from_answer(&answer, &before) {
                Ok((Value::Null, why)) => msg = Some((why, "dashboard")),
                Ok((new, said)) => {
                    let said = if said.is_empty() { t(lang, "Your new dashboard is ready, sir.", "Votre nouveau tableau de bord est prêt, monsieur.").into() } else { said };
                    msg = Some(match self.skin.put(new) {
                        Ok(()) => (format!("{said} {}", t(lang, "Say undo to go back.", "Dites annule pour revenir en arrière.")), "dashboard changed"),
                        Err(e) => (ts(lang, format!("I couldn't save the new design, sir: {e}"), format!("Je n'ai pas pu enregistrer le nouveau design, monsieur : {e}")), "dashboard"),
                    });
                }
                Err(why) => {
                    println!("[skin] the design can't be used: {why}");
                    retry = Some((answer, why));
                    continue;
                }
            }
            break;
        }
        let (msg, action) = msg.unwrap_or_else(|| (t(lang, "My AI's design wasn't safe or complete, sir, so I changed nothing. Try asking for something simpler.",
            "Le design de mon IA n'était pas sûr ou complet, monsieur ; je n'ai rien changé. Essayez quelque chose de plus simple.").into(), "dashboard"));
        for _ in 0..500 {
            if self.design_said.load(Ordering::SeqCst) { break }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.store.add_message("ultron", &msg, "system", Some(action), lang);
        self.store.log("system", "Dashboard design");
        self.designing.store(false, Ordering::SeqCst);
        self.tell(&asker, &msg, || json!({"type": "design", "text": msg, "lang": lang}));
    }

    // ------------------------------------------------------------------ apps (config/apps.yaml)
    /// An app/site by name or alias -> (its settings, display name).
    fn find_app(&self, name: &str) -> Option<(&serde_yaml::Value, String)> {
        let mut wanted = name.to_lowercase();
        wanted = wanted.trim_matches(|c| " .!?".contains(c)).to_string();
        for art in ["the ", "le ", "la ", "l'", "l’", "my ", "mon ", "ma "] {
            if let Some(rest) = wanted.strip_prefix(art) {
                wanted = rest.to_string();
            }
        }
        for (key, app) in &self.apps {
            let mut names = vec![key.to_lowercase()];
            if let Some(a) = app.get("aliases").and_then(|a| a.as_sequence()) {
                names.extend(a.iter().filter_map(|x| x.as_str()).map(str::to_lowercase));
            }
            if names.iter().any(|n| *n == wanted || wanted.starts_with(&format!("{n} "))) {
                let display = match app.get("name").and_then(|n| n.as_str()) {
                    Some(n) if !n.is_empty() => n.to_string(),
                    _ if key.chars().all(|c| !c.is_uppercase()) => title_case(key),
                    _ => key.clone(),
                };
                return Some((app, display));
            }
        }
        None
    }

    // ------------------------------------------------------------------ greeting and briefing
    pub fn greeting(&self) -> Value {
        let lang = self.last_lang();
        let hello = t(lang, "Hello, sir.", "Bonjour, monsieur.");
        let today = Local::now().format("%Y-%m-%d").to_string();
        let locked = self.live.lock().locked;
        if locked || !self.prefs.get_bool("briefing") || self.prefs.get_str("last_brief").as_deref() == Some(&today) {
            return json!({"lang": lang, "text": hello, "brief": null});
        }
        self.prefs.mark("last_brief", json!(today));
        let text = self.briefing(lang, None);
        self.store.add_message("ultron", &text, "system", Some("briefing"), lang);
        json!({"lang": lang, "text": briefing::salute(lang, &Local::now()), "brief": text})
    }

    pub fn briefing(&self, lang: &str, at: Option<chrono::DateTime<Local>>) -> String {
        let now_dt = at.unwrap_or_else(Local::now);
        let midnight = Local.from_local_datetime(&(now_dt.date_naive() + Days::days(1)).and_hms_opt(0, 0, 0).unwrap()).single();
        let end = midnight.map(|m| m.timestamp() as f64).unwrap_or(now_dt.timestamp() as f64 + 86400.0);
        let end_dt = Local.timestamp_opt(end as i64, 0).single().map(|d| d.naive_local()).unwrap_or(now_dt.naive_local());
        let cal = Context::calendar_events(self, now_dt.naive_local(), end_dt);
        let cities = self.weather.snapshot()["cities"].clone();
        let have = cities.as_array().is_some_and(|c| !c.is_empty());
        let weather = json!({"ok": have, "cities": cities});
        briefing::compose(lang, &now_dt, &weather, &cal, &self.store.objectives_today())
    }

    // ------------------------------------------------------------------ settings (gear button)
    pub fn settings_get(&self) -> Value {
        let mut m = self.prefs.all();
        m.insert("autostart".into(), json!(autostart::is_on()));
        m.insert("autostart_available".into(), json!(autostart::available()));
        m.insert("has_pin".into(), json!(self.has_pin()));
        m.insert("phone".into(), json!(self.phone.connected()));
        m.insert("specs".into(), self.specs.clone());
        m.insert("gemma_state".into(), self.gemma_state());
        m.insert("coder_state".into(), self.coder_state());
        m.insert("data_dir".into(), json!(self.root.join("data").to_string_lossy()));
        Value::Object(m)
    }

    pub fn settings_set(&self, key: &str, value: Value) -> Value {
        if self.live.lock().locked {
            return err("locked");
        }
        let with = |mut v: Value| { v["settings"] = self.settings_get(); v };
        if key == "autostart" {
            if !autostart::available() {
                return err("windows_only");
            }
            let on = value.as_bool().unwrap_or(false);
            let done = if on { autostart::enable(&self.exe, &self.root) } else { autostart::disable() };
            if done {
                self.store.log("system", &if on { format!("Starts with {}", crate::platform::NAME) } else { format!("No longer starts with {}", crate::platform::NAME) });
            }
            return with(if done { ok() } else { err("failed") });
        }
        if key == "lock_on_start" && value == json!(true) && !self.has_pin() {
            return with(err("no_pin"));
        }
        if key == "phone_briefing" && value == json!(true) && !self.phone.connected() {
            return with(err("no_phone"));
        }
        if (key == "gemma" || key == "coder") && value == json!(true) && !gemma::fits(&Specs::detect()) {
            return with(err("too_small"));
        }
        if !self.prefs.set(key, value) {
            return with(err("bad_value"));
        }
        if key == "gemma" {
            self.gemma_changed();
        }
        if key == "coder" {
            self.coder_get("en");
        }
        if key == "home_on" {
            self.home_changed();
        }
        if key == "local_only" {
            self.brain.set_local_only(self.prefs.get_bool("local_only"));
        }
        if key == "chat_ai" {
            self.brain.set_pick(&self.prefs.get_str("chat_ai").unwrap_or_default());
        }
        if key == "calm" {
            let on = self.prefs.get_bool("calm");
            crate::calm::set_on(on);
            if !on { self.brain.rouse_soon(); }
        }
        if key == "adapt" { self.adapt_changed(); }
        if key == "effort" {
            self.brain.set_effort(self.prefs.get("effort").as_u64().unwrap_or(1) as usize);
        }
        if key == "study_on" || key == "study_time" {
            self.study_changed();
        }
        if (key == "phone_briefing" || key == "brief_time") && self.prefs.get_bool("phone_briefing") {
            // set up after today's time: start tomorrow rather than right now
            let n = Local::now();
            if self.brief_at(n).is_some_and(|at| n >= at) {
                self.prefs.mark("last_phone_brief", json!(n.format("%Y-%m-%d").to_string()));
            }
        }
        with(ok())
    }

    // ------------------------------------------------------------------ lock and PIN (same argon2 hashes as Python)
    pub fn has_pin(&self) -> bool {
        self.store.get_setting("pin_hash").is_some()
    }

    pub fn lock(&self) {
        if self.has_pin() {
            let mut l = self.live.lock();
            l.locked = true;
            l.lock_reason = Some("manual".into());
        }
    }

    pub fn set_pin(&self, pin: &str) -> Value {
        let (lo, hi) = (self.settings.i64("security.pin_min_length", 4) as usize, self.settings.i64("security.pin_max_length", 8) as usize);
        if self.has_pin() && self.live.lock().locked {
            return err("locked");
        }
        if !(pin.chars().all(|c| c.is_ascii_digit()) && (lo..=hi).contains(&pin.len())) {
            return err(&format!("PIN must be {lo}-{hi} digits"));
        }
        // argon2id with the Python version's parameters (m=64 MB, t=3, p=4)
        let params = argon2::Params::new(65536, 3, 4, Some(32)).unwrap();
        let a2 = Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        match a2.hash_password(pin.as_bytes()) {
            Ok(h) => {
                self.store.set_setting("pin_hash", &h.to_string());
                self.store.log("security", "PIN created");
                ok()
            }
            Err(e) => err(&e.to_string()),
        }
    }

    pub fn unlock(&self, pin: &str) -> Value {
        let t_now = now();
        {
            let l = self.live.lock();
            if t_now < l.pin_block_until {
                return json!({"ok": false, "error": "blocked", "wait": (l.pin_block_until - t_now).round()});
            }
        }
        let Some(stored) = self.store.get_setting("pin_hash") else {
            let mut l = self.live.lock();
            l.locked = false;
            l.lock_reason = None;
            l.strikes = 0;
            return ok();
        };
        let good = PasswordHash::new(&stored).map(|h| Argon2::default().verify_password(pin.as_bytes(), &h).is_ok()).unwrap_or(false);
        let mut l = self.live.lock();
        if !good {
            l.pin_fail += 1;
            let left = self.settings.i64("security.max_pin_attempts", 5) - l.pin_fail;
            if left <= 0 {
                l.pin_fail = 0;
                l.pin_block_until = t_now + 60.0;
                drop(l);
                self.store.log("security", "Too many wrong PINs, blocked 60 s");
                return json!({"ok": false, "error": "blocked", "wait": 60});
            }
            return json!({"ok": false, "error": "wrong", "left": left});
        }
        l.pin_fail = 0;
        l.locked = false;
        l.lock_reason = None;
        l.strikes = 0;
        drop(l);
        self.face_forgive();
        self.face_used("");
        self.store.log("security", "Unlocked with PIN");
        ok()
    }
}

// ---------------------------------------------------------------------- the ears, wake word, voice ID, strikes
impl Ultron {
    fn pin_ok(&self, pin: &str) -> bool {
        self.store.get_setting("pin_hash")
            .is_some_and(|h| PasswordHash::new(&h).is_ok_and(|h| Argon2::default().verify_password(pin.as_bytes(), &h).is_ok()))
    }

    fn push_js(&self, name: &str, payload: Value) {
        if let Some(f) = self.notify.lock().as_ref() {
            f(name, &payload);
        }
    }

    fn strikes_lock(&self) -> bool {
        let l = self.live.lock();
        l.locked && l.lock_reason.as_deref() == Some("strikes")
    }

    fn voice_can_unlock(&self) -> bool {
        let (locked, reason) = { let l = self.live.lock(); (l.locked, l.lock_reason.clone()) };
        locked && reason.as_deref() != Some("strikes") && self.gate.id_active() && !self.face_on()
    }

    /// The always-on ear rests while Ultron talks (so it can't hear itself) or is busy.
    fn wake_paused(&self) -> bool {
        let t = now();
        let last = {
            let mut l = self.live.lock();
            if self.voice.speaking() {
                l.last_spoke = t;
            }
            l.last_spoke
        };
        t - last < 0.8 || self.listener.state() != "idle" || self.wake_busy.load(Ordering::SeqCst)
            || self.gate.enrolling() || self.strikes_lock()
    }

    fn strike(&self, source: &str, score: Option<f64>) {
        let mx = self.gate.max_strikes();
        let n = { let mut l = self.live.lock(); l.strikes += 1; l.strikes };
        self.store.log("security", &format!("Unknown voice ({n}/{mx})"));
        println!("[guard] unknown voice via {source}, score {score:?}, strike {n}/{mx}");
        if !self.has_pin() {
            return;
        }
        if n >= mx {
            { let mut l = self.live.lock(); l.locked = true; l.lock_reason = Some("strikes".into()); }
            self.store.log("security", "Voice locked: PIN required");
            self.push_js("intruder", json!({"final": true, "strikes": n, "max": mx}));
        } else {
            {
                let mut l = self.live.lock();
                if !(l.locked && l.lock_reason.as_deref() == Some("strikes")) {
                    l.locked = true;
                    l.lock_reason = Some("voice".into());
                }
            }
            self.push_js("intruder", json!({"final": false, "strikes": n, "max": mx}));
        }
    }

    /// Your voice was recognised: reset the strikes; unlock unless the PIN or the face is required.
    fn owner_heard(&self) -> bool {
        if self.live.lock().locked && self.face_on() {
            return false;
        }
        *self.face_clock() = now();
        let unlocked = {
            let mut l = self.live.lock();
            (l.strikes, l.unsure) = (0, 0);
            if l.locked && l.lock_reason.as_deref() != Some("strikes") {
                l.locked = false;
                l.lock_reason = None;
                true
            } else {
                false
            }
        };
        if unlocked {
            self.store.log("security", "Unlocked by voice");
        }
        unlocked
    }

    /// Called by the always-on ear when a sentence starts with "Ultron".
    fn on_wake(&self, w: Wake) {
        if self.strikes_lock() {
            return;
        }
        self.wake_busy.store(true, Ordering::SeqCst);
        self.brain.rouse_soon();
        self.wake(w);
        self.wake_busy.store(false, Ordering::SeqCst);
    }

    fn wake(&self, w: Wake) {
        if !self.home_mine(&w.audio) {
            return; // another of the owner's PCs is nearer
        }
        self.face_idle();
        let seconds = w.audio.len() as f64 / SR as f64;
        if seconds < self.gate.wake_seconds() + 0.7 {
            // just "Ultron": too short to judge the voice; ask for the command, judge both together
            let locked = self.live.lock().locked;
            if locked && self.face_on() {
                return self.face_first(String::new());
            }
            if locked && !self.voice_can_unlock() {
                return;
            }
            self.live.lock().pending_wake = Some((now(), Arc::new(w.audio)));
            self.push_js("wake", json!({"mode": "listen", "locked": locked}));
            return;
        }
        let (verdict, score) = self.gate.verify(&w.audio);
        if verdict == Some(false) && self.gate.unsure(&w.audio, score) {
            // it may be the owner: he asks, and judges the answer
            let locked = self.live.lock().locked;
            if !locked || self.voice_can_unlock() {
                self.push_js("wake", json!({"mode": "listen", "locked": locked, "unsure": true}));
            }
            return;
        }
        if verdict == Some(false) {
            // a stranger: count it only if they clearly said "Ultron" (keyword spotter)
            if w.kws {
                self.strike("wake", score);
            }
            return;
        }
        let unlocked = verdict == Some(true) && self.owner_heard();
        let locked = self.live.lock().locked;
        if locked && !self.face_on() {
            return;
        }
        let (text, lang) = self.listener.transcribe(&w.audio);
        if !w.kws && !text.is_empty() && !crate::router::says_wake(&text) {
            // it only sounded like his name: the owner was talking to someone else
            println!("[guard] not for him: he heard no \"Ultron\"");
            return;
        }
        let command = if text.is_empty() { String::new() } else { strip_wake(&text) };
        if locked {
            return self.face_first(if command.is_empty() { command } else { text });
        }
        println!("[guard] wake ({}), voice {score:?}: {text:?}", if w.kws { "kws" } else { "match" });
        self.push_js("wake", json!({"mode": if command.is_empty() { "listen" } else { "command" }, "text": text, "lang": lang,
                                    "unlocked": unlocked}));
    }

    /// Start recording your voice. Ultron stops talking first so it doesn't hear itself.
    /// While locked by an unknown voice, this is how you prove it's you.
    fn start_listening(&self) -> Value {
        if self.live.lock().locked && !self.voice_can_unlock() {
            return err("locked");
        }
        self.voice.stop();
        self.brain.rouse_soon();
        self.listener.start()
    }

    fn listen_status(&self) -> Value {
        let mut st = self.listener.poll();
        let res = st["result"].clone();
        if res["reason"] == "ok" {
            let seen = self.live.lock().vetted.as_ref().is_some_and(|v| v["seq"] == res["seq"]);
            if !seen {
                let v = self.vet_listen(res);
                self.live.lock().vetted = Some(v);
            }
            st["result"] = self.live.lock().vetted.clone().unwrap_or(Value::Null);
        } else if res.is_object() && self.live.lock().locked {
            if let Some(o) = st["result"].as_object_mut() {
                o.remove("text");
            }
        }
        st
    }

    /// Push-to-talk / after "Ultron": is it really you?
    fn vet_listen(&self, mut res: Value) -> Value {
        let mut audio = self.listener.last_audio();
        let pend = self.live.lock().pending_wake.take();
        if let (Some((t, wake)), Some(a)) = (pend, audio.as_ref()) {
            if now() - t < 20.0 {
                audio = Some(Arc::new([wake.as_slice(), a.as_slice()].concat()));
            }
        }
        let heard = audio;
        let (verdict, score) = heard.as_ref().map_or((None, None), |a| self.gate.verify(a));
        res["voice_score"] = json!(score);
        if verdict == Some(false) && heard.is_some_and(|a| self.gate.unsure(&a, score)) {
            let mut l = self.live.lock();
            l.unsure += 1;
            if l.unsure < 3 {
                res["text"] = json!("");
                res["reason"] = json!("unsure");
                return res;
            }
        }
        if verdict == Some(false) {
            self.live.lock().unsure = 0;
            self.strike("listen", score);
            let l = self.live.lock();
            res["text"] = json!("");
            res["reason"] = json!("unknown_voice");
            res["strikes"] = json!(l.strikes);
            res["final"] = json!(l.lock_reason.as_deref() == Some("strikes"));
            return res;
        }
        if verdict == Some(true) {
            res["unlocked"] = json!(self.owner_heard());
        }
        if self.live.lock().locked {
            // no voice ID: only the PIN unlocks
            res["text"] = json!("");
            res["reason"] = json!("locked");
        }
        res
    }

    /// Voice set-up needs the PIN, so nobody else can register their voice.
    fn voiceid_begin(&self, pin: &str) -> Value {
        if self.has_pin() {
            if self.live.lock().locked {
                return err("locked");
            }
            if !self.pin_ok(pin) {
                return err("wrong_pin");
            }
        }
        self.voice.stop();
        self.gate.enroll_begin()
    }

    fn voiceid_finish(&self) -> Value {
        let r = self.gate.enroll_finish();
        if r["ok"] == true {
            self.live.lock().strikes = 0;
            self.store.log("security", "Voice ID set up");
        }
        r
    }

    fn voiceid_forget(&self, pin: &str) -> Value {
        if self.has_pin() && !self.pin_ok(pin) {
            return err("wrong_pin");
        }
        self.gate.forget();
        self.store.log("security", "Voice ID deleted");
        ok()
    }
}

/// The set-up windows' "Open" buttons: a fixed list, never a page chosen by the page itself.
pub fn link(which: &str) -> Option<&'static str> {
    Some(match which {
        "botfather" => "https://t.me/BotFather",
        "g_project" => "https://console.cloud.google.com/projectcreate",
        "g_api" => "https://console.cloud.google.com/apis/library/calendar-json.googleapis.com",
        "g_auth" => "https://console.cloud.google.com/auth/overview",
        "g_clients" => "https://console.cloud.google.com/auth/clients",
        "g_calendar" => "https://calendar.google.com",
        "openai_keys" => "https://platform.openai.com/api-keys",
        "anthropic_keys" => "https://console.anthropic.com/settings/keys",
        "xai_keys" => "https://console.x.ai",
        _ => return None,
    })
}

/// Opens a web page, a folder, a program ("chrome", "calc") or a link ("spotify:") the way Windows does
/// (Python: os.startfile). Mac: mac.rs, Linux: linux.rs.
#[cfg(windows)]
pub fn open_with_os(target: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(target));
    // SAFETY: both strings are NUL-terminated UTF-16 and outlive the call; the other pointers may be null.
    let r = crate::calm::as_usual(|| unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) });
    if (r as isize) <= 32 {
        eprintln!("[open] {target}: Windows error {}", r as isize);
    }
}

#[cfg(not(windows))]
pub fn open_with_os(target: &str) {
    #[cfg(target_os = "macos")]
    let done = crate::mac::open(target);
    #[cfg(not(target_os = "macos"))]
    let done = crate::linux::open(target);
    if !done {
        eprintln!("[open] {target}: nothing here opens it");
    }
}

/// config/apps.yaml, in file order. (With the project's own folder, the list for this system.)
fn load_apps(root: &Path) -> Vec<(String, serde_yaml::Value)> {
    let own = if cfg!(target_os = "macos") { "apps-mac.yaml" } else { "apps-linux.yaml" };
    let read = |f: &str| std::fs::read_to_string(root.join("config").join(f)).ok();
    let text = if cfg!(windows) { None } else { read(own) }.or_else(|| read("apps.yaml")).unwrap_or_default();
    let map: serde_yaml::Mapping = serde_yaml::from_str(&text).unwrap_or_default();
    map.into_iter().filter_map(|(k, v)| Some((k.as_str()?.to_string(), v))).collect()
}

/// An app by its name in the Start menu (Mac: the Applications folders, Linux: the apps menu): "Word" finds "Word.lnk".
/// The shortest name that starts with (or has) the words.
#[cfg(not(windows))]
fn start_menu(name: &str) -> Option<(String, PathBuf)> {
    #[cfg(target_os = "macos")]
    return best_app(name, crate::mac::apps());
    #[cfg(not(target_os = "macos"))]
    best_app(name, crate::linux::apps())
}
#[cfg(windows)]
fn start_menu(name: &str) -> Option<(String, PathBuf)> {
    let dirs = ["APPDATA", "ProgramData"].iter().filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join("Microsoft").join("Windows").join("Start Menu").join("Programs"));
    let mut found = vec![];
    for d in dirs {
        links(&d, 0, &mut found);
    }
    best_link(name, found)
}

#[cfg(windows)]
fn links(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        if p.is_dir() {
            if depth < 4 { links(&p, depth + 1, out) }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            out.push(p);
        }
    }
}

#[cfg(any(windows, test))]
fn best_link(name: &str, found: Vec<PathBuf>) -> Option<(String, PathBuf)> {
    best_app(name, found.into_iter().filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p))).collect())
}
fn best_app(name: &str, found: Vec<(String, PathBuf)>) -> Option<(String, PathBuf)> {
    let want = router::norm(name);
    if want.len() < 2 {
        return None;
    }
    found.into_iter().filter_map(|(shown, p)| {
        let n = router::norm(&shown);
        // "Uninstall Foo" is never what "open Foo" means
        let bad = ["uninstall", "desinstaller", "remove", "setup"].iter().any(|b| n.contains(b));
        let rank = if n == want { 0 } else if n.starts_with(&format!("{want} ")) { 1 } else if format!(" {n} ").contains(&format!(" {want} ")) { 2 } else { return None };
        (!bad).then_some(((rank, n.len()), shown, p))
    }).min_by_key(|(k, ..)| *k).map(|(_, s, p)| (s, p))
}

/// Python's str.title(): "task manager" -> "Task Manager".
fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if start { out.extend(c.to_uppercase()) } else { out.extend(c.to_lowercase()) }
            start = false;
        } else {
            out.push(c);
            start = true;
        }
    }
    out
}

fn epoch(d: NaiveDateTime) -> f64 {
    Local.from_local_datetime(&d).earliest().map(|d| d.timestamp_millis() as f64 / 1000.0).unwrap_or_else(now)
}


/// Python's bool(): what the dashboard sends for "on".
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

/// The media keys a music command can fall back to.
fn media_key(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "pause" | "resume" | "toggle" => "play_pause",
        "next" => "next",
        "prev" => "prev",
        _ => return None,
    })
}

/// What the command router may do (app/api.py's "router context" methods).
impl Context for Ultron {
    fn now(&self) -> NaiveDateTime {
        Local::now().naive_local()
    }
    fn add_timer(&self, seconds: f64, label: &str, lang: &str) {
        Ultron::add_timer(self, seconds, label, lang);
    }
    fn add_reminder(&self, text: &str, due: NaiveDateTime, lang: &str) {
        self.store.add_reminder(text, epoch(due), lang);
    }
    fn add_objective(&self, text: &str) {
        self.store.add_objective(text);
    }
    fn remember(&self, fact: &str) {
        self.store.remember(fact);
    }
    fn open_target(&self, name: &str) -> Option<String> {
        let (app, display) = self.find_app(name)?;
        let target = app.get("url").or_else(|| app.get("open")).and_then(|v| v.as_str())?;
        self.open(target);
        Some(display)
    }
    fn open_url(&self, url: &str) {
        self.open(url);
    }
    fn lock(&self) {
        Ultron::lock(self);
    }
    fn stop_speaking(&self) {
        self.voice.stop();
    }
    fn log(&self, kind: &str, text: &str) {
        self.store.log(kind, text);
    }
    /// Play on Spotify. Not connected: open Spotify's own search for it instead.
    fn play_music(&self, query: &str, kind: Option<&str>, by: Option<&str>, mine: bool) -> Value {
        if self.spotify.connected() {
            match self.spotify.play(query, kind, by, mine) {
                Ok(mut res) => {
                    let name = res["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Spotify").to_string();
                    let by = res["by"].as_str().filter(|b| !b.is_empty()).map(|b| format!(" · {b}")).unwrap_or_default();
                    self.store.log("music", &format!("♫ {name}{by}"));
                    res["via"] = json!("spotify");
                    return res;
                }
                Err(e) if e.code != "not_connected" => return err(&e.code),
                Err(_) => {}
            }
        }
        if kind == Some("liked") {
            self.open("spotify:collection:tracks");
        } else {
            let q = [Some(query), by].into_iter().flatten().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
            self.open(&format!("spotify:search:{}", router::quote_plus(&q)));
        }
        self.store.log("music", &format!("Spotify search: {query}"));
        json!({"ok": true, "via": "search"})
    }
    /// pause | resume | toggle | next | prev | like | shuffle | now. Spotify first, media keys as backup.
    fn music(&self, cmd: &str, value: Option<bool>) -> Value {
        let mut cmd = cmd;
        if self.spotify.connected() {
            if cmd == "toggle" {
                cmd = if self.spotify.cached_now(60.0)["playing"].as_bool().unwrap_or(false) { "pause" } else { "resume" };
            }
            let res = if cmd == "now" { self.spotify.now_playing() } else { self.spotify.control(cmd, value.map(Value::Bool)) };
            match res {
                Ok(mut r) => {
                    r["ok"] = json!(true);
                    r["via"] = json!("spotify");
                    return r;
                }
                Err(e) if cmd == "pause" && e.code == "refused" => return json!({"ok": true, "via": "spotify"}), // already paused
                Err(e) if !(media_key(cmd).is_some() && ["offline", "no_device", "not_connected", "auth"].contains(&e.code.as_str())) => {
                    return err(&e.code);
                }
                Err(_) => {}
            }
        }
        if let Some(key) = media_key(cmd) {
            let ok = self.pc.read().key(key, 1);
            let mut out = json!({"ok": ok, "via": "keys"});
            if !ok {
                out["error"] = json!("no_keys");
            }
            return out;
        }
        err("not_connected")
    }
    /// Windows master volume.
    fn set_volume(&self, v: Volume) -> Value {
        let pc = self.pc.read();
        let out = match v {
            Volume::Mute(on) => json!({"ok": pc.mute(on), "level": null}),
            Volume::Level(level) => {
                let lv = pc.set_volume(level);
                json!({"ok": lv.is_some(), "level": lv})
            }
            Volume::Delta(delta) => {
                let before = pc.volume()["level"].clone();
                let lv = pc.change_volume(delta);
                json!({"ok": lv.is_some() || before.is_null() && cfg!(windows), "level": lv})
            }
        };
        self.vol_cache.lock().0 = 0.0;
        out
    }
    fn pc_command(&self, cmd: &str, target: Option<&str>) -> Value {
        match cmd {
            "lock" => {
                let ok = self.pc.read().lock();
                if ok {
                    self.store.log("pc", "Locked the PC");
                }
                json!({"ok": ok})
            }
            "screenshot" => {
                let path = self.screenshot();
                if let Some(p) = &path {
                    self.store.log("pc", &format!("Screenshot · {}", p.file_name().unwrap_or_default().to_string_lossy()));
                }
                json!({"ok": path.is_some(), "path": path.map(|p| p.to_string_lossy().into_owned())})
            }
            "close" => {
                let Some((app, display)) = self.find_app(target.unwrap_or("")) else { return err("unknown") };
                if app.get("protected").and_then(|p| p.as_bool()).unwrap_or(false) {
                    return json!({"ok": false, "error": "protected", "name": display});
                }
                let procs: Vec<String> = match app.get("process") {
                    Some(serde_yaml::Value::String(p)) => vec![p.clone()],
                    Some(serde_yaml::Value::Sequence(v)) => v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    _ => vec![],
                };
                if procs.is_empty() {
                    let e = if app.get("url").is_some_and(|u| !u.is_null()) { "website" } else { "unknown" };
                    return json!({"ok": false, "error": e, "name": display});
                }
                if !self.pc.read().close_process(&procs) {
                    return json!({"ok": false, "error": "not_running", "name": display});
                }
                self.store.log("pc", &format!("Closed {display}"));
                json!({"ok": true, "name": display})
            }
            "game" | "not_game" => self.game_said(target.unwrap_or(""), cmd == "game"),
            _ => err("unknown"),
        }
    }
    /// Start a search in the background. The answer arrives later as a chat message, read aloud.
    fn web_search(&self, query: &str, lang: &str) -> Value {
        if !self.web.read().enabled {
            return err("disabled");
        }
        let Some(me) = self.me.upgrade() else { return err("disabled") };
        let sid = self.store.add_search(query, lang);
        let (q, l) = (query.to_string(), lang.to_string());
        let asker = self.asker();
        if std::thread::Builder::new().name("web-search".into()).spawn(move || me.run_search(sid, &q, &l, asker)).is_err() {
            return err("disabled");
        }
        json!({"ok": true, "id": sid})
    }
    fn open_last_search(&self) -> Option<String> {
        let rows = self.store.recent_searches(1);
        let q = rows.first()?["query"].as_str()?.to_string();
        let url = format!("https://duckduckgo.com/?q={}", router::quote_plus(&q));
        self.open(&url);
        Some(url)
    }
    fn weather(&self, place: Option<&str>, lang: &str) -> Value {
        let Some(place) = place.filter(|p| !p.is_empty()) else {
            let cities = self.weather.snapshot()["cities"].clone();
            let any = cities.as_array().is_some_and(|c| !c.is_empty());
            return if any { json!({"ok": true, "cities": cities}) } else { json!({"ok": false, "cities": [], "error": "offline"}) };
        };
        match self.weather.lookup(place, lang) {
            Ok(Some(c)) => json!({"ok": true, "cities": [c]}),
            Ok(None) => json!({"ok": false, "error": "not_found"}),
            Err(_) => json!({"ok": false, "error": "offline"}),
        }
    }
    fn phone_send(&self, text: &str) -> Value {
        if !self.phone.connected() {
            return err("not_connected");
        }
        if text.trim().is_empty() {
            return err("empty");
        }
        if !self.phone.send(text) {
            return err("offline");
        }
        self.store.log("phone", "Sent to your phone");
        ok()
    }
    fn phone_ring(&self) -> Value {
        if !self.phone.connected() {
            return err("not_connected");
        }
        if !self.phone.send("🔔 Sir, you asked me to find your phone. · Monsieur, vous cherchez votre téléphone.") {
            return err("offline");
        }
        let phone = self.phone.clone();
        let _ = std::thread::Builder::new().name("phone-ring".into()).spawn(move || {
            for _ in 0..2 {
                std::thread::sleep(std::time::Duration::from_millis(2500));
                phone.send("🔔");
            }
        });
        self.store.log("phone", "Phone alert");
        ok()
    }
    fn last_reply(&self) -> Option<String> {
        self.store.last_reply()
    }
    /// Google Calendar when connected, else Ultron's own reminders.
    fn calendar_events(&self, start: NaiveDateTime, end: NaiveDateTime) -> Value {
        if self.cal.connected() {
            return match self.cal.between(start, end) {
                Ok(ev) => json!({"ok": true, "source": "google", "events": ev}),
                Err(e) => err(&e.code),
            };
        }
        let events: Vec<Value> = self.store.reminders_between(epoch(start), epoch(end)).into_iter()
            .map(|r| json!({"title": r["text"], "start": r["due"], "end": r["due"], "all_day": false})).collect();
        json!({"ok": true, "source": "local", "events": events})
    }
    fn calendar_add(&self, title: &str, start: NaiveDateTime, end: Option<NaiveDateTime>, all_day: bool, lang: &str) -> Value {
        if self.cal.connected() {
            return match self.cal.add_event(title, start, end, all_day) {
                Ok(ev) => {
                    self.store.log("calendar", &format!("Added: {title}"));
                    json!({"ok": true, "event": ev})
                }
                Err(e) => err(&e.code),
            };
        }
        let due = if all_day { start.date().and_hms_opt(9, 0, 0).unwrap_or(start) } else { start };
        if epoch(due) > now() {
            self.store.add_reminder(title, epoch(due), lang);
            return json!({"ok": false, "error": "not_connected", "reminder": true});
        }
        json!({"ok": false, "error": "not_connected"})
    }
    fn briefing(&self, lang: &str) -> String {
        Ultron::briefing(self, lang, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_apps_in_the_start_menu() {
        let all = || ["Word.lnk", "WordPad.lnk", "Uninstall Blender.lnk", "Blender 4.2.lnk", "Adobe Photoshop 2026.lnk", "Éditeur vidéo.lnk"].iter().map(PathBuf::from).collect::<Vec<_>>();
        let f = |n: &str| best_link(n, all()).map(|x| x.0);
        assert_eq!(f("word").as_deref(), Some("Word"));
        assert_eq!(f("Blender").as_deref(), Some("Blender 4.2"));
        assert_eq!(f("photoshop").as_deref(), Some("Adobe Photoshop 2026"));
        assert_eq!(f("editeur video").as_deref(), Some("Éditeur vidéo"));
        assert_eq!((f("shop"), f("x"), f("")), (None, None, None));
    }
}
