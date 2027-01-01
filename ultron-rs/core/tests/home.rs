//! Two whole Ultrons on this computer: linked with a code, sharing, thinking for each other; and a pretend lamp on the network.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::storage::now;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
type Log = Arc<Mutex<Vec<(String, usize, bool)>>>;

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> { Err(Offline("no internet in tests".into())) }
}
struct Mind(&'static str, Log);
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], gen: &Gen) -> anyhow::Result<String> {
        self.1.lock().push((m.last().unwrap().content.clone(), gen.threads, gen.background));
        if m.last().unwrap().content.contains("slow") { std::thread::sleep(Duration::from_secs(10)) } // longer than a line stays silent
        Ok(self.0.into())
    }
}
struct Pc { _dir: tempfile::TempDir, u: Arc<Ultron>, log: Log }
fn pc(says: Option<&'static str>) -> Pc {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), p.join("config").join(f)).unwrap();
    }
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap();
    let log: Log = Default::default();
    if let Some(says) = says {
        let l = log.clone();
        u.brain().load(Box::new(move |_, _, _| Ok(Box::new(Mind(says, l)))));
    }
    Pc { _dir: dir, u, log }
}
impl Pc {
    fn call(&self, m: &str, a: Value) -> Value { self.u.call(m, a.as_array().unwrap()).unwrap() }
    fn set(&self, k: &str, v: Value) { assert_eq!(self.call("settings_set", json!([k, v]))["ok"], true, "{k}") }
    fn say(&self, t: &str) -> String { self.call("send_message", json!([t]))["reply"].as_str().unwrap().to_string() }
    fn home(&self) -> Value { self.call("home_get", json!([]))["home"].clone() }
    fn memories(&self) -> Vec<String> { self.u.store().memories(50) }
    fn code(&self) -> String { self.call("home_code", json!([]))["home"]["code"]["code"].as_str().unwrap().to_string() }
    /// Finds the other one by its address, as if the owner typed it.
    fn find(&self, other: &Pc) -> String {
        let r = self.call("home_add", json!([format!("127.0.0.1:{}", other.u.home_port())]));
        assert_eq!(r["ok"], true, "{r}");
        r["home"]["near"].as_array().unwrap().iter().find(|n| n["name"] == "PC 127.0.0.1" || !n["id"].is_null()).unwrap()["id"].as_str().unwrap().to_string()
    }
}
fn soon(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(25), "never: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn linked(a: &Pc, b: &Pc) {
    a.set("home_on", json!(true));
    b.set("home_on", json!(true));
    let id = b.find(a);
    let r = b.call("home_link", json!([id, a.code()]));
    assert_eq!(r["ok"], true, "{r}");
    soon("both see each other", || a.home()["pcs"][0]["on"] == true && b.home()["pcs"][0]["on"] == true);
}

#[test]
fn off_until_the_owner_says_so() {
    let a = pc(None);
    assert_eq!((a.u.home_port(), a.home()["on"].clone()), (0, json!(false)));
    assert_eq!(a.call("home_code", json!([]))["error"], "off");
    a.set("home_on", json!(true));
    let port = a.u.home_port();
    assert!(port != 0);
    let keys = ultron_core::link::Keys::new().unwrap();
    let who = || ultron_core::link::Line::call(([127, 0, 0, 1], port).into(), &keys, None).ok().map(|l| l.peer);
    let me = who();
    assert!(me.is_some());
    a.set("home_on", json!(false));
    // (another test may take the free number at once)
    soon("the door closes", || who() != me);
}

#[test]
fn links_only_with_the_right_code() {
    let (a, b) = (pc(None), pc(None));
    a.set("home_on", json!(true));
    b.set("home_on", json!(true));
    let id = b.find(&a);
    let try_ = |code: &str| b.call("home_link", json!([id, code]))["error"].as_str().unwrap_or("").to_string();
    assert_eq!(try_("123456"), "no_code"); // nobody asked for one
    let code = a.code();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    for _ in 0..5 { assert_eq!(try_(wrong), "wrong_code"); }
    assert_eq!(try_(&code), "no_code"); // five tries, and the code is dead
    assert!(a.home()["pcs"].as_array().unwrap().is_empty() && b.home()["pcs"].as_array().unwrap().is_empty());
    assert_eq!(try_(&a.code()), "");
    assert_eq!(a.home()["pcs"].as_array().unwrap().len(), 1);
    // unlinked on one side: gone on both
    b.call("home_unlink", json!([id]));
    assert!(a.home()["pcs"].as_array().unwrap().is_empty() && b.home()["pcs"].as_array().unwrap().is_empty());
}

#[test]
fn two_pcs_share_and_ring_once() {
    let (a, b) = (pc(None), pc(None));
    a.u.store().remember("The owner likes red");
    b.u.store().remember("The owner has a cat");
    linked(&a, &b);
    let both = |p: &Pc| p.memories().len() == 2;
    soon("the memories are on both", || both(&a) && both(&b));
    // a reminder made on A rings on A only, while it is on
    a.u.store().add_reminder("Tea", now() + 12.0, "en");
    soon("the reminder is on both", || b.u.store().upcoming_reminders(9).len() == 1);
    let rang = |p: &Pc| p.call("get_state", json!([0]))["events"].to_string().contains("Tea");
    let (mut on_a, mut on_b) = (false, false);
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(16) {
        on_a |= rang(&a);
        on_b |= rang(&b);
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(on_a && !on_b, "{on_a} {on_b}");
    // announced from one, heard on the other
    assert!(b.say("Announce that dinner is ready").contains("other PC"));
    assert!(a.call("get_state", json!([0]))["events"].to_string().contains("dinner is ready"));
}

#[test]
fn one_thinks_and_the_other_answers() {
    let (strong, small) = (pc(Some("From the strong PC.")), pc(Some("From the small PC.")));
    soon("brains", || strong.u.brain().status() == "ready" && small.u.brain().status() == "ready");
    linked(&strong, &small);
    small.set("home_think", json!(true));
    assert_eq!(small.say("Tell me a story"), "From the small PC."); // the other one lends nothing yet
    strong.set("home_lend", json!("full"));
    soon("it lends", || small.home()["pcs"][0]["thinks"] == true);
    assert_eq!(small.say("Tell me another story"), "From the strong PC.");
    assert!(!small.call("get_state", json!([0]))["home"]["helped"].is_null());
    assert_eq!(small.say("Tell me a slow story"), "From the strong PC.");
    // a little: only when this PC can't, with less of the processor, and giving way to its owner
    strong.set("home_lend", json!("little"));
    soon("only a little", || small.home()["pcs"][0]["lend"] == "little");
    assert_eq!(small.say("Tell me a third story"), "From the small PC.");
    let weak = pc(None);
    weak.set("home_on", json!(true));
    let id = weak.find(&strong);
    assert_eq!(weak.call("home_link", json!([id, strong.code()]))["ok"], true);
    weak.set("home_think", json!(true));
    soon("it lends to the weak one", || weak.home()["pcs"][0]["thinks"] == true);
    assert_eq!(weak.say("Tell me a fourth story"), "From the strong PC.");
    let (_, threads, background) = strong.log.lock().last().cloned().unwrap();
    assert!(threads >= 1 && background);
    // switched off in the middle of the day: this PC answers by itself again
    strong.set("home_lend", json!("full"));
    soon("it lends again", || small.home()["pcs"][0]["thinks"] == true);
    strong.set("home_on", json!(false));
    assert_eq!(small.say("Tell me a last story"), "From the small PC.");
}

#[test]
fn a_stranger_gets_nothing() {
    let a = pc(Some("Secret."));
    a.set("home_on", json!(true));
    a.set("home_lend", json!("full"));
    a.u.store().remember("The owner likes red");
    let keys = ultron_core::link::Keys::new().unwrap();
    for ask in ["hello", "sync", "think", "announce", "heard", "bye", ""] {
        let mut l = ultron_core::link::Line::call(([127, 0, 0, 1], a.u.home_port()).into(), &keys, None).unwrap();
        l.send(&json!({"do": ask, "rows": [], "messages": [["user", "hi"]], "text": "x"})).unwrap();
        assert_eq!(l.hear().unwrap(), json!({"error": "not_linked"}), "{ask}");
    }
    assert!(a.log.lock().is_empty());
}

/// A WLED lamp, as its documentation describes it.
fn lamp() -> (u16, Log) {
    let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (port, log) = (door.local_addr().unwrap().port(), Log::default());
    let l = log.clone();
    std::thread::spawn(move || for s in door.incoming() {
        let mut s = s.unwrap();
        let mut b = [0u8; 4096];
        let mut got = String::new();
        let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
        while let Ok(n) = s.read(&mut b) {
            if n == 0 { break }
            got += &String::from_utf8_lossy(&b[..n]);
            if got.starts_with("GET") && got.contains("\r\n\r\n") { break }
        }
        let (status, body) = if got.contains("/json/info") { ("200 OK", r#"{"name":"Desk lamp","mac":"aa","leds":{"count":3}}"#) }
            else if got.contains("/json/state") { ("200 OK", r#"{"on":true,"bri":128}"#) } else { ("404 Not Found", "{}") };
        if got.starts_with("POST") { l.lock().push((got.split("\r\n\r\n").nth(1).unwrap_or("").into(), 0, false)) }
        let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    });
    (port, log)
}

#[test]
fn a_lamp_is_seen_allowed_and_obeys() {
    let a = pc(Some("I am a brain."));
    assert!(a.say("Turn on the desk lamp").contains("Open Home"));
    a.set("home_on", json!(true));
    let (port, log) = lamp();
    let r = a.call("home_add", json!([format!("127.0.0.1:{port}")]));
    let seen = r["home"]["seen"].as_array().unwrap().iter().find(|d| d["name"] == "Desk lamp").unwrap().clone();
    assert_eq!((&seen["can"], &seen["used"]), (&json!(true), &json!(false)));
    // seen, but not allowed: not touched
    assert!(a.say("Turn off the desk lamp").contains("Open Home"));
    assert!(log.lock().is_empty());
    let r = a.call("home_allow", json!([seen["id"], ""]));
    assert_eq!(r["added"], 1, "{r}");
    assert_eq!(a.say("Turn off the desk lamp"), "Desk lamp is off, sir.");
    assert_eq!(a.say("mets la lampe du bureau à 40 %"), "C'est réglé à 40 %, monsieur : Desk lamp.");
    let sent: Vec<Value> = log.lock().iter().map(|l| serde_json::from_str(&l.0).unwrap()).collect();
    assert_eq!(sent, [json!({"on": false}), json!({"on": true, "bri": 102})]);
    assert_eq!(a.say("Is the desk lamp on?"), "Desk lamp is on, sir.");
    let id = r["home"]["devices"][0]["id"].clone();
    a.call("home_name", json!([id, "Bedside"]));
    assert!(a.say("turn on the bedside lamp").starts_with("Bedside is on"));
    a.call("home_forget", json!([id]));
    assert!(a.home()["devices"].as_array().unwrap().is_empty());
    // other sentences still go where they went
    assert_eq!(a.say("Tell me a story"), "I am a brain.");
}

/// Says what it was given to hear: how long, in samples.
#[cfg(unix)]
struct Ears(&'static str);
#[cfg(unix)]
impl ultron_core::listen::Transcriber for Ears {
    fn transcribe(&self, audio: &[f32]) -> anyhow::Result<(String, String)> {
        assert!((audio[1] - 0.5).abs() < 0.001);
        Ok((format!("{} {}", self.0, audio.len()), "en".into()))
    }
}
/// A program in a folder of games; closed at the end, whatever happens.
#[cfg(unix)]
struct Game(std::process::Child);
#[cfg(unix)]
impl Drop for Game {
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}
#[cfg(unix)]
struct NoMic;
#[cfg(unix)]
impl ultron_core::listen::Mic for NoMic {
    fn open(&self, _: Arc<std::sync::atomic::AtomicBool>) -> anyhow::Result<ultron_core::listen::Frames> { anyhow::bail!("no microphone") }
}

/// The owner plays on the strong PC: the weak one works for it, until the game is over or the weak one goes.
#[cfg(unix)]
#[test]
fn a_game_on_one_and_the_work_on_the_other() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (strong, weak) = (pc(Some("From the strong PC.")), pc(Some("From the weak PC.")));
    let game = |title: &str| {
        let dir = strong._dir.path().join("steamapps/common").join(title);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("play");
        std::fs::copy(which::which("sleep").unwrap(), &exe).unwrap();
        let mut c = std::process::Command::new(&exe);
        std::os::unix::process::CommandExt::arg0(&mut c, "sleep");
        Game(c.arg("150").spawn().unwrap())
    };
    for (p, name) in [(&strong, "strong"), (&weak, "weak")] {
        p.u.listener().set_parts(Arc::new(NoMic), Box::new(move |_, _| Ok(Arc::new(Ears(name)))));
        p.u.listener().load_async();
    }
    linked(&strong, &weak);
    for p in [&strong, &weak] { for k in ["gemma", "coder"] { p.set(k, json!(false)) } } // (2.5 GB would be downloaded)
    strong.set("home_lend", json!("full"));
    weak.set("home_lend", json!("little"));
    let (quit, small) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(vec![])));
    let (q, s) = (quit.clone(), small.clone());
    strong.u.set_quitter(Box::new(move || { q.fetch_add(1, Ordering::SeqCst); }));
    strong.u.set_small(Box::new(move |yes| s.lock().push(yes)));
    strong.u.set_easel(Arc::new(|_| anyhow::bail!("not in this test")));
    strong.u.start_background();
    soon("they know what each lends", || weak.home()["pcs"][0]["thinks"] == true && strong.home()["pcs"][0]["lend"] == "little");
    let sound = vec![0.5f32; 16000];
    assert_eq!(strong.say("Tell me a story"), "From the strong PC.");
    assert_eq!(strong.u.listener().transcribe(&sound).0, "strong 16000");
    std::thread::sleep(Duration::from_secs(3)); // (the first look at the programs)

    let g = game("Stardew Valley");
    soon("he shares", || strong.home()["play"]["game"] == "Stardew Valley");
    let play = strong.home()["play"].clone();
    assert!(play["mine"].as_u64() < play["theirs"].as_u64() || play["mine"] == 1, "{play}");
    assert_eq!(*small.lock(), [true]);
    assert_eq!(strong.say("Tell me another story"), "From the weak PC.");
    let cores = std::fs::read_to_string("/proc/cpuinfo").map_or(0, |c| c.matches("processor\t").count());
    let (_, threads, background) = weak.log.lock().last().cloned().unwrap();
    assert!(background && (cores == 0 || threads == (cores / 2).max(1) || threads <= 2), "{threads} of {cores}");
    assert_eq!(strong.u.listener().transcribe(&sound).0, "weak 16000");
    // the weak one doesn't bother the PC with the game, though that one lends everything
    soon("it is left alone", || weak.home()["pcs"][0]["gaming"] == true);
    let before = strong.log.lock().len();
    assert_eq!(weak.say("Tell me a third story"), "From the weak PC.");
    assert_eq!(strong.log.lock().len(), before);
    assert!(strong.say("Make me a picture of a red dragon").contains("your game has it"));
    let said = strong.call("get_state", json!([0]))["messages"].to_string();
    assert!(said.contains("Stardew Valley has this PC now, sir") && said.contains("Stardew Valley is not a game"), "{said}");

    drop(g);
    soon("the game is over", || strong.home()["play"].is_null());
    assert_eq!(*small.lock(), [true, false]);
    assert_eq!(strong.say("Tell me a fourth story"), "From the strong PC.");
    assert_eq!((strong.u.listener().transcribe(&sound).0.as_str(), quit.load(Ordering::SeqCst)), ("strong 16000", 0));

    // told that it isn't one: over at once. And when the weak PC goes, he closes as without one.
    let mut g = game("Celeste");
    soon("he shares again", || strong.home()["play"]["game"] == "Celeste");
    strong.say("Celeste is not a game");
    soon("not a game", || strong.home()["play"].is_null());
    let mut g2 = game("Hades");
    soon("he shares once more", || strong.home()["play"]["game"] == "Hades");
    weak.set("home_on", json!(false));
    let t = Instant::now();
    soon("no answer from there", || strong.home()["play"]["with"] == "");
    let said = strong.say("Tell me a last story");
    assert!(said == "From the strong PC." || said.contains("belongs to your game now"), "{said}");
    while quit.load(Ordering::SeqCst) == 0 { assert!(t.elapsed() < Duration::from_secs(75), "he stayed"); std::thread::sleep(Duration::from_millis(200)) }
    println!("closed {:.0} s after the other PC went", t.elapsed().as_secs_f32());
    for c in [&mut g, &mut g2] { assert!(c.0.try_wait().unwrap().is_none(), "he closed a game"); }
}
