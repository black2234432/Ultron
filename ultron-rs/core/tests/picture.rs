//! Pictures and videos in the chat, with a pretend maker (the real one: voice/tests/picture.rs).
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::{picture, sound, Ultron};

type Log = Arc<Mutex<Vec<String>>>;
struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> {
        Err(Offline("no internet in tests".into()))
    }
}
struct Mind(Log);
impl Engine for Mind {
    fn chat(&mut self, _: &[Msg], _: &Gen) -> anyhow::Result<String> {
        let mut a = self.0.lock();
        Ok(if a.is_empty() { "Just talking, sir.".into() } else { a.remove(0) })
    }
}

struct Kit { dir: tempfile::TempDir, u: Arc<Ultron>, answers: Log, made: Log, opened: Log }

fn kit() -> Kit {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config")).join(f), p.join("config").join(f)).unwrap();
    }
    let (answers, made, opened): (Log, Log, Log) = Default::default();
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap();
    let l = opened.clone();
    u.set_opener(Box::new(move |t| l.lock().push(t.into())));
    let m = Mutex::new(Some(Mind(answers.clone())));
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(m.lock().take().unwrap()))));
    let l = made.clone();
    u.set_easel(Arc::new(move |j| {
        l.lock().push(format!("{} {} {}{}{}", if j.video { "video" } else { "picture" }, j.seed, j.words,
            if j.video { format!(" [{:?} {} s{}]", j.shape, j.seconds, j.sound.map_or(String::new(), |w| format!(", hear {w}"))) } else { String::new() }, j.start.map_or(String::new(), |s| format!(" from {s:?}"))));
        if j.words.contains("broken") { anyhow::bail!("nothing came out") }
        if j.words.contains("crash") { panic!("on purpose") }
        while j.words.contains("endless") { if j.stop.now() { anyhow::bail!("cancelled") } std::thread::sleep(Duration::from_millis(5)) }
        std::fs::write(j.out, "x")?;
        Ok(if j.video { vec![] } else { vec![0.5] })
    }));
    Kit { dir, u, answers, made, opened }
}
impl Kit {
    /// Its models are "downloaded" and made ready.
    fn installed(&self) {
        let p = self.dir.path();
        std::fs::create_dir_all(picture::dir(p)).unwrap();
        for m in [picture::IMAGE, picture::VIDEO] { std::fs::write(picture::dir(p).join(format!("{m}.bin")), "x").unwrap() }
        for m in picture::missing(p) {
            std::fs::create_dir_all(m.dest.parent().unwrap()).unwrap();
            std::fs::write(&m.dest, "x").unwrap();
        }
    }
    /// What it takes to make sounds too.
    fn sounds(&self) {
        std::fs::write(picture::dir(self.dir.path()).join(format!("{}.bin", sound::SOUND)), "x").unwrap();
    }
    fn say(&self, t: &str) -> (String, String) {
        let r = self.u.call("send_message", &[json!(t)]).unwrap();
        (r["reply"].as_str().unwrap_or("").into(), r["action"].as_str().unwrap_or("").into())
    }
    /// Says it, and gives the message that comes later.
    fn work(&self, t: &str) -> String {
        let (first, action) = self.say(t);
        assert_eq!(action, "picture", "{t}: {first}");
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let last = self.u.store().last_reply().unwrap_or_default();
            if last != first { return last }
            assert!(Instant::now() < end, "{t}: nothing after \"{first}\"");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn last(&self) -> String {
        self.made.lock().last().cloned().unwrap_or_default()
    }
}

#[test]
fn asks_before_the_download() {
    let k = kit();
    let (r, a) = k.say("make a picture of a castle");
    assert!(a == "picture" && r.contains("3.0 GB") && r.contains("yes or no"), "{r}");
    assert!(k.say("no").0.contains("won't download") && k.made.lock().is_empty());
    assert!(k.say("fais une vidéo d'un cheval").0.contains("3,0 Go"));
    // another subject: the question is forgotten
    k.say("what time is it");
    assert_ne!(k.say("yes").1, "picture");
    // without the maker (a program that has none), nothing changes in the chat
    assert!(k.made.lock().is_empty());
}

#[test]
fn pictures_and_videos_from_words() {
    let k = kit();
    k.installed();
    let r = k.work("make a picture of a castle");
    let file = PathBuf::from(r.lines().next().unwrap().split_once("sir: ").unwrap().1);
    assert!(file.is_file() && file.starts_with(k.dir.path().join("data").join("pictures")) && file.extension().unwrap() == "png", "{r}");
    assert_eq!(k.opened.lock().last().unwrap(), &file.to_string_lossy());
    let first = k.last();
    assert!(first.starts_with("picture ") && first.contains(" a castle, "), "{first}");
    // the graphs are written next to the weights
    assert!(picture::dir(k.dir.path()).join(format!("{}.0.onnx", picture::VIDEO)).is_file());
    // another one: the same words, other noise. Then the same thing as a video
    k.work("another one");
    assert!(k.last() != first && k.last().contains(" a castle, "));
    assert!(k.say("I like it").0.contains("glad"));
    let r = k.work("make it move");
    assert!(r.contains(".mp4") && r.contains("video is ready") && k.last().starts_with("video ") && k.last().contains(" a castle") && k.last().ends_with("from [0.5]"), "{r}");
    k.work("another one");
    assert!(k.last().starts_with("video ") && k.last().ends_with("from [0.5]"));
    // from words alone, then nothing to start from
    k.work("make a video of a river");
    assert!(k.last().starts_with("video ") && !k.last().contains("from ["));
    assert!(k.last().ends_with("[Wide 3 s]"), "{}", k.last());
    // French: translated by the brain on this PC
    k.answers.lock().push("a black cat".into());
    assert!(k.work("fais-moi une image d'un chat noir").contains("Votre image est prête") && k.last().contains(" a black cat"));
    assert!(k.work("draw a fox").contains("picture is ready"));
    // refused, broken, crashed
    let n = k.made.lock().len();
    assert!(k.say("make a picture of a naked woman").0.contains("won't make that"));
    k.answers.lock().push("a nude woman".into());
    assert!(k.work("dessine une femme sans rien").contains("ferai pas"));
    assert_eq!(k.made.lock().len(), n);
    assert!(k.work("make a picture of a broken mirror").contains("nothing came out"));
    assert!(k.work("make a picture of a car crash").contains("stopped by itself"));
    // 3D models, Blender's own videos and charts aren't for the painter
    let n = k.made.lock().len();
    for t in ["make a 3D model of a dragon", "make a video of the scene", "add a cube in Blender"] { assert_ne!(k.say(t).1, "picture", "{t}") }
    assert_eq!(k.made.lock().len(), n);
}

#[test]
fn videos_as_the_owner_wants_them() {
    let k = kit();
    k.installed();
    k.sounds();
    let seed = |l: &str| l.split(' ').nth(1).unwrap().to_string();
    let r = k.work("make a 10 second vertical video of a river");
    assert!(r.contains(".mp4") && !r.contains("add sound"), "{r}");
    let first = k.last();
    // the sound is there: videos have it when nothing else is said
    assert!(first.contains(" a river") && first.ends_with("[Tall 10 s, hear a river]"), "{first}");
    // the same one, changed: the same noise
    k.work("make it longer");
    assert!(k.last().ends_with("[Tall 20 s, hear a river]") && seed(&k.last()) == seed(&first), "{}", k.last());
    k.work("without sound");
    assert!(k.last().ends_with("[Tall 20 s]") && seed(&k.last()) == seed(&first), "{}", k.last());
    k.work("fais-la en carré");
    assert!(k.last().ends_with("[Square 20 s]"));
    // another one: other noise, the same style
    k.work("another one");
    assert!(k.last().ends_with("[Square 20 s]") && seed(&k.last()) != seed(&first));
    // a GIF has no sound
    let r = k.work("make a gif of a dancing robot");
    assert!(r.contains(".gif") && k.last().ends_with("[Wide 3 s]"), "{r} {}", k.last());
    // longer than possible: said, and as long as possible
    let (said, _) = k.say("make a 2 minute video of a train");
    assert!(said.contains("30 seconds is the longest"), "{said}");
}

#[test]
fn sound_is_a_download_of_its_own() {
    let k = kit();
    k.installed();
    let r = k.work("make a video of a river");
    assert!(r.contains("add sound") && k.last().ends_with("[Wide 3 s]"), "{r}");
    let n = k.made.lock().len();
    let (r, a) = k.say("add sound");
    assert!(a == "picture" && r.contains("1.8 GB") && r.contains("yes or no"), "{r}");
    assert!(k.say("no").0.contains("won't download") && k.made.lock().len() == n);
    assert!(k.say("fais une vidéo d'un cheval avec du son").0.contains("1,8 Go"));
}

#[test]
fn stop_cancels_it() {
    let k = kit();
    k.installed();
    let working = || k.u.call("get_state", &[json!(0)]).unwrap()["working"].clone();
    assert!(working().is_null());
    k.say("make a video of an endless road");
    // the face in the bar shows what he is on
    assert!(working()["what"] == "video" && working()["seconds"].is_number(), "{}", working());
    let end = Instant::now() + Duration::from_secs(5);
    while k.made.lock().is_empty() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)) }
    assert!(k.say("make a picture of a castle").0.contains("still working"));
    k.say("stop");
    let end = Instant::now() + Duration::from_secs(5);
    while !k.u.store().last_reply().unwrap_or_default().contains("Cancelled") { assert!(Instant::now() < end, "{:?}", k.u.store().last_reply()); std::thread::sleep(Duration::from_millis(5)) }
    assert!(k.work("make a picture of a castle").contains("ready"));
}
