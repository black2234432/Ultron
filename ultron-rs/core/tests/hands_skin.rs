//! "Use my PC to ..." and "change the dashboard ...", from the chat to the result, with a pretend internet and a pretend screen.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::hands::{Click, Item, Maker, Screen, View};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// ChatGPT, answering from a list; keeps what it was sent.
#[derive(Default)]
struct Gpt {
    answers: Mutex<VecDeque<String>>,
    asked: Mutex<Vec<String>>,
}
impl Http for Gpt {
    fn request(&self, r: &Req) -> Result<(u16, Value), Offline> {
        if !r.url.contains("chat/completions") {
            return Err(Offline("no internet in tests".into()));
        }
        self.asked.lock().push(format!("{r:?}"));
        let text = self.answers.lock().pop_front().unwrap_or_else(|| r#"{"do":"wait"}"#.into());
        Ok((200, json!({"choices": [{"message": {"content": text}}], "usage": {"total_tokens": 10}})))
    }
}

type Log = Arc<Mutex<Vec<String>>>;
struct Desk {
    log: Log,
    view: View,
}
impl Screen for Desk {
    fn look(&mut self) -> Result<View, String> {
        Ok(self.view.clone())
    }
    fn click(&mut self, n: usize, _: Click) -> Result<(), String> {
        self.log.lock().push(format!("click {}", self.view.items[n].name));
        Ok(())
    }
    fn type_text(&mut self, _: Option<usize>, text: &str, _: bool) -> Result<(), String> {
        self.log.lock().push(format!("type {text}"));
        Ok(())
    }
    fn keys(&mut self, k: &[u8]) -> Result<(), String> {
        self.log.lock().push(format!("keys {k:?}"));
        Ok(())
    }
    fn scroll(&mut self, _: Option<usize>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn settle(&self, ms: u64) {
        // 10 times faster than real; a task of 30 "wait" steps still lasts 6 s, longer than a slow PC needs to say "stop"
        std::thread::sleep(Duration::from_millis(ms / 10));
    }
}

struct Kit {
    _dir: tempfile::TempDir,
    u: Arc<Ultron>,
    gpt: Arc<Gpt>,
    log: Log,
}

fn kit(answers: &[&str]) -> Kit {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    let gpt = Arc::new(Gpt::default());
    gpt.answers.lock().extend(answers.iter().map(|s| s.to_string()));
    let u = Ultron::with_http(dir.path(), &dir.path().join("Ultron.exe"), gpt.clone()).unwrap();
    let log: Log = Default::default();
    let l = log.clone();
    u.set_opener(Box::new(move |t| l.lock().push(format!("open {t}"))));
    let l = log.clone();
    u.hands().set_maker(Maker {
        screen: Box::new(move || {
            let item = |role: &str, name: &str| Item { role: role.into(), name: name.into(), enabled: true, ..Default::default() };
            let secret = Item { value: "hunter2".into(), password: true, ..item("edit", "Password") };
            Ok(Box::new(Desk { log: l.clone(), view: View { app: "notepad.exe".into(), title: "Notes".into(), items: vec![item("document", "Text"), item("button", "Delete"), secret] } }))
        }),
        canvas: || Err("no canvas here".into()), esc: || false,
        eyes: || None,
    });
    u.prefs().set("local_only", json!(false));
    u.brain().set_local_only(false);
    Kit { _dir: dir, u, gpt, log }
}

impl Kit {
    fn key(self) -> Self {
        assert_eq!(self.call("ai_set_key", json!(["chatgpt", "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa"]))["ok"], true);
        self
    }
    fn call(&self, m: &str, a: Value) -> Value {
        self.u.call(m, a.as_array().unwrap()).unwrap()
    }
    fn say(&self, text: &str) -> (String, String) {
        let r = self.call("send_message", json!([text]));
        (r["reply"].as_str().unwrap_or("").into(), r["action"].as_str().unwrap_or("").into())
    }
    fn wait(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let t = Instant::now();
        loop {
            let s = self.call("get_state", json!([0]));
            if f(&s) { return s }
            assert!(t.elapsed() < Duration::from_secs(10), "waited too long for {what}: {}", s["hands"]);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn last(&self) -> String {
        self.call("get_state", json!([0]))["messages"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().into()
    }
    fn free(&self) {
        self.wait("the end", |s| s["hands"]["on"] == false);
        std::thread::sleep(Duration::from_millis(60)); // the last message comes right after
    }
}

#[test]
fn asks_once_then_works() {
    let k = kit(&[r#"{"do":"open","app":"notepad"}"#, r#"{"do":"type","n":0,"text":"hello"}"#, r#"{"do":"done","say":"The note is written, sir."}"#]).key();
    let (reply, action) = k.say("Ultron, use my PC to write hello in Notepad");
    assert!(reply.contains("ChatGPT") && reply.contains("Esc") && action == "pc", "{reply}");
    assert!(k.log.lock().is_empty() && k.gpt.asked.lock().is_empty());
    assert_eq!(k.say("yes").1, "using the pc");
    k.free();
    let log = k.log.lock().clone();
    assert!(log[0].starts_with("open ") && log[1] == "type hello", "{log:?}");
    assert_eq!(k.last(), "The note is written, sir.");
    // the AI gets your words and the screen, never what is in a password field
    let sent = k.gpt.asked.lock().join("\n");
    assert!(sent.contains("write hello in Notepad") && sent.contains("Password") && !sent.contains("hunter2"));
    // allowed from now on; the setting turns it off again
    assert_eq!(k.call("settings_get", json!([]))["use_pc"], true);
    k.gpt.answers.lock().push_back(r#"{"do":"done","say":"ok"}"#.into());
    assert_eq!(k.say("utilise mon PC pour écrire une note").1, "using the pc");
    k.free();
    k.call("settings_set", json!(["use_pc", false]));
    assert_eq!(k.say("use my pc to write a note").1, "pc");
    assert!(k.say("no").0.contains("won't touch"));
    assert_ne!(k.say("yes").1, "using the pc"); // the question is over
}

#[test]
fn a_risky_step_waits_for_yes() {
    let click = r#"{"do":"click","n":1}"#;
    let k = kit(&[click, r#"{"do":"fail","say":"You refused, sir."}"#, click, r#"{"do":"done","say":"Deleted, sir."}"#]).key();
    k.call("settings_set", json!(["use_pc", true]));
    k.say("use my pc to clean my notes");
    let s = k.wait("the question", |s| s["hands"]["asking"] == true);
    assert!(s["hands"]["step"].as_str().unwrap().contains("press \"Delete\""));
    assert!(k.log.lock().is_empty());
    assert_eq!(k.say("no").1, "answered");
    k.free();
    assert!(k.log.lock().is_empty() && k.last() == "You refused, sir.");
    assert!(k.gpt.asked.lock().last().unwrap().contains("the owner refused"));
    k.say("use my pc to clean my notes");
    k.wait("the question", |s| s["hands"]["asking"] == true);
    k.say("yes");
    k.free();
    assert_eq!(*k.log.lock(), ["click Delete"]);
}

#[test]
fn stops_when_told_or_locked() {
    let k = kit(&[]).key(); // the AI only ever waits
    k.call("settings_set", json!(["use_pc", true]));
    k.say("use my pc to do something long");
    assert!(k.say("use my pc to do another thing").0.contains("already"));
    assert_eq!(k.say("stop").1, "pc stopped");
    k.free();
    assert!(k.last().contains("I stopped"));
    k.call("set_pin", json!(["1234"]));
    k.say("use my pc to do something long");
    k.wait("the start", |s| s["hands"]["on"] == true);
    k.call("lock", json!([]));
    k.free();
    assert_eq!(k.call("hands_stop", json!([]))["error"], "locked");
    // passwords: refused by the rules, whatever the AI wants
    k.call("unlock", json!(["1234"]));
    k.gpt.answers.lock().extend([r#"{"do":"type","n":2,"text":"secret"}"#.to_string(), r#"{"do":"fail","say":"Type it yourself, sir."}"#.to_string()]);
    k.say("use my pc to log in");
    k.free();
    assert!(k.log.lock().is_empty() && k.last() == "Type it yourself, sir.");
}

#[test]
fn without_an_internet_ai() {
    let k = kit(&[]);
    assert!(k.say("use my pc to write a note").0.contains("internet AIs"));
    assert!(k.say("add a clock widget to the dashboard").0.contains("internet AIs"));
    let rev = |k: &Kit| k.call("get_state", json!([0]))["skin"].as_u64().unwrap();
    let r0 = rev(&k);
    assert_eq!(k.say("make the dashboard blue").1, "dashboard changed");
    assert!(rev(&k) > r0);
    assert_eq!(k.call("skin_get", json!([]))["accent"], "#2b7bff");
    assert!(k.say("cache la carte météo").0.contains("carte météo est masquée"));
    assert!(k.say("undo").0.contains("previous design"));
    assert_eq!(k.call("skin_get", json!([]))["hide"], json!([]));
    k.say("undo");
    assert!(k.say("undo").0.contains("no dashboard change"));
}

#[test]
fn an_ai_designs_the_dashboard() {
    let good = json!({"css": ".card { border-radius: 40px; }", "widgets": [{"id": "clock", "title": "Clock", "place": "left", "html": "<b data-live=\"time\"></b>"}], "say": "A clock, sir."}).to_string();
    // the first answer tries to load something: refused, and the AI is told why
    let k = kit(&[r#"{"css": ".card { background: url(https://evil.example/x.png); }"}"#, &good]).key();
    assert_eq!(k.say("add a clock widget and rounder cards to the dashboard").1, "designing");
    k.wait("the design", |s| s["designing"] == false);
    let s = k.call("skin_get", json!([]));
    assert_eq!((s["css"].as_str(), s["widgets"][0]["id"].as_str()), (Some(".card { border-radius: 40px; }"), Some("clock")));
    assert!(k.last().starts_with("A clock, sir. Say undo"));
    assert!(k.gpt.asked.lock()[1].contains("url( is not allowed"));
    // two bad answers change nothing
    k.gpt.answers.lock().extend(["no".to_string(), "still no".to_string()]);
    k.say("redesign the dashboard");
    k.wait("the design", |s| s["designing"] == false);
    assert!(k.last().contains("changed nothing"));
    assert_eq!(k.call("skin_get", json!([]))["css"], s["css"]);
    assert_eq!(k.call("skin_undo", json!([]))["ok"], true);
    assert_eq!(k.call("skin_get", json!([]))["css"], "");
}
