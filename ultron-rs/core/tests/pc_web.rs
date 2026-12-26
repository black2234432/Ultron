//! Step 6 and 7 in Rust: volume, media keys, lock, screenshots, closing apps, and web search read
//! aloud. The same cases as tests/test_music.py and tests/test_search.py: a fake PC and a fake
//! search engine record what Ultron asks them to do (no real internet, nothing pressed).
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::pc::{Os, Pc};
use ultron_core::web::{fallback_answer, tidy_answer, Searcher, WebSearch};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

// --- fakes -------------------------------------------------------------------------------------

#[derive(Default)]
struct PcRec {
    keys: Vec<u8>,
    level: f32,
    muted: bool,
    locked: bool,
    killed: Vec<String>,
}
struct FakeOs(Arc<Mutex<PcRec>>);
impl Os for FakeOs {
    fn real(&self) -> bool { true }
    fn press(&self, vk: u8) -> bool { self.0.lock().unwrap().keys.push(vk); true }
    fn volume_get(&self) -> Result<(f32, bool), String> { let r = self.0.lock().unwrap(); Ok((r.level, r.muted)) }
    fn volume_set(&self, s: f32) -> Result<(), String> { let mut r = self.0.lock().unwrap(); r.level = s; r.muted = false; Ok(()) }
    fn volume_mute(&self, on: bool) -> Result<(), String> { self.0.lock().unwrap().muted = on; Ok(()) }
    fn lock_workstation(&self) -> bool { self.0.lock().unwrap().locked = true; true }
    fn screenshot(&self, path: &Path) -> bool { std::fs::write(path, b"png").is_ok() }
    fn running(&self) -> Option<Vec<String>> { Some(vec!["Spotify.exe".into()]) }
    fn taskkill(&self, name: &str) -> bool { self.0.lock().unwrap().killed.push(name.into()); true }
}

fn text_results() -> Vec<Value> {
    serde_json::from_value(json!([
        {"title": "Raja Casablanca 2-1 Wydad: match report", "href": "https://www.hespress.com/raja-wydad",
         "body": "Raja Casablanca beat Wydad 2-1 on Sunday evening at the Mohammed V stadium in the Botola Pro derby."},
        {"title": "Botola Pro: Raja wins the derby", "href": "https://le360.ma/sport/raja",
         "body": "Raja won the Casablanca derby 2-1 thanks to a late goal."},
        {"title": "duplicate", "href": "https://le360.ma/sport/raja/", "body": "same page again"},
        {"title": "no snippet", "href": "https://example.com", "body": ""},
    ])).unwrap()
}
fn news_results() -> Vec<Value> {
    vec![json!({"title": "Raja beat Wydad", "url": "https://www.mapexpress.ma/raja", "body": "Raja beat Wydad 2-1 in the derby.",
                "source": "MAP Express", "date": "2026-12-13T21:30:00+00:00"})]
}

#[derive(Default)]
struct Engine2 {
    text: Option<Vec<Value>>,
    news: Option<Vec<Value>>,
    error: Option<String>,
    calls: Vec<Value>,
}
#[derive(Clone, Default)]
struct FakeSearcher(Arc<Mutex<Engine2>>);
impl Searcher for FakeSearcher {
    fn search(&self, kind: &str, query: &str, region: &str, _max: usize, timelimit: Option<&str>, _t: u64) -> Result<Vec<Value>, String> {
        let mut e = self.0.lock().unwrap();
        e.calls.push(json!({"kind": kind, "query": query, "region": region, "timelimit": timelimit}));
        if let Some(err) = &e.error {
            return Err(err.clone());
        }
        Ok(if kind == "news" { e.news.clone().unwrap_or_else(news_results) } else { e.text.clone().unwrap_or_else(text_results) })
    }
}

/// The local LLM: answers with a fixed text and remembers what it was asked.
struct FakeBrain(Arc<Mutex<(Option<String>, Vec<String>)>>);
impl Engine for FakeBrain {
    fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
        let mut s = self.0.lock().unwrap();
        s.1.push(format!("{}\n{}", m[0].content, m[1].content));
        s.0.clone().ok_or_else(|| anyhow::anyhow!("no answer"))
    }
}

struct T {
    _dir: tempfile::TempDir,
    u: Arc<Ultron>,
    pc: Arc<Mutex<PcRec>>,
    web: FakeSearcher,
    brain: Arc<Mutex<(Option<String>, Vec<String>)>>,
    opened: Arc<Mutex<Vec<String>>>,
    shots: PathBuf,
}

fn setup_with(search_enabled: bool) -> T {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    if !search_enabled {
        let p = dir.path().join("config/settings.yaml");
        let s = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n") // Windows checkouts end lines with \r\n
            .replacen("search:\n", "search:\n  enabled: false\n", 1)
            .replacen("  enabled: true             # false = open the results", "  # false = open the results", 1);
        std::fs::write(p, s).unwrap();
    }
    std::fs::create_dir_all(dir.path().join("models")).unwrap();
    std::fs::write(dir.path().join("models/qwen2.5-3b-instruct-q4_k_m.gguf"), b"x").unwrap();
    let u = Ultron::new(dir.path(), &dir.path().join("Ultron.exe")).unwrap();
    let pc = Arc::new(Mutex::new(PcRec { level: 0.4, ..Default::default() }));
    let shots = dir.path().join("shots");
    u.set_pc(Pc::new(Box::new(FakeOs(pc.clone())), Some(shots.clone())));
    let web = FakeSearcher::default();
    u.set_searcher(Box::new(web.clone()));
    let brain = Arc::new(Mutex::new((Some("Raja beat Wydad 2-1 on Sunday, sir [1]. See https://hespress.com".to_string()), vec![])));
    let b = brain.clone();
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(FakeBrain(b.clone())))));
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    u.set_opener(Box::new(move |t| rec.lock().unwrap().push(t.to_string())));
    T { _dir: dir, u, pc, web, brain, opened, shots }
}

fn setup() -> T {
    setup_with(true)
}

impl T {
    fn say(&self, text: &str) -> Value {
        self.u.call("send_message", &[json!(text)]).unwrap()
    }
    fn call(&self, m: &str, args: Value) -> Value {
        self.u.call(m, args.as_array().unwrap()).unwrap()
    }
    fn wait_done(&self) -> Value {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if let Some(row) = self.u.store().recent_searches(1).first() {
                if row["status"] == "done" || row["status"] == "error" {
                    return row.clone();
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("search did not finish");
    }
}

// --- the search module (test_search.py) --------------------------------------------------------

#[test]
fn search_cleans_and_dedupes() {
    let s = WebSearch::new(&json!({}), Some(Box::new(FakeSearcher::default())));
    let out = s.search("best tajine in Rabat", "en").unwrap();
    assert_eq!(out["news"], false);
    let urls: Vec<&str> = out["results"].as_array().unwrap().iter().map(|r| r["url"].as_str().unwrap()).collect();
    assert_eq!(urls, ["https://www.hespress.com/raja-wydad", "https://le360.ma/sport/raja"]); // no duplicate, no empty
    assert_eq!(out["results"][0]["source"], "hespress.com");
}

#[test]
fn news_questions_search_news_first_and_regions() {
    let f = FakeSearcher::default();
    let s = WebSearch::new(&json!({}), Some(Box::new(f.clone())));
    let out = s.search("qui a gagné le match du Raja hier", "fr").unwrap();
    assert_eq!(out["news"], true);
    let calls = f.0.lock().unwrap().calls.clone();
    assert_eq!(calls.iter().map(|c| c["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["news", "text"]);
    assert_eq!((calls[0]["timelimit"].as_str(), calls[0]["region"].as_str()), (Some("w"), Some("fr-fr")));
    assert_eq!(out["results"][0]["date"], "2026-12-13");
    assert_eq!(out["results"][0]["source"], "MAP Express");
    s.search("capital of Japan", "en").unwrap();
    let last = f.0.lock().unwrap().calls.last().cloned().unwrap();
    assert_eq!((last["region"].as_str(), last["kind"].as_str()), (Some("us-en"), Some("text")));
}

#[test]
fn search_errors() {
    let f = FakeSearcher::default();
    { let mut e = f.0.lock().unwrap(); e.text = Some(vec![]); e.news = Some(vec![]); }
    let e = WebSearch::new(&json!({}), Some(Box::new(f))).search("zzqx", "en").unwrap_err();
    assert_eq!(e.code, "no_results");
    let f = FakeSearcher::default();
    f.0.lock().unwrap().error = Some("Failed to establish".into());
    assert_eq!(WebSearch::new(&json!({}), Some(Box::new(f.clone()))).search("x", "en").unwrap_err().code, "offline");
    f.0.lock().unwrap().error = Some("No results found.".into());
    assert_eq!(WebSearch::new(&json!({}), Some(Box::new(f))).search("x", "en").unwrap_err().code, "no_results");
    let off = WebSearch::new(&json!({"enabled": false}), Some(Box::new(FakeSearcher::default())));
    assert_eq!(off.search("x", "en").unwrap_err().code, "disabled");
}

#[test]
fn context_is_short_and_numbered() {
    let long: Vec<Value> = (0..10).map(|i| json!({"title": format!("T{i}"), "url": format!("https://s{i}.com"),
        "snippet": "x".repeat(300), "source": format!("s{i}.com"), "date": ""})).collect();
    let ctx = WebSearch::context(&long, 1000);
    assert!(ctx.starts_with("[1] T0") && ctx.chars().count() <= 1400 && !ctx.contains("[10]"));
}

#[test]
fn tidy_and_fallback() {
    assert_eq!(tidy_answer("Raja won 2-1, sir [1][2]. **More** at https://x.com/a"), "Raja won 2-1, sir. More at");
    let res = [json!({"title": "t", "url": "u", "snippet": "Rabat is the capital of Morocco. It has 600,000 people.",
                      "source": "wikipedia.org", "date": ""})];
    assert_eq!(fallback_answer("capital", &res, "en"), "Here's what I found, sir, according to wikipedia.org: Rabat is the capital of Morocco.");
    assert!(fallback_answer("capital", &res, "fr").starts_with("Voici ce que j'ai trouvé, monsieur, selon wikipedia.org"));
}

// --- through the router and Ultron -------------------------------------------------------------

#[test]
fn search_runs_in_background_and_is_read_aloud() {
    let t = setup();
    let r = t.say("Ultron, search who won the Raja match");
    assert_eq!(r["reply"], "One moment, sir. I'm looking it up.");
    assert_eq!(r["action"], "searching the web");
    let row = t.wait_done();
    assert_eq!((row["status"].as_str(), row["query"].as_str()), (Some("done"), Some("who won the Raja match")));
    assert_eq!(row["answer"], "Raja beat Wydad 2-1 on Sunday, sir. See");
    let sources: Vec<&str> = row["sources"].as_array().unwrap().iter().map(|s| s["source"].as_str().unwrap()).collect();
    assert_eq!(sources[..2], ["MAP Express", "hespress.com"]);
    let asked = t.brain.lock().unwrap().1[0].clone();
    assert!(asked.contains("[1] Raja beat Wydad") && asked.contains("Reply in English"), "{asked}");
    let st = t.call("get_state", json!([0]));
    let ev: Vec<&Value> = st["events"].as_array().unwrap().iter().filter(|e| e["type"] == "search_done").collect();
    assert_eq!(ev[0]["text"], row["answer"]);
    assert_eq!(ev[0]["ok"], true);
    let last = st["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["role"].as_str(), last["action"].as_str()), (Some("ultron"), Some("web · 3 sources")));
    assert_eq!(last["text"], row["answer"]);
    assert_eq!(st["searches"][0]["answer"], row["answer"]);
}

#[test]
fn french_search() {
    let t = setup();
    t.brain.lock().unwrap().0 = Some("Le Raja a battu le Wydad 2-1, monsieur.".into());
    assert_eq!(t.say("cherche le résultat du match du Raja")["reply"], "Un instant, monsieur, je me renseigne.");
    assert_eq!(t.wait_done()["answer"], "Le Raja a battu le Wydad 2-1, monsieur.");
    assert!(t.brain.lock().unwrap().1[0].contains("Reply in French"));
}

#[test]
fn no_brain_reads_best_snippet() {
    let t = setup();
    t.brain.lock().unwrap().0 = None;
    t.say("search capital of Morocco");
    assert!(t.wait_done()["answer"].as_str().unwrap().starts_with("Here's what I found, sir, according to hespress.com:"));
}

#[test]
fn search_failures_are_spoken() {
    let t = setup();
    t.web.0.lock().unwrap().error = Some("Failed to establish a new connection".into());
    t.say("search anything");
    let row = t.wait_done();
    assert_eq!(row["status"], "error");
    assert!(row["answer"].as_str().unwrap().contains("can't reach the internet"));
    let st = t.call("get_state", json!([0]));
    assert!(st["events"].as_array().unwrap().iter().any(|e| e["type"] == "search_done" && e["ok"] == false));
}

#[test]
fn nothing_found() {
    let t = setup();
    { let mut e = t.web.0.lock().unwrap(); e.text = Some(vec![]); e.news = Some(vec![]); }
    t.say("search zzqxv");
    assert_eq!(t.wait_done()["answer"], "I found nothing about zzqxv, sir.");
}

#[test]
fn questions_that_need_the_web() {
    for (text, query) in [
        ("who won the Raja match yesterday?", "who won the Raja match yesterday"),
        ("qui a gagné le match du Raja hier ?", "qui a gagné le match du Raja hier"),
        ("prix du bitcoin ?", "prix du bitcoin"),
        ("how much is the iPhone 17 in Morocco?", "how much is the iPhone 17 in Morocco"),
        ("what's the latest news about Morocco", "latest news Morocco"),
        ("les dernières nouvelles du Raja", "actualités Raja"),
        ("les actualités", "actualités du jour"),
        ("what's the news?", "today's top news"),
        ("look up the train times Rabat Casablanca", "the train times Rabat Casablanca"),
    ] {
        let t = setup();
        let r = t.say(text);
        assert_eq!(r["action"], "searching the web", "{text}");
        assert_eq!(t.wait_done()["query"], query);
    }
}

#[test]
fn open_results_and_disabled_search() {
    let t = setup();
    assert!(t.say("open the results")["reply"].as_str().unwrap().contains("haven't searched"));
    t.say("search tajine recipe");
    t.wait_done();
    let r = t.say("ouvre les résultats");
    assert_eq!(r["silent"], true);
    assert_eq!(t.opened.lock().unwrap().last().unwrap(), "https://duckduckgo.com/?q=tajine+recipe");

    let t = setup_with(false);
    let r = t.say("search tajine recipe");
    assert_eq!(t.opened.lock().unwrap().last().unwrap(), "https://duckduckgo.com/?q=tajine+recipe");
    assert!(r["reply"].as_str().unwrap().contains("results"));
    assert!(t.web.0.lock().unwrap().calls.is_empty());
}

// --- volume and PC (test_music.py) -------------------------------------------------------------

#[test]
fn volume_commands() {
    let t = setup();
    assert_eq!(t.say("volume 30")["reply"], "Volume at 30 %, sir.");
    assert_eq!(t.say("monte le son")["reply"], "Volume à 40 %, monsieur.");
    assert!((t.pc.lock().unwrap().level - 0.4).abs() < 1e-6);
    let r = t.say("mute");
    assert!(t.pc.lock().unwrap().muted);
    assert_eq!(r["silent"], true);
    t.say("unmute");
    assert!(!t.pc.lock().unwrap().muted);
    // the dashboard's slider and mute button
    assert_eq!(t.call("volume_set", json!([55]))["level"], 55);
    assert_eq!(t.call("get_state", json!([0]))["volume"], json!({"level": 55, "muted": false}));
    assert_eq!(t.call("volume_mute", json!([true]))["ok"], true);
    assert!(t.pc.lock().unwrap().muted);
}

#[test]
fn media_keys_without_spotify() {
    let t = setup();
    assert_eq!(t.say("next song")["action"], "⏭ next");
    assert_eq!(t.call("media_button", json!(["toggle"]))["via"], "keys");
    assert_eq!(t.pc.lock().unwrap().keys, vec![0xB0, 0xB3]);
    assert_eq!(t.call("media_button", json!(["rm -rf"])), json!({"ok": false}));
    assert!(t.say("like this song")["reply"].as_str().unwrap().to_lowercase().contains("connect"));
}

#[test]
fn lock_pc_is_not_lock_dashboard() {
    let t = setup();
    let r = t.say("Ultron, lock the computer");
    assert_eq!(r["reply"], "Locking the computer, sir.");
    assert!(t.pc.lock().unwrap().locked);
    assert_eq!(t.call("get_state", json!([0]))["locked"], false);
    assert_eq!(t.say("verrouille l'ordinateur")["reply"], "Je verrouille l'ordinateur, monsieur.");
}

#[test]
fn screenshot() {
    let t = setup();
    let hidden = Arc::new(Mutex::new(vec![]));
    let h = hidden.clone();
    t.u.set_window_hider(Box::new(move |hide| h.lock().unwrap().push(hide)));
    assert!(t.say("take a screenshot")["reply"].as_str().unwrap().contains("Screenshot saved"));
    assert!(t.say("fais une capture d'écran")["reply"].as_str().unwrap().contains("Capture enregistrée"));
    assert_eq!(*hidden.lock().unwrap(), vec![true, false, true, false]);
    assert!(std::fs::read_dir(&t.shots).unwrap().count() >= 1);
}

#[test]
fn close_apps() {
    let t = setup();
    assert_eq!(t.say("close Spotify")["reply"], "Spotify is closed, sir.");
    assert_eq!(t.pc.lock().unwrap().killed, vec!["Spotify.exe"]);
    assert_eq!(t.say("ferme Chrome")["reply"], "Chrome n'est pas ouvert, monsieur.");
    assert!(t.say("close youtube")["reply"].as_str().unwrap().contains("website"));
    assert!(t.say("close file explorer")["reply"].as_str().unwrap().contains(&format!("{} needs it", ultron_core::platform::NAME)));
    assert!(t.say("close banana")["reply"].as_str().unwrap().contains("apps.yaml"));
}

/// The real engines (needs the internet): run with `cargo test -p ultron-core --test pc_web -- --ignored`.
#[test]
#[ignore]
fn live_duckduckgo_and_wikipedia() {
    use ultron_core::web::DuckDuckGo;
    let s = WebSearch::new(&json!({"timeout": 10}), Some(Box::new(DuckDuckGo)));
    for (q, lang) in [("capital of Morocco", "en"), ("météo Rabat aujourd'hui", "fr"), ("latest news Morocco", "en")] {
        match s.search(q, lang) {
            Ok(out) => {
                let results = out["results"].as_array().unwrap();
                println!("{q} ({lang}, news: {}): {} results", out["news"], results.len());
                for r in results.iter().take(3) {
                    println!("  [{}] {} — {}", r["source"].as_str().unwrap(), r["title"].as_str().unwrap(), r["url"].as_str().unwrap());
                }
                assert!(!results.is_empty());
            }
            Err(e) => panic!("{q}: {} {}", e.code, e.detail),
        }
    }
}
