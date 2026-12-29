//! Voice set-up, "Ultron", voice ID and Whisper with bad sound: a far microphone, a fan, music, a keyboard, a room that
//! echoes... The owner is Ultron's English voice, the stranger his French one (ULTRON_TEST_VOICES, ULTRON_TEST_EARS).
mod faults;
use faults::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use ultron_core::guard::{build_voiceprint, trim, Gatekeeper, Voiceprint, Wake, WakeWatcher};
use ultron_core::listen::{only_speech, Frames, Mic, SR};

const SAID: [&str; 7] = ["Ultron", "Ultron.", "Ultron!", "Ultron, what's the weather in Rabat today?", "Ultron, set a timer for ten minutes, please.",
    "I'd like to listen to some music while I work tonight.", "Hello, it's me. Do you recognise my voice now?"];

fn dirs() -> Option<(PathBuf, PathBuf)> {
    let (v, e) = (PathBuf::from(std::env::var_os("ULTRON_TEST_VOICES")?), PathBuf::from(std::env::var_os("ULTRON_TEST_EARS")?));
    (v.join("en_GB-alan-medium.onnx").exists() && e.join("voiceid").exists()).then_some((v, e))
}

/// `text` said by one of Ultron's voices, 16 kHz, at the loudness of someone sitting at a laptop.
fn say(voices: &Path, voice: &str, text: &str) -> Vec<f32> {
    ultron_voice::espeak::start(&std::env::temp_dir().join("ultron-voice-test")).unwrap();
    let mut out = Vec::new();
    ultron_voice::piper::PiperVoice::load(&voices.join(voice), 2).unwrap().synth(text, 1.0, 0.6, 0.8, &mut |a, sr| {
        // (a mean of the samples around: enough to go from 22,050 Hz to 16 kHz for this)
        let k = sr as f32 / SR as f32;
        out.extend((0..(a.len() as f32 / k) as usize - 1).map(|i| { let x = i as f32 * k; let j = x as usize; 0.15 * (a[j] * (1.0 - x.fract()) + a[j + 1] * x.fract()) }));
        true
    }).unwrap();
    out
}
fn owner(voices: &Path, text: &str) -> Vec<f32> { say(voices, "en_GB-alan-medium.onnx", text) }

fn set_up() -> Option<&'static (Vec<Vec<f32>>, PathBuf, PathBuf)> {
    static CLIPS: OnceLock<Option<(Vec<Vec<f32>>, PathBuf, PathBuf)>> = OnceLock::new();
    let c = CLIPS.get_or_init(|| dirs().map(|(v, e)| (SAID.iter().map(|t| owner(&v, t)).collect(), v, e))).as_ref();
    if c.is_none() { eprintln!("[bad sound] ULTRON_TEST_VOICES or ULTRON_TEST_EARS not set: skipped") }
    c
}

/// A microphone that plays what it is given.
struct Room(parking_lot::Mutex<Vec<f32>>);
impl Mic for Room {
    fn open(&self, stop: Arc<AtomicBool>) -> anyhow::Result<Frames> {
        let f: Vec<Vec<f32>> = self.0.lock().chunks(480).map(<[f32]>::to_vec).collect();
        Ok(Box::new(f.into_iter().take_while(move |_| !stop.load(Ordering::SeqCst))))
    }
}

/// The beep of the dashboard, the time to react, the words, then the room.
fn heard(words: &[f32], kind: &str, seed: u64) -> Vec<f32> {
    let mut a = vec![0.0f32; 1600];
    a.extend((0..2240).map(|i| 0.1 * (i as f32 * 660.0 / 16000.0 * std::f32::consts::TAU).sin()));
    a.resize(1600 + [3200, 7200, 12800][seed as usize % 3], 0.0);
    a.extend(words);
    a.resize(a.len() + 48000, 0.0);
    let mut d = Dice::new(seed);
    fault(&a, kind, seed).into_iter().map(|x| x + d.next() * 0.002).collect()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(e.file_name());
        if e.path().is_dir() { copy(&e.path(), &to) } else { std::fs::copy(e.path(), to).unwrap(); }
    }
}

/// Every recording of the set-up is kept, whatever the room (it once refused them all: the beep passed for noise).
#[test]
fn the_set_up_keeps_every_recording() {
    let Some((clips, _, ears)) = set_up() else { return };
    let root = tempfile::tempdir().unwrap();
    copy(&ears.join("voiceid"), &root.path().join("models").join("voiceid"));
    copy(&ears.join("wake"), &root.path().join("models").join("wake"));
    let g = Gatekeeper::new(root.path(), &serde_json::json!({}), &serde_json::json!({}));
    let mic = Arc::new(Room(parking_lot::Mutex::new(vec![])));
    g.set_parts(ultron_voice::ears::guard_parts(root.path(), mic.clone(), 1));
    g.start(Arc::new(|_| {}), Arc::new(|| true));
    let t = std::time::Instant::now();
    while g.status() != "ready" {
        assert!(t.elapsed() < Duration::from_secs(60), "{}", g.status());
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut refused = vec![];
    for kind in FAULTS {
        assert_eq!(g.enroll_begin()["ok"], true);
        for (i, c) in clips.iter().enumerate() {
            *mic.0.lock() = heard(c, kind, i as u64);
            let seq = g.enroll_record(i as i64)["seq"].clone();
            let r = loop {
                let s = g.enroll_status();
                if s["state"] != "recording" && s["result"]["seq"] == seq { break s["result"].clone() }
                std::thread::sleep(Duration::from_millis(2));
            };
            if r["ok"] != true { refused.push(format!("{kind}, recording {}: {}", i + 1, r["reason"])) }
        }
        g.enroll_cancel();
    }
    eprintln!("[bad sound] set-up: {} of {} recordings kept; refused: {refused:?}", FAULTS.len() * 7 - refused.len(), FAULTS.len() * 7);
    // (a second try is asked for: one or two over twelve rooms is fine, never in a normal one)
    assert!(refused.len() <= 4 && !refused.iter().any(|r| r.starts_with("clean") || r.starts_with("quiet") || r.starts_with("echo")), "{refused:?}");
}

fn print(clips: &[Vec<f32>], ears: &Path) -> (Voiceprint, ultron_core::guard::Parts) {
    let root = tempfile::tempdir().unwrap();
    let mut parts = ultron_voice::ears::guard_parts(root.path(), Arc::new(Room(parking_lot::Mutex::new(vec![]))), 2);
    parts.speaker = { let m = ears.join("voiceid").join(ultron_voice::speaker_id::MODEL); Box::new(move || Ok(Arc::new(ultron_voice::speaker_id::SpeakerModel::load(&m, 2)?) as _)) };
    parts.spotter = ultron_voice::ears::spotter_factory(ears.join("wake"), 1);
    let c: Vec<_> = clips.iter().enumerate().map(|(i, c)| only_speech(&heard(c, "clean", i as u64))).collect();
    let sp = (parts.speaker)().unwrap();
    let v = build_voiceprint(&c, sp.as_ref(), Some(&parts.spotter)).unwrap();
    let m = ears.join("voiceid").join(ultron_voice::speaker_id::MODEL);
    parts.speaker = Box::new(move || Ok(Arc::new(ultron_voice::speaker_id::SpeakerModel::load(&m, 2)?) as _));
    (v, parts)
}

/// "Ultron, ..." wakes him in bad sound, and he knows whose voice it is: the owner's passes, the other never.
#[test]
fn the_owner_wakes_him_and_nobody_else() {
    let Some((clips, voices, ears)) = set_up() else { return };
    let (vp, parts) = print(clips, ears);
    let vp = Arc::new(vp);
    let speaker = (parts.speaker)().unwrap();
    let alike = |a: &[f32]| { let e = speaker.embed(trim(a)).unwrap(); let n = e.iter().map(|x| x * x).sum::<f32>().sqrt(); vp.similarity(&e.iter().map(|x| x / n).collect::<Vec<_>>()) as f64 };
    let limit = vp.meta["threshold"].as_f64().unwrap();
    let asked: Vec<_> = ["Ultron, open Spotify and play some music.", "Ultron, turn the volume down a little, please."].iter().map(|t| owner(voices, t)).collect();
    let other: Vec<_> = ["Ultron, ouvre Spotify et mets de la musique.", "Bonjour, est-ce que tu peux ouvrir la porte ?"].iter().map(|t| say(voices, "fr_FR-tom-medium.onnx", t)).collect();
    let (mut woke, mut total, mut known) = (0, 0, 0);
    // ("fast" makes the voice higher too: another person's voice)
    for kind in FAULTS.into_iter().filter(|k| *k != "fast") {
        let mut all = vec![0.0f32; 24000];
        for a in &asked { all.extend(a); all.extend(vec![0.0f32; 24000]); }
        let mut d = Dice::new(9);
        let all: Vec<f32> = fault(&all, kind, 4).into_iter().map(|x| x + d.next() * 0.002).collect();
        let kws = (parts.spotter)(vp.meta["kws_threshold"].as_f64().unwrap_or(0.15) as f32).unwrap();
        let w = WakeWatcher::new(Some(kws), 0.7, 10.0);
        let got: Arc<parking_lot::Mutex<Vec<Wake>>> = Arc::default();
        let (g, v) = (got.clone(), vp.clone());
        w.start(Arc::new(Room(parking_lot::Mutex::new(all))), Arc::new(move |x| g.lock().push(x)), Arc::new(|| false),
                Arc::new(move |a: &[f32]| v.wake_distance(a) <= v.meta["match"].as_f64().unwrap()));
        std::thread::sleep(Duration::from_millis(50));
        while w.running.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(5)) }
        std::thread::sleep(Duration::from_millis(200));
        let mine: Vec<f64> = got.lock().iter().map(|w| alike(&w.audio)).collect();
        let theirs: Vec<f64> = other.iter().enumerate().map(|(i, a)| alike(&fault(a, kind, i as u64))).collect();
        eprintln!("[bad sound] {kind}: woke {} of 2, owner {mine:.2?}, stranger {theirs:.2?} (needs {limit:.2})", mine.len());
        assert!(theirs.iter().all(|s| *s < limit), "{kind}: a stranger passes");
        assert!(mine.iter().all(|s| *s >= 0.25), "{kind}: the owner is taken for a stranger");
        (woke, total, known) = (woke + mine.len().min(2), total + 2, known + mine.iter().filter(|s| **s >= limit).count());
    }
    assert!(woke * 10 >= total * 8, "woke {woke} of {total}");
    assert!(known * 10 >= woke * 9, "knew the owner {known} of {woke}");
}

/// Whisper understands requests in bad sound, and writes his name.
#[test]
fn he_understands_bad_sound() {
    let Some((_, voices, ears)) = set_up() else { return };
    let w = ultron_voice::whisper::Whisper::load(&ears.join("whisper"), None, 2).unwrap();
    let both = ["fr".to_string(), "en".to_string()];
    let asked = [(owner(voices, "Ultron, what time is it in London?"), "london"), (owner(voices, "Turn the volume down, please."), "volume down"),
                 (say(voices, "fr_FR-tom-medium.onnx", "Ultron, quelle heure est-il ?"), "quelle heure")];
    let (mut ok, mut n) = (0, 0);
    for kind in ["clean", "quiet", "too loud", "cheap microphone", "keyboard", "music", "far away"] {
        for (i, (a, want)) in asked.iter().enumerate() {
            let (text, _) = w.transcribe_after(&only_speech(&heard(a, kind, i as u64)), None, &both, &ultron_voice::ears::expected).unwrap();
            let good = text.to_lowercase().contains(want) && (i == 1 || ultron_core::router::says_wake(&text));
            eprintln!("[bad sound] {kind}: {text:?}{}", if good { "" } else { "  <- not understood" });
            (ok, n) = (ok + good as usize, n + 1);
        }
    }
    assert!(ok * 10 >= n * 8, "{ok} of {n}");
}
