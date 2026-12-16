//! Runs a real .gguf through llama.cpp. Set ULTRON_TEST_MODEL to a model file (any size); skipped otherwise.
//! Windows CI uses a 15M-parameter story model; locally any Qwen file works (e.g. models\qwen2.5-3b-instruct-q4_k_m.gguf).
use std::path::PathBuf;
use std::time::Instant;
use ultron_core::brain::{Brain, Msg, CHAT};

fn model() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("ULTRON_TEST_MODEL")?);
    p.exists().then_some(p)
}

#[test]
fn a_real_model_answers() {
    let Some(path) = model() else {
        eprintln!("ULTRON_TEST_MODEL not set: skipped");
        return;
    };
    let t0 = Instant::now();
    let mut engine = ultron_brain::load(&path, 4, 2048).expect("model loads");
    println!("loaded in {:.1}s", t0.elapsed().as_secs_f32());
    let messages = Brain::messages("Hello, who are you?", &[], &["likes coffee".into()], &chrono::Local::now());
    let t1 = Instant::now();
    let reply = engine.chat(&messages, &CHAT).expect("model answers");
    println!("reply in {:.1}s: {reply:?}", t1.elapsed().as_secs_f32());
    // a second question on the same engine (a fresh context each time)
    let again = engine.chat(&[Msg { role: "user", content: "Say hi.".into() }], &CHAT).expect("second answer");
    println!("second: {again:?}");

    // through Brain, as the app does
    let brain = Brain::new(path, Some(4), 2048);
    brain.load(Box::new(ultron_brain::load));
    assert_eq!(brain.status(), "ready", "{:?}", brain.error());
    let r = brain.reply("Bonjour, qui es-tu ?", "fr", &[], &[]).unwrap();
    assert!(!r.is_empty());
}

#[test]
fn a_missing_or_broken_file_is_a_clear_error() {
    let dir = std::env::temp_dir().join("ultron-brain-test");
    std::fs::create_dir_all(&dir).unwrap();
    let e = ultron_brain::load(&dir.join("nope.gguf"), 2, 512).err().unwrap();
    assert!(e.to_string().contains("is missing"));
    std::fs::write(dir.join("bad.gguf"), b"not a model").unwrap();
    let brain = Brain::new(dir.join("bad.gguf"), Some(2), 512);
    brain.load(Box::new(ultron_brain::load));
    assert_eq!(brain.status(), "error");
    assert!(brain.reply("hi", "en", &[], &[]).unwrap().starts_with("My brain failed to start, sir: couldn't read bad.gguf"));
}
