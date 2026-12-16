//! Runs a real .gguf through llama.cpp. Set ULTRON_TEST_MODEL to a model file (any size); skipped otherwise.
//! Windows CI uses Qwen2.5-0.5B; locally any Qwen file works (e.g. models\qwen2.5-3b-instruct-q4_k_m.gguf).
use std::path::PathBuf;
use std::time::Instant;
use ultron_core::brain::{Brain, Gen, Msg, CHAT};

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
    println!("[model] loaded in {:.1}s", t0.elapsed().as_secs_f32());
    let messages = Brain::messages("Hello, who are you?", &[], &["likes coffee".into()], &chrono::Local::now());

    // one token: mostly the time to read the prompt (system prompt + question)
    let one = Gen { max_tokens: 1, ..CHAT };
    let t = Instant::now();
    engine.chat(&messages, &one).expect("model reads the prompt");
    let read = t.elapsed().as_secs_f32();
    println!("[model] prompt read in {read:.1}s");

    // a short answer: the rest is the speed of writing
    let short = Gen { max_tokens: 33, ..CHAT };
    let t = Instant::now();
    let reply = engine.chat(&messages, &short).expect("model answers");
    let total = t.elapsed().as_secs_f32();
    println!("[model] {:.1} tokens/s, reply: {reply:?}", 32.0 / (total - read).max(0.01));
    assert!(!reply.is_empty());

    // a second question on the same engine (a fresh context each time)
    let again = engine.chat(&[Msg { role: "user", content: "Say hi.".into() }], &short).expect("second answer");
    println!("[model] second: {again:?}");

    // through Brain, as the app does
    let brain = Brain::new(path, Some(4), 2048);
    brain.load(Box::new(ultron_brain::load));
    assert_eq!(brain.status(), "ready", "{:?}", brain.error());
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
