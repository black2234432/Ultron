//! The Rust voice against the Python one (golden/voice.json, made by make_voice_golden.py), and the speaking
//! queue with a fake voice and fake speakers.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::voice::{clean_text, ultronize, Player, Settings, Tts, Voice, OUT_SR};

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/voice.json")).unwrap()
}

fn signal(sr: u32, n: usize) -> Vec<f32> {
    let mut x: Vec<f64> = (0..n)
        .map(|i| {
            let i = i as f64;
            0.5 * (2.0 * std::f64::consts::PI * 220.0 * i / sr as f64).sin()
                + 0.2 * (2.0 * std::f64::consts::PI * 1375.0 * i / sr as f64).sin()
        })
        .collect();
    x[n / 3] += 0.6;
    x.into_iter().map(|v| v as f32).collect()
}

#[test]
fn text_is_cleaned_like_python() {
    for case in golden()["texts"].as_array().unwrap() {
        let got = clean_text(case["text"].as_str().unwrap(), case["lang"].as_str().unwrap());
        assert_eq!(got, case["clean"].as_str().unwrap(), "for {:?}", case["text"]);
    }
}

#[test]
fn sound_is_ultronized_like_python() {
    for case in golden()["sound"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let st = &case["settings"];
        let f = |k: &str| st[k].as_f64().unwrap() as f32;
        let s = Settings { pitch: f("pitch"), speed: f("speed"), bass: f("bass"), metal: f("metal"), reverb: f("reverb"), volume: f("volume") };
        let sr = case["sr"].as_u64().unwrap() as u32;
        let y = ultronize(&signal(sr, case["n"].as_u64().unwrap() as usize), sr, &s);
        assert_eq!(y.len() as u64, case["len"].as_u64().unwrap(), "{name}: length");
        let every = case["every"].as_u64().unwrap() as usize;
        let mut worst = 0.0f64;
        for (i, want) in case["samples"].as_array().unwrap().iter().enumerate() {
            worst = worst.max((y[i * every] as f64 - want.as_f64().unwrap()).abs());
        }
        assert!(worst < 2e-4, "{name}: a sample is off by {worst}");
        let sum: f64 = y.iter().map(|v| v.abs() as f64).sum();
        let want = case["abs_sum"].as_f64().unwrap();
        assert!((sum - want).abs() / want.max(1e-9) < 1e-4, "{name}: loudness {sum} vs {want}");
    }
}

// ---------------------------------------------------------------- the speaking queue

#[derive(Default)]
struct Speakers {
    pushed: Mutex<Vec<usize>>, // lengths of what was played
    cleared: AtomicUsize,
}
impl Player for Speakers {
    fn push(&self, audio: Vec<f32>) {
        self.pushed.lock().push(audio.len());
    }
    fn clear(&self) {
        self.cleared.fetch_add(1, Ordering::SeqCst);
    }
    fn busy(&self) -> bool {
        false
    }
    fn level(&self) -> f32 {
        0.5
    }
    fn close_if_idle(&self, _seconds: f32) {}
}

/// One "sentence" per word, each 10 ms of sound per letter; slow on demand to test interruptions.
struct Words {
    langs: Vec<String>,
    heard: Arc<Mutex<Vec<(String, String, f32)>>>,
    delay: Duration,
}
impl Tts for Words {
    fn languages(&self) -> Vec<String> {
        self.langs.clone()
    }
    fn load(&mut self, _lang: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn synth(&mut self, text: &str, lang: &str, ls: f32, out: &mut dyn FnMut(Vec<f32>, u32) -> bool) -> anyhow::Result<()> {
        self.heard.lock().push((text.to_string(), lang.to_string(), ls));
        for w in text.split(' ') {
            std::thread::sleep(self.delay);
            if !out(vec![0.1; 220 * w.len()], 22050) {
                break;
            }
        }
        Ok(())
    }
}

fn wait_for(what: impl Fn() -> bool) {
    let t = Instant::now();
    while !what() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn voice(cfg: Value, langs: &[&str], delay_ms: u64) -> (Arc<Voice>, Arc<Speakers>, Arc<Mutex<Vec<(String, String, f32)>>>) {
    let v = Voice::new(&PathBuf::from("/nowhere"), &cfg);
    let speakers = Arc::new(Speakers::default());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let (sp, h) = (speakers.clone(), heard.clone());
    let langs: Vec<String> = langs.iter().map(|s| s.to_string()).collect();
    v.set_loader(Box::new(move |_models: &BTreeMap<String, PathBuf>| {
        let tts: Box<dyn Tts> = Box::new(Words { langs, heard: h, delay: Duration::from_millis(delay_ms) });
        let player: Arc<dyn Player> = sp;
        Ok((tts, player))
    }));
    (v, speakers, heard)
}

#[test]
fn ultron_speaks_and_can_be_interrupted() {
    let (v, speakers, heard) = voice(json!({"pitch": 0.8, "speed": 1.25}), &["en", "fr"], 0);
    assert!(!v.say("too early", "en"), "nothing to speak with before start");
    v.start();
    wait_for(|| v.ready());
    assert_eq!(v.snapshot()["status"], "ready");

    assert!(v.say("Hello **sir**", "en"));
    wait_for(|| speakers.pushed.lock().len() == 2);
    wait_for(|| !v.speaking());
    // clean text, and length_scale = 1/speed * pitch (Piper speaks fast; ultronize slows it back down)
    let (text, lang, ls) = heard.lock()[0].clone();
    assert_eq!((text.as_str(), lang.as_str()), ("Hello sir", "en"));
    assert!((ls - 0.8 / 1.25).abs() < 1e-6);
    // 5 letters * 220 samples at 22050, read at pitch 0.8, plus the 0.18 s echo tail
    let expect = (1100.0f64 * OUT_SR as f64 / (22050.0 * 0.8)).round() as usize + (OUT_SR as f64 * 0.18) as usize;
    assert_eq!(speakers.pushed.lock()[0], expect);
    assert_eq!(v.level(), 0.5);
    assert!(!v.say("   ", "en"));
}

#[test]
fn a_new_sentence_cuts_the_old_one() {
    let (v, speakers, heard) = voice(json!({}), &["en"], 60);
    v.start();
    wait_for(|| v.ready());
    v.say("one two three four five six seven eight nine ten", "en");
    wait_for(|| speakers.pushed.lock().len() >= 1);
    assert!(v.speaking());
    let cleared = speakers.cleared.load(Ordering::SeqCst);
    v.say("stop", "en");
    assert!(speakers.cleared.load(Ordering::SeqCst) > cleared, "the speakers were cleared");
    wait_for(|| heard.lock().len() == 2 && !v.speaking());
    // the long sentence stopped early: far fewer than its 10 words were played before "stop"
    assert!(speakers.pushed.lock().len() < 6, "{:?}", speakers.pushed.lock());
    v.stop();
    assert!(!v.speaking());
}

#[test]
fn no_voice_files_or_switched_off() {
    let (v, _, _) = voice(json!({}), &[], 0);
    v.start();
    wait_for(|| v.status() != "loading");
    assert_eq!(v.status(), "not_installed");
    assert!(!v.say("hello", "en"));

    let (off, _, _) = voice(json!({"enabled": false}), &["en"], 0);
    off.start();
    assert_eq!(off.status(), "off");
    assert_eq!(off.snapshot(), json!({"status": "off", "error": null, "voices": {}}));

    let broken = Voice::new(&PathBuf::from("/nowhere"), &json!({}));
    broken.set_loader(Box::new(|_| anyhow::bail!("no sound card")));
    broken.start();
    wait_for(|| broken.status() != "loading");
    assert_eq!(broken.snapshot()["error"], "no sound card");
}

#[test]
fn the_french_voice_is_deeper_and_as_fast() {
    use ultron_core::voice::{Settings, DEFAULTS, FRENCH_BASS, FRENCH_PITCH};
    // nothing in settings.yaml: French is deeper and fuller, as fast as English
    let none = serde_json::json!({});
    let fr = Settings::french_from_cfg(&none);
    assert_eq!((fr.pitch, fr.bass, fr.speed), (FRENCH_PITCH, FRENCH_BASS, DEFAULTS.speed));
    assert!(fr.pitch < DEFAULTS.pitch && fr.bass > DEFAULTS.bass);
    // the main speed applies to both; voice: french: changes only French
    let cfg = serde_json::json!({"speed": 1.4, "pitch": 0.9, "french": {"pitch": 0.7}});
    assert_eq!(Settings::from_cfg(&cfg).pitch, 0.9);
    let fr = Settings::french_from_cfg(&cfg);
    assert_eq!((fr.pitch, fr.speed, fr.bass), (0.7, 1.4, FRENCH_BASS));
}
