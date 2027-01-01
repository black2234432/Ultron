//! The coach through Ultron: the chat, the watch's line, the window, and that none of it reaches an AI on the internet.
use chrono::{Local, TimeZone};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use ultron_core::brain::{Brain, Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> { Err(Offline("no internet in tests".into())) }
}
struct Mind(Arc<Mutex<String>>);
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
        *self.0.lock().unwrap() = m.iter().map(|m| m.content.clone()).collect::<Vec<_>>().join("\n");
        Ok("A little more protein at dinner, sir.".into())
    }
}
fn open(p: &Path) -> (Arc<Ultron>, Arc<Mutex<String>>) {
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config")).join(f), p.join("config").join(f)).unwrap();
    }
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap();
    let read = Arc::new(Mutex::new(String::new()));
    let r = read.clone();
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(Mind(r)))));
    (u, read)
}
fn call(u: &Ultron, m: &str, a: Value) -> Value { u.call(m, a.as_array().unwrap()).unwrap() }
fn say(u: &Ultron, t: &str) -> String {
    let r = call(u, "send_message", json!([t]));
    println!("> {t}\n{}  [{}]", r["reply"].as_str().unwrap_or("?"), r["action"]);
    r["reply"].as_str().unwrap_or("").into()
}
fn me() -> Value { json!([{"sex": "m", "age": 25, "cm": 178, "kg": 78, "goal": "lose", "steps": 9000}]) }

#[test]
fn a_day_with_the_coach() {
    let d = tempfile::tempdir().unwrap();
    let (u, read) = open(d.path());
    // before he knows the owner
    assert!(say(&u, "I ate 2 eggs and a slice of bread").contains("about 250 calories."));
    assert!(say(&u, "how is my day going?").contains("Coach window"));
    let v = call(&u, "coach_profile", me());
    assert!(v["ok"] == true && v["coach"]["known"] == true && v["coach"]["aim"] == "lose", "{v}");
    assert_eq!(call(&u, "coach_profile", json!([{"cm": 20}]))["error"], "range");

    assert!(say(&u, "I walked 6,200 steps").contains("2,800 to go"));
    assert!(say(&u, "j'ai fait 9 500 pas").contains("Objectif atteint"));
    assert!(say(&u, "j'ai mangé un tajine de poulet et du pain").contains("Il vous reste"));
    assert!(say(&u, "how many calories in a banana?").contains("110 calories"));
    // he asks for what he doesn't know, once
    assert!(say(&u, "I ate a quiche").contains("quiche is 300 calories"));
    say(&u, "a quiche is 410 calories");
    assert!(say(&u, "I ate a quiche").contains("quiche, about 410 calories"));
    assert!(say(&u, "undo my last meal").contains("quiche"));
    assert!(say(&u, "I drank 2 glasses of water").contains("0.5 litres"));
    say(&u, "I played tennis for an hour");
    // ideas
    let one = say(&u, "what should I eat for dinner?");
    let two = say(&u, "something else");
    assert!(one.contains("For your dinner") && two.contains("For your dinner") && one != two);
    assert!(say(&u, "I ate it").contains("Noted"));
    assert!(say(&u, "plan my meals").lines().count() == 6);
    assert!(say(&u, "fais-moi un menu").contains("Petit-déjeuner :"));
    assert!(say(&u, "give me a workout").contains("3 rounds"));
    assert!(say(&u, "how was my week").contains("steps a day"));
    call(&u, "coach_profile", json!([{"avoid": "nuts"}]));
    assert!(say(&u, "I ate a handful of almonds").contains("avoid nuts"));

    // a free question: the brain on this PC reads the day, and its answer is marked
    assert!(say(&u, "am I eating enough protein?").contains("protein at dinner"));
    assert!(read.lock().unwrap().contains("178 cm"), "the numbers are there");
    let all = call(&u, "get_state", json!([0]))["messages"].clone();
    let last = all.as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["action"], "coach");
    let public = Brain::public(all.as_array().unwrap());
    let text = serde_json::to_string(&public).unwrap();
    for secret in ["eggs", "tajine", "steps", "protein", "almonds"] { assert!(!text.contains(secret), "{secret}: {text}") }

    // ordinary talk isn't taken
    for t in ["I had a meeting", "I ate too much", "set a 5 minute timer", "why are there tides?"] { assert_ne!(call(&u, "send_message", json!([t]))["action"], "coach", "{t}") }

    // the window
    let v = call(&u, "coach_food", json!(["une pomme"]))["said"].to_string();
    assert!(v.contains("pomme"), "{v}");
    let v = call(&u, "coach_idea", json!([]))["coach"].clone();
    assert!(v["idea"]["kcal"].as_f64().unwrap() > 50.0 && v["week"].as_array().unwrap().len() == 7, "{v}");
    let n = v["foods"].as_array().unwrap().len();
    let v = call(&u, "coach_remove", json!([v["foods"][0]["id"]]));
    assert_eq!(v["coach"]["foods"].as_array().unwrap().len(), n - 1);
    let v = call(&u, "coach_wipe", json!([]));
    assert!(v["coach"]["known"] == false && v["coach"]["steps"].is_null());
}

#[test]
fn he_reminds_once() {
    let d = tempfile::tempdir().unwrap();
    let (u, _) = open(d.path());
    let at = |h, m| { let n = Local::now().date_naive(); Local.from_local_datetime(&n.and_hms_opt(h, m, 0).unwrap()).unwrap() };
    let count = || call(&u, "get_state", json!([0]))["messages"].as_array().unwrap().iter().filter(|m| m["action"] == "coach").count();
    u.coach_remind(at(12, 35));
    assert_eq!(count(), 0, "not before he knows the owner");
    call(&u, "coach_profile", me());
    u.coach().counted(&ultron_core::coach::key(Local::now().date_naive()), Some(3000.0), Some(150.0));
    for (h, m, n) in [(9, 0, 0), (12, 35, 1), (12, 50, 1), (18, 10, 2), (18, 30, 2), (21, 5, 3), (21, 40, 3), (23, 0, 3)] { u.coach_remind(at(h, m)); assert_eq!(count(), n, "{h}:{m}") }
    assert_eq!(u.coach().lately().len(), 1, "one idea, not one each minute");
    u.coach().set_note("reminded", "");
    call(&u, "coach_profile", json!([{"nudge": false}]));
    u.coach_remind(at(12, 35));
    assert_eq!(count(), 3);
}

#[test]
fn the_watch_sends_its_numbers() {
    let d = tempfile::tempdir().unwrap();
    let (u, _) = open(d.path());
    call(&u, "settings_set", json!(["home_on", true]));
    let code = call(&u, "home_watch_code", json!([]))["home"]["watch"]["code"]["code"].as_str().unwrap().to_string();
    let port = u.watch_port();
    let http = |method: &str, path: &str, more: &str, body: &str| {
        let mut t = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(t, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut s = String::new();
        let _ = t.read_to_string(&mut s);
        s
    };
    const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";
    let to = http("POST", "/", &format!("User-Agent: iPhone\r\n{FORM}"), &format!("code={code}"));
    let key = to.lines().find_map(|l| l.strip_prefix("Location: /w/")).unwrap().trim_end_matches("/apple").to_string();
    let health = format!("/health/{key}");
    assert!(http("GET", &format!("/w/{key}/apple"), "", "").contains(&format!("{port}{health}")));
    assert!(http("POST", &health, FORM, "steps=8%2C432+count&active=412.7+kcal").ends_with("8,432 steps today, sir, and about 410 calories burned by moving. Goal reached."));
    assert!(http("POST", &health, "Content-Type: application/json\r\n", r#"{"steps": 8600, "active": "430"}"#).contains("8,600 steps"));
    assert!(http("POST", &health, "Content-Type: multipart/form-data; boundary=X\r\n", "--X\r\nContent-Disposition: form-data; name=\"steps\"\r\n\r\n8 900\r\n--X--\r\n").contains("8,900"));
    assert!(http("POST", &health, FORM, "steps=").contains("no numbers"));
    assert!(http("POST", "/health/0123456789abcdef0123456789abcdef", FORM, "steps=1").starts_with("HTTP/1.1 404"));
    let page = http("GET", &format!("/w/{key}"), "", "");
    assert!(page.contains("8,900 steps") && page.contains("What to eat?"), "{page}");
    // locked: taken, and nothing told
    call(&u, "set_pin", json!(["2468"]));
    call(&u, "lock", json!([]));
    let r = http("POST", &health, FORM, "steps=9100");
    assert!(r.contains("Received") && !r.contains("9,100"), "{r}");
    assert!(call(&u, "coach_get", json!([]))["coach"].is_null());
    assert_eq!(u.coach().day(&ultron_core::coach::key(Local::now().date_naive())).steps, Some(9100.0));
}
