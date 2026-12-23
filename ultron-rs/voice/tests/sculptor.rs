//! The whole way from the chat to the real Blender with the real models: xvfb-run -a env
//! ULTRON_TEST_SCULPTOR=<folder of the models> ULTRON_TEST_OUT=<where the render goes> cargo test --release -p ultron-voice --test sculptor
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::net::RealHttp;
use ultron_core::{sculptor, Ultron};

/// Ultron in a new folder, with the real models.
fn ultron(models: &Path, p: &Path) -> Arc<Ultron> {
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config")).join(f), p.join("config").join(f)).unwrap();
    }
    std::fs::create_dir_all(sculptor::dir(p)).unwrap();
    for f in std::fs::read_dir(models).unwrap().flatten() {
        if ["onnx", "json", "txt"].iter().any(|e| f.path().extension().is_some_and(|x| x == *e)) {
            std::fs::hard_link(f.path(), sculptor::dir(p).join(f.file_name())).or_else(|_| std::fs::copy(f.path(), sculptor::dir(p).join(f.file_name())).map(|_| ())).unwrap();
        }
    }
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(RealHttp)).unwrap();
    u.set_opener(Box::new(|_| {}));
    u.set_sculptor(Arc::new(ultron_voice::sculptor::make));
    u.set_artist(Arc::new(ultron_voice::sculptor::Painter));
    u
}

/// Says it and waits for the last answer.
fn work(u: &Ultron, say: &str) -> String {
    let t = Instant::now();
    let first = u.call("send_message", &[json!(say)]).unwrap()["reply"].as_str().unwrap().to_string();
    loop {
        let last = u.store().last_reply().unwrap_or_default();
        if last != first { println!("{say}\n  -> {last} ({:.1} s)", t.elapsed().as_secs_f32()); return last }
        assert!(t.elapsed() < Duration::from_secs(240), "{say}: {first}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn close_blender(u: &Ultron) {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(u.blender().dir().join("alive.json")).unwrap()).unwrap();
    std::process::Command::new("kill").arg(v["pid"].to_string()).status().unwrap();
}

/// Taste, practice and memory with the real painter. ULTRON_TEST_PHOTOS: the first is a photo of a cat.
#[test]
fn learns_from_what_it_makes() {
    let (Some(models), Ok(photos)) = (std::env::var_os("ULTRON_TEST_SCULPTOR").map(PathBuf::from), std::env::var("ULTRON_TEST_PHOTOS")) else { return };
    let dir = tempfile::tempdir().unwrap();
    let u = ultron(&models, dir.path());
    let photos: Vec<PathBuf> = photos.split(',').map(PathBuf::from).collect();
    u.set_picker(Box::new(move |_| photos.clone()));
    u.set_fetcher(Box::new(|_| Err("no internet".into())));
    assert_eq!(u.call("learn_add", &[json!(false)]).unwrap()["photos"], 3);
    assert!(work(&u, "make a 3D model of a sports car").contains("Do you like it?"));
    assert!(u.call("send_message", &[json!("I like it")]).unwrap()["reply"].as_str().unwrap().contains("remember"));
    let t = Instant::now();
    assert!(work(&u, "make the same sports car again that spins").contains("it moves"));
    assert!(t.elapsed() < Duration::from_secs(8), "it was made again");
    assert!(work(&u, "make a 3D model of my cat").contains("in Blender"));
    *u.teacher().spoke.lock() = 0.0;
    assert!(u.train(10));
    let t = Instant::now();
    while u.studio().counts()[3] == 0 { assert!(t.elapsed() < Duration::from_secs(60)); std::thread::sleep(Duration::from_millis(100)) }
    println!("practised once in {:.1} s", t.elapsed().as_secs_f32());
    u.call("learn_stop", &[]).unwrap();
    while u.call("learn_get", &[]).unwrap()["learn"]["now"]["on"] == true { assert!(t.elapsed() < Duration::from_secs(90)); std::thread::sleep(Duration::from_millis(50)) }
    println!("{}", u.store().last_reply().unwrap_or_default());
    work(&u, "make a 3D model of a sports car");
    let mut v = u.studio().view();
    if let Some(out) = std::env::var_os("ULTRON_TEST_OUT").map(PathBuf::from) {
        for f in std::fs::read_dir(dir.path().join("data/studio")).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "png")) { std::fs::copy(f.path(), out.join(f.file_name())).unwrap(); }
        std::fs::write(out.join("view.json"), v.to_string()).unwrap();
    }
    for w in v["works"].as_array_mut().unwrap() { assert_ne!(w["small"], "", "no small picture"); w["small"] = json!("") }
    println!("{v}");
    close_blender(&u);
}

#[test]
fn from_the_chat_to_blender() {
    let Some(models) = std::env::var_os("ULTRON_TEST_SCULPTOR").map(PathBuf::from) else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let u = ultron(&models, p);
    let work = |say: &str| work(&u, say);
    assert!(work("make a 3D model of a red dragon").contains("in Blender"));
    assert!(work("make a pirate ship in Blender").contains("in Blender"));
    let info = u.blender().run(&[json!({"do": "info"})], Duration::from_secs(20)).unwrap();
    println!("{}", info["scene"]);
    let names: Vec<&str> = info["scene"]["objects"].as_array().unwrap().iter().filter_map(|o| o["name"].as_str()).collect();
    assert!(names.contains(&"Red dragon") && names.contains(&"Pirate ship") && !names.contains(&"Cube"), "{names:?}");
    assert!(work("make a flying eagle in Blender").contains("it moves"));
    assert!(work("render").contains("ready"));
    assert!(work("make a video of it").contains(".mp4"));
    assert!(work("export it as stl").contains(".stl"));
    let out = PathBuf::from(std::env::var_os("ULTRON_TEST_OUT").expect("ULTRON_TEST_OUT"));
    for f in std::fs::read_dir(p.join("data/blender/renders")).unwrap().flatten() { std::fs::copy(f.path(), out.join(format!("chat.{}", f.path().extension().unwrap().to_string_lossy()))).unwrap(); }
    close_blender(&u);
}
