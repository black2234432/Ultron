//! Face ID and the lock: a made-up camera and made-up models, the real rules.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use ultron_core::Ultron;

mod scene;
use scene::{follow, Scene};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn call(u: &Ultron, m: &str, a: Value) -> Value { u.call(m, a.as_array().unwrap()).unwrap() }
fn state(u: &Ultron) -> Value { call(u, "get_state", json!([0])) }

fn start(root: &Path, scene: &Arc<Mutex<Scene>>) -> Arc<Ultron> {
    std::fs::create_dir_all(root.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] { std::fs::copy(Path::new(REPO).join("config").join(f), root.join("config").join(f)).unwrap(); }
    let u = Ultron::new(root, Path::new("ultron.exe")).unwrap();
    scene::install(&u, scene);
    u
}

#[test]
fn the_face_opens_ultron() {
    let dir = tempfile::tempdir().unwrap();
    let scene = Arc::new(Mutex::new(Scene { who: Some(7), way: None }));
    let u = start(dir.path(), &scene);
    // learning needs a PIN, and the right one
    assert_eq!(call(&u, "face_begin", json!([""]))["error"], "no_pin");
    call(&u, "set_pin", json!(["2468"]));
    assert_eq!(call(&u, "face_begin", json!(["1111"]))["error"], "wrong_pin");
    assert_eq!(call(&u, "face_check", json!([]))["error"], "open");
    assert_eq!(call(&u, "face_begin", json!(["2468"]))["ok"], true);
    let v = follow(&u, &scene);
    assert_eq!((v["stage"].as_str(), v["learn"].as_bool()), (Some("yes"), Some(true)), "{v}");
    assert!(v["picture"].as_str().unwrap().starts_with("data:image/jpeg;base64,"));
    assert_eq!(state(&u)["face"], json!({"on": true, "learned": true, "ready": true, "pin_only": false}));
    // only numbers are kept
    let kept = std::fs::read_to_string(dir.path().join("data/faceid.json")).unwrap();
    assert!(!kept.contains("jpeg") && serde_json::from_str::<Value>(&kept).unwrap()["front"].as_array().unwrap().len() == 128);
    drop(u);

    // the next start: closed, until the face is seen
    let u = start(dir.path(), &scene);
    let st = state(&u);
    assert_eq!((st["locked"].as_bool(), st["lock_reason"].as_str()), (Some(true), Some("face")));
    assert!(u.face_needed());
    for m in ["face_begin", "face_forget", "face_cameras", "settings_get", "send_message"] { assert_eq!(call(&u, m, json!(["2468"]))["error"], "locked", "{m}"); }
    assert_eq!(call(&u, "face_check", json!([]))["ok"], true);
    assert_eq!(follow(&u, &scene)["stage"], "yes");
    assert_eq!(state(&u)["locked"], false);

    // closed by hand: another face doesn't open it, and after three only the PIN does
    call(&u, "lock", json!([]));
    assert!(u.face_needed());
    scene.lock().who = Some(8);
    for left in [2, 1, 0] {
        assert_eq!(call(&u, "face_check", json!([]))["ok"], true);
        let v = follow(&u, &scene);
        assert_eq!((v["stage"].as_str(), v["say"].as_str(), v["left"].as_i64()), (Some("no"), Some("stranger"), Some(left)));
    }
    scene.lock().who = Some(7);
    assert_eq!(call(&u, "face_check", json!([]))["error"], "pin");
    drop(u);
    let u = start(dir.path(), &scene); // starting again doesn't give more tries
    assert_eq!(call(&u, "face_check", json!([]))["error"], "pin");
    assert!(!u.face_needed() && state(&u)["face"]["pin_only"] == true);
    assert_eq!(call(&u, "unlock", json!(["2468"]))["ok"], true);
    call(&u, "lock", json!([]));
    assert_eq!(call(&u, "face_check", json!([]))["ok"], true);
    assert_eq!(follow(&u, &scene)["stage"], "yes");

    // a camera that isn't there says so
    assert_eq!(call(&u, "settings_set", json!(["camera", "Gone"]))["ok"], true);
    call(&u, "lock", json!([]));
    call(&u, "face_check", json!([]));
    let v = follow(&u, &scene);
    assert_eq!((v["stage"].as_str(), v["error"].as_str()), (Some("error"), Some("no camera Gone")));
    call(&u, "unlock", json!(["2468"]));
    assert_eq!(call(&u, "settings_set", json!(["camera", "Webcam"]))["ok"], true);

    // every time: closed as soon as the dashboard shrinks to the bar
    assert_eq!(call(&u, "settings_set", json!(["face_again", "sometimes"]))["error"], "bad_value");
    call(&u, "settings_set", json!(["face_again", "always"]));
    u.set_mode("full");
    assert_eq!(state(&u)["locked"], false);
    u.set_mode("bar");
    assert_eq!(state(&u)["lock_reason"], "face");

    // the file with the face taken away: the PIN, not an open door
    std::fs::remove_file(dir.path().join("data/faceid.json")).unwrap();
    drop(u);
    let u = start(dir.path(), &scene);
    assert_eq!((state(&u)["locked"].as_bool(), call(&u, "face_check", json!([]))["error"].as_str()), (Some(true), Some("pin")));
    call(&u, "unlock", json!(["2468"]));
    assert_eq!(call(&u, "face_forget", json!(["1"]))["error"], "wrong_pin");
    assert_eq!(call(&u, "face_forget", json!(["2468"]))["ok"], true);
    assert_eq!(state(&u)["face"]["on"], false);
    let log: Vec<String> = u.store().recent_activity(&["security"], 50).iter().map(|a| a["text"].as_str().unwrap_or("").to_string()).collect();
    for t in ["Face ID set up", "Unlocked by face", "Face ID: another face (3/3)", "Face ID deleted"] { assert!(log.iter().any(|l| l == t), "{t}: {log:?}"); }
}
