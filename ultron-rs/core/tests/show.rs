//! "Watch me", then "continue" and "do it again", with a pretend screen, mouse and internet. One test: they share the mouse.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::hands::{Click, Item, Maker, Screen, View};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::show::Input;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct World {
    input: Input,
    view: View,
    log: Vec<String>,
    /// how many times the mouse was looked at
    looks: usize,
    /// how long reading the window takes, in ms
    slow: u64,
}
static WORLD: Mutex<Option<World>> = Mutex::new(None);
fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    f(WORLD.lock().as_mut().unwrap())
}

#[derive(Default)]
struct Gpt {
    answers: Mutex<VecDeque<String>>,
    asked: Mutex<Vec<String>>,
}
impl Http for Gpt {
    fn request(&self, r: &Req) -> Result<(u16, Value), Offline> {
        if !r.url.contains("chat/completions") { return Err(Offline("no internet in tests".into())) }
        self.asked.lock().push(format!("{r:?}"));
        let text = self.answers.lock().pop_front().unwrap_or_else(|| r#"{"do":"wait"}"#.into());
        Ok((200, json!({"choices": [{"message": {"content": text}}], "usage": {"total_tokens": 10}})))
    }
}

struct Desk;
impl Screen for Desk {
    fn look(&mut self) -> Result<View, String> {
        let v = world(|w| w.view.clone());
        ms(world(|w| w.slow)); // a slow computer: what was read is old already
        Ok(v)
    }
    fn click(&mut self, n: usize, how: Click) -> Result<(), String> {
        world(|w| { let l = format!("{how:?} {}", w.view.items[n].name); w.log.push(l) });
        Ok(())
    }
    fn type_text(&mut self, n: Option<usize>, text: &str, replace: bool) -> Result<(), String> {
        world(|w| { let l = format!("type {text} in {} {replace}", w.view.items[n.unwrap()].name); w.log.push(l) });
        Ok(())
    }
    fn keys(&mut self, k: &[u8]) -> Result<(), String> { world(|w| w.log.push(format!("keys {k:?}"))); Ok(()) }
    fn scroll(&mut self, _: Option<usize>, _: bool) -> Result<(), String> { Ok(()) }
    fn places(&self) -> Vec<[i32; 4]> { (0..9).map(|i| [0, i * 20, 100, 20]).collect() }
    fn window(&self) -> (u64, u32) { (7, 7) }
    fn settle(&self, ms: u64) { std::thread::sleep(Duration::from_millis(ms / 20)) }
}

fn ms(n: u64) { std::thread::sleep(Duration::from_millis(n)) }
/// Until the mouse, as it is now, was looked at (however slow this computer is).
fn seen() {
    let (n, t) = (world(|w| w.looks), Instant::now());
    while world(|w| w.looks) < n + 2 {
        assert!(t.elapsed() < Duration::from_secs(5), "nobody looks at the mouse");
        ms(1);
    }
}
fn tap(n: i32, own: bool) {
    world(|w| w.input = Input { x: 50, y: n * 20 + 10, left: true, window: 7, pid: 7, own, ..Default::default() });
    seen();
    world(|w| w.input.left = false);
    seen();
}
/// Clicks on item `n` as the owner would.
fn click(n: i32, own: bool) {
    tap(n, own);
    ms(120);
}
fn write(n: usize, text: &str) {
    for i in 1..=text.len() {
        world(|w| { w.view.items.iter_mut().for_each(|i| i.focused = false); w.view.items[n].focused = true; w.view.items[n].value = text[..i].into(); w.input.typing = true });
        ms(40);
        world(|w| w.input.typing = false);
        ms(40);
    }
}
fn press(k: &[u8]) {
    world(|w| w.input.keys = k.to_vec());
    ms(60);
    world(|w| w.input.keys.clear());
    ms(120);
}

#[test]
fn watches_then_goes_on() {
    watch_and_go_on(0);
    watch_and_go_on(120);
}
fn watch_and_go_on(slow: u64) {
    let item = |role: &str, name: &str| Item { role: role.into(), name: name.into(), enabled: true, ..Default::default() };
    let items = vec![item("edit", "Name"), item("edit", "City"), item("button", "Next"), Item { password: true, ..item("edit", "Password") }, item("button", "Delete all"), item("document", "Notes")];
    *WORLD.lock() = Some(World { input: Input::default(), looks: 0, slow, log: vec![], view: View { app: "table.exe".into(), title: "Clients".into(), items } });
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] { std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap(); }
    let gpt = Arc::new(Gpt::default());
    let u = Ultron::with_http(dir.path(), &dir.path().join("Ultron.exe"), gpt.clone()).unwrap();
    u.set_opener(Box::new(|_| {}));
    u.hands().set_maker(Maker { screen: Box::new(|| Ok(Box::new(Desk))), canvas: || Err("no canvas here".into()), esc: || false, eyes: || Some(Box::new(|| world(|w| { w.looks += 1; w.input.clone() }))) });
    let call = |m: &str, a: Value| u.call(m, a.as_array().unwrap()).unwrap();
    let say = |s: &str| { let r = call("send_message", json!([s])); (r["reply"].as_str().unwrap().to_string(), r["action"].as_str().unwrap_or("").to_string()) };
    let until = |what: &str, f: &dyn Fn(&Value) -> bool| {
        let t = Instant::now();
        loop {
            let s = call("get_state", json!([0]));
            if f(&s) { return s }
            assert!(t.elapsed() < Duration::from_secs(12), "waited too long for {what}: {s}");
            ms(15);
        }
    };
    let free = || { until("the end", &|s| s["hands"]["on"] == false && s["show"]["on"] == false); ms(80) };
    let log = || world(|w| std::mem::take(&mut w.log));
    u.prefs().set("local_only", json!(true));

    // the owner fills in a line and explains it
    assert_eq!(say("Ultron, watch me: fill in every client").1, "watching");
    assert!(say("use my pc to write a note").1 == "explained"); // what is said meanwhile is an explanation
    ms(150);
    click(0, false);
    write(0, "Ali");
    click(1, false);
    write(1, "Rabat");
    assert_eq!(say("the city comes from the list").1, "explained");
    ms(250); // still in that field: it isn't written twice
    write(3, "hunter2"); // the password field
    press(&[0x11, b'S']);
    tap(2, false);
    click(2, false); // twice, quickly
    write(5, "ok");
    click(3, true); // Ultron's own bar
    assert_eq!(say("I'm done").1, "watched");
    free();
    let kept = call("show_get", json!([]))["show"].clone();
    let l = kept["lessons"][0].clone();
    let words: Vec<&str> = l["steps"].as_array().unwrap().iter().map(|s| s["words"].as_str().unwrap()).collect();
    assert_eq!(words, ["explained: \"use my pc to write a note\"", "went to table.exe \"Clients\"", "clicked edit \"Name\"", "wrote \"Ali\" in edit \"Name\"", "clicked edit \"City\"", "wrote \"Rabat\" in edit \"City\"",
                       "explained: \"the city comes from the list\"", "pressed ctrl+s", "double-clicked button \"Next\"", "wrote \"ok\" in document \"Notes\""]);
    assert_eq!((l["how"].as_str(), l["name"].as_str()), (Some("fill in every client"), Some("fill in every client")));
    let file = std::fs::read_to_string(dir.path().join("data/shown.json")).unwrap();
    assert!(!file.contains("hunter2") && !kept.to_string().contains("hunter2"));
    assert!(gpt.asked.lock().is_empty()); // watching asks nobody

    // exactly the same, without any AI, also with "local only"
    let id = l["id"].as_i64().unwrap();
    assert_eq!(call("show_edit", json!([id, "text", 3, "Karim"]))["ok"], true);
    assert_eq!(say("do it again 2 times").1, "using the pc");
    free();
    let once = ["Left Name", "type Karim in Name true", "Left City", "type Rabat in City true", "keys [17, 83]", "Double Next", "type ok in Notes false"];
    assert_eq!(log(), [once, once].concat());
    assert!(gpt.asked.lock().is_empty());
    // the rules hold for what was shown too
    call("show_start", json!([id]));
    ms(150);
    click(4, false);
    call("show_stop", json!([]));
    free();
    assert_eq!(say("do it again").1, "using the pc");
    until("the question", &|s| s["hands"]["asking"] == true && s["hands"]["step"].as_str().unwrap().contains("Delete all"));
    say("no");
    free();
    assert!(!log().contains(&"Left Delete all".to_string()));
    // what isn't there any more is said
    let n = call("show_get", json!([]))["show"]["lessons"][0]["steps"].as_array().unwrap().len();
    call("show_edit", json!([id, "drop", n - 1]));
    world(|w| w.view.items[2].name = "Suivant".into());
    say("do it again");
    free();
    let last = || call("get_state", json!([0]))["messages"].as_array().unwrap().last().unwrap()["text"].as_str().unwrap().to_string();
    assert!(last().contains("can't find") && last().contains("Next"), "{}", last());

    // going on needs an AI: refused with "local only", asked once, and it gets the steps
    assert!(say("continue").0.contains("Local only"));
    u.prefs().set("local_only", json!(false));
    u.brain().set_local_only(false);
    call("ai_set_key", json!(["chatgpt", "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa"]));
    assert!(say("continue").0.contains("Do you allow it"));
    gpt.answers.lock().extend([r#"{"do":"click","n":2}"#.to_string(), r#"{"do":"done","say":"All clients are in, sir."}"#.to_string()]);
    log();
    assert_eq!(say("yes").1, "using the pc");
    free();
    assert_eq!((log(), last().as_str()), (vec!["Left Suivant".to_string()], "All clients are in, sir."));
    let sent = gpt.asked.lock()[0].clone();
    assert!(sent.contains("fill in every client") && sent.contains("Karim") && sent.contains("the city comes from the list") && !sent.contains("hunter2"), "{sent}");
    assert_eq!(call("show_forget", json!([id]))["show"]["lessons"], json!([]));
    assert_ne!(say("continue").1, "using the pc");
}
