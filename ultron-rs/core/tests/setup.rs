//! R6: ultron.exe sets itself up. The downloads themselves need the internet (CI runs `--setup` on Windows);
//! here: what Ultron says and does around them, on a temporary Ultron folder.
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::{setup, Ultron};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn ultron(extra: &str) -> (tempfile::TempDir, Arc<Ultron>) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::copy(Path::new(REPO).join("config/apps.yaml"), cfg.join("apps.yaml")).unwrap();
    let text = std::fs::read_to_string(Path::new(REPO).join("config/settings.yaml")).unwrap().replace("\r\n", "\n");
    std::fs::write(cfg.join("settings.yaml"), text + extra).unwrap();
    let u = Ultron::new(dir.path(), &dir.path().join("Ultron.exe")).unwrap();
    (dir, u)
}

fn texts(u: &Ultron) -> Vec<String> {
    u.store().messages_after(0, 100).iter().map(|m| m["text"].as_str().unwrap_or("").to_string()).collect()
}

fn ask(u: &Ultron, text: &str) -> String {
    u.call("send_message", &[json!(text)]).unwrap()["reply"].as_str().unwrap().to_string()
}

struct Fine;
impl Engine for Fine {
    fn chat(&mut self, _: &[Msg], _: &Gen) -> anyhow::Result<String> {
        Ok("At your service, sir.".into())
    }
}

#[test]
fn the_brain_wakes_up_once_it_is_downloaded() {
    let (d, u) = ultron("");
    let brain = u.brain();
    brain.set_loader(Box::new(|_, _, _| Ok(Box::new(Fine))));
    brain.load_async(); // nothing to load yet: the loader waits
    assert_eq!(brain.status(), "not_installed");
    brain.set_download(Some(42));
    assert!(ask(&u, "how are you?").starts_with("I'm downloading my brain, sir: 42% done."));

    // the download finishes: the file is there, and the brain picks it up by itself
    let file = d.path().join("models").join(u.specs()["using"].as_str().unwrap());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"gguf").unwrap();
    u.setup_finished(&[], Ok(vec!["brain"]));
    let t0 = Instant::now();
    while brain.status() != "ready" && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(brain.status(), "ready");
    assert_eq!(brain.path(), file);
    assert_eq!(ask(&u, "how are you?"), "At your service, sir.");
    assert!(texts(&u).iter().any(|t| t == "My brain is downloaded, sir. It's waking up now."));
}

#[test]
fn says_when_the_voice_and_ears_need_a_restart() {
    let (_d, u) = ultron("");
    u.setup_finished(&[], Ok(vec!["voice", "whisper"]));
    assert!(texts(&u).iter().any(|t| t == "Everything is downloaded, sir. Restart me once to use my voice and ears."));
    assert_eq!(u.brain().status(), "not_installed"); // no brain was downloaded
}

#[test]
fn a_failed_download_is_explained_and_resumed_later() {
    let (_d, u) = ultron("");
    u.brain().set_download(Some(10));
    u.setup_finished(&[], Err("couldn't reach huggingface.co: timed out".into()));
    let said = texts(&u);
    assert!(said.iter().any(|t| t.starts_with("I couldn't download") && t.contains("timed out")
                                && t.ends_with("I'll pick up where I stopped next time I start.")), "{said:?}");
    assert!(ask(&u, "hello?").starts_with("My brain isn't installed yet, sir. Connect me to the internet and restart me"));
    let log = u.call("get_state", &[json!(0)]).unwrap();
    assert_eq!(log["setup"]["stage"], "idle");
}

#[test]
fn setup_can_be_turned_off() {
    let (d, u) = ultron("");
    let f = d.path().join("config/settings.yaml");
    let text = std::fs::read_to_string(&f).unwrap().replace("setup:\n  auto: true", "setup:\n  auto: false");
    std::fs::write(&f, text).unwrap();
    let u = { drop(u); Ultron::new(d.path(), &d.path().join("Ultron.exe")).unwrap() };
    assert!(!u.start_setup());
    assert_eq!(u.setup_progress(), json!({"stage": "idle"}));
}

#[test]
fn the_dashboard_sees_the_downloads() {
    let (_d, u) = ultron("");
    let st: Value = u.call("get_state", &[json!(0)]).unwrap();
    assert_eq!(st["setup"], json!({"stage": "idle"}));
}

#[test]
fn health_check_without_settings() {
    let dir = tempfile::tempdir().unwrap();
    let text = setup::check(dir.path());
    assert!(text.starts_with("Ultron health check"), "{text}");
    assert!(text.contains("settings: MISSING") && text.contains("can't be read"), "{text}");
    assert!(text.contains("downloads: ") && text.contains(&format!("start with {}: ", ultron_core::platform::NAME)), "{text}");
}

/// The real thing, from sherpa-onnx's GitHub releases: the wake word (a .tar.bz2) and voice ID (a file),
/// the voice ID one stopped half-way first and resumed. `cargo test -p ultron-core --test setup -- --ignored`
#[test]
#[ignore]
fn live_downloads_from_github() {
    let (d, _u) = ultron("");
    let settings = ultron_core::settings::Settings::load(d.path()).unwrap();
    let plan = ultron_core::specs::recommend(&ultron_core::specs::Specs::detect());
    let todo: Vec<_> = setup::parts(d.path(), &settings, &plan).into_iter().filter(|p| p.group == "wake" || p.group == "voiceid").collect();
    assert_eq!(todo.len(), 2);
    // half a download left over from last time
    let spk = &todo[1];
    let first = reqwest::blocking::Client::new().get(&spk.url).header("Range", "bytes=0-999999").send().unwrap().bytes().unwrap();
    assert_eq!(first.len(), 1_000_000);
    std::fs::create_dir_all(spk.dest.parent().unwrap()).unwrap();
    std::fs::write(spk.dest.with_file_name(format!("{}.part", setup::SPK_NAME)), &first).unwrap();
    let progress = setup::Progress::default();
    assert_eq!(setup::run(&todo, &progress).unwrap(), vec!["wake", "voiceid"]);
    assert!(todo.iter().all(|p| p.done()));
    assert_eq!(progress.get()["stage"], "done");
    let wake = d.path().join("models/wake").join(setup::KWS_NAME);
    let mut names: Vec<String> = std::fs::read_dir(&wake).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    println!("{names:?}, voice ID {} bytes", std::fs::metadata(&spk.dest).unwrap().len());
    assert!(names.iter().any(|n| n.ends_with(".int8.onnx")) && names.contains(&"tokens.txt".to_string()));
    assert!(std::fs::metadata(&spk.dest).unwrap().len() > 20_000_000);
}

/// Only some bytes of a file (the sound's word reader is one half of one), stopped on the way and resumed.
#[test]
fn a_piece_of_a_file() {
    use std::io::{Read, Write};
    let whole: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model", l.local_addr().unwrap());
    let file = whole.clone();
    std::thread::spawn(move || for c in l.incoming() {
        let (mut c, mut b) = (c.unwrap(), [0u8; 4096]);
        let n = c.read(&mut b).unwrap();
        let ask = String::from_utf8_lossy(&b[..n]).to_lowercase();
        let (a, z) = ask.split("range: bytes=").nth(1).unwrap().split_once("\r\n").unwrap().0.split_once('-').map(|(a, z)| (a.parse::<usize>().unwrap(), z.parse::<usize>().unwrap())).unwrap();
        let _ = write!(c, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{z}/3000000\r\nConnection: close\r\n\r\n", z + 1 - a);
        let _ = c.write_all(&file[a..=z]);
    });
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("half.bin");
    let part = setup::Part { group: "pictures", label: "test".into(), url, dest: dest.clone(), mb: 2, kind: setup::Kind::Piece(500_000, 2_900_000), done_when: vec![dest.clone()] };
    let first = setup::fetch(&part, &mut |_, _| false);
    assert!(first == Err("stopped".into()) && !dest.exists(), "{first:?}");
    let left = std::fs::metadata(d.path().join("half.bin.part")).unwrap().len();
    assert!(left > 0 && left < 2_400_000);
    setup::fetch(&part, &mut |_, total| { assert_eq!(total, 2_400_000); true }).unwrap();
    assert!(std::fs::read(&dest).unwrap() == whole[500_000..2_900_000]);
}
