//! Training mode, the owner's files and his habits, from the chat to the result, with a pretend brain and a pretend internet.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::ultron::Seen;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
type Log = Arc<Mutex<Vec<String>>>;

struct Gpt(Log);
impl Http for Gpt {
    fn request(&self, r: &Req) -> Result<(u16, Value), Offline> {
        if !r.url.contains("chat/completions") { return Err(Offline("no internet in tests".into())) }
        self.0.lock().push(format!("{r:?}"));
        Ok((200, json!({"choices": [{"message": {"content": "From the internet."}}], "usage": {"total_tokens": 10}})))
    }
}
struct Mind(Log);
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], gen: &Gen) -> anyhow::Result<String> {
        self.0.lock().push(m.iter().map(|m| m.content.clone()).collect::<Vec<_>>().join("\n"));
        Ok(if gen.background { std::thread::sleep(Duration::from_millis(3)); "A useful fact. Words: extrusion, maillage".into() } else { "From this PC.".into() })
    }
}

struct Kit { dir: tempfile::TempDir, u: Arc<Ultron>, cloud: Log, mind: Log, fetched: Log, opened: Log, online: Arc<AtomicBool> }

fn kit() -> Kit {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), p.join("config").join(f)).unwrap();
    }
    let (cloud, mind, fetched, opened): (Log, Log, Log, Log) = Default::default();
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(Gpt(cloud.clone()))).unwrap();
    let l = opened.clone();
    u.set_opener(Box::new(move |t| l.lock().push(t.into())));
    let m = mind.clone();
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(Mind(m)))));
    let online = Arc::new(AtomicBool::new(true));
    let (l, on) = (fetched.clone(), online.clone());
    u.set_fetcher(Box::new(move |url| {
        l.lock().push(url.into());
        if on.load(Ordering::SeqCst) { Ok(format!("This page explains how to extrude a face, step by step, on {url}")) } else { Err("offline".into()) }
    }));
    let k = Kit { dir, u, cloud, mind, fetched, opened, online };
    assert_eq!(k.call("ai_set_key", json!(["chatgpt", "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa"]))["ok"], true);
    k
}
impl Kit {
    fn call(&self, m: &str, a: Value) -> Value { self.u.call(m, a.as_array().unwrap()).unwrap() }
    fn say(&self, t: &str) -> (String, String) {
        let r = self.call("send_message", json!([t]));
        (r["reply"].as_str().unwrap_or("").into(), r["action"].as_str().unwrap_or("").into())
    }
    fn give(&self, name: &str, text: &str) -> Value {
        let f: PathBuf = self.dir.path().join(name);
        std::fs::write(&f, text).unwrap();
        self.u.set_picker(Box::new(move |_| vec![f.clone()]));
        self.call("learn_add", json!([false]))
    }
    fn over(&self) -> Value {
        let t = Instant::now();
        while self.call("learn_get", json!([]))["learn"]["now"]["on"] == true {
            assert!(t.elapsed() < Duration::from_secs(20), "the training doesn't end");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.call("learn_get", json!([]))["learn"].clone()
    }
}

#[test]
fn the_owners_files_stay_on_this_pc() {
    let k = kit();
    let r = k.give("atlas.txt", "The Atlas project has a budget of 1200 dirhams and starts on Monday in Rabat.");
    assert_eq!((r["added"].as_i64(), r["learn"]["docs"][0]["title"].as_str()), (Some(1), Some("atlas.txt")));
    // a photo has no text, but it is kept for 3D models
    let r = k.give("photo.png", "\0\0\0");
    assert_eq!((r["photos"].as_i64(), r["bad"].as_array().map(Vec::len), r["added"].as_i64()), (Some(1), Some(0), Some(0)));
    assert_eq!(k.give("clip.mp4", "\0\0\0")["bad"][0]["why"], "no_text");

    // "Local only" is on from the start: a key alone sends nothing
    assert_eq!(k.say("tell me a joke about cats").0, "From this PC.");
    assert!(k.cloud.lock().is_empty());
    assert!(k.say("use my PC to write a note in Notepad").0.contains("Windows") || k.cloud.lock().is_empty());
    assert!(k.say("redesign the dashboard like a spaceship").0.contains("Local only"));

    // off: ChatGPT answers, except about the owner's files
    assert_eq!(k.call("settings_set", json!(["local_only", false]))["ok"], true);
    assert_eq!(k.say("tell me a joke about cats").0, "From the internet.");
    assert_eq!(k.say("What is the budget of the Atlas project?"), ("From this PC.".into(), "from your files".into()));
    assert!(k.mind.lock().last().unwrap().contains("1200 dirhams"));
    // and that question and its answer aren't sent with the next one
    assert_eq!(k.say("tell me another joke about cats").0, "From the internet.");
    let sent = k.cloud.lock().join("\n");
    assert!(!sent.contains("Atlas") && !sent.contains("1200"), "{sent}");
    assert_eq!(k.fetched.lock().len(), 0);
}

#[test]
fn trains_when_told_and_takes_it_back() {
    let k = kit();
    k.give("atlas.txt", "The Atlas project has a budget of 1200 dirhams and starts on Monday in Rabat.");
    for s in ["design", "3d", "coding", "vscode"] { k.call("learn_subject", json!([s, false])); }
    assert_eq!(k.say("start training mode").1, "training");
    assert!(k.say("start training mode").0.contains("already"));
    assert_eq!(k.call("learn_wipe", json!([]))["error"], "busy");
    // it waits while the owner talks
    std::thread::sleep(Duration::from_millis(300));
    let v = k.call("learn_get", json!([]));
    assert_eq!((v["learn"]["now"]["notes"].as_i64(), v["learn"]["now"]["on"].as_bool()), (Some(0), Some(true)));
    *k.u.teacher().spoke.lock() = 0.0;
    let v = k.over();
    let n = v["bits"].as_i64().unwrap();
    assert!(n > 15 && v["notes"].as_i64() == Some(n) && v["last"]["why"] == "done", "{}", v["last"]);
    // the owner's file first; only the pages of the subject that is on; nothing personal in the addresses
    assert!(k.mind.lock().iter().find(|m| m.contains("study notes")).unwrap().contains("Atlas"));
    assert!(k.fetched.lock().iter().all(|u| u.starts_with("https://docs.blender.org/")));
    assert!(k.cloud.lock().is_empty());
    assert_eq!(k.say("how do I extrude a face?").1, "from my studies");
    // again: nothing left to read
    let pages = k.fetched.lock().len();
    *k.u.teacher().spoke.lock() = 0.0;
    k.call("learn_start", json!([]));
    k.over();
    assert_eq!(k.fetched.lock().len(), pages);
    assert_eq!(k.say("forget your last training").1, "training");
    let v = k.call("learn_get", json!([]))["learn"].clone();
    assert_eq!((v["bits"].as_i64(), v["notes"].as_i64()), (Some(1), Some(0)));
    assert!(k.say("what have you learned?").0.contains("1 of your files"));
    k.call("learn_wipe", json!([]));
    assert_eq!(k.call("learn_get", json!([]))["learn"]["bits"], 0);
}

#[test]
fn offline_and_at_the_chosen_time() {
    let k = kit();
    k.online.store(false, Ordering::SeqCst);
    k.call("learn_start", json!([]));
    assert_eq!(k.over()["last"]["pages"], 0);
    assert_eq!(k.fetched.lock().len(), 4); // it doesn't insist
    k.call("settings_set", json!(["study_web", false]));

    let at = |h: i64| { use chrono::TimeZone; let d = chrono::Local::now().date_naive() + chrono::Duration::days(3);
        chrono::Local.from_local_datetime(&d.and_hms_opt(h as u32, 10, 0).unwrap()).unwrap().timestamp() as f64 };
    let trainings = || k.call("get_state", json!([0]))["messages"].as_array().unwrap().iter().filter(|m| m["action"] == "training" && m["source"] == "system").count();
    let before = trainings();
    let nobody = Seen { idle: 9999.0, app: None };
    k.u.look(at(3), &nobody);
    assert_eq!(trainings(), before); // no time chosen
    assert!(k.say("train yourself every night at 3 am").0.contains("03:00"));
    k.u.look(at(1), &nobody);
    k.u.look(at(7), &nobody); // too late
    assert_eq!(trainings(), before);
    *k.u.teacher().spoke.lock() = 0.0;
    k.u.look(at(3), &nobody);
    k.over();
    std::thread::sleep(Duration::from_millis(100));
    k.u.look(at(4), &nobody); // once a day
    k.over();
    assert_eq!(trainings(), before + 1);
    assert_eq!(k.call("settings_set", json!(["study_minutes", 5]))["ok"], false);
}

#[test]
fn does_by_himself_what_the_owner_does_every_day() {
    let k = kit();
    let l = &k.u.teacher().learn;
    let t = ultron_core::storage::now();
    let today = ultron_core::learn::Moment::at(t);
    let here = Seen { idle: 1.0, app: None };
    for d in 1..=3 {
        let m = ultron_core::learn::Moment { day: today.day - d, min: 100 + 60 * d };
        l.active(m);
        l.did(m, "timer 25:00", "set a 25 minute timer", "en");
        l.did(m, "app Blender", "C:\\nowhere\\blender.exe", "en");
    }
    k.u.look(t, &here);
    let s = k.call("get_state", json!([0]));
    assert_eq!(s["timers"].as_array().unwrap().len(), 1, "{}", s["messages"]);
    let last: Vec<String> = s["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_string()).collect();
    assert!(last.iter().any(|m| m.contains("You do this every day")) && last.iter().any(|m| m.contains("You open Blender")), "{last:?}");
    assert!(k.opened.lock().is_empty()); // an app waits for a yes
    k.u.look(t + 30.0, &here);
    assert_eq!(k.call("get_state", json!([0]))["timers"].as_array().unwrap().len(), 1);
    assert!(k.say("stop doing that").0.contains("won't"));
    let r = k.call("learn_get", json!([]))["learn"]["routines"].clone();
    assert!(r.as_array().unwrap().iter().any(|r| r["what"] == "set a 25 minute timer" && r["state"] == "off"), "{r}");
    // later "stop doing that" is about something else
    assert_ne!(k.say("stop doing that").1, "training");
    // habits off: nothing is noted
    k.call("settings_set", json!(["watch", false]));
    k.say("set a 7 minute timer");
    k.call("settings_set", json!(["watch", true]));
    for d in 1..=3 { l.did(ultron_core::learn::Moment { day: today.day - d, min: 100 }, "timer 07:00", "x", "en"); }
    assert!(l.habits(today.day).is_empty());
}

/// Every guide of the list, read for real: `cargo test --test learn -- --ignored --nocapture`
#[test]
#[ignore = "needs the internet"]
fn the_guides_can_be_read() {
    let all: Vec<String> = ultron_core::learn::SUBJECTS.iter().flat_map(|s| s.pages).map(|p| ultron_core::learn::address(p)).collect();
    let bad = Mutex::new(vec![]);
    std::thread::scope(|s| for part in all.chunks(all.len().div_ceil(6)) {
        let bad = &bad;
        s.spawn(move || for url in part {
            match ultron_core::learn::fetch(url) {
                Ok(t) if t.chars().count() > 600 => println!("{:>7} {url} | {}", t.len(), t.trim().chars().take(130).collect::<String>().replace('\n', " / ")),
                Ok(t) => bad.lock().push(format!("{url}: only {t:?}")),
                Err(e) if e.contains("429") => println!("   busy {url}"), // the address is right; training tries it again next time
                Err(e) => bad.lock().push(format!("{url}: {e}")),
            }
        });
    });
    assert!(bad.lock().is_empty(), "{:#?}", bad.lock());
}
