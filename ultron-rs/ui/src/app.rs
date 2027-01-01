//! The dashboard's state and its start: one `App` for the page, the refresh every second (`get_state`),
//! the top bar ↔ dashboard switch, and the hooks ultron.exe calls (window.ultron.*, window.setMode).
use crate::api::Api;
use crate::util::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use wasm_bindgen::prelude::*;

/// The voice ID window's progress.
#[derive(Default)]
pub struct Vid {
    pub stage: &'static str,
    pub prompts: Vec<Value>,
    pub idx: usize,
    pub seq: f64,
    pub done: Vec<bool>,
    pub timer: i32,
}

/// A set-up window (Spotify, phone, Google): setup -> waiting -> done.
#[derive(Default)]
pub struct Setup {
    pub stage: &'static str,
    pub timer: i32,
}

pub struct App {
    pub api: Api,
    pub state: RefCell<Value>,
    pub last_msg_id: Cell<f64>,
    pub mode: RefCell<String>,
    pub busy: Cell<bool>,
    pub lang: RefCell<String>,
    pub shown: RefCell<HashSet<i64>>,
    // the PIN pad
    pub pin_stage: Cell<&'static str>,
    pub first_pin: RefCell<String>,
    // you talking, Ultron talking
    pub listening: Cell<bool>,
    pub last_listen_call: Cell<f64>,
    pub voice_level: Cell<f64>,
    pub following: Cell<bool>,
    /// The Windows voice is talking (no loudness to read, so the orb follows its rhythm).
    pub windows_voice: Cell<bool>,
    pub audio: RefCell<Option<web_sys::AudioContext>>,
    pub voices: RefCell<Vec<web_sys::SpeechSynthesisVoice>>,
    pub toast_timer: Cell<i32>,
    // panels
    pub open_searches: RefCell<HashSet<i64>>,
    pub vid: RefCell<Vid>,
    pub spm: RefCell<Setup>,
    pub tgm: RefCell<Setup>,
    pub gcm: RefCell<Setup>,
    pub ai_timer: Cell<i32>,
    pub learn_timer: Cell<i32>,
    pub home_timer: Cell<i32>,
    pub coach_timer: Cell<i32>,
    pub vol_timer: Cell<i32>,
}

thread_local! {
    static APP: Cell<Option<&'static App>> = const { Cell::new(None) };
}

/// The page's one App (made at start, lives as long as the page).
pub fn app() -> &'static App {
    APP.with(|a| a.get()).expect("the dashboard hasn't started")
}

/// The latest `get_state` answer.
pub fn state() -> std::cell::Ref<'static, Value> {
    app().state.borrow()
}

pub fn mode() -> String {
    app().mode.borrow().clone()
}

/// `api.method(args…)`; null when it failed (logged).
pub async fn call(method: &str, args: Vec<Value>) -> Value {
    match app().api.try_call(method, args).await {
        Ok(v) => v,
        Err(e) => {
            log_error(&format!("{method}: {e}"));
            Value::Null
        }
    }
}

/// The same, fire and forget.
pub fn call_later(method: &'static str, args: Vec<Value>) {
    spawn(async move {
        call(method, args).await;
    });
}

// ------------------------------------------------------------------------------------------------- start

pub fn start() {
    let api = if crate::api::in_tauri() { Api::Tauri } else { Api::Demo(Box::new(RefCell::new(crate::demo::Demo::new()))) };
    let demo = api.is_demo();
    let me: &'static App = Box::leak(Box::new(App {
        api,
        state: RefCell::new(json!({})),
        last_msg_id: Cell::new(0.0),
        mode: RefCell::new("bar".into()),
        busy: Cell::new(false),
        lang: RefCell::new("en".into()),
        shown: RefCell::new(HashSet::new()),
        pin_stage: Cell::new("unlock"),
        first_pin: RefCell::new(String::new()),
        listening: Cell::new(false),
        last_listen_call: Cell::new(0.0),
        voice_level: Cell::new(0.0),
        following: Cell::new(false),
        windows_voice: Cell::new(false),
        audio: RefCell::new(None),
        voices: RefCell::new(vec![]),
        toast_timer: Cell::new(0),
        open_searches: RefCell::new(HashSet::new()),
        vid: RefCell::new(Vid { stage: "pin", ..Default::default() }),
        spm: RefCell::new(Setup { stage: "setup", timer: 0 }),
        tgm: RefCell::new(Setup { stage: "setup", timer: 0 }),
        gcm: RefCell::new(Setup { stage: "setup", timer: 0 }),
        ai_timer: Cell::new(0), learn_timer: Cell::new(0), home_timer: Cell::new(0), coach_timer: Cell::new(0),
        vol_timer: Cell::new(0),
    }));
    APP.with(|a| a.set(Some(me)));
    expose_hooks();
    if demo {
        set_mode(match param("mode").as_deref() { Some("bar") => "bar", Some("face") => "face", _ => "full" });
        if mode() == "face" { crate::faceid::started(); }
    }
    name_the_system();
    crate::talk::load_voices();
    crate::render::build_waves();
    crate::lock::build_keypad();
    crate::bind::bind_ui();
    // ultron.exe logs where the start time goes (window, page, first call): ultron.exe --check-window
    if !demo {
        let perf = win().performance();
        let origin = perf.as_ref().map(|p| p.time_origin()).unwrap_or(0.0);
        let loaded = perf.as_ref().and_then(|p| p.get_entries_by_type("navigation").get(0).dyn_into::<web_sys::PerformanceNavigationTiming>().ok())
            .map(|n| n.dom_content_loaded_event_end()).unwrap_or(0.0);
        call_later("ui_timing", vec![json!(origin), json!(loaded), json!(perf_now())]);
    }
    spawn(async move {
        tick().await;
        // a double-click opens the whole dashboard: say hello too, once the voice and the weather had time to load
        if !demo && mode() == "full" {
            timeout(7000, || if mode() == "full" && !app().busy.get() && !app().listening.get() {
                spawn(welcome());
            });
        }
    });
    interval(1000, || spawn(tick()));
    let (mut last, mut bars) = (0.0, vec![]);
    crate::hud::every_frame(move |now| {
        let new = crate::hud::due(now, last, 120.0);
        if new { last = now }
        // (in the small bar they needn't be as smooth)
        if new || mode() == "full" { crate::render::animate_waves(&mut bars, new) }
    });
    crate::hud::start();
    crate::crystal::start();
    crate::face::start();
}

// ------------------------------------------------------------------------------------------------- mode

pub fn set_mode(m: &str) {
    *app().mode.borrow_mut() = m.to_string();
    body_toggle("starting", false);
    body_toggle("mode-bar", m == "bar");
    body_toggle("mode-full", m == "full");
    body_toggle("mode-face", m == "face");
    if let Api::Demo(d) = &app().api {
        d.borrow_mut().set_mode(m);
    }
}

/// Open the full dashboard; `greet`: say hello (and the briefing, the first time today).
pub async fn expand(greet: bool) {
    if mode() == "full" {
        return;
    }
    crate::faceid::open(greet).await; // his owner's face first, if Face ID is on
    crate::render::scroll_chat();
}

/// "Hello, sir", and the day's briefing the first time today.
pub async fn welcome() {
    let g = call("greeting", vec![]).await;
    let st = el("#orbState");
    st.set_text_content(Some(&g.str("text")));
    let _ = st.class_list().add_1("greet");
    let say = if g.on("brief") { g.str("brief") } else { g.str("text") };
    crate::talk::speak(say, g.str("lang")); // first time today: the briefing (it is also in the chat)
    timeout(3500, || {
        let _ = el("#orbState").class_list().remove_1("greet");
        crate::talk::set_orb_label("");
    });
    if g.on("brief") {
        tick().await;
        crate::render::scroll_chat();
    }
    let (locked, has_pin) = { let s = state(); (s.on("locked"), s.on("has_pin")) };
    if !locked && has_pin {
        timeout(300, || focus("#chatInput"));
    }
    crate::render::scroll_chat();
}

pub async fn collapse() {
    call("collapse", vec![]).await;
    set_mode("bar");
}

pub async fn voice_unlocked(say_it: bool) {
    tick().await;
    expand(false).await;
    if say_it {
        crate::talk::speak("Welcome back, sir.".into(), "en".into());
    } else {
        crate::talk::toast("Welcome back, sir. · Bon retour, monsieur.");
    }
}

/// What ultron.exe calls on the page: window.ultron.hotkey/listen/wake/intruder and window.setMode.
fn expose_hooks() {
    let ultron = js_sys::Object::new();
    let set = |name: &str, f: JsValue| {
        let _ = js_sys::Reflect::set(&ultron, &JsValue::from_str(name), &f);
    };
    set("hotkey", Closure::<dyn FnMut()>::new(|| spawn(async {
        expand(true).await;
        focus("#chatInput");
    })).into_js_value());
    set("listen", Closure::<dyn FnMut()>::new(|| spawn(crate::talk::listen(false))).into_js_value());
    // "Ultron" was heard (pushed by ultron.exe right away)
    set("wake", Closure::<dyn FnMut(JsValue)>::new(|p: JsValue| {
        let p = json_of(&p);
        spawn(async move {
            if p.on("unlocked") {
                voice_unlocked(!p.on("text")).await;
            }
            if p.str("mode") == "command" && p.on("text") {
                if mode() == "bar" {
                    crate::render::set_bar_status("Thinking…");
                }
                crate::talk::send(p.str("text"), "voice").await;
                crate::render::set_bar_status("");
            } else {
                crate::talk::listen(true).await;
            }
        });
    }).into_js_value());
    // "Ultron" was heard while he waits for the face
    set("face", Closure::<dyn FnMut()>::new(|| spawn(crate::faceid::open(false))).into_js_value());
    // an unknown voice: shut the dashboard; after the last strike open it locked (PIN only)
    set("intruder", Closure::<dyn FnMut(JsValue)>::new(|p: JsValue| {
        let p = json_of(&p);
        spawn(async move {
            crate::talk::stop_speaking().await;
            crate::talk::beep(220.0);
            tick().await;
            if p.on("final") {
                expand(false).await;
                tick().await;
                crate::talk::toast(&format!("Voice not recognised {} times. PIN required. · Voix non reconnue, code PIN requis.", p.str("strikes")));
            } else {
                if mode() == "full" {
                    collapse().await;
                }
                crate::render::set_bar_status(&format!("Unknown voice · {}/{}", p.str("strikes"), p.str("max")));
            }
        });
    }).into_js_value());
    set_global("ultron", &ultron);
    set_global("setMode", &Closure::<dyn FnMut(String)>::new(|m: String| set_mode(&m)).into_js_value());
}

fn json_of(v: &JsValue) -> Value {
    js_sys::JSON::stringify(v).ok().and_then(|s| s.as_string()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

// ------------------------------------------------------------------------------------------------- the refresh

/// Ask ultron.exe for everything on screen and redraw what changed.
pub async fn tick() {
    let after = app().last_msg_id.get();
    let s = match app().api.try_call("get_state", vec![json!(after)]).await {
        Ok(Value::Object(m)) => Value::Object(m),
        Ok(_) => return,
        Err(e) => return log_error(&format!("get_state: {e}")),
    };
    *app().state.borrow_mut() = s.clone();
    let m = s.str("mode");
    if !m.is_empty() && m != mode() {
        set_mode(&m);
        if m == "face" {
            crate::faceid::started();
        }
    }
    crate::render::render_all(&s);
    for ev in s.list("events") {
        on_event(ev);
    }
}

/// A timer or reminder went off.
fn on_event(ev: &Value) {
    crate::face::about(match ev.str("type").as_str() { "timer_done" | "reminder" => "reminder", "calendar" => "calendar", _ => "" });
    crate::talk::chime();
    crate::talk::toast(&ev.str("text"));
    crate::talk::speak(ev.str("text"), ev.str("lang"));
    replay(&el("#bar"), "alert");
}
