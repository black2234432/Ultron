//! What Ultron changes on a battery, with little memory, without a network, in a loud room.
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use ultron_core::calm;
use ultron_core::net::{Http, Offline, Req};
use ultron_core::ultron::around::{Look, Power};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> { Err(Offline("no internet".into())) }
}
fn state(u: &Ultron) -> Value {
    u.call("get_state", &[json!(0)]).unwrap()
}
fn around(u: &Ultron) -> Value {
    state(u)["system"]["around"].clone()
}

// (one test: the processor's share is the same for the whole program)
#[test]
fn he_adapts_and_comes_back() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("config")).unwrap();
    std::fs::create_dir_all(d.path().join("secrets")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] { std::fs::copy(Path::new(REPO).join("config").join(f), d.path().join("config").join(f)).unwrap(); }
    std::fs::write(d.path().join("secrets/ai.json"), r#"{"chatgpt": "sk-test-not-real"}"#).unwrap();
    let u = Ultron::with_http(d.path(), &d.path().join("Ultron.exe"), Arc::new(NoNet)).unwrap();
    let quiet = Look { power: Some(Power { plugged: true, percent: 80 }), free_gb: 4.0, network: true };
    let on = |percent| Look { power: Some(Power { plugged: false, percent }), ..quiet.clone() };
    let told = || state(&u)["messages"].as_array().unwrap().iter().filter(|m| m["text"].as_str().unwrap_or("").contains("The battery is at")).count();

    u.adapt(quiet.clone());
    assert_eq!(around(&u), json!({"battery": null, "low": false, "tight": false, "offline": false}));
    assert_eq!((calm::saving(), calm::threads(4)), (false, 4));

    // the cable is pulled out, and the battery runs down: told once, and again only after it was charged
    u.adapt(on(60));
    assert_eq!((calm::threads(4), told()), (2, 0));
    for p in [20, 19, 12] { u.adapt(on(p)); }
    assert_eq!((told(), around(&u)["low"].clone()), (1, json!(true)));
    u.adapt(quiet.clone());
    assert!(!calm::saving());
    u.adapt(on(15));
    assert_eq!(told(), 2);

    // memory: it isn't on and off at the same line
    let free = |gb| Look { free_gb: gb, ..quiet.clone() };
    for (gb, tight) in [(1.0, false), (0.5, true), (1.0, true), (1.5, false)] {
        u.adapt(free(gb));
        assert_eq!(around(&u)["tight"], json!(tight), "{gb}");
    }

    // no network: the online AI isn't even asked, and is again at once when it is back
    let brain = u.brain();
    u.call("settings_set", &[json!("local_only"), json!(false)]).unwrap();
    assert_eq!(brain.next_source(), "chatgpt");
    u.adapt(Look { network: false, ..quiet.clone() });
    assert_eq!((brain.next_source(), around(&u)["offline"].clone()), ("local".into(), json!(true)));
    u.adapt(quiet.clone());
    assert_eq!(brain.next_source(), "chatgpt");

    // turned off: nothing of it stays
    u.adapt(Look { network: false, ..on(10) });
    u.call("settings_set", &[json!("adapt"), json!(false)]).unwrap();
    assert_eq!((around(&u), calm::saving(), brain.next_source()), (json!({}), false, "chatgpt".into()));
}
