//! A game starts and Ultron leaves; and what he says when he is back.
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::{sync::atomic::{AtomicUsize, Ordering}, time::{Duration, Instant}};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct NoNet;
impl Http for NoNet {
    fn request(&self, _: &Req) -> Result<(u16, Value), Offline> { Err(Offline("no internet".into())) }
}

fn open(p: &Path) -> Arc<Ultron> {
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] { std::fs::copy(Path::new(REPO).join("config").join(f), p.join("config").join(f)).unwrap(); }
    Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(NoNet)).unwrap()
}
fn call(u: &Ultron, m: &str, a: Value) -> Value {
    u.call(m, a.as_array().unwrap()).unwrap()
}
fn say(u: &Ultron, t: &str) -> String {
    call(u, "send_message", json!([t]))["reply"].as_str().unwrap_or("").into()
}
#[cfg(unix)]
fn chat(u: &Ultron) -> String {
    call(u, "get_state", json!([0]))["messages"].to_string()
}

#[test]
fn what_is_a_game() {
    let d = tempfile::tempdir().unwrap();
    let u = open(d.path());
    let lists = || (u.prefs().get("games_mine"), u.prefs().get("games_never"));
    assert!(say(&u, "Heroes 3 is a game").contains("When Heroes 3 starts, I close"));
    assert!(say(&u, "Paint n'est pas un jeu").contains("Je reste quand Paint"));
    assert_eq!(lists(), (json!(["Heroes 3"]), json!(["Paint"])));
    // he changes his mind
    assert!(say(&u, "heroes 3 isn't a game.").contains("I stay"));
    assert!(say(&u, "Paint, c'est un jeu").contains("me ferme"));
    assert_eq!(lists(), (json!(["Paint"]), json!(["heroes 3"])));
    assert!(say(&u, "Paint, ce n'est pas un jeu").contains("Je reste quand Paint"));
    say(&u, "Paint is a game");
    // a question or a chat isn't an order
    let before = lists();
    for t in ["what is a game", "life is a game", "do you think that chess with friends is a game"] { say(&u, t); }
    assert_eq!(lists(), before);
}

/// The whole way, with a real program in a folder of games.
#[cfg(unix)]
#[test]
fn a_game_closes_him() {
    let d = tempfile::tempdir().unwrap();
    let game = |title: &str| {
        let dir = d.path().join("steamapps/common").join(title);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("play");
        std::fs::copy(which::which("sleep").unwrap(), &exe).unwrap();
        std::os::unix::fs::PermissionsExt::set_mode(&mut std::fs::metadata(&exe).unwrap().permissions(), 0o755);
        let mut c = std::process::Command::new(&exe);
        // (busybox and some systems have one program for all tools, that looks at its name)
        std::os::unix::process::CommandExt::arg0(&mut c, "sleep");
        c.arg("60").spawn().unwrap()
    };
    let mut old = game("Celeste");
    let u = open(d.path());
    for k in ["gemma", "coder"] { call(&u, "settings_set", json!([k, false])); } // (2.5 GB would be downloaded)
    let left = Arc::new(AtomicUsize::new(0));
    let l = left.clone();
    u.set_quitter(Box::new(move || { l.fetch_add(1, Ordering::SeqCst); }));
    u.start_background();
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(left.load(Ordering::SeqCst), 0, "a game that was open before him");
    // told that it isn't one
    say(&u, "Hades is not a game");
    let mut no = game("Hades");
    std::thread::sleep(Duration::from_millis(4500));
    assert_eq!(left.load(Ordering::SeqCst), 0, "the owner said it isn't a game");
    let mut new = game("Hollow Knight");
    let t = Instant::now();
    while left.load(Ordering::SeqCst) == 0 { assert!(t.elapsed() < Duration::from_secs(8), "he stayed"); std::thread::sleep(Duration::from_millis(20)) }
    println!("closed after {:.1} s", t.elapsed().as_secs_f32());
    for c in [&mut old, &mut no, &mut new] {
        assert!(c.try_wait().unwrap().is_none(), "he closed a game");
        c.kill().unwrap();
        c.wait().unwrap();
    }
    drop(u);
    // back: he says why, once
    let u = open(d.path());
    u.start_background();
    let said = chat(&u);
    assert!(said.contains("to leave the whole PC to Hollow Knight, sir") && said.contains("Hollow Knight is not a game"), "{said}");
    assert!(say(&u, "it is not a game").contains("I stay when Hollow Knight"));
    drop(u);
    let u = open(d.path());
    u.start_background();
    assert_eq!(chat(&u).matches("leave the whole PC to").count(), 1);
}
