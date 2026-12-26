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

    // (Linux and the Mac: this run's own home, not the owner's)
    #[cfg(unix)]
    unsafe { std::env::set_var("HOME", d.path()); std::env::remove_var("XDG_CONFIG_HOME") }
    let r = call(&u, "settings_set", json!(["autostart", true]));
    assert_eq!(r["ok"], true);
    assert!(autostart::is_on());
    call(&u, "settings_set", json!(["autostart", false]));
    assert!(!autostart::is_on());
}

#[test]
#[cfg(windows)]
fn launcher_script() {
    let s = autostart::script(Path::new(r"C:\Ultron\Ultron.exe"), Path::new(r"C:\Ultron"));
    assert_eq!(s, "Set sh = CreateObject(\"WScript.Shell\")\r\nsh.CurrentDirectory = \"C:\\Ultron\"\r\nsh.Run \"\"\"C:\\Ultron\\Ultron.exe\"\" --bar\", 1, False\r\n");
}

#[test]
fn links_are_a_fixed_list() {
    let (_d, u) = setup();
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    u.set_opener(Box::new(move |t| rec.lock().unwrap().push(t.to_string())));
    call(&u, "open_link", json!(["botfather"]));
    call(&u, "open_link", json!(["https://evil.example"]));
    call(&u, "open_source", json!(["javascript:alert(1)"]));
    call(&u, "open_source", json!(["https://www.hespress.com"]));
    assert_eq!(*opened.lock().unwrap(), vec!["https://t.me/BotFather", "https://www.hespress.com"]);
}

#[test]
fn set_up_windows_answer_calmly() {
    let (_d, u) = setup();
    assert_eq!(call(&u, "spotify_status", json!([]))["connected"], false);
    assert_eq!(call(&u, "phone_connect", json!(["x"]))["ok"], false);
    assert_eq!(call(&u, "listen_status", json!([]))["state"], "idle");
}

fn recorder(u: &Arc<Ultron>) -> Arc<Mutex<Vec<String>>> {
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    u.set_opener(Box::new(move |t| rec.lock().unwrap().push(t.to_string())));
    opened
}

#[test]
fn typed_commands_work_end_to_end() {
    let (_d, u) = setup();
    let opened = recorder(&u);
    let say = |text: &str| call(&u, "send_message", json!([text]));

    let r = say("Ultron, mets un minuteur de 10 minutes");
    assert_eq!((r["reply"].as_str().unwrap(), r["action"].as_str().unwrap(), r["lang"].as_str().unwrap()),
               ("C'est fait, monsieur. Minuteur réglé sur 10 minutes.", "timer 10:00", "fr"));
    let st = call(&u, "get_state", json!([0]));
    assert_eq!(st["timers"][0]["label"], "minuteur de 10 minutes");

    say("add objective: finish the report");
    say("remind me in 2 hours to call mom");
    say("remember that my sister is called Lina");
    let st = call(&u, "get_state", json!([0]));
    assert_eq!(st["objectives"][0]["text"], "finish the report");
    assert_eq!(st["reminders"][0]["text"], "call mom");
    let due = st["reminders"][0]["due"].as_f64().unwrap() - st["now"].as_f64().unwrap();
    assert!((7190.0..7210.0).contains(&due), "{due}");
    assert_eq!(st["memory_count"], 1);

    // apps from config/apps.yaml, and music through Spotify's own search
    assert_eq!(say("open Chrome")["reply"], "Chrome is open, sir.");
    assert_eq!(say("ouvre youtube")["reply"], "YouTube est ouvert, monsieur.");
    assert!(say("open my flux capacitor")["reply"].as_str().unwrap().contains("config/apps.yaml"));
    let r = say("ouvre spotify et mets ma playlist Focus");
    assert_eq!(r["action"], "launched Spotify · Spotify search");
    assert_eq!(*opened.lock().unwrap(), vec!["chrome", "https://www.youtube.com", "spotify:", "spotify:search:Focus"]);
    // calendar without Google: kept as a reminder, read back from the reminders
    let r = say("add dentist tomorrow at 10:00 to my calendar");
    assert!(r["reply"].as_str().unwrap().starts_with("Google Calendar isn't connected yet, sir, so I've kept it as a reminder: Dentist, tomorrow at 10:00."));
    assert!(say("what do i have tomorrow")["reply"].as_str().unwrap().contains("Dentist at 10:00"));
    // no phone linked yet: says how to link it
    assert!(say("send it to my phone")["reply"].as_str().unwrap().starts_with("Your phone isn't connected yet, sir."));
    // lock: only with a PIN
    call(&u, "set_pin", json!(["2468"]));
    assert_eq!(say("lock")["action"], "locked");
    assert_eq!(call(&u, "get_state", json!([0]))["locked"], true);
}

#[test]
fn the_brain_answers_the_rest() {
    use ultron_core::brain::{Engine, Gen, Msg};
    struct Fake;
    impl Engine for Fake {
        fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
            Ok(format!("Tokyo, sir. ({} messages, memory: {})", m.len(), m[0].content.contains("- likes tea")))
        }
    }
    let (d, u) = setup();
    let st = call(&u, "get_state", json!([0]));
    assert_eq!((st["brain"]["status"].as_str().unwrap(), st["brain"]["model"].as_str().unwrap()),
               ("not_installed", "qwen2.5-3b-instruct-q4_k_m"));
    let r = call(&u, "send_message", json!(["what's the capital of Japan?"]));
    assert!(r["reply"].as_str().unwrap().starts_with("My brain isn't installed yet, sir."));
    assert_eq!(r["action"], Value::Null);

    std::fs::create_dir_all(d.path().join("models")).unwrap();
    std::fs::write(d.path().join("models/qwen2.5-3b-instruct-q4_k_m.gguf"), b"x").unwrap();
    let u = Ultron::new(d.path(), &d.path().join("Ultron.exe")).unwrap();
    u.store().remember("likes tea");
    u.brain().load(Box::new(|_, _, _| Ok(Box::new(Fake))));
    assert_eq!(call(&u, "get_state", json!([0]))["brain"]["status"], "ready");
    let r = call(&u, "send_message", json!(["Ultron, what's the capital of Japan?"]));
    // system prompt + the earlier exchange + the time and language note + this question (stored with "Ultron,", asked without)
    assert_eq!(r["reply"], "Tokyo, sir. (6 messages, memory: true)");
}

#[test]
fn the_dashboard_makes_ultron_speak() {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use ultron_core::voice::{Player, Tts};
    struct Said(Arc<Mutex<Vec<String>>>);
    impl Tts for Said {
        fn languages(&self) -> Vec<String> { vec!["en".into(), "fr".into()] }
        fn load(&mut self, _: &str) -> anyhow::Result<()> { Ok(()) }
        fn synth(&mut self, text: &str, lang: &str, _: f32, out: &mut dyn FnMut(Vec<f32>, u32) -> bool) -> anyhow::Result<()> {
            self.0.lock().unwrap().push(format!("{lang}: {text}"));
            out(vec![0.2; 2205], 22050);
            Ok(())
        }
    }
    struct Quiet;
    impl Player for Quiet {
        fn push(&self, _: Vec<f32>) {}
        fn clear(&self) {}
        fn busy(&self) -> bool { false }
        fn level(&self) -> f32 { 0.25 }
        fn close_if_idle(&self, _: f32) {}
    }
    let (_d, u) = setup();
    let st = call(&u, "get_state", json!([0]));
    assert_eq!(st["voice"]["status"], "idle");
    assert_eq!(call(&u, "say", json!(["Hello", "en"])), json!(false), "before the voice is loaded: the browser speaks");

    let said = Arc::new(Mutex::new(Vec::new()));
    let s2 = said.clone();
    u.voice().set_loader(Box::new(move |models: &BTreeMap<String, PathBuf>| {
        assert!(models["en"].ends_with("models/voices/en_GB-alan-medium.onnx"), "{:?}", models["en"]);
        assert!(models["fr"].ends_with("models/voices/fr_FR-tom-medium.onnx"));
        let p: Arc<dyn Player> = Arc::new(Quiet);
        Ok((Box::new(Said(s2)) as Box<dyn Tts>, p))
    }));
    u.voice().start();
    let t = std::time::Instant::now();
    while call(&u, "get_state", json!([0]))["voice"]["status"] != "ready" {
        assert!(t.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(call(&u, "say", json!(["Il est 14:30, **monsieur**", "fr"])), json!(true));
    while said.lock().unwrap().is_empty() {
        assert!(t.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(said.lock().unwrap()[0], "fr: Il est 14 heures 30, monsieur");
    assert_eq!(call(&u, "voice_level", json!([]))["level"], 0.25);
    assert_eq!(call(&u, "stop_speaking", json!([])), Value::Null);
}

#[test]
fn locked_means_locked() {
    let (_d, u) = setup();
    u.store().add_objective("secret plan");
    assert_eq!(call(&u, "set_pin", json!(["9753"]))["ok"], true);
    call(&u, "lock", json!([]));
    // nothing private is sent, and nothing can be changed, until the PIN
    let st = call(&u, "get_state", json!([0]));
    for k in ["objectives", "reminders", "searches", "activity", "messages"] {
        assert_eq!(st[k], json!([]), "{k} while locked");
    }
    for m in ["add_objective", "delete_objective", "settings_set", "voiceid_begin", "voiceid_forget", "phone_test",
              "open_data_folder", "spotify_disconnect", "phone_disconnect", "calendar_disconnect", "quick_timer"] {
        assert_eq!(call(&u, m, json!(["x"]))["error"], "locked", "{m}");
    }
    assert!(call(&u, "voice_level", json!([])).get("level").is_some()); // the orb still moves
    assert_eq!(call(&u, "unlock", json!(["9753"]))["ok"], true);
    assert_eq!(call(&u, "get_state", json!([0]))["objectives"][0]["text"], "secret plan");
}

#[test]
fn ai_keys_and_status_for_the_dashboard() {
    let (d, u) = setup();
    std::env::remove_var("OPENAI_API_KEY");
    std::env::remove_var("ANTHROPIC_API_KEY");
    std::env::remove_var("XAI_API_KEY");
    let st = call(&u, "ai_status", json!([]));
    let ids: Vec<&str> = st["order"].as_array().unwrap().iter().map(|v| v["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["chatgpt", "claude", "grok", "local"]);
    assert_eq!(st["order"][0]["state"], "no_key");
    assert_eq!(st["order"][0]["model"], "chat-latest");
    assert_eq!(st["order"][1]["model"], "claude-opus-5-5");
    assert_eq!(st["order"][2]["state"], "no_key");
    assert_eq!(st["order"][2]["label"], "Grok");
    assert_eq!(st["order"][3]["state"], "not_installed");
    assert_eq!(st["next"], "local");
    assert_eq!(call(&u, "get_state", json!([0]))["brain"]["next"], "local");

    assert_eq!(call(&u, "ai_set_key", json!(["chatgpt", "nope"]))["error"], "bad_key");
    let ok = call(&u, "ai_set_key", json!(["claude", "sk-ant-api03-xxxxxxxxxxxxxxxxxxxxxxxx"]));
    assert_eq!(ok["ok"], true);
    assert_eq!(ok["ai"]["order"][1]["state"], "ready");
    assert_eq!((ok["ai"]["next"].as_str(), ok["ai"]["local_only"].as_bool()), (Some("local"), Some(true))); // "Local only" is on at first
    call(&u, "settings_set", json!(["local_only", false]));
    assert_eq!(call(&u, "ai_status", json!([]))["next"], "claude");
    // the key never comes back to the dashboard
    assert!(!ok.to_string().contains("xxxxxxxx"));
    assert!(std::fs::read_to_string(d.path().join("secrets").join("ai.json")).unwrap().contains("sk-ant-api03-"));
    assert_eq!(call(&u, "ai_test", json!(["chatgpt"]))["error"], "no_key");
    // Grok's key goes in the same private file and is never shown either
    let g = call(&u, "ai_set_key", json!(["grok", "xai-yyyyyyyyyyyyyyyyyyyyyyyy"]));
    assert_eq!(g["ok"], true);
    assert_eq!(g["ai"]["order"][2]["state"], "ready");
    assert!(!g.to_string().contains("yyyyyyyy"));
    assert!(std::fs::read_to_string(d.path().join("secrets").join("ai.json")).unwrap().contains("xai-"));

    // locked: no key changes
    u.store().set_setting("pin_hash", PY_HASH);
    call(&u, "lock", json!([]));
    assert_eq!(call(&u, "ai_set_key", json!(["claude", ""]))["error"], "locked");
}
