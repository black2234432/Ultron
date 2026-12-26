//! The Rust router must answer exactly like the Python one (app/router.py).
//! tests/golden/router.json holds what Python said and did for 465 phrases (make_golden.py makes it).
use chrono::{Duration, Local, NaiveDateTime, TimeZone};
use serde_json::{json, Value};
use std::cell::RefCell;
use ultron_core::router::{self, Context, Volume};

fn wall(d: &NaiveDateTime) -> String {
    d.format("%Y-%m-%d %H:%M:%S").to_string()
}
fn epoch(d: NaiveDateTime) -> f64 {
    Local.from_local_datetime(&d).earliest().unwrap().timestamp() as f64
}

/// The same fake as `Fake` in make_golden.py.
struct FakeCtx {
    now: NaiveDateTime,
    calls: RefCell<Vec<Value>>,
}

impl FakeCtx {
    fn c(&self, v: Value) {
        self.calls.borrow_mut().push(v);
    }
}

impl Context for FakeCtx {
    fn now(&self) -> NaiveDateTime {
        self.now
    }
    fn add_timer(&self, seconds: f64, label: &str, lang: &str) {
        self.c(json!(["add_timer", seconds, label, lang]));
    }
    fn add_reminder(&self, text: &str, due: NaiveDateTime, lang: &str) {
        self.c(json!(["add_reminder", text, wall(&due), lang]));
    }
    fn add_objective(&self, text: &str) {
        self.c(json!(["add_objective", text]));
    }
    fn remember(&self, fact: &str) {
        self.c(json!(["remember", fact]));
    }
    fn open_target(&self, name: &str) -> Option<String> {
        self.c(json!(["open_target", name]));
        match name.to_lowercase().trim() {
            "chrome" => Some("Chrome".into()),
            "spotify" => Some("Spotify".into()),
            "notepad" => Some("Notepad".into()),
            "youtube" => Some("YouTube".into()),
            _ => None,
        }
    }
    fn open_url(&self, url: &str) {
        self.c(json!(["open_url", url]));
    }
    fn lock(&self) {
        self.c(json!(["lock"]));
    }
    fn stop_speaking(&self) {
        self.c(json!(["stop_speaking"]));
    }
    fn log(&self, kind: &str, text: &str) {
        self.c(json!(["log", kind, text]));
    }
    fn play_music(&self, query: &str, kind: Option<&str>, by: Option<&str>, mine: bool) -> Value {
        self.c(json!(["play_music", query, kind, by, mine]));
        if query.to_lowercase() == "nothingfound" {
            return json!({"ok": false, "error": "not_found"});
        }
        json!({"ok": true, "name": query, "by": by.unwrap_or(""), "kind": kind.unwrap_or("track"), "mine": mine})
    }
    fn music(&self, cmd: &str, value: Option<bool>) -> Value {
        self.c(json!(["music", cmd, value]));
        if cmd == "now" {
            return json!({"ok": true, "track": "Get Lucky", "artist": "Daft Punk"});
        }
        json!({"ok": true, "track": "Get Lucky"})
    }
    fn set_volume(&self, v: Volume) -> Value {
        let (level, delta, mute) = match v {
            Volume::Level(l) => (json!(l), Value::Null, Value::Null),
            Volume::Delta(d) => (Value::Null, json!(d), Value::Null),
            Volume::Mute(m) => (Value::Null, Value::Null, json!(m)),
        };
        self.c(json!(["set_volume", level, delta, mute]));
        json!({"ok": true, "level": level})
    }
    fn pc_command(&self, cmd: &str, target: Option<&str>) -> Value {
        self.c(json!(["pc_command", cmd, target]));
        match target.unwrap_or("").to_lowercase().as_str() {
            "explorer" => json!({"ok": false, "error": "protected", "name": "File Explorer"}),
            "youtube" => json!({"ok": false, "error": "website", "name": "YouTube"}),
            "notepad" => json!({"ok": false, "error": "not_running", "name": "Notepad"}),
            "zzz" => json!({"ok": false, "error": "unknown"}),
            _ => json!({"ok": true, "name": target}),
        }
    }
    fn web_search(&self, query: &str, lang: &str) -> Value {
        self.c(json!(["web_search", query, lang]));
        json!({"ok": true})
    }
    fn open_last_search(&self) -> Option<String> {
        self.c(json!(["open_last_search"]));
        Some("https://duckduckgo.com/?q=x".into())
    }
    fn weather(&self, place: Option<&str>, lang: &str) -> Value {
        self.c(json!(["weather", place, lang]));
        if place.map(str::to_lowercase).as_deref() == Some("atlantis") {
            return json!({"ok": false, "error": "not_found"});
        }
        let names: Vec<String> = match place { Some(p) => vec![p.into()], None => vec!["Rabat".into(), "Salé".into()] };
        let cities: Vec<Value> = names.into_iter().map(|n| json!({"name": n, "temp": 20, "desc_en": "Clear sky", "desc_fr": "Ciel dégagé",
            "tomorrow_min": 11, "tomorrow_max": 22, "tomorrow_en": "Rain", "tomorrow_fr": "Pluie"})).collect();
        json!({"ok": true, "cities": cities})
    }
    fn phone_send(&self, text: &str) -> Value {
        self.c(json!(["phone_send", text]));
        if text.is_empty() { json!({"ok": false, "error": "empty"}) } else { json!({"ok": true}) }
    }
    fn phone_ring(&self) -> Value {
        self.c(json!(["phone_ring"]));
        json!({"ok": true})
    }
    fn last_reply(&self) -> Option<String> {
        self.c(json!(["last_reply"]));
        Some("The last answer".into())
    }
    fn calendar_events(&self, start: NaiveDateTime, end: NaiveDateTime) -> Value {
        self.c(json!(["calendar_events", wall(&start), wall(&end)]));
        json!({"ok": true, "source": "google", "events": [
            {"title": "Dentist", "start": epoch(start + Duration::hours(1)), "all_day": false},
            {"title": "Holiday", "start": epoch(start), "all_day": true}]})
    }
    fn calendar_add(&self, title: &str, start: NaiveDateTime, end: Option<NaiveDateTime>, all_day: bool, lang: &str) -> Value {
        self.c(json!(["calendar_add", title, wall(&start), end.as_ref().map(wall), all_day, lang]));
        json!({"ok": true})
    }
    fn briefing(&self, lang: &str) -> String {
        self.c(json!(["briefing", lang]));
        format!("BRIEF-{lang}")
    }
}

/// Python writes 1.0 as 1.0 and Rust json as 1.0 too, but 60 (int) vs 60.0 (float) differ: compare numbers as f64.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-9,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

#[test]
fn rust_router_answers_like_python() {
    let golden: Value = serde_json::from_str(include_str!("golden/router.json")).unwrap();
    let now = NaiveDateTime::parse_from_str(golden["now"].as_str().unwrap(), "%Y-%m-%d %H:%M:%S").unwrap();
    let cases = golden["cases"].as_array().unwrap();
    let mut bad = vec![];
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let ctx = FakeCtx { now, calls: RefCell::new(vec![]) };
        let got = router::route(text, &ctx).map(|r| json!({"reply": r.reply, "lang": r.lang, "actions": r.actions, "silent": r.silent}));
        let got = json!({"result": got, "calls": ctx.calls.into_inner()});
        let mut want = json!({"result": case["result"], "calls": case["calls"]});
        // the Python version only knew Windows; Ultron names the system he is on
        if let Some(r) = want["result"]["reply"].as_str().filter(|r| r.contains("File Explorer")) { want["result"]["reply"] = json!(r.replace("Windows", ultron_core::platform::NAME)) }
        if !same(&got, &want) {
            bad.push(format!("{text:?}\n   python: {want}\n   rust:   {got}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} phrases differ:\n{}", bad.len(), cases.len(), bad.join("\n"));
    assert!(cases.len() > 400);
}

#[test]
fn parsers() {
    let now = NaiveDateTime::parse_from_str("2026-03-10 14:05:00", "%Y-%m-%d %H:%M:%S").unwrap();
    assert_eq!(router::parse_volume("mets le volume à 30 %"), Some(Volume::Level(30)));
    assert_eq!(router::parse_volume("turn it down a bit"), Some(Volume::Delta(-5)));
    let p = router::parse_play("play my Focus playlist").unwrap();
    assert_eq!((p.query.as_str(), p.kind, p.mine), ("Focus", Some("playlist"), true));
    let w = router::parse_when("tomorrow at 3pm for 2 hours", now).unwrap();
    assert_eq!(wall(&w.start), "2026-03-11 15:00:00");
    assert_eq!(wall(&w.end.unwrap()), "2026-03-11 17:00:00");
    assert_eq!(router::parse_place("weather in New York today").as_deref(), Some("New York"));
}
