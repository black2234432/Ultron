//! From the chat to a picture and a video, with the real models:
//! ULTRON_TEST_PICTURES=<folder with dream, hyper and motion.safetensors, and sound-1.bin to hear the videos> ULTRON_TEST_SCULPTOR=<the sculptor's models>
//! ULTRON_TEST_OUT=<where what it makes goes> cargo test --release -p ultron-voice --test picture -- --nocapture
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::net::RealHttp;
use ultron_core::{picture, sculptor, Ultron};

#[test]
fn makes_a_picture_and_a_video() {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let (Some(models), Some(shared), Some(out)) = (var("ULTRON_TEST_PICTURES"), var("ULTRON_TEST_SCULPTOR"), var("ULTRON_TEST_OUT")) else { return };
    // on the same disk, for the links
    let dir = tempfile::tempdir_in(&out).unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config")).join(f), p.join("config").join(f)).unwrap();
    }
    for (from, to) in [(&models, picture::dir(p)), (&shared, sculptor::dir(p))] {
        std::fs::create_dir_all(&to).unwrap();
        for f in std::fs::read_dir(from).unwrap().flatten().filter(|f| f.path().is_file()) {
            std::fs::hard_link(f.path().canonicalize().unwrap(), to.join(f.file_name())).unwrap();
        }
    }
    assert!(picture::missing(p).is_empty(), "{:?}", picture::missing(p));
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(RealHttp)).unwrap();
    u.set_opener(Box::new(|_| {}));
    u.set_easel(Arc::new(ultron_voice::picture::make));
    for (say, kind) in std::env::var("ULTRON_TEST_SAY").unwrap_or("make a picture of a red dragon on a snowy mountain|make it move|make it square|make it a gif".into()).split('|').map(|s| (s, ["png", "mp4", "gif"])) {
        let t = Instant::now();
        let first = u.call("send_message", &[json!(say)]).unwrap()["reply"].as_str().unwrap().to_string();
        let last = loop {
            let last = u.store().last_reply().unwrap_or_default();
            if last != first { break last }
            assert!(t.elapsed() < Duration::from_secs(1500), "{say}: {first}");
            std::thread::sleep(Duration::from_millis(100));
        };
        println!("{say}\n  -> {last} ({:.1} s)", t.elapsed().as_secs_f32());
        let file = PathBuf::from(last.lines().next().unwrap().split_once("sir: ").expect("a file").1);
        assert!(kind.contains(&file.extension().unwrap().to_str().unwrap()));
        std::fs::copy(&file, out.join(file.file_name().unwrap())).unwrap();
    }
    assert!(picture::ready(p) && !picture::dir(p).join("dream.safetensors").exists());
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") { println!("{}", s.lines().find(|l| l.starts_with("VmHWM")).unwrap_or("")) }
}
