//! "Daddy's home, open Spotify, Steam and Discord", with a pretend PC: one by one, and not more than its memory can take.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::ultron::opening::Machine;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const MORE: &str = "\nsteam: {name: Steam, open: \"steam.lnk\", process: steam.exe}\ndiscord: {name: Discord, open: \"discord.lnk\", process: discord.exe}\ngta: {name: GTA, open: \"gta.lnk\", process: gta5.exe}\nghost: {name: Ghost, open: \"ghost.lnk\", process: ghost.exe}\n";

/// An app loads for some seconds: its memory goes up and the processor works.
#[derive(Default)]
struct Sim {
    free: f64,
    running: Vec<(String, f64)>,
    loading: Option<(String, u32, f64)>,
    opened: Vec<String>,
    /// opened while another one was still loading
    rushed: bool,
}
struct Pc(Arc<Mutex<Sim>>);
impl Machine for Pc {
    fn memory(&self) -> (f64, f64) { (8192.0, self.0.lock().free) }
    fn cpu(&self) -> f64 { if self.0.lock().loading.is_some() { 95.0 } else { 9.0 } }
    fn programs(&self) -> Vec<(String, f64)> { self.0.lock().running.clone() }
    fn wait(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms / 500));
        let mut s = self.0.lock();
        if let Some((name, left, step)) = s.loading.take() {
            s.free -= step;
            if left > 1 { s.loading = Some((name, left - 1, step)) }
        }
    }
}
struct Kit { dir: tempfile::TempDir, u: Arc<Ultron>, pc: Arc<Mutex<Sim>> }

fn kit(free: f64) -> Kit {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::copy(Path::new(REPO).join("config/settings.yaml"), dir.path().join("config/settings.yaml")).unwrap();
    let apps = std::fs::read_to_string(Path::new(REPO).join("config/apps.yaml")).unwrap().replace("\r\n", "\n");
    std::fs::write(dir.path().join("config/apps.yaml"), apps + MORE).unwrap();
    let u = Ultron::new(dir.path(), &dir.path().join("Ultron.exe")).unwrap();
    let pc = Arc::new(Mutex::new(Sim { free, running: vec![("chrome.exe".into(), 700.0), ("chrome.exe".into(), 900.0)], ..Default::default() }));
    u.set_machine(Arc::new(Pc(pc.clone())));
    let p = pc.clone();
    u.set_opener(Box::new(move |t| {
        let mut s = p.lock();
        s.opened.push(t.to_string());
        s.rushed |= s.loading.is_some();
        let (exe, mb) = match t { t if t.starts_with("steam") => ("steam.exe", 700.0), t if t.starts_with("discord") => ("discord.exe", 500.0), t if t.starts_with("gta") => ("gta5.exe", 5000.0), t if t.starts_with("spotify") => ("spotify.exe", 420.0), _ => return };
        s.running.push((exe.into(), mb));
        s.loading = Some((exe.into(), 7, mb / 7.0));
    }));
    Kit { dir, u, pc }
}
impl Kit {
    fn say(&self, text: &str) -> String {
        let r: Value = self.u.call("send_message", &[json!(text)]).unwrap();
        r["reply"].as_str().unwrap_or("").to_string()
    }
    /// What he says by himself, until `last` is heard.
    fn hear(&self, last: &str) -> Vec<String> {
        let (t0, mut all) = (Instant::now(), vec![]);
        while t0.elapsed() < Duration::from_secs(20) {
            let s = self.u.call("get_state", &[json!(0)]).unwrap();
            for e in s["events"].as_array().unwrap() { all.push(e["text"].as_str().unwrap().to_string()) }
            if all.iter().any(|t: &String| t.contains(last)) { return all }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("never heard {last:?}: {all:?}");
    }
}

#[test]
fn daddys_home() {
    let k = kit(5000.0);
    let said = k.say("Wake up, Ultron. Daddy's home. Open Spotify, Steam, Discord.");
    assert_eq!(said, "Welcome home, sir. Opening Spotify, Steam and Discord, one by one.");
    let all = k.hear("Everything is open");
    assert_eq!(all, ["Spotify is ready. Next, Steam.", "Steam is ready. Next, Discord.", "Everything is open, sir: Spotify, Steam and Discord."]);
    let s = k.pc.lock();
    assert_eq!((s.opened.len(), s.rushed), (3, false), "{:?}", s.opened);
    drop(s);
    // what Steam really took is remembered
    let learnt: Value = serde_json::from_slice(&std::fs::read(k.dir.path().join("data/apps.json")).unwrap()).unwrap();
    assert!((learnt["steam"].as_f64().unwrap() - 700.0).abs() < 5.0, "{learnt}");
}

#[test]
fn too_much_for_this_pc() {
    let k = kit(3000.0);
    k.say("open Steam, GTA and Discord");
    let all = k.hear("anyway?");
    let last = all.last().unwrap();
    assert!(last.contains("Steam and Discord are open") && last.contains("GTA would be too much for your PC") && last.contains("8 gigabytes") && last.contains("close it"), "{last}");
    assert!(!k.pc.lock().opened.iter().any(|a| a.starts_with("gta")));
    assert!(k.say("no").contains("wise"));
    // one app alone is checked too, and the owner decides
    k.say("open GTA");
    k.hear("too much");
    assert!(k.say("open it anyway").contains("slow down"));
    k.hear("GTA");
    assert!(k.pc.lock().opened.iter().any(|a| a.starts_with("gta")));
}

#[test]
fn small_things() {
    let k = kit(5000.0);
    assert_eq!(k.say("wake up Ultron, daddy's home"), "Welcome home, sir.");
    assert_eq!(k.say("réveille-toi Ultron, papa est rentré"), "Bon retour, monsieur.");
    // one app from the config opens as before, at once
    assert!(k.say("open Steam").contains("Steam"));
    assert_eq!(k.pc.lock().opened.len(), 1);
    assert!(k.say("open Spotify, Discord and Blorbotron").contains("I don't find Blorbotron"));
    assert!(k.say("stop").contains("nothing more"));
    std::thread::sleep(Duration::from_millis(200));
    assert!(k.pc.lock().opened.len() < 3);
    // an app that never comes, then an order for afterwards
    let k = kit(5000.0);
    k.say("open Ghost and Discord then set a timer for 5 minutes");
    assert!(k.hear("didn't start").last().unwrap().contains("Discord is open, sir. Ghost didn't start."));
    let k = kit(5000.0);
    k.say("open Steam and Discord then set a timer for 5 minutes");
    assert!(k.hear("5 min").iter().any(|t| t.contains("Everything is open")));
}
