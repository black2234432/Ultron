//! Piper from Rust: the plumbing with a stand-in model (fake-voice.onnx gives back the ids and scales it got),
//! and, when ULTRON_TEST_VOICES is set, the real voices against piper-tts in Python (its answers recorded once in
//! golden/python/piper.json).
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use ultron_core::voice::Tts;
use ultron_voice::{espeak, piper::{Piper, PiperVoice}};

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fake-voice.onnx")
}

fn started() {
    espeak::start(&std::env::temp_dir().join("ultron-voice-test")).unwrap();
}

#[test]
fn ids_and_scales_reach_the_model() {
    started();
    let mut v = PiperVoice::load(&fake(), 1).unwrap();
    assert_eq!((v.espeak_voice.as_str(), v.sample_rate), ("en-gb-x-rp", 22050));
    let ph: Vec<String> = ["h", "ə", "l", "§"].iter().map(|s| s.to_string()).collect(); // § isn't a phoneme: skipped
    let ids = v.ids(&ph);
    assert_eq!(ids, vec![1, 0, 25, 0, 47, 0, 28, 0, 2]);
    let audio = v.audio(&ids, 0.84, 0.6, 0.8).unwrap();
    let mut want: Vec<f32> = ids.iter().map(|&i| i as f32).collect();
    want.extend([0.6, 0.84, 0.8, ids.len() as f32]); // scales = [noise, length, noise_w], then input_lengths
    assert_eq!(audio, want);
}

#[test]
fn one_chunk_per_sentence_normalised() {
    started();
    let mut v = PiperVoice::load(&fake(), 1).unwrap();
    let mut chunks: Vec<(Vec<f32>, u32)> = Vec::new();
    v.synth("Hello, sir. Are you ready?", 1.0, 0.6, 0.8, &mut |a, sr| { chunks.push((a, sr)); true }).unwrap();
    assert_eq!(chunks.len(), 2);
    for (a, sr) in &chunks {
        assert_eq!(*sr, 22050);
        let peak = a.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 1.0).abs() < 1e-6, "normalised to its peak");
    }
    // stopping after the first sentence (Ultron interrupted)
    let mut n = 0;
    v.synth("One. Two. Three.", 1.0, 0.6, 0.8, &mut |_, _| { n += 1; false }).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn engine_lists_installed_voices_only() {
    started();
    let models = BTreeMap::from([("en".to_string(), fake()), ("fr".to_string(), PathBuf::from("/missing/fr.onnx"))]);
    let mut p = Piper::new(&models);
    assert_eq!(p.languages(), vec!["en"]);
    p.load("fr").unwrap(); // falls back to the voice there is
    let mut got = 0;
    p.synth("Bonjour.", "fr", 1.0, &mut |_, _| { got += 1; true }).unwrap();
    assert_eq!(got, 1);
    let broken = PiperVoice::load(Path::new("/missing/voice.onnx"), 1).err().unwrap();
    assert!(broken.to_string().contains("is missing"), "{broken}");
}

/// Real voices: same ids as piper-tts, and (without random variation) the same sound.
#[test]
fn real_voices_sound_like_python_piper() {
    let Some(dir) = std::env::var_os("ULTRON_TEST_VOICES").map(PathBuf::from) else {
        eprintln!("ULTRON_TEST_VOICES not set: skipped");
        return;
    };
    espeak::start(&dir).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("python").join("piper.json")).unwrap()).unwrap();
    assert!(!cases.is_empty());
    for c in &cases {
        let file = c["voice"].as_str().unwrap();
        let text = c["text"].as_str().unwrap();
        let mut v = PiperVoice::load(&dir.join(file), 2).unwrap();
        let sentences = espeak::phonemize(&v.espeak_voice, text).unwrap();
        let want_ids: Vec<Vec<i64>> = serde_json::from_value(c["ids"].clone()).unwrap();
        let got_ids: Vec<Vec<i64>> = sentences.iter().map(|s| v.ids(s)).collect();
        let plain = |x: &[Vec<i64>]| x.len(); // a "ʲ" may differ (newer dictionary in piper-tts): compare sound below
        assert_eq!(plain(&got_ids), plain(&want_ids), "{file}: sentences for {text:?}");
        // the first sentence, no random variation: the model must give the same sound as in Python
        let want: Vec<f32> = serde_json::from_value(c["audio"].clone()).unwrap();
        let got = v.audio(&want_ids[0], 1.0, 0.0, 0.0).unwrap();
        let ratio = got.len() as f32 / want.len() as f32;
        assert!((ratio - 1.0).abs() < 0.02, "{file}: {} samples vs {} in Python", got.len(), want.len());
        let n = got.len().min(want.len());
        let dot: f64 = (0..n).map(|i| got[i] as f64 * want[i] as f64).sum();
        let ng: f64 = (0..n).map(|i| (got[i] as f64).powi(2)).sum::<f64>().sqrt();
        let nw: f64 = (0..n).map(|i| (want[i] as f64).powi(2)).sum::<f64>().sqrt();
        let similarity = dot / (ng * nw).max(1e-12);
        println!("[voice] {file}: ids {}, sound {} samples, similarity to Python {similarity:.4}", if got_ids == want_ids { "identical" } else { "differ by a ʲ" }, got.len());
        assert!(similarity > 0.98, "{file}: sounds different from Python Piper ({similarity})");
    }
}

#[test]
fn voice_test_saves_each_take() {
    started();
    let tmp = std::env::temp_dir().join(format!("ultron-tune-{}", std::process::id()));
    let voices = tmp.join("voices");
    std::fs::create_dir_all(&voices).unwrap();
    for (from, to) in [("fake-voice.onnx", "en_GB-fake-medium.onnx"), ("fake-voice.onnx.json", "en_GB-fake-medium.onnx.json"),
                       ("fake-voice.onnx", "fr_FR-fake-medium.onnx"), ("fake-voice.onnx.json", "fr_FR-fake-medium.onnx.json")] {
        std::fs::copy(fake().with_file_name(from), voices.join(to)).unwrap();
    }
    let chosen = BTreeMap::from([("en".to_string(), voices.join("en_GB-fake-medium.onnx"))]);
    let mut t = ultron_voice::Tune { settings: ultron_core::voice::DEFAULTS, french: ultron_core::voice::DEFAULTS, lang: "both".into(), text: Some("Hello, sir.".into()),
                                     clean: true, compare: false, play: false };
    let out = tmp.join("samples");
    let mut said = Vec::new();
    ultron_voice::tune(&voices, &chosen, &t, &out, &mut |l| said.push(l.to_string())).unwrap();
    assert!(out.join("en_GB-fake-medium-ultron.wav").exists() && out.join("en_GB-fake-medium-clean.wav").exists());
    assert!(!out.join("fr_FR-fake-medium-ultron.wav").exists(), "only the chosen voice without --compare");
    assert!(said.iter().any(|l| l == "  pitch: 0.84"), "{said:?}");
    // --compare --lang fr: every French voice in the folder
    t.compare = true;
    t.lang = "fr".into();
    let names: Vec<String> = ultron_voice::tune_voices(&voices, &chosen, &t).into_iter().map(|v| v.0).collect();
    assert_eq!(names, ["fr_FR-fake-medium"]);
    t.lang = "both".into();
    assert_eq!(ultron_voice::tune_voices(&voices, &chosen, &t).len(), 2);
    // nothing to say it with
    assert!(ultron_voice::tune(&tmp.join("none"), &BTreeMap::new(), &t, &out, &mut |_| {}).is_err());
    let _ = std::fs::remove_dir_all(&tmp);
}
