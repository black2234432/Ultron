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
    /// The message that comes after this one.
    fn after(&self, first: &str) -> String {
        let end = Instant::now() + Duration::from_secs(400);
        while self.last().contains(first) {
            assert!(Instant::now() < end, "nothing after \"{first}\"");
            std::thread::sleep(Duration::from_millis(50));
        }
        self.last()
    }
    /// Says it, and gives the message that comes later.
    fn work(&self, t: &str) -> String {
        let (first, action) = self.say(t);
        assert_eq!(action, "blender", "{t}: {first}");
        let end = Instant::now() + Duration::from_secs(10);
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
    assert!(k.work("make a griffin in Blender").contains("I changed nothing"));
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
    // things move, and it can be filmed
    assert!(k.say("make the seat bounce").0.contains("Done"));
    assert!(k.say("stop the animation").0.contains("Done"));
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

// ------------------------------------------------------------------------------------------------- the sculptor

/// A small pyramid, whatever is asked. What it was asked is kept.
fn sculptor(k: &Kit) -> Log {
    use ultron_core::sculptor::{Mesh, Want};
    let made: Log = Default::default();
    let l = made.clone();
    k.u.set_sculptor(Arc::new(move |_, want, picture, _, stop| {
        l.lock().push(match want { Want::Words(w) => w.clone(), Want::Photo(p) => p.file_name().unwrap().to_string_lossy().into_owned() });
        if let Want::Words(w) = want {
            if w == "nothing" { anyhow::bail!("no shape came out of the picture") }
            if w == "crash" { panic!("on purpose") }
            while w == "mountain" && !stop.now() { std::thread::sleep(Duration::from_millis(5)) }
        }
        std::fs::write(picture, "png")?;
        Ok(Mesh { points: vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.], [0., 0., 2.]], colors: vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]],
                  faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] })
    }));
    made
}
/// Its models are "downloaded".
fn installed(k: &Kit) {
    for p in ultron_core::sculptor::missing(k._dir.path(), true) {
        std::fs::create_dir_all(p.dest.parent().unwrap()).unwrap();
        std::fs::write(&p.dest, "x").unwrap();
    }
}

/// Hugging Face, on this PC: a small .glb for every address ("damaged" when it is told so). What it was asked is kept.
fn shelf(k: &Kit, damaged: Arc<AtomicBool>) -> Log {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    k.u.set_library(&format!("http://{}", l.local_addr().unwrap()));
    let asked: Log = Default::default();
    let log = asked.clone();
    std::thread::spawn(move || for s in l.incoming() {
        let mut s = s.unwrap();
        let (mut b, mut n) = ([0u8; 4096], 0);
        while !b[..n].windows(4).any(|w| w == b"\r\n\r\n") { n += s.read(&mut b[n..]).unwrap(); }
        log.lock().push(String::from_utf8_lossy(&b[..n]).to_lowercase());
        let body: &[u8] = if damaged.load(Ordering::SeqCst) { b"<html>sorry" } else { b"glTF\x02\0\0\0\x0c\0\0\0" };
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = s.write_all(body);
    });
    asked
}

#[test]
fn finds_models_made_by_artists() {
    let k = kit();
    let b = pretend(&k);
    let damaged: Arc<AtomicBool> = Default::default();
    let asked = shelf(&k, damaged.clone());
    // nothing is downloaded before the owner says yes, once
    let (r, _) = k.say("find me a 3D model of a dragon");
    assert!(r.contains("Hugging Face") && r.contains("yes or no"), "{r}");
    assert!(k.say("no").0.contains("won't download") && asked.lock().is_empty() && !k.u.prefs().get_bool("library"));
    k.say("find me a 3D model of a dragon");
    let r = k.work("yes");
    assert!(r.contains("is in Blender") && r.contains("CC") && r.contains(" by ") && r.contains("another one"), "{r}");
    let job = b.jobs.lock().last().unwrap().clone();
    assert_eq!((&job[0]["do"], &job[1]["do"], &job[2]["show"]), (&json!("fresh"), &json!("bring"), &json!("material")));
    let file = PathBuf::from(job[1]["path"].as_str().unwrap());
    assert!(file.is_file() && std::fs::read_to_string(file.with_file_name("credits.txt")).unwrap().contains("sketchfab.com/3d-models/"));
    // Hugging Face sees which file, not the words
    let seen = asked.lock().clone();
    assert!(seen.len() == 1 && seen[0].starts_with("get /glbs/000-") && !seen[0].contains("dragon"), "{seen:?}");
    // the next one; then the same again: already here
    assert!(k.work("another one").contains("in Blender") && asked.lock().len() == 2);
    assert_ne!(b.jobs.lock().last().unwrap()[0]["path"], job[1]["path"]);
    k.work("find me a 3D model of a dragon");
    assert_eq!((asked.lock().len(), &b.jobs.lock().last().unwrap()[0]["path"]), (2, &job[1]["path"]));
    assert!(k.say("I like it").0.contains("glad"));
    // animated ones first, and one that isn't is moved
    assert!(k.work("find a horse that walks in the library").contains("It moves"));
    // French, translated on this PC
    k.answers.lock().push("castle".into());
    assert!(k.work("trouve-moi un modèle 3D de château").contains("est dans Blender") && k.asked.lock().last().unwrap().contains("château"));
    // what isn't there, what is refused, what is damaged
    assert!(k.work("find a 3D model of a zzyzx").contains("I can sculpt one"));
    assert!(k.say("find a 3D model of a naked woman").0.contains("won't look"));
    damaged.store(true, Ordering::SeqCst);
    assert!(k.work("find a 3D model of a guitar").contains("damaged"));
    // a sculpted model came after: "another one" is about that one
    damaged.store(false, Ordering::SeqCst);
    k.work("find a 3D model of a guitar");
    sculptor(&k);
    installed(&k);
    k.u.set_artist(Arc::new(Painter(Default::default(), Default::default())));
    k.work("make a 3D model of a castle");
    let n = asked.lock().len();
    assert!(k.work("another one").contains("Do you like it?") && asked.lock().len() == n);
}

/// A real model from the real Hugging Face in the real Blender: ULTRON_TEST_LIBRARY="walking horse".
#[test]
fn a_real_model_from_the_library() {
    let Ok(what) = std::env::var("ULTRON_TEST_LIBRARY") else { return };
    let k = kit();
    k.u.prefs().set("library", json!(true));
    k.say(&format!("find a {what} in the library"));
    let end = Instant::now() + Duration::from_secs(100);
    while !k.last().contains("Blender") && Instant::now() < end { std::thread::sleep(Duration::from_millis(50)) }
    println!("{}", k.last());
    assert!(k.last().contains("is in Blender"));
    k.close();
}

/// A pretend painter: what it was told is written in the picture; the "clay" look shows things best.
struct Painter(Log, Arc<AtomicBool>);
impl ultron_core::studio::Artist for Painter {
    fn draw(&self, _: &Path, words: &str, tries: &[ultron_core::studio::Try], out: &Path, _: usize, stop: &ultron_core::sculptor::Stop) -> anyhow::Result<Vec<ultron_core::studio::Sketch>> {
        while self.1.load(Ordering::SeqCst) { if stop.now() { anyhow::bail!("cancelled") } std::thread::sleep(Duration::from_millis(5)) }
        tries.iter().enumerate().map(|(i, t)| {
            let said = format!("{words}/{}", ultron_core::studio::LOOKS[t.look].0);
            self.0.lock().push(said.clone());
            let file = out.join(format!("{i}.png"));
            std::fs::write(&file, &said)?;
            Ok(ultron_core::studio::Sketch { file, shows: if t.look == 2 { 0.4 } else { 0.28 }, edge: if words == "car" && t.look == 0 { 0.2 } else { 0.0 } })
        }).collect()
    }
    fn see(&self, _: &Path, picture: &Path, small: &Path, _: usize) -> anyhow::Result<Vec<f32>> {
        let cat = std::fs::read(picture)? == b"a cat";
        std::fs::write(small, "small")?;
        Ok(vec![if cat { 1.0 } else { 0.0 }, 0.0])
    }
    fn read(&self, _: &Path, words: &str, _: usize) -> anyhow::Result<Vec<f32>> {
        Ok(vec![if words == "cat" { 0.3 } else { 0.1 }, 0.0])
    }
}

#[test]
fn learns_from_what_was_made() {
    let k = kit();
    let b = pretend(&k);
    sculptor(&k);
    installed(&k);
    let (drawn, slow): (Log, Arc<AtomicBool>) = Default::default();
    k.u.set_artist(Arc::new(Painter(drawn.clone(), slow.clone())));
    let last = || drawn.lock().last().unwrap().clone();
    assert!(k.work("make a 3D model of a red dragon").contains("Do you like it?"));
    assert_eq!(last(), "red dragon/render");
    // not liked: another look is offered, and that one isn't the first choice any more
    assert!(k.say("I don't like it").0.contains("another one"));
    assert!(k.work("yes").contains("in Blender"));
    assert_eq!(last(), "red dragon/figurine");
    assert!(k.say("I love it!").0.contains("remember"));
    k.work("make a 3D model of a castle");
    assert_eq!(last(), "castle/figurine");
    assert!(k.work("another one").contains("in Blender"));
    assert_ne!(last(), "castle/figurine");
    // cut off by the edge: drawn again (with the usual look, liked again)
    for w in k.u.studio().view()["works"].as_array().unwrap() { k.u.studio().like(w["id"].as_i64().unwrap(), 0); }
    k.work("make a 3D model of a car");
    let all = drawn.lock().clone();
    assert_eq!(all[all.len() - 4..], ["car/render", "car/render", "car/figurine", "car/clay"]);
    // the same one again: nothing is drawn, the model itself comes back, and it can move
    let n = drawn.lock().len();
    assert!(k.work("make the same dragon again that flies").contains("it moves"));
    let job = b.jobs.lock().last().unwrap().clone();
    assert_eq!((drawn.lock().len(), &job[0]["do"], &job[1]["kind"]), (n, &json!("sculpt"), &json!("fly")));
    // a photo that was given is found by what is on it, whatever its name
    let photo = k._dir.path().join("IMG_2031.jpg");
    std::fs::write(&photo, "a cat").unwrap();
    k.u.set_picker(Box::new(move |_| vec![photo.clone()]));
    let r = k.u.call("learn_add", &[json!(false)]).unwrap();
    assert_eq!((&r["photos"], &r["added"], r["bad"].as_array().unwrap().len(), &r["learn"]["made"]["photos"]), (&json!(1), &json!(0), 0, &json!(1)), "{r}");
    assert!(k.work("make a 3D model of my cat").contains("in Blender") && drawn.lock().len() == n);
    assert!(k.work("make a 3D model of my horse").contains("in Blender") && last().starts_with("horse/"));
    assert!(k.say("what have you learned").0.contains("photos"));
}

#[test]
fn practises_in_training_mode() {
    let k = kit();
    let _b = pretend(&k);
    sculptor(&k);
    installed(&k);
    let (drawn, slow): (Log, Arc<AtomicBool>) = Default::default();
    k.u.set_artist(Arc::new(Painter(drawn.clone(), slow.clone())));
    k.u.set_fetcher(Box::new(|_| Err("no internet".into())));
    k.work("make a 3D model of a red dragon");
    let wait = |f: &dyn Fn() -> bool| { let end = Instant::now() + Duration::from_secs(20); while !f() { assert!(Instant::now() < end, "{:?} {}", drawn.lock(), k.last()); std::thread::sleep(Duration::from_millis(5)) } };
    // "stop" stops the painter at once
    *k.u.teacher().spoke.lock() = 0.0;
    slow.store(true, Ordering::SeqCst);
    assert!(k.u.train(10));
    std::thread::sleep(Duration::from_millis(300));
    k.u.call("learn_stop", &[]).unwrap();
    wait(&|| k.last().contains("training is over"));
    assert_eq!((drawn.lock().len(), k.u.studio().counts()[3]), (1, 0));
    slow.store(false, Ordering::SeqCst);
    assert!(k.u.train(10));
    wait(&|| k.last().contains("15 pictures drawn"));
    // the best one is used the next time, without drawing
    let n = drawn.lock().len();
    k.work("make a 3D model of a red dragon");
    assert_eq!((drawn.lock().len(), &k.u.studio().view()["works"][0]["look"]), (n, &json!("clay")));
    // and it can be taken back
    assert_eq!(k.u.call("learn_undo", &[]).unwrap()["ok"], json!(true));
    k.work("make a 3D model of a red dragon");
    assert_eq!(drawn.lock().last().unwrap(), "red dragon/render");
}

#[test]
fn models_from_words_and_photos() {
    let k = kit();
    let b = pretend(&k);
    let made = sculptor(&k);
    // nothing is downloaded without a yes
    let (r, _) = k.say("make a 3D model of a red dragon");
    assert!(r.contains("1.4 GB") && r.contains("yes or no"), "{r}");
    assert!(k.say("no").0.contains("won't download") && made.lock().is_empty());
    assert!(k.say("sculpte un dragon").0.contains("1,4 Go"));
    installed(&k);
    let r = k.work("make a 3D model of a red dragon");
    assert!(r.contains("in Blender") && r.contains(".glb"), "{r}");
    let job = b.jobs.lock().last().unwrap().clone();
    assert_eq!((&job[0]["do"], &job[1]["do"], &job[1]["name"], &job[2]["show"]), (&json!("fresh"), &json!("sculpt"), &json!("Red dragon"), &json!("material")));
    let glb = std::fs::read_dir(k.u.blender().dir().join("models")).unwrap().flatten().find(|f| f.path().extension().is_some_and(|e| e == "glb")).unwrap();
    assert!(std::fs::read(glb.path()).unwrap().starts_with(b"glTF"));
    // French words are translated by the brain on this PC
    k.answers.lock().push("Blue whale.".into());
    assert!(k.work("fais un modèle 3D de baleine bleue").contains("dans Blender"));
    // in Blender, a thing it has no ready-made model for; a ready-made one stays with Blender
    assert!(k.work("make a pirate ship in Blender").contains("in Blender"));
    assert_eq!(*made.lock(), ["red dragon", "Blue whale", "pirate ship"]);
    // modelled and animated from one sentence; the painter is told to show the wings
    assert!(k.work("make a red dragon that flies").contains("it moves"));
    let job = b.jobs.lock().last().unwrap().clone();
    assert_eq!((&job[0]["name"], &job[1]), (&json!("Red dragon"), &json!({"do": "motion", "what": "last", "kind": "fly", "seconds": 4.0})));
    assert_eq!(made.lock().pop().unwrap(), "red dragon flying with wings spread wide");
    assert!(k.say("make it dance slowly").0.contains("Done"));
    assert_eq!(b.jobs.lock().last().unwrap()[0], json!({"do": "motion", "what": "last", "kind": "dance", "seconds": 8.0}));
    assert!(k.work("make a video of it").contains(".mp4"));
    // a photo, by its place or chosen
    let photo = k._dir.path().join("My cat.jpg");
    std::fs::write(&photo, "jpg").unwrap();
    assert!(k.work(&format!("turn {} into 3D", photo.display())).contains("in Blender"));
    assert!(k.work("turn /nowhere/cat.jpg into 3D").contains("can't find that photo"));
    k.u.set_photo_picker(Box::new(move || Some(photo.clone())));
    assert!(k.work("turn a photo into 3D").contains("in Blender"));
    assert_eq!(made.lock()[3..], ["My cat.jpg", "My cat.jpg"]);
    // what goes wrong is said, and nothing stays stuck
    assert!(k.work("make a 3D model of nothing").contains("no shape came out"));
    assert!(k.work("make a 3D model of a crash").contains("couldn't make"));
    assert!(k.say("make a 3D model of a naked woman").0.contains("won't make that"));
    let (first, _) = k.say("make a 3D model of a mountain");
    assert!(k.say("make a 3D model of a cat").0.contains("still working"));
    assert!(k.say("stop").0.contains("I stop there"));
    let end = Instant::now() + Duration::from_secs(10);
    while !k.last().contains("Cancelled") { assert!(Instant::now() < end, "{first} {}", k.last()); std::thread::sleep(Duration::from_millis(5)) }
    // the rules aren't sure: the brain chooses who gets it
    k.answers.lock().extend(["MAKER: knight on a horse".into(), "TALKER".into()]);
    assert!(k.work("I would love a little figurine of a knight on his horse").contains("in Blender"));
    assert_eq!(made.lock().last().unwrap(), "knight on a horse");
    assert_eq!(k.say("who made the statue of David").0, "Just talking, sir.");
}

#[test]
fn without_blender_the_model_is_opened() {
    let k = kit();
    let made = sculptor(&k);
    installed(&k);
    k.u.blender().set_starter(Box::new(|_| Err(Fail::NotFound)));
    assert!(k.work("make a 3D model of a dragon").contains("ready"));
    assert!(k.opened.lock()[0].ends_with(".glb") && made.lock().len() == 1);
    assert!(k.work("sculpt a dragon in Blender").contains("couldn't put it in Blender"));
}

/// No mouse for him here (a pretend Blender has no window): the link does the same steps.
#[test]
fn shows_how_a_dragon_is_made() {
    let k = kit();
    let p = pretend(&k);
    for (say, colour) in [("wake up Ultron, daddy's home, open Blender and like create me a real dragon", "#9c1c18"), ("ouvre Blender et crée-moi un vrai dragon vert", "")] {
        let (said, action) = k.say(say);
        assert_eq!(action, "using the pc", "{say}: {said}");
        let said = k.after(&said);
        assert!(said.contains("Your dragon is ready") && said.contains("my link") || said.contains("Votre dragon est prêt"), "{said}");
        let jobs: Vec<Value> = std::mem::take(&mut *p.jobs.lock());
        let ops: Vec<Value> = jobs.iter().flat_map(|j| j.as_array().cloned().unwrap_or_default()).collect();
        let n = |op: &str| ops.iter().filter(|o| o["op"] == op).count();
        assert!(n("rig") > 38 && n("sheet") == 4 && n("spikes") > 12 && n("gather") == 1 && n("end") == 1, "{ops:?}");
        let dress = ops.iter().rfind(|o| o["op"] == "dress").unwrap();
        assert!(colour.is_empty() || dress["color"] == colour);
        assert_eq!(ops.last().unwrap()["op"], "end");
    }
    // a ready-made model, part by part, then together
    let (said, _) = k.say("make a table in Blender, step by step");
    assert!(k.after(&said).contains("in front of you"));
    let jobs = std::mem::take(&mut *p.jobs.lock());
    let g = jobs.iter().flat_map(|j| j.as_array().unwrap()).find(|o| o["op"] == "gather").unwrap().clone();
    assert_eq!(g["parts"].as_array().unwrap().len(), 5);
    // "stop" halfway: Blender is left clean
    let (said, _) = k.say("open Blender and create me a dragon");
    std::thread::sleep(Duration::from_millis(400));
    k.say("stop");
    assert!(k.after(&said).contains("top"), "{}", k.last());
    let end = Instant::now() + Duration::from_secs(10);
    while !p.jobs.lock().iter().any(|j| j.as_array().unwrap().iter().any(|o| o["op"] == "end")) { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(20)) }
    // without "live" or "open Blender" it stays the quick way
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(k.say("make a table in Blender").1, "blender");
}

/// By hand, with the real mouse and keys: a window manager and a screen are needed too.
/// xvfb-run -a -s "-screen 0 1366x768x24" bash -c 'openbox & sleep 1; ULTRON_TEST_HANDS=1 cargo test -p ultron-core --test blender by_hand'
#[test]
fn by_hand_in_the_real_blender() {
    if std::env::var_os("ULTRON_TEST_HANDS").is_none() { return }
    let k = kit();
    let (said, action) = k.say("open Blender and create me a real dragon that flies");
    assert!(said.contains("Watch Blender") && action == "using the pc", "{said} {action}");
    let said = k.after("Watch Blender");
    assert!(said.contains("Your dragon is ready") && !said.contains("my link"), "{said}");
    let info = || k.u.blender().run(&[json!({"do": "info"})], Duration::from_secs(20)).unwrap()["scene"].clone();
    let s = info();
    let names: Vec<String> = s["objects"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap().to_string()).collect();
    for n in ["Dragon body", "Wings", "Horns", "Spikes", "Claws", "Eye 1", "Eye 2"] { assert!(names.iter().any(|x| x.starts_with(n)), "{n}: {names:?}") }
    assert!(!names.iter().any(|n| n.starts_with("Cube") || n.starts_with("Plane")), "{names:?}");
    if let Some(to) = std::env::var_os("ULTRON_TEST_KEEP") {
        k.u.blender().run(&[json!({"do": "save", "path": to.to_string_lossy()})], Duration::from_secs(60)).unwrap();
    }
    // a ready-made model, the same way, then away with it: it is one thing
    let n = s["count"].as_i64().unwrap();
    k.say("make a table in Blender, live");
    let said = k.after("Watch Blender");
    assert!(said.contains("in front of you") && !said.contains("my link"), "{said}");
    assert_eq!(info()["count"].as_i64().unwrap(), n + 6);
    k.say("delete it");
    assert_eq!(info()["count"].as_i64().unwrap(), n);
    // Esc in the middle: he lets go, and Blender is as usual again
    let (first, _) = k.say("ouvre Blender et crée-moi un dragon bleu qui vole");
    std::thread::sleep(Duration::from_secs(9));
    std::process::Command::new("xdotool").args(["key", "--delay", "120", "Escape"]).status().unwrap();
    let t = Instant::now();
    let said = k.after(&first);
    assert!(said.contains("Je me suis arrêté") && t.elapsed() < Duration::from_secs(4), "{said} {:?}", t.elapsed());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(k.u.blender().run(&[json!({"do": "live", "op": "look"})], Duration::from_secs(20)).unwrap()["live"]["mode"], "OBJECT");
    k.say("supprime-le");
    assert_eq!(info()["count"].as_i64().unwrap(), n);
    k.close();
}
