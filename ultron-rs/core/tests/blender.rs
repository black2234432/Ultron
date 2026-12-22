//! Blender in the chat: with a pretend Blender, and (when it is installed: ULTRON_TEST_BLENDER=1) with the real one.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::blender::Fail;
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
type Log = Arc<Mutex<Vec<String>>>;
const STOOL: &str = r##"{"actions":[{"do":"add","shape":"cylinder","name":"Seat","at":[0,0,0.62],"size":[0.5,0.5,0.06],"color":"#cc1111"},{"do":"add","shape":"cube","name":"Leg 1","at":[0,0,0.3],"size":[0.05,0.05,0.6]}]}"##;

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> {
        Err(Offline("no internet in tests".into()))
    }
}
struct Mind { asked: Log, answers: Log, slow: Arc<AtomicBool> }
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
        while self.slow.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(5)) }
        self.asked.lock().push(m.iter().map(|m| m.content.clone()).collect::<Vec<_>>().join("\n"));
        let mut a = self.answers.lock();
        Ok(if a.is_empty() { "Just talking, sir.".into() } else { a.remove(0) })
    }
}

struct Kit { _dir: tempfile::TempDir, u: Arc<Ultron>, asked: Log, answers: Log, opened: Log, slow: Arc<AtomicBool> }

fn kit() -> Kit {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), p.join("config").join(f)).unwrap();
    }
    let (asked, answers, opened): (Log, Log, Log) = Default::default();
    let slow = Arc::new(AtomicBool::new(false));
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap();
    let l = opened.clone();
    u.set_opener(Box::new(move |t| l.lock().push(t.into())));
    let m = Mind { asked: asked.clone(), answers: answers.clone(), slow: slow.clone() };
    let m = Mutex::new(Some(m));
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(m.lock().take().unwrap()))));
    Kit { _dir: dir, u, asked, answers, opened, slow }
}

/// Answers every job as the connector does; what it was asked is kept.
struct Pretend { jobs: Arc<Mutex<Vec<Value>>>, end: Arc<AtomicBool>, broken: Arc<AtomicBool> }
impl Drop for Pretend {
    fn drop(&mut self) { self.end.store(true, Ordering::SeqCst) }
}
fn pretend(k: &Kit) -> Pretend {
    let p = Pretend { jobs: Default::default(), end: Default::default(), broken: Default::default() };
    let (jobs, end, broken) = (p.jobs.clone(), p.end.clone(), p.broken.clone());
    k.u.blender().set_starter(Box::new(move |dir| {
        let (dir, jobs, end, broken): (PathBuf, _, _, _) = (dir.into(), jobs.clone(), end.clone(), broken.clone());
        std::thread::spawn(move || {
            while !end.load(Ordering::SeqCst) {
                let _ = std::fs::write(dir.join("alive.json"), "{\"pid\":0}");
                for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    let n = f.file_name().to_string_lossy().into_owned();
                    if n.starts_with("job-") && n.ends_with(".json") {
                        let job: Value = serde_json::from_slice(&std::fs::read(f.path()).unwrap()).unwrap();
                        std::fs::remove_file(f.path()).unwrap();
                        jobs.lock().push(job);
                        let a = if broken.load(Ordering::SeqCst) { json!({"ok": false, "error": "paint: nothing is called that"}) }
                                else { json!({"ok": true, "saved": "a.blend", "scene": {"count": 1, "objects": [{"name": "Seat", "type": "mesh"}]}}) };
                        std::fs::write(dir.join("x"), a.to_string()).unwrap();
                        std::fs::rename(dir.join("x"), dir.join(n.replace("job-", "done-"))).unwrap();
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Ok(())
    }));
    p
}

impl Kit {
    fn call(&self, m: &str, a: Value) -> Value { self.u.call(m, a.as_array().unwrap()).unwrap() }
    fn say(&self, t: &str) -> (String, String) {
        let r = self.call("send_message", json!([t]));
        (r["reply"].as_str().unwrap_or("").into(), r["action"].as_str().unwrap_or("").into())
    }
    fn last(&self) -> String {
        self.u.store().last_reply().unwrap_or_default()
    }
    /// Closes the real Blender that a test opened.
    fn close(&self) {
        let v: Value = serde_json::from_slice(&std::fs::read(self.u.blender().dir().join("alive.json")).unwrap()).unwrap();
        std::process::Command::new("kill").arg(v["pid"].to_string()).status().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    /// Says it, and gives the message that comes later.
    fn work(&self, t: &str) -> String {
        let (first, action) = self.say(t);
        assert_eq!(action, "blender", "{t}: {first}");
        let end = Instant::now() + Duration::from_secs(100);
        while self.last() == first {
            assert!(Instant::now() < end, "{t}: nothing after \"{first}\"");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.last()
    }
}

#[test]
fn blender_from_the_chat() {
    let k = kit();
    let b = pretend(&k);
    // Blender is opened for the first order, and its starting cube goes away
    assert!(k.work("add a red cube in Blender").contains("Done in Blender"));
    assert_eq!(b.jobs.lock()[0], json!([{"do": "fresh"}, {"do": "add", "shape": "cube", "color": "#d01010"}]));
    // then everything is quick, and "in Blender" isn't needed any more
    assert_eq!(k.say("make it bigger"), ("Done in Blender, sir.".into(), "blender".into()));
    assert!(k.say("undo").0.contains("one step"));
    assert!(k.say("save it").0.contains("a.blend"));
    assert!(k.asked.lock().is_empty(), "no AI was needed");
    // a picture is opened when it is ready
    assert!(k.work("render").contains("picture is ready"));
    assert!(k.opened.lock().last().unwrap().ends_with(".png"));
    // something else in between: "undo" isn't for Blender any more
    k.say("make the dashboard blue");
    let n = b.jobs.lock().len();
    k.say("undo");
    assert_eq!(b.jobs.lock().len(), n);
    // Blender says no
    b.broken.store(true, Ordering::SeqCst);
    assert!(k.say("in Blender, make the seat blue").0.contains("left everything as it was"));
}

#[test]
fn an_ai_on_this_pc_builds_it() {
    let k = kit();
    let b = pretend(&k);
    *k.answers.lock() = vec!["import bpy".into(), format!("Here it is: {STOOL}")];
    let said = k.work("build a stool with a cushion in Blender");
    assert!(said.contains("It's in Blender"), "{said}");
    let job = b.jobs.lock().last().unwrap().clone();
    assert_eq!((job.as_array().unwrap().len(), &job[1]["name"], &job[3]["do"]), (4, &json!("Seat"), &json!("view")));
    assert!(k.asked.lock()[1].contains("couldn't be used"), "it was told why");
    // two bad answers: nothing is sent
    let n = b.jobs.lock().len();
    *k.answers.lock() = vec![r#"{"actions":[{"do":"exec","code":"x"}]}"#.into(), "no".into()];
    assert!(k.work("make a dragon in Blender").contains("I changed nothing"));
    assert!(b.jobs.lock()[n..].iter().all(|j| j[0]["do"] == "info"));
    // "stop" while the AI thinks
    k.slow.store(true, Ordering::SeqCst);
    *k.answers.lock() = vec![STOOL.into()];
    k.say("make another stool with a cushion in Blender");
    assert!(k.say("add a cube in Blender").0.contains("still working"));
    assert!(k.say("stop").0.contains("stop there"));
    let n = b.jobs.lock().iter().filter(|j| j[0]["do"] == "add").count();
    k.slow.store(false, Ordering::SeqCst);
    let end = Instant::now() + Duration::from_secs(10);
    while !k.last().contains("Cancelled") { assert!(Instant::now() < end, "{}", k.last()); std::thread::sleep(Duration::from_millis(5)) }
    assert_eq!(b.jobs.lock().iter().filter(|j| j[0]["do"] == "add").count(), n);
}

#[test]
fn honest_when_it_cannot() {
    let k = kit();
    k.u.blender().set_starter(Box::new(|_| Err(Fail::NotLinked)));
    assert!(k.work("open Blender").contains("already open"));
    k.u.blender().set_starter(Box::new(|_| Err(Fail::NotFound)));
    assert!(k.work("Ouvre Blender").contains("Je ne trouve pas Blender"));
    // a question about Blender is a question
    assert_eq!(k.say("how do I extrude a face in Blender?").0, "Just talking, sir.");
}

/// xvfb-run -a env ULTRON_TEST_BLENDER=1 cargo test -p ultron-core --test blender real
#[test]
fn the_real_blender() {
    if std::env::var_os("ULTRON_TEST_BLENDER").is_none() { return }
    let k = kit();
    let count = |k: &Kit| k.u.blender().run(&[json!({"do": "info"})], Duration::from_secs(20)).unwrap()["scene"]["count"].as_i64().unwrap();
    let said = k.work("open Blender");
    assert!(said.contains("Blender is open"), "{said}");
    assert_eq!(count(&k), 3);
    assert_eq!(k.say("add a gold torus and two small blue spheres").0, "Done in Blender, sir.");
    assert_eq!(count(&k), 6);
    k.say("undo");
    assert_eq!(count(&k), 3);
    *k.answers.lock() = vec![STOOL.into()];
    assert!(k.work("build a stool with a cushion in Blender").contains("It's in Blender"));
    assert_eq!(count(&k), 5);
    assert!(k.say("make the seat green").0.contains("Done"));
    assert!(k.say("delete the cone").0.contains("couldn't do that"));
    assert!(k.say("save it").0.contains(".blend"));
    let said = k.work("render");
    let png = k.opened.lock().last().cloned().unwrap_or_default();
    assert!(said.contains("ready") && std::fs::metadata(&png).unwrap().len() > 50_000, "{said}");
    assert!(k.work("export it as glb").contains(".glb"));
    // a ready-made model is one thing: it is copied, moved and deleted whole
    let n = count(&k);
    assert_eq!(k.say("add a table").0, "Done in Blender, sir.");
    assert_eq!(count(&k), n + 6);
    assert_eq!(k.say("put a small red sphere on the table").0, "Done in Blender, sir.");
    let s = k.u.blender().run(&[json!({"do": "info"})], Duration::from_secs(20)).unwrap()["scene"]["objects"].clone();
    let ball = s.as_array().unwrap().iter().find(|o| o["name"] == "Sphere").unwrap().clone();
    assert!((ball["at"][2].as_f64().unwrap() - (0.755 + 0.5)).abs() < 0.02, "{ball}");
    assert_eq!(k.say("make the table blue").0, "Done in Blender, sir.");
    k.say("duplicate it");
    assert_eq!(count(&k), n + 13);
    k.say("delete it");
    assert_eq!(count(&k), n + 7);
    // the Blender opened for this test is closed again
    k.close();
}

/// Every ready-made model in one picture, to look at: ULTRON_TEST_MODELS=<file.png>, with the real Blender.
#[test]
fn picture_of_every_model() {
    let Some(png) = std::env::var_os("ULTRON_TEST_MODELS") else { return };
    let k = kit();
    k.work("open Blender");
    let mut jobs = vec![json!({"do": "delete", "what": "everything"})];
    for (i, t) in ultron_core::blender_things::names().split('|').enumerate() {
        let (x, y) = ((i % 5) as f64 * 3.0, (i / 5) as f64 * -3.4);
        jobs.push(json!({"do": "build", "name": t, "parts": ultron_core::blender_things::parts(t, None).unwrap(), "at": [x, y, 0], "size": 2.3}));
    }
    jobs.extend([json!({"do": "add", "shape": "plane", "size": 60, "at": [6, 0, -0.01], "color": "#6a7078"}), json!({"do": "scene", "background": "#8898a8"}),
        json!({"do": "add", "shape": "sun", "power": 3, "at": [-4, -14, 14], "look": [6, -5, 0]}),
        json!({"do": "add", "shape": "camera", "at": [6, -25, 14.5], "look": [6, -5.6, 0.5]}), json!({"do": "render", "path": png.to_string_lossy()})]);
    k.u.blender().run(&jobs, Duration::from_secs(100)).unwrap();
    k.close();
}

/// Actions written by the real AI (brain/tests/model.rs), built and rendered: ULTRON_TEST_BUILT=<folder with built-N.json>.
#[test]
fn what_the_ai_wrote() {
    let Some(dir) = std::env::var_os("ULTRON_TEST_BUILT").map(PathBuf::from) else { return };
    let k = kit();
    k.work("open Blender");
    for i in 0..9 {
        let Ok(f) = std::fs::read(dir.join(format!("built-{i}.json"))) else { break };
        let mut jobs: Vec<Value> = vec![json!({"do": "delete", "what": "all"}), json!({"do": "add", "shape": "cube", "name": "Tower", "size": [1, 1, 4]})];
        jobs.extend(serde_json::from_slice::<Vec<Value>>(&f).unwrap());
        jobs.push(json!({"do": "render", "path": dir.join(format!("built-{i}.png")).to_string_lossy()}));
        println!("{i}: {:?}", k.u.blender().run(&jobs, Duration::from_secs(60)).map(|r| r["scene"]["count"].clone()));
    }
    k.close();
}
