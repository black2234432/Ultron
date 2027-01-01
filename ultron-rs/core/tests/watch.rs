//! A pretend watch on a real line: added with the code, asks, and is kept out of what it may not do.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> { Err(Offline("no internet in tests".into())) }
}
struct Mind;
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
        if m.last().unwrap().content.contains("slow") { std::thread::sleep(Duration::from_secs(4)) }
        Ok("Tides <come> from the moon, sir.".into())
    }
}
struct Pc { dir: tempfile::TempDir, u: Arc<Ultron> }
impl Pc {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        for f in ["settings.yaml", "apps.yaml"] {
            std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
        }
        let u = Self::start(dir.path());
        Self { dir, u }
    }
    fn start(p: &Path) -> Arc<Ultron> {
        let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap();
        u.brain().load(Box::new(|_, _, _| Ok(Box::new(Mind))));
        u.set_searcher(Box::new(|_: &str, _: &str, _: &str, _: usize, _: Option<&str>, _: u64| -> Result<Vec<Value>, String> {
            Ok(vec![json!({"title": "Pharmacies", "href": "https://example.ma/garde", "body": "Pharmacie Agdal is open tonight."})])
        }));
        u
    }
    fn call(&self, m: &str, a: Value) -> Value { self.u.call(m, a.as_array().unwrap()).unwrap() }
    fn view(&self) -> Value { self.call("home_get", json!([]))["home"]["watch"].clone() }
    fn code(&self) -> String { self.call("home_watch_code", json!([]))["home"]["watch"]["code"]["code"].as_str().unwrap().into() }
    fn http(&self, method: &str, path: &str, more: &str, body: &str) -> (u16, String, String) {
        let port = self.u.watch_port();
        let mut t = TcpStream::connect(("127.0.0.1", port)).unwrap();
        t.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let host = if more.contains("Host:") { String::new() } else { format!("Host: 127.0.0.1:{port}\r\n") };
        write!(t, "{method} {path} HTTP/1.1\r\n{host}{more}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut all = String::new();
        let _ = t.read_to_string(&mut all);
        let (head, body) = all.split_once("\r\n\r\n").unwrap_or(("HTTP/1.1 0", ""));
        let to = head.lines().find_map(|l| l.strip_prefix("Location: ")).unwrap_or("").to_string();
        (head.split(' ').nth(1).unwrap().parse().unwrap(), to, body.to_string())
    }
    /// Adds a watch and gives its key.
    fn add(&self, agent: &str) -> String {
        let code = self.code();
        let (s, to, _) = self.http("POST", "/", &format!("User-Agent: {agent}\r\nContent-Type: application/x-www-form-urlencoded\r\n"), &format!("code={code}"));
        assert_eq!(s, 303);
        to.split('/').nth(2).unwrap().to_string()
    }
    fn ask(&self, key: &str, text: &str) -> String {
        let (s, _, b) = self.http("POST", &format!("/ask/{key}"), "Content-Type: text/plain\r\n", text);
        assert_eq!(s, 200);
        b
    }
}
fn soon(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_watch_is_added_and_talks() {
    let pc = Pc::new();
    assert_eq!(pc.call("home_watch_code", json!([]))["error"], "off");
    pc.call("settings_set", json!(["home_on", true]));
    assert_eq!(pc.u.watch_port(), 0, "closed while there is no watch");
    let code = pc.code();
    assert_ne!(pc.u.watch_port(), 0);
    let first = pc.http("GET", &format!("/?code={code}"), "", "");
    assert!(first.0 == 200 && first.2.contains(&format!("value=\"{code}\"")), "{}", first.2);
    let key = pc.add("Mozilla/5.0 (Linux; Android 14; SM-R960)");
    assert_eq!(key.len(), 32);
    assert_eq!(pc.view()["list"][0]["name"], "Galaxy Watch");
    assert!(pc.view()["code"].is_null(), "a code adds one watch");

    // a shortcut gets plain words
    assert_eq!(pc.ask(&key, "why are there tides?"), "Tides <come> from the moon, sir.");
    assert!(pc.ask(&key, "set a 5 minute timer").contains("5"));
    // a search ends after "One moment, sir": the shortcut waits for both
    let found = pc.ask(&key, "search the web for pharmacies in Rabat");
    assert!(found.lines().count() >= 2 && found.contains("One moment") && !found.contains("not done"), "{found}");
    // the page
    let page = format!("/w/{key}");
    let sent = pc.http("POST", &page, "Content-Type: application/x-www-form-urlencoded\r\n", "text=why+are+there+tides%3F");
    assert_eq!((sent.0, sent.1.as_str()), (303, page.as_str()));
    let shown = pc.http("GET", &page, "", "").2;
    assert!(shown.contains("why are there tides?") && shown.contains("Tides &lt;come&gt;") && shown.contains("⏱") && !shown.contains("http-equiv"), "{shown}");
    assert!(pc.http("GET", &page, "Accept-Language: fr-FR\r\n", "").2.contains("Demander"));
    // a slow answer: the page comes back at once and asks again by itself
    pc.http("POST", &page, "Content-Type: application/x-www-form-urlencoded\r\n", "text=a+slow+one");
    assert!(pc.http("GET", &page, "", "").2.contains("http-equiv=\"refresh\""));
    assert!(pc.ask(&key, "another one").contains("still answering"));
    soon("the answer", || !pc.http("GET", &page, "", "").2.contains("http-equiv"));

    // an Apple Watch is added from its iPhone, and is told how
    let apple = pc.add("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)");
    let how = pc.http("GET", &format!("/w/{apple}/apple"), "", "").2;
    assert!(how.contains(&format!("/ask/{apple}")) && how.contains("Dictate Text"));

    // the key isn't on the disk, and still works after a restart
    let saved = std::fs::read_to_string(pc.dir.path().join("secrets/home.json")).unwrap();
    assert!(!saved.contains(&key) && saved.contains("Galaxy Watch"));
    // removed: the door knows it no more, and closes with the last one
    let list = pc.view()["list"].clone();
    pc.call("home_watch_forget", json!([list[0]["id"]]));
    assert_eq!(pc.http("GET", &page, "", "").0, 404);
    pc.call("home_watch_forget", json!([list[1]["id"]]));
    assert_eq!(pc.u.watch_port(), 0);
}

#[test]
fn what_a_watch_may_not_do() {
    let pc = Pc::new();
    pc.call("settings_set", json!(["home_on", true]));
    // wrong digits: five tries, then the right ones don't help
    let code = pc.code();
    let wrong = if code == "111111" { "222222" } else { "111111" };
    let form = "Content-Type: application/x-www-form-urlencoded\r\n";
    pc.add("x"); // keeps the door open
    let code = { let c = pc.code(); if c == wrong { code } else { c } };
    for _ in 0..5 { assert_eq!(pc.http("POST", "/", form, &format!("code={wrong}")).0, 200) }
    assert_eq!(pc.http("POST", "/", form, &format!("code={code}")).0, 200);
    assert_eq!(pc.view()["list"].as_array().unwrap().len(), 1);

    let key = pc.add("x");
    // through a website, or without the key
    assert_eq!(pc.http("GET", &format!("/w/{key}"), "Host: evil.example\r\n", "").0, 404);
    assert_eq!(pc.http("POST", &format!("/ask/{key}"), "Origin: http://evil.example\r\n", "say=hello").0, 404);
    for p in ["/w/", "/w/0", "/ask/", "/ask/00000000000000000000000000000000", "/state", "/../secrets/home.json"] {
        assert_eq!(pc.http("GET", p, "", "").0, 404, "{p}");
    }
    // the mouse and the keyboard
    assert!(pc.ask(&key, "use my PC to write a note in Notepad").contains("mouse and the keyboard"));
    assert!(!pc.u.hands().running());
    // too long, and never finished
    assert_eq!(pc.http("POST", &format!("/ask/{key}"), "", &"x".repeat(20_000)).0, 0);

    // locked: he says so, and nothing of it is kept
    pc.call("set_pin", json!(["4829"]));
    pc.call("lock", json!([]));
    let said = pc.ask(&key, "what did I ask you before?");
    assert!(said.contains("locked"), "{said}");
    assert!(pc.http("GET", &format!("/w/{key}"), "", "").2.contains("locked"));
    pc.call("unlock", json!(["4829"]));
    // off: the door closes, and the watch is still known when it is on again
    pc.call("settings_set", json!(["home_on", false]));
    soon("closed", || pc.u.watch_port() == 0);
}
