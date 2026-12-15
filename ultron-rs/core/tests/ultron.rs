//! The dashboard's calls, end to end, on a temporary Ultron folder (no internet needed).
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use ultron_core::{autostart, Ultron};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
/// Made by the Python version (argon2-cffi) for the PIN "2468".
const PY_HASH: &str = "$argon2id$v=19$m=65536,t=3,p=4$wEnYAVbopB0RgK6RkiX33A$L6fpj0r940cBiF6WTXxrF6VrKaOpmZLQPXrGrtEggL0";

fn setup() -> (tempfile::TempDir, Arc<Ultron>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    let u = Ultron::new(dir.path(), &dir.path().join("Ultron.exe")).unwrap();
    u.weather().set_cities(vec![json!({"name": "Rabat", "temp": 17, "desc_en": "Partly cloudy", "desc_fr": "Partiellement nuageux"})]);
    (dir, u)
}

fn call(u: &Ultron, m: &str, args: Value) -> Value {
    u.call(m, args.as_array().unwrap()).unwrap()
}

#[test]
fn state_has_everything_the_dashboard_reads() {
    let (_d, u) = setup();
    let st = call(&u, "get_state", json!([0]));
    for k in ["now", "mode", "locked", "has_pin", "timers", "objectives", "reminders", "messages", "events", "weather",
              "searches", "activity", "calendar", "phone", "music", "volume", "brain", "voice", "listen", "guard",
              "memory_count", "system", "speak", "sounds", "pin_blocked_for", "max_strikes"] {
        assert!(st.get(k).is_some(), "missing {k}");
    }
    assert_eq!(st["has_pin"], false);
    assert_eq!(st["weather"]["cities"][0]["name"], "Rabat");
    assert!(u.call("no_such_thing", &[]).is_err());
}

#[test]
fn pin_from_the_python_version_still_works() {
    let (_d, u) = setup();
    u.store().set_setting("pin_hash", PY_HASH);
    call(&u, "lock", json!([]));
    assert_eq!(call(&u, "get_state", json!([0]))["locked"], true);
    assert_eq!(call(&u, "send_message", json!(["hi"]))["error"], "locked");
    let wrong = call(&u, "unlock", json!(["1111"]));
    assert_eq!(wrong["error"], "wrong");
    assert_eq!(wrong["left"], 4);
    assert_eq!(call(&u, "unlock", json!(["2468"]))["ok"], true);
}

#[test]
fn new_pin_and_lockout() {
    let (_d, u) = setup();
    assert!(call(&u, "set_pin", json!(["12"]))["error"].as_str().unwrap().contains("4-8 digits"));
    assert_eq!(call(&u, "set_pin", json!(["9753"]))["ok"], true);
    assert!(u.store().get_setting("pin_hash").unwrap().starts_with("$argon2id$v=19$m=65536,t=3,p=4$"));
    call(&u, "lock", json!([]));
    for left in (1..=4).rev() {
        assert_eq!(call(&u, "unlock", json!(["0000"]))["left"], left);
    }
    let blocked = call(&u, "unlock", json!(["0000"]));
    assert_eq!(blocked["error"], "blocked");
    assert_eq!(call(&u, "unlock", json!(["9753"]))["error"], "blocked");    // even the right PIN waits 60 s
    assert!(call(&u, "get_state", json!([0]))["pin_blocked_for"].as_f64().unwrap() > 50.0);
}

#[test]
fn timers_objectives_reminders() {
    let (_d, u) = setup();
    call(&u, "quick_timer", json!([5]));
    let st = call(&u, "get_state", json!([0]));
    assert_eq!(st["timers"][0]["label"], "5 min timer");
    let id = st["timers"][0]["id"].clone();
    call(&u, "cancel_timer", json!([id]));
    assert!(call(&u, "get_state", json!([0]))["timers"].as_array().unwrap().is_empty());

    u.add_timer(0.0, "Tea timer", "en");
    u.store().add_reminder("Drink water", ultron_core::storage::now() - 1.0, "fr");
    let st = call(&u, "get_state", json!([0]));
    let texts: Vec<&str> = st["events"].as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap()).collect();
    assert!(texts.contains(&"Sir, your tea timer is done."));
    assert!(texts.contains(&"Rappel, monsieur : Drink water."));
    assert!(call(&u, "get_state", json!([0]))["events"].as_array().unwrap().is_empty()); // each event once

    call(&u, "add_objective", json!(["Finish chapter 4"]));
    call(&u, "add_objective", json!(["   "]));
    let objs = call(&u, "get_state", json!([0]))["objectives"].clone();
    assert_eq!(objs.as_array().unwrap().len(), 1);
    call(&u, "toggle_objective", json!([objs[0]["id"]]));
    assert_eq!(call(&u, "get_state", json!([0]))["objectives"][0]["done"], 1);
}

#[test]
fn briefing_once_a_day_and_on_demand() {
    let (_d, u) = setup();
    call(&u, "add_objective", json!(["Finish chapter 4"]));
    let g = call(&u, "greeting", json!([]));
    let brief = g["brief"].as_str().unwrap();
    assert!(brief.contains("In Rabat it's 17 degrees, partly cloudy.") && brief.contains("One objective is open: Finish chapter 4."));
    assert_eq!(u.store().last_reply().unwrap(), brief);
    let again = call(&u, "greeting", json!([]));
    assert_eq!(again["brief"], Value::Null);
    assert_eq!(again["text"], "Hello, sir.");

    let r = call(&u, "send_message", json!(["Ultron, fais-moi le point"]));
    assert_eq!(r["action"], "briefing");
    assert!(r["reply"].as_str().unwrap().contains("À Rabat, il fait 17 degrés"));
    let r = call(&u, "send_message", json!(["Ultron"]));
    assert_eq!(r["reply"], "Yes, sir?");
}

#[test]
fn settings_and_start_with_windows() {
    let (d, u) = setup();
    std::env::set_var("APPDATA", d.path().join("Roaming"));
    let s = call(&u, "settings_get", json!([]));
    assert_eq!(s["speak"], true);
    assert_eq!(s["briefing"], true);
    assert_eq!(call(&u, "settings_set", json!(["sounds", false]))["ok"], true);
    assert_eq!(call(&u, "get_state", json!([0]))["sounds"], false);
    assert_eq!(call(&u, "settings_set", json!(["brief_time", "6:45"]))["settings"]["brief_time"], "06:45");
    assert_eq!(call(&u, "settings_set", json!(["brief_time", "late"]))["error"], "bad_value");
    assert_eq!(call(&u, "settings_set", json!(["lock_on_start", true]))["error"], "no_pin");
    // the same prefs.json the Python version reads
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(d.path().join("data/prefs.json")).unwrap()).unwrap();
    assert_eq!(saved["sounds"], false);

    let r = call(&u, "settings_set", json!(["autostart", true]));
    if cfg!(windows) {
        assert_eq!(r["ok"], true);
        assert!(autostart::is_on());
        call(&u, "settings_set", json!(["autostart", false]));
        assert!(!autostart::is_on());
    } else {
        assert_eq!(r["error"], "windows_only");
    }
}

#[test]
fn launcher_script() {
    let s = autostart::script(Path::new(r"C:\Ultron\Ultron.exe"), Path::new(r"C:\Ultron"));
    assert_eq!(s, "Set sh = CreateObject(\"WScript.Shell\")\r\nsh.CurrentDirectory = \"C:\\Ultron\"\r\nsh.Run \"\"\"C:\\Ultron\\Ultron.exe\"\"\", 0, False\r\n");
}

#[test]
fn links_are_a_fixed_list() {
    let (_d, mut u) = setup();
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    Arc::get_mut(&mut u).unwrap().opener = Box::new(move |t| rec.lock().unwrap().push(t.to_string()));
    call(&u, "open_link", json!(["botfather"]));
    call(&u, "open_link", json!(["https://evil.example"]));
    call(&u, "open_source", json!(["javascript:alert(1)"]));
    call(&u, "open_source", json!(["https://www.hespress.com"]));
    assert_eq!(*opened.lock().unwrap(), vec!["https://t.me/BotFather", "https://www.hespress.com"]);
}

#[test]
fn parts_not_rebuilt_yet_answer_calmly() {
    let (_d, u) = setup();
    assert_eq!(call(&u, "say", json!(["Hello", "en"])), json!(false));
    assert_eq!(call(&u, "spotify_status", json!([]))["connected"], false);
    assert_eq!(call(&u, "phone_connect", json!(["x"]))["ok"], false);
    assert_eq!(call(&u, "listen_status", json!([]))["state"], "idle");
}
