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
    let messages = Brain::messages("Hello, who are you?", "en", &[], &["likes coffee".into()], &chrono::Local::now());

    // one token: mostly the time to read the prompt (system prompt + question)
    let one = Gen { max_tokens: 1, ..CHAT };
    let t = Instant::now();
    engine.chat(&messages, &one).expect("model reads the prompt");
    let read = t.elapsed().as_secs_f32();
    println!("[model] prompt read in {read:.1}s");

    // a short answer: the prompt is kept from the first call, so this is the speed of writing
    let short = Gen { max_tokens: 33, ..CHAT };
    let t = Instant::now();
    let reply = engine.chat(&messages, &short).expect("model answers");
    let total = t.elapsed().as_secs_f32();
    println!("[model] {:.1} tokens/s, reply: {reply:?}", 33.0 / total.max(0.01));
    assert!(!reply.is_empty());

    // a follow-up: only the new part is read, so it starts much sooner than the first question
    let mut follow = messages.clone();
    follow.push(Msg { role: "assistant", content: reply.clone() });
    follow.push(Msg { role: "user", content: "And what can you do?".into() });
    let t = Instant::now();
    engine.chat(&follow, &one).expect("follow-up read");
    let read_again = t.elapsed().as_secs_f32();
    println!("[model] follow-up read in {read_again:.2}s (first question: {read:.2}s)");
    assert!(read_again < read, "the system prompt was read again");

    // a different conversation on the same engine still works (nothing shared but the start)
    let again = engine.chat(&[Msg { role: "user", content: "Say hi.".into() }], &short).expect("second answer");
    println!("[model] second: {again:?}");
    assert!(!again.is_empty());

    // through Brain, as the app does
    let brain = Brain::new(path, Some(4), 2048);
    brain.load(Box::new(ultron_brain::load));
    assert_eq!(brain.status(), "ready", "{:?}", brain.error());
}

/// Training mode with a real model: a note is written, a question interrupts the next one, and a file is used to answer.
#[test]
fn a_real_model_studies_and_gives_way() {
    let Some(path) = model() else { return };
    let brain = Brain::new(path, Some(4), 2048);
    brain.load(Box::new(ultron_brain::load));
    let text = "The Atlas project is run by Karim. Its budget is 1200 dirhams. The first meeting is on Monday at 10:00 in Rabat, \
                in the library. Everyone brings a laptop and the signed form. The second meeting is online, two weeks later.";
    let pages = ultron_core::learn::note_messages("atlas.txt", text);
    let t = Instant::now();
    let note = brain.study(&pages).expect("nobody is asking anything").expect("a note");
    println!("[model] note in {:.1}s: {note:?}", t.elapsed().as_secs_f32());
    assert!(note.len() > 40);

    let long = ultron_core::learn::note_messages("long.txt", &text.repeat(8));
    let (waited, answer) = std::thread::scope(|s| {
        let studying = s.spawn(|| brain.study(&long));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let t = Instant::now();
        let found = [ultron_core::learn::Found { title: "atlas.txt".into(), text: text.into(), own: true }];
        let answer = brain.reply_with("What is the budget of the Atlas project?", "en", &[], &[], &found).unwrap();
        let waited = t.elapsed().as_secs_f32();
        assert!(studying.join().unwrap().is_none(), "the study didn't give way");
        (waited, answer)
    });
    println!("[model] answered in {waited:.1}s while studying: {answer:?}");
    // (the small model used on GitHub isn't asked to be right)
    if std::env::var_os("ULTRON_TEST_SMART").is_some() {
        assert!(answer.replace([',', ' '], "").contains("1200"), "{answer}");
    }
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

/// How well the laptop's model turns requests into Blender actions (blender.rs). ULTRON_TEST_SMART=1, answers printed.
#[test]
fn builds_in_blender() {
    if std::env::var_os("ULTRON_TEST_SMART").is_none() { return }
    let Some(path) = std::env::var_os("ULTRON_TEST_MODEL") else { return };
    use ultron_core::{blender, brain::WORK};
    let mut brain = ultron_brain::load(std::path::Path::new(&path), 4, 2048).unwrap();
    let only = std::env::var("ULTRON_TEST_ASK").ok();
    let mut good = 0;
    let all = ["a house with two trees and a red car in front of it", "a snowman next to a pine tree", "une table avec une tasse bleue dessus", "put a small gold sphere on top of the Tower", "a lighthouse with a red roof"];
    let asks: Vec<&str> = only.as_deref().map(|a| a.split('|').collect()).unwrap_or(all.to_vec());
    for ask in &asks {
        let scene = serde_json::json!({"objects": [{"name": "Tower", "type": "mesh", "at": [5.0, 0.0, 2.0], "size": [1.0, 1.0, 4.0]}]});
        let mut wrong: Option<(String, String)> = None;
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let m = blender::messages(ask, &scene, true, wrong.as_ref().map(|(a, w)| (a.as_str(), w.as_str())));
            let answer = brain.chat(&m, &WORK).unwrap();
            let r = blender::from_answer(&answer, ask);
            println!("## {ask} ({:.1} s, {} letters)\n{}", t.elapsed().as_secs_f32(), answer.len(), match &r { Ok(Ok(a)) => { std::fs::write(format!("{}/built-{good}.json", std::env::temp_dir().display()), serde_json::to_string(a).unwrap()).unwrap(); answer.clone() } x => format!("{x:?}\n{answer}") });
            match r { Ok(Ok(_)) => { good += 1; break } Ok(Err(_)) => break, Err(why) => wrong = Some((answer, why)) }
        }
    }
    assert!(good * 4 >= asks.len() * 3, "only {good} of {}", asks.len());
}

/// The optional brain, for real: the switch in Settings downloads Gemma (3.1 GB), it answers, and the usual brain comes back.
/// ULTRON_TEST_MODEL=<usual.gguf> ULTRON_TEST_GEMMA=1 cargo test --release -p ultron-brain --test model gemma -- --nocapture
#[test]
fn gemma_on_and_off() {
    let (Some(usual), Some(_)) = (std::env::var_os("ULTRON_TEST_MODEL"), std::env::var_os("ULTRON_TEST_GEMMA")) else { return };
    let dir = tempfile::tempdir().unwrap();
    for d in ["models", "config"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
    std::fs::write(dir.path().join("config/settings.yaml"), "brain:\n  auto: false\n  threads: 4\n  model_file: usual.gguf\n").unwrap();
    std::fs::hard_link(&usual, dir.path().join("models/usual.gguf")).or_else(|_| std::fs::copy(&usual, dir.path().join("models/usual.gguf")).map(|_| ())).unwrap();
    let u = ultron_core::Ultron::new(dir.path(), &dir.path().join("ultron.exe")).unwrap();
    u.brain().set_loader(Box::new(ultron_brain::load));
    u.brain().set_waker(ultron_brain::load);
    u.brain().load_async();
    let memory = || std::fs::read_to_string("/proc/self/status").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS")).map(|l| l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024));
    let wait = |name: &str| {
        let t = std::time::Instant::now();
        while !(u.brain().status() == "ready" && u.brain().model_name().to_lowercase().starts_with(name)) {
            assert!(t.elapsed().as_secs() < 900, "{:?} {:?}", u.gemma_state(), u.brain().error());
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let said = u.brain().reply("What is the capital of Japan?", "en", &[], &[]).unwrap();
        println!("{name}: {said} ({:.0} s, {:?} MB)", t.elapsed().as_secs_f32(), memory());
        assert!(said.contains("Tokyo"), "{said}");
    };
    wait("usual");
    assert_eq!(u.settings_set("gemma", serde_json::json!(true))["ok"], true);
    wait("gemma");
    u.settings_set("gemma", serde_json::json!(false));
    wait("usual");
}

/// Coding, for real: the coding brain comes for the code, corrects itself, and leaves for the rest.
/// ULTRON_TEST_MODEL=<usual.gguf> ULTRON_TEST_CODER=<gemma.gguf> cargo test --release -p ultron-brain --test model coding -- --nocapture
#[test]
fn coding_and_back() {
    let (Some(usual), Some(coder)) = (std::env::var_os("ULTRON_TEST_MODEL"), std::env::var_os("ULTRON_TEST_CODER")) else { return };
    let dir = tempfile::tempdir().unwrap();
    for d in ["models", "config"] { std::fs::create_dir_all(dir.path().join(d)).unwrap(); }
    std::fs::write(dir.path().join("config/settings.yaml"), "brain:\n  auto: false\n  threads: 4\n  model_file: usual.gguf\n").unwrap();
    for (from, to) in [(usual, "usual.gguf"), (coder, ultron_core::ultron::gemma::FILE)] {
        let to = dir.path().join("models").join(to);
        std::fs::hard_link(&from, &to).or_else(|_| std::fs::copy(&from, &to).map(|_| ())).unwrap();
    }
    let u = ultron_core::Ultron::new(dir.path(), &dir.path().join("ultron.exe")).unwrap();
    u.brain().set_waker(ultron_brain::load);
    u.brain().load(Box::new(ultron_brain::load));
    let ask = |q: &str| {
        let t = std::time::Instant::now();
        let r = u.send_message(q, "typed");
        let mb = std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("VmRSS")).map(|l| l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024));
        println!("\n> {q}\n{}\n[{:.0} s, {mb:?} MB, {}]", r["reply"].as_str().unwrap(), t.elapsed().as_secs_f32(), r["action"]);
        (r["reply"].as_str().unwrap().to_string(), r["action"].clone())
    };
    let (r, a) = ask("Write a Rust function that returns the largest number of a list, or None if it is empty.");
    assert!(r.contains("```rust") && a == "code" && u.brain().coding());
    let (r, a) = ask("Maintenant, traduis-la en Python.");
    assert!(r.contains("```python") && a == "code");
    let (r, a) = ask("What is the capital of Japan?");
    assert!(r.contains("Tokyo") && a.is_null() && !u.brain().coding());
}

/// Two linked Ultrons: one has the brain, the other asks (core/src/home.rs).
#[test]
fn a_linked_pc_thinks_with_a_real_model() {
    use serde_json::{json, Value};
    let Some(path) = model() else { return };
    let pc = || {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("config")).unwrap();
        for f in ["settings.yaml", "apps.yaml"] {
            std::fs::copy(format!("{}/../../config/{f}", env!("CARGO_MANIFEST_DIR")), d.path().join("config").join(f)).unwrap();
        }
        let u = ultron_core::Ultron::new(d.path(), &d.path().join("Ultron.exe")).unwrap();
        (d, u)
    };
    let (_a, strong) = pc();
    let (_b, small) = pc();
    let call = |u: &ultron_core::Ultron, m: &str, a: Value| u.call(m, a.as_array().unwrap()).unwrap();
    let soon = |what: &str, f: &dyn Fn() -> bool| for i in 0.. {
        if f() { break }
        assert!(i < 600, "never: {what}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    strong.brain().switch(path);
    strong.brain().load(Box::new(ultron_brain::load));
    soon("the brain is ready", &|| strong.brain().status() == "ready");
    for u in [&strong, &small] { call(u, "settings_set", json!(["home_on", true])); }
    let r = call(&small, "home_add", json!([format!("127.0.0.1:{}", strong.home_port())]));
    let id = r["home"]["near"][0]["id"].clone();
    let code = call(&strong, "home_code", json!([]))["home"]["code"]["code"].clone();
    assert_eq!(call(&small, "home_link", json!([id, code]))["ok"], true);
    for lend in ["little", "full"] {
        call(&strong, "settings_set", json!(["home_lend", lend]));
        soon("it lends", &|| { let v = call(&small, "home_get", json!([])); v["home"]["pcs"][0]["lend"] == lend && v["home"]["pcs"][0]["thinks"] == true });
        let t = Instant::now();
        let r = call(&small, "send_message", json!(["Tell me one fact about the moon."]));
        println!("[linked, {lend}] {:.1}s: {}", t.elapsed().as_secs_f32(), r["reply"]);
        assert!(r["reply"].as_str().unwrap().len() > 10);
        assert!(small.brain().helped().is_some(), "{r}");
    }
}

/// The stop square of the chat: a long answer ends at once, and the next question is answered as usual.
#[test]
fn stops_when_asked() {
    use ultron_core::brain::{stop_answer, Answering, STOPPED};
    let Some(path) = model() else { return eprintln!("ULTRON_TEST_MODEL not set: skipped") };
    let mut engine = ultron_brain::load(&path, 4, 2048).expect("model loads");
    let ask = |t: &str| vec![Msg { role: "user", content: t.into() }];
    let owner = Answering::start();
    let presses = std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_secs(3)); stop_answer(); Instant::now() });
    let r = engine.chat(&ask("Write a very long story about a robot, at least 2000 words."), &Gen { max_tokens: 1500, ..CHAT });
    let late = presses.join().unwrap().elapsed().as_secs_f32();
    println!("[model] stopped {late:.2}s after the button");
    assert_eq!(r.expect_err("it went on to the end").to_string(), STOPPED);
    assert!(owner.cut() && late < 2.0);
    drop(owner);
    let owner = Answering::start();
    assert!(!engine.chat(&ask("Say hi."), &Gen { max_tokens: 20, ..CHAT }).expect("the next answer").is_empty() && !owner.cut());
}

/// Asleep, he gives the memory back; awake again, he goes on where he was, without reading everything again.
#[test]
fn sleeps_and_remembers() {
    let Some(path) = model() else { return };
    let memory = || std::fs::read_to_string("/proc/self/statm").ok().and_then(|s| s.split(' ').nth(1)?.parse::<f64>().ok()).unwrap_or(0.0) * 4096.0 / 1e9;
    let sure = Gen { max_tokens: 40, temperature: 0.01, ..CHAT };
    let ask = |engine: &mut Box<dyn ultron_core::brain::Engine>, m: &[Msg]| { let t = Instant::now(); (engine.chat(m, &sure).unwrap(), t.elapsed().as_secs_f32()) };
    let messages = Brain::messages("Why is the sky blue?", "en", &[], &[], &chrono::Local::now());
    let mut engine = ultron_brain::load(&path, 4, 2048).unwrap();
    let t = Instant::now();
    engine.warm(&messages);
    let read = t.elapsed().as_secs_f32();
    let (first, _) = ask(&mut engine, &messages);
    let full = memory();
    let note = engine.note().expect("nothing kept");
    drop(engine);
    let empty = memory();
    let t = Instant::now();
    let mut engine = ultron_brain::load(&path, 4, 2048).unwrap();
    let loaded = t.elapsed().as_secs_f32();
    let t = Instant::now();
    assert!(engine.remind(note), "the note wasn't taken");
    let reminded = t.elapsed().as_secs_f32();
    let t = Instant::now();
    engine.warm(&messages);
    let again = t.elapsed().as_secs_f32();
    let (second, _) = ask(&mut engine, &messages);
    println!("[sleep] {full:.2} GB awake, {empty:.2} asleep; loads in {loaded:.1}s; reads in {read:.1}s the first time, {:.2}s after the sleep", reminded + again);
    println!("[sleep] before: {first:?}\n[sleep] after:  {second:?}");
    assert!(reminded + again < read * 0.6, "everything was read again");
    assert_eq!(first, second);
    // the owner works in another program: half the cores, and what was read stays read
    ultron_core::calm::set_working(true);
    let t = Instant::now();
    engine.warm(&messages);
    let half = t.elapsed().as_secs_f32();
    let (_, there) = ask(&mut engine, &messages);
    ultron_core::calm::set_working(false);
    engine.warm(&messages);
    let (_, here) = ask(&mut engine, &messages);
    println!("[calm] changing to half the cores: {half:.2}s; 40 words in {there:.1}s with half, {here:.1}s with all");
    assert!(half < read * 0.6);
}

/// At the next start the instructions are there in a moment, and he answers the same. A damaged file is read again.
#[test]
fn instructions_stay_on_the_disk() {
    let Some(path) = model() else { return };
    let sure = Gen { max_tokens: 30, temperature: 0.01, ..CHAT };
    let messages = Brain::messages("Why is the sky blue?", "en", &[], &[], &chrono::Local::now());
    let kept = path.with_extension("read");
    let _ = std::fs::remove_file(&kept);
    let start = || {
        let mut engine = ultron_brain::load(&path, 4, 2048).unwrap();
        let t = Instant::now();
        engine.learn(&messages);
        let took = t.elapsed().as_secs_f32();
        (took, engine.chat(&messages, &sure).unwrap())
    };
    let (first, said) = start();
    assert!(kept.is_file(), "nothing was kept");
    let (second, again) = start();
    println!("[model] instructions: {first:.2}s the first time, {second:.2}s at the next start");
    assert!(second < first * 0.4 && said == again, "{said:?} {again:?}");
    let mut bytes = std::fs::read(&kept).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 255;
    std::fs::write(&kept, bytes).unwrap();
    let (third, still) = start();
    assert!(third > first * 0.5 && still == said, "a damaged file was used");
}
