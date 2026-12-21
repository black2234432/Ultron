//! The ears' features and models give what sherpa-onnx gives the Python version (golden/ears.json).
use serde_json::Value;
use ultron_voice::fbank::{fbank, Fbank};

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/ears.json")).unwrap()
}

fn floats(v: &Value) -> Vec<f32> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect()
}

#[test]
fn filterbank_matches_kaldi_native_fbank() {
    let g = golden();
    let samples = floats(&g["fbank"]["samples"]);
    let want: Vec<Vec<f32>> = g["fbank"]["frames"].as_array().unwrap().iter().map(floats).collect();
    let got = fbank(&samples, 80);
    assert_eq!(got.len(), want.len());
    let worst = got.iter().flatten().zip(want.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    assert!(worst < 2e-3, "largest difference {worst}");
    // fed in small pieces, the stream gives the same frames
    let mut f = Fbank::new(80);
    for c in samples.chunks(333) {
        f.accept(c);
    }
    f.finish();
    let streamed: Vec<Vec<f32>> = std::iter::from_fn(|| f.pop()).collect();
    assert_eq!(streamed, got);
}

/// The models (wake, voiceid, whisper as Ultron keeps them), if ULTRON_TEST_EARS names their folder.
fn ears_dir() -> Option<std::path::PathBuf> {
    let d = std::path::PathBuf::from(std::env::var_os("ULTRON_TEST_EARS")?);
    d.join("voiceid").exists().then_some(d)
}

/// What Python's sherpa-onnx (the Python version's ears) answered for the clips, recorded once on GitHub's
/// Windows machine: golden/python/ears.json and golden/python/clips (said by Ultron's Piper voices).
fn recorded() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("python")
}

fn reference(_models: &std::path::Path) -> serde_json::Map<String, Value> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(recorded().join("ears.json")).unwrap()).unwrap()
        .as_object().unwrap().clone()
}

/// A 16-bit mono wav as written by Python's wave module.
fn read_wav(path: &std::path::Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    let data = b.windows(4).position(|w| w == b"data").unwrap() + 8;
    b[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    dot / (a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt())
}

#[test]
fn voice_id_gives_python_voiceprints() {
    let Some(d) = ears_dir() else { return eprintln!("[ears] ULTRON_TEST_EARS not set: skipped") };
    let model = ultron_voice::speaker_id::SpeakerModel::load(&d.join("voiceid").join(ultron_voice::speaker_id::MODEL), 2).unwrap();
    for (name, r) in reference(&d).into_iter().filter(|(n, _)| !n.starts_with('_')) {
        let audio = read_wav(&recorded().join("clips").join(format!("{name}.wav")));
        let e = model.embed(&audio).unwrap();
        let sim = cosine(&e, &floats(&r["embedding"]));
        eprintln!("[ears] voiceprint of {name}: similarity to Python {sim:.5}");
        assert!(sim > 0.999, "{name}: {sim}");
    }
}

#[test]
fn keyword_spotter_fires_where_python_fires() {
    let Some(d) = ears_dir() else { return eprintln!("[ears] ULTRON_TEST_EARS not set: skipped") };
    let refs = reference(&d);
    let clip = |name: &str| read_wav(&recorded().join("clips").join(format!("{name}.wav")));
    for th in ["0.15", "0.05"] {
        let model = std::sync::Arc::new(ultron_voice::kws::KeywordModel::load(&d.join("wake"), th.parse().unwrap(), 1).unwrap());
        for (name, r) in &refs {
            // "_stream" is every clip one after the other, in the order the reference script lists them
            let audio = if name == "_stream" {
                r["order"].as_array().unwrap().iter().flat_map(|n| clip(n.as_str().unwrap())).collect()
            } else {
                clip(name)
            };
            let mut s = model.stream();
            let mut hits = Vec::new();
            for (i, frame) in audio.chunks(480).enumerate() {
                if s.accept(frame).unwrap() {
                    hits.push(((i + 1) * 480) as u64);
                }
            }
            let want: Vec<u64> = r["kws_hits"][th].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
            eprintln!("[ears] \"Ultron\" heard in {name} (threshold {th}): rust {hits:?}, python {want:?}");
            assert_eq!(hits, want, "{name} at {th}");
        }
    }
}

#[test]
fn whisper_spectrogram_matches_kaldi_native_fbank() {
    let g = golden();
    let samples = floats(&g["fbank"]["samples"]);
    let want: Vec<Vec<f32>> = g["whisper"].as_array().unwrap().iter().map(floats).collect();
    let got = ultron_voice::whisper::features(&samples, 80);
    assert_eq!(got.len(), want.len());
    let worst = got.iter().flatten().zip(want.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    assert!(worst < 1e-3, "largest difference {worst}");
}

#[test]
fn whisper_writes_what_python_writes() {
    let Some(d) = ears_dir() else { return eprintln!("[ears] ULTRON_TEST_EARS not set: skipped") };
    let w = ultron_voice::whisper::Whisper::load(&d.join("whisper"), None, 2).unwrap();
    let both = ["fr".to_string(), "en".to_string()];
    let mut exact = 0;
    let refs = reference(&d);
    for (name, r) in &refs {
        if name.starts_with('_') {
            continue;
        }
        let audio = read_wav(&recorded().join("clips").join(format!("{name}.wav")));
        let lang = r["lang"].as_str().unwrap();
        let t0 = std::time::Instant::now();
        let (text, _) = w.transcribe(&audio, Some(lang), &both).unwrap();
        let took = t0.elapsed().as_secs_f32();
        eprintln!("[ears] Whisper {} on {name} ({:.1}s of sound, {took:.1}s): {text:?}", w.name, audio.len() as f32 / 16000.0);
        // the same text, give or take a near tie: Whisper sometimes hesitates between two words (once "U" and "8"
        // differed by 0.003), or between going on and stopping ("Ultron" / "Ultron, Ultron": Python's own answer
        // changed between two runs on the same clip), and the int8 arithmetic differs between builds and processors
        let want = r["whisper"].as_str().unwrap();
        let same = similarity(&text, want);
        let first = |t: &str| t.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        // "identical" = the same words: punctuation and capitals don't change a command
        // ("Ultron. Open Spotify." / "Ultron Open Spotify")
        let words = |t: &str| t.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        exact += (words(&text) == words(want)) as usize;
        assert!(same >= 0.9 || (!first(&text).is_empty() && first(&text) == first(want)),
                "{name}: {text:?} vs python {want:?} ({same:.2})");
        // left to choose between French and English, it hears the right language in full sentences
        if !name.starts_with("wake") {
            let (_, picked) = w.transcribe(&audio, None, &both).unwrap();
            assert_eq!(picked, lang, "{name}");
        }
    }
    let clips = refs.keys().filter(|k| !k.starts_with('_')).count();
    eprintln!("[ears] Whisper: {exact} of {clips} transcripts with the same words as Python's");
    assert!(exact + 2 >= clips, "only {exact} of {clips} identical");
}

/// 1 - edit distance / length, on characters.
fn similarity(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (row[j] + 1).min(row[j - 1] + 1).min(prev + (a[i - 1] != b[j - 1]) as usize);
            prev = cur;
        }
    }
    1.0 - row[b.len()] as f32 / a.len().max(b.len()).max(1) as f32
}
