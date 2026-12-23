//! The whole way from the chat to the real Blender with the real models: xvfb-run -a env
//! ULTRON_TEST_SCULPTOR=<folder of the models> ULTRON_TEST_OUT=<where the render goes> cargo test --release -p ultron-voice --test sculptor
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::net::RealHttp;
use ultron_core::{sculptor, Ultron};

#[test]
fn from_the_chat_to_blender() {
    let Some(models) = std::env::var_os("ULTRON_TEST_SCULPTOR").map(PathBuf::from) else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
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
    let work = |say: &str| {
        let first = u.call("send_message", &[json!(say)]).unwrap()["reply"].as_str().unwrap().to_string();
        let end = Instant::now() + Duration::from_secs(240);
        loop {
            let last = u.store().last_reply().unwrap_or_default();
            if last != first { println!("{say}\n  -> {last}"); return last }
            assert!(Instant::now() < end, "{say}: {first}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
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
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(u.blender().dir().join("alive.json")).unwrap()).unwrap();
    std::process::Command::new("kill").arg(v["pid"].to_string()).status().unwrap();
}
