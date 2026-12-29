//! The ears' logic (app/listen.py, app/guard.py and the strike rules of app/api.py), checked against the
//! Python version: golden numbers from tests/golden/make_guard_golden.py, and the lock flow with fake models.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::guard::{self, build_voiceprint, dtw_start, mfcc, trim, Parts, Speaker, Spotter, Voiceprint};
use ultron_core::listen::{clean_transcript, only_speech, Endpointer, End, Frames, Mic, Transcriber, FRAME, SR};
use ultron_core::Ultron;

mod scene;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn golden() -> Value {
    serde_json::from_str(&std::fs::read_to_string(Path::new(GOLDEN).join("guard.json")).unwrap()).unwrap()
}

/// The same clips as make_guard_golden.py's synth (f64 maths, an integer random generator).
fn synth(seed: u64, before: f64, speech: f64, after: f64, f0: f64) -> Vec<f32> {
    let sr = SR as f64;
    let (n0, n1, n2) = ((before * sr) as usize, (speech * sr) as usize, (after * sr) as usize);
    let mut state = seed;
    let pi = std::f64::consts::PI;
    (0..n0 + n1 + n2)
        .map(|i| {
            state = (state * 1103515245 + 12345) % 2147483648;
            let noise = state as f64 / 2147483648.0 - 0.5;
            let mut v = 0.002 * noise;
            if (n0..n0 + n1).contains(&i) {
                let t = (i - n0) as f64 / sr;
                let env = (pi * t / speech).sin();
                let f = f0 * (1.0 + 0.15 * (2.0 * pi * 2.5 * t).sin());
                v += env * (0.3 * (2.0 * pi * f * t).sin() + 0.15 * (2.0 * pi * 2.0 * f * t).sin() + 0.05 * noise);
            }
            v as f32
        })
        .collect()
}

fn clips(g: &Value) -> Vec<Vec<f32>> {
    g["clips"].as_array().unwrap().iter().map(|c| {
        let p: Vec<f64> = c.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        synth(p[0] as u64, p[1], p[2], p[3], p[4])
    }).collect()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + b.abs())
}

/// The stand-in for CAM++ in make_guard_golden.py (raw: the guard normalises).
struct FakeSpeaker;
impl Speaker for FakeSpeaker {
    fn embed(&self, a: &[f32]) -> anyhow::Result<Vec<f32>> {
        let n = a.len() as f64;
        let x: Vec<f64> = a.iter().map(|&v| v as f64).collect();
        let sign = |v: f64| -> f64 { if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 } };
        let zc = if x.len() > 1 { x.windows(2).map(|w| (sign(w[1]) - sign(w[0])).abs()).sum::<f64>() / (n - 1.0) / 2.0 } else { 0.0 };
        Ok(vec![
            (x.iter().map(|v| v.abs()).sum::<f64>() / n) as f32,
            (x.iter().map(|v| v * v).sum::<f64>() / n).sqrt() as f32,
            x.iter().fold(0.0f64, |m, v| m.max(v.abs())) as f32,
            (n / SR as f64) as f32,
            zc as f32,
        ])
    }
}

#[test]
fn trim_and_mfcc_match_numpy() {
    let g = golden();
    for (i, c) in clips(&g).iter().enumerate() {
        let t = trim(c);
        let start = t.as_ptr() as usize - c.as_ptr() as usize;
        let want = &g["trim"][i];
        assert_eq!([start / 4, t.len()], [want[0].as_u64().unwrap() as usize, want[1].as_u64().unwrap() as usize], "trim of clip {i}");
        let m = mfcc(t);
        let w = &g["mfcc"][i];
        assert_eq!(m.len() as u64, w["frames"].as_u64().unwrap(), "frames of clip {i}");
        for (row, key) in [(&m[0], "first"), (&m[m.len() - 1], "last")] {
            for (k, v) in row.iter().enumerate() {
                let p = w[key][k].as_f64().unwrap();
                assert!(close(*v, p, 1e-4), "clip {i} {key}[{k}]: rust {v}, numpy {p}");
            }
        }
        let sum: f64 = m.iter().flatten().map(|v| v.abs()).sum();
        assert!(close(sum, w["sum"].as_f64().unwrap(), 1e-5), "clip {i}: sum {sum} vs {}", w["sum"]);
    }
}

#[test]
fn ultron_match_distance_matches_numpy() {
    let g = golden();
    let c = clips(&g);
    for i in 0..3 {
        let t = mfcc(trim(&c[i]));
        for (j, x) in c.iter().enumerate() {
            let x = trim(x);
            let d = dtw_start(&t, &mfcc(&x[..x.len().min(SR * 22 / 10)]));
            let p = g["dtw"][i][j].as_f64().unwrap();
            assert!(close(d, p, 1e-6), "dtw {i}->{j}: rust {d}, numpy {p}");
        }
    }
}

#[test]
fn voice_setup_calibrates() {
    let g = golden();
    let c = clips(&g);
    let vp = build_voiceprint(&c, &FakeSpeaker, None).unwrap();
    // what is still measured as Python did
    for k in ["consistency", "wake_seconds", "kws_hits", "kws_total"] {
        let (r, p) = (vp.meta[k].as_f64().unwrap(), g["meta"][k].as_f64().unwrap());
        assert!(close(r, p, 1e-5), "{k}: rust {r}, python {p}");
    }
    assert_eq!(vp.meta["kws_threshold"], Value::Null);
    let t = vp.meta["threshold"].as_f64().unwrap();
    assert!((0.36..=0.42).contains(&t), "{t}");
    // the word three ways, in three sounds: each recording of it is well within the limit
    assert_eq!((vp.templates.len(), &vp.meta["match_kind"]), (9, &json!(2)));
    let limit = vp.meta["match"].as_f64().unwrap();
    for x in &c[..3] {
        assert!(vp.wake_distance(x) < limit);
    }
    // saved and read again: the same distances
    let dir = tempfile::tempdir().unwrap();
    vp.save(&dir.path().join("v.npz")).unwrap();
    let back = Voiceprint::load(&dir.path().join("v.npz")).unwrap().unwrap();
    assert!(close(back.wake_distance(&c[3]), vp.wake_distance(&c[3]), 1e-3));
}

/// The dashboard beeps when he starts to listen, and people answer at once: neither may hide the words.
#[test]
fn a_beep_and_a_quick_answer_are_no_trouble() {
    let mut d = 7u64;
    let mut noise = move || { d ^= d << 13; d ^= d >> 7; d ^= d << 17; (d >> 40) as f32 / (1u64 << 23) as f32 - 1.0 };
    let beep: Vec<f32> = (0..2240).map(|i| 0.1 * (i as f32 * 660.0 / 16000.0 * std::f32::consts::TAU).sin()).collect();
    for wait in [0, 3200, 16000] {
        let mut a: Vec<f32> = beep.clone();
        a.extend(vec![0.0; wait]);
        a.extend(synth(3, 0.0, 0.8, 1.5, 130.0));
        let a: Vec<f32> = a.iter().map(|x| x * 0.4 + 0.002 * noise()).collect();
        let kept = only_speech(&a).len() as f64 / SR as f64;
        assert!((0.7..1.6).contains(&kept), "wait {wait}: {kept} s");
    }
    // keys pressed, or a room where nobody speaks: no words
    let mut keys = vec![0.0f32; SR * 3];
    for k in [9000, 20000, 33000] { for i in 0..300 { keys[k + i] = 0.3 * noise(); } }
    assert!(only_speech(&keys.iter().map(|x| x + 0.002 * noise()).collect::<Vec<_>>()).is_empty());
    assert!(only_speech(&vec![0.0; SR * 2]).is_empty());
}

#[test]
fn voiceprint_file_is_shared_with_python() {
    let g = golden();
    let c = clips(&g);
    // the file Python wrote
    let py = Voiceprint::load(&Path::new(GOLDEN).join("voiceprint.npz")).unwrap().unwrap();
    assert_eq!(py.templates.len(), 3);
    assert_eq!(py.meta["kws_total"], 5);
    for (i, x) in c.iter().enumerate() {
        let (d, p) = (py.wake_distance(x), g["wake_distance"][i].as_f64().unwrap());
        assert!(close(d, p, 1e-6), "wake distance {i}: rust {d}, python {p}");
    }
    // written back by Rust, read again: the same
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("voiceprint.npz");
    py.save(&path).unwrap();
    let back = Voiceprint::load(&path).unwrap().unwrap();
    assert_eq!(back.profile, py.profile);
    assert_eq!(back.templates, py.templates);
    assert_eq!(back.meta, py.meta);
    // and numpy can read Rust's file (checked when Python is around, as on the CI)
    if let Ok(out) = std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args(["-c", "import sys, json, numpy as np\nz = np.load(sys.argv[1], allow_pickle=False)\nprint(json.dumps({'profile': z['profile'].dtype.str, 'n': len([k for k in z.files if k.startswith('t')]), 'meta': json.loads(str(z['meta'])), 't0': list(z['t0'].shape)}))"])
        .arg(&path).output()
    {
        if out.status.success() {
            let r: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(r["profile"], "<f4");
            assert_eq!(r["n"], 3);
            assert_eq!(r["meta"], Value::Object(py.meta.clone()));
            assert_eq!(r["t0"], json!([py.templates[0].len(), 12]));
            eprintln!("[ears] numpy reads Rust's voiceprint.npz");
        } else {
            eprintln!("[ears] numpy not available: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
        }
    }
}

#[test]
fn whisper_hallucinations_are_dropped() {
    assert_eq!(clean_transcript("  Merci beaucoup. "), "");
    assert_eq!(clean_transcript("Thanks for watching!"), "");
    assert_eq!(clean_transcript("..."), "");
    assert_eq!(clean_transcript("Sous-titrage ST' 501"), "");
    assert_eq!(clean_transcript("Merci, mets un minuteur"), "Merci, mets un minuteur");
    assert_eq!(clean_transcript(" Ultron,\n open  Spotify "), "Ultron, open Spotify");
}

#[test]
fn endpointer_hears_the_start_and_the_end() {
    let quiet = vec![0.002f32; FRAME];
    let loud: Vec<f32> = (0..FRAME).map(|i| 0.2 * (i as f32 * 0.3).sin()).collect();
    let mut ep = Endpointer::new(0.9, 6.0, 15.0);
    let mut end = None;
    for f in std::iter::repeat_n(&quiet, 10).chain(std::iter::repeat_n(&loud, 20)).chain(std::iter::repeat_n(&quiet, 40)) {
        if let Some(e) = ep.feed(f) {
            end = Some(e);
            break;
        }
    }
    assert!(ep.started);
    assert_eq!(end, Some(End::Done));
    let mut ep = Endpointer::new(0.9, 1.0, 15.0);
    let r = (0..100).find_map(|_| ep.feed(&quiet));
    assert_eq!(r, Some(End::NoSpeech));
}

// ---------------------------------------------------------------------------------------------- the lock flow, with fake models

/// Plays a clip then silence, in 30 ms frames, until stopped.
struct FakeMic(Vec<f32>);
impl Mic for FakeMic {
    fn open(&self, stop: Arc<AtomicBool>) -> anyhow::Result<Frames> {
        let mut audio = self.0.clone();
        audio.extend(std::iter::repeat_n(0.001f32, SR * 3));
        let frames: Vec<Vec<f32>> = audio.chunks(FRAME).map(<[f32]>::to_vec).collect();
        Ok(Box::new(frames.into_iter().take_while(move |_| !stop.load(Ordering::SeqCst))))
    }
}

/// A microphone that hears nothing (the always-on ear in these tests).
struct NoMic;
impl Mic for NoMic {
    fn open(&self, _stop: Arc<AtomicBool>) -> anyhow::Result<Frames> {
        Ok(Box::new(std::iter::empty()))
    }
}

struct FakeWhisper;
impl Transcriber for FakeWhisper {
    fn transcribe(&self, _audio: &[f32]) -> anyhow::Result<(String, String)> {
        Ok(("What time is it?".into(), "en".into()))
    }
}

/// Says whoever the test decides is speaking.
struct Who(Arc<Mutex<Vec<f32>>>);
impl Speaker for Who {
    fn embed(&self, _audio: &[f32]) -> anyhow::Result<Vec<f32>> {
        Ok(self.0.lock().clone())
    }
}

struct Deaf;
impl Spotter for Deaf {
    fn feed(&mut self, _frame: &[f32]) -> bool {
        false
    }
    fn reset(&mut self) {}
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn call(u: &Ultron, m: &str, args: Value) -> Value {
    u.call(m, args.as_array().unwrap()).unwrap()
}

/// One push-to-talk round: start, wait for the result.
fn speak(u: &Ultron) -> Value {
    let r = call(u, "start_listening", json!([]));
    if r["ok"] != true {
        return r;
    }
    let mut out = Value::Null;
    wait("the transcript", || {
        let st = call(u, "listen_status", json!([]));
        out = st["result"].clone();
        st["state"] == "idle" && out.is_object()
    });
    out
}

#[test]
fn three_strikes_then_only_the_pin() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    // the owner's voiceprint points one way; strangers point elsewhere
    let mut meta = serde_json::Map::new();
    meta.insert("threshold".into(), json!(0.5));
    meta.insert("wake_seconds".into(), json!(0.6));
    Voiceprint::new(vec![1.0, 0.0, 0.0], vec![], meta).save(&dir.path().join("data").join("voiceprint.npz")).unwrap();
    let owner = vec![0.9f32, 0.1, 0.0];
    let stranger = vec![0.1f32, 0.9, 0.2];
    let voice = Arc::new(Mutex::new(stranger.clone()));

    let u = Ultron::new(dir.path(), &dir.path().join("Ultron.exe")).unwrap();
    let pushed: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let p = pushed.clone();
    u.set_notifier(Box::new(move |name, payload| p.lock().push((name.to_string(), payload.clone()))));
    let speech = synth(9, 0.3, 1.2, 0.2, 140.0);
    u.listener().set_parts(Arc::new(FakeMic(speech)), Box::new(|_, _| Ok(Arc::new(FakeWhisper) as Arc<dyn Transcriber>)));
    let v = voice.clone();
    u.gate().set_parts(Parts {
        mic: Arc::new(NoMic),
        speaker: Box::new(move || Ok(Arc::new(Who(v)) as Arc<dyn Speaker>)),
        spotter: Arc::new(|_| Ok(Box::new(Deaf) as Box<dyn Spotter>)),
        installed: true,
    });
    u.start_ears();
    wait("the ears", || {
        let st = call(&u, "get_state", json!([0]));
        st["listen"]["status"] == "ready" && st["guard"]["status"] == "ready"
    });
    let st = call(&u, "get_state", json!([0]));
    assert_eq!(st["guard"]["enrolled"], true);
    assert_eq!(st["guard"]["id_on"], true);
    assert_eq!(st["guard"]["kws"], true);

    // no PIN yet: a stranger is ignored but nothing locks
    let r = speak(&u);
    assert_eq!(r["reason"], "unknown_voice");
    assert_eq!(r["text"], "");
    assert_eq!(call(&u, "get_state", json!([0]))["locked"], false);

    // with a PIN: the stranger locks it, your voice unlocks it
    assert_eq!(call(&u, "unlock", json!([""]))["ok"], true); // resets the strike count
    assert_eq!(call(&u, "set_pin", json!(["2468"]))["ok"], true);
    let r = speak(&u);
    assert_eq!((r["reason"].as_str(), r["strikes"].as_u64(), r["final"].as_bool()), (Some("unknown_voice"), Some(1), Some(false)));
    let st = call(&u, "get_state", json!([0]));
    assert_eq!((st["locked"].as_bool(), st["lock_reason"].as_str(), st["voice_unlock"].as_bool()), (Some(true), Some("voice"), Some(true)));
    assert_eq!(pushed.lock().last().unwrap(), &("intruder".to_string(), json!({"final": false, "strikes": 1, "max": 3})));

    *voice.lock() = owner.clone();
    let r = speak(&u);
    assert_eq!((r["reason"].as_str(), r["text"].as_str(), r["unlocked"].as_bool()), (Some("ok"), Some("What time is it?"), Some(true)));
    assert!(r["voice_score"].as_f64().unwrap() > 0.9);
    let st = call(&u, "get_state", json!([0]));
    assert_eq!((st["locked"].as_bool(), st["strikes"].as_u64()), (Some(false), Some(0)));

    // nearly your voice (a cold, a noisy room): he asks again, twice, and does nothing meanwhile; the third time counts
    *voice.lock() = vec![0.35f32, 0.9, 0.2];
    for _ in 0..2 {
        let r = speak(&u);
        assert_eq!((r["reason"].as_str(), r["text"].as_str()), (Some("unsure"), Some("")));
        let st = call(&u, "get_state", json!([0]));
        assert_eq!((st["locked"].as_bool(), st["strikes"].as_u64()), (Some(false), Some(0)));
    }
    assert_eq!(speak(&u)["strikes"], 1);
    *voice.lock() = owner.clone();
    assert_eq!(speak(&u)["unlocked"], true);

    // three strangers in a row: only the PIN
    let other = stranger.clone();
    *voice.lock() = stranger;
    for n in 1..=3 {
        let r = speak(&u);
        assert_eq!(r["strikes"], n);
        assert_eq!(r["final"], n == 3);
    }
    let st = call(&u, "get_state", json!([0]));
    assert_eq!((st["lock_reason"].as_str(), st["voice_unlock"].as_bool()), (Some("strikes"), Some(false)));
    assert_eq!(pushed.lock().last().unwrap().1["final"], true);
    *voice.lock() = owner;
    assert_eq!(speak(&u)["error"], "locked"); // even your voice can't open it now
    assert_eq!(call(&u, "voiceid_begin", json!(["2468"]))["error"], "locked");
    assert_eq!(call(&u, "unlock", json!(["2468"]))["ok"], true);
    assert_eq!(call(&u, "get_state", json!([0]))["strikes"], 0);
    let log: Vec<String> = u.store().recent_activity(&["security"], 20).iter()
        .map(|a| a["text"].as_str().unwrap_or_default().to_string()).collect();
    assert!(log.iter().any(|t| t == "Unknown voice (3/3)"), "{log:?}");
    assert!(log.iter().any(|t| t == "Voice locked: PIN required"));
    assert!(log.iter().any(|t| t == "Unlocked by voice"));

    // Face ID on: the voice comes second
    let scene = Arc::new(Mutex::new(scene::Scene { who: Some(7), way: None }));
    scene::install(&u, &scene);
    assert_eq!(call(&u, "face_begin", json!(["2468"]))["ok"], true);
    assert_eq!(scene::follow(&u, &scene)["stage"], "yes");
    assert_eq!(speak(&u)["text"], "What time is it?"); // open, and it's your voice
    call(&u, "lock", json!([]));
    let st = call(&u, "get_state", json!([0]));
    assert_eq!((st["locked"].as_bool(), st["voice_unlock"].as_bool()), (Some(true), Some(false)));
    assert_eq!(speak(&u)["error"], "locked"); // your voice doesn't open it
    assert_eq!(call(&u, "face_check", json!([]))["ok"], true);
    assert_eq!(scene::follow(&u, &scene)["stage"], "yes");
    // open, but another voice asks: nothing is done, and it closes; then the face again
    let yours = voice.lock().clone();
    *voice.lock() = other;
    let r = speak(&u);
    assert_eq!((r["reason"].as_str(), r["text"].as_str()), (Some("unknown_voice"), Some("")));
    assert_eq!(pushed.lock().last().unwrap().0, "intruder");
    assert_eq!(call(&u, "get_state", json!([0]))["lock_reason"], "voice");
    *voice.lock() = yours;
    assert_eq!(speak(&u)["error"], "locked");
    assert_eq!(call(&u, "face_check", json!([]))["ok"], true);
    assert_eq!(scene::follow(&u, &scene)["stage"], "yes");
    assert_eq!(speak(&u)["reason"], "ok");

    // voice set-up and forgetting need the PIN
    assert_eq!(call(&u, "voiceid_begin", json!(["1111"]))["error"], "wrong_pin");
    let b = call(&u, "voiceid_begin", json!(["2468"]));
    assert_eq!(b["prompts"].as_array().unwrap().len(), guard::ENROLL_PROMPTS.len());
    assert_eq!(b["prompts"][3]["kind"], "cmd");
    call(&u, "voiceid_cancel", json!([]));
    assert_eq!(call(&u, "voiceid_forget", json!(["0000"]))["error"], "wrong_pin");
    assert_eq!(call(&u, "voiceid_forget", json!(["2468"]))["ok"], true);
    assert!(!dir.path().join("data").join("voiceprint.npz").exists());
    assert_eq!(call(&u, "get_state", json!([0]))["guard"]["enrolled"], false);
    // without voice ID everyone is accepted
    let r = speak(&u);
    assert_eq!((r["reason"].as_str(), r["voice_score"].clone()), (Some("ok"), Value::Null));
}
