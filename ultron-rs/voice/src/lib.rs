//! Ultron's deep voice in Rust: Piper voice models (espeak-ng for phonemes, ONNX Runtime for the model)
//! and the speakers. The rest of the voice (the deep filter, the queue) is `ultron_core::voice`.
pub mod ears;
pub mod espeak;
pub mod face;
pub mod fbank;
pub mod kws;
pub mod mic;
pub mod onnx;
pub mod sculptor;
pub mod speaker_id;
pub mod whisper;
pub mod picture;
pub mod sound;
pub mod piper;
pub mod speakers;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use ultron_core::voice::{clean_text, ultronize, Player, Settings, Tts, OUT_SR};

/// Handed to `ultron_core::voice::Voice::set_loader`: the Piper voices and the default speakers.
pub fn load(models: &BTreeMap<String, PathBuf>) -> anyhow::Result<(Box<dyn Tts>, Arc<dyn Player>)> {
    let tts: Box<dyn Tts> = Box::new(piper::Piper::new(models));
    if tts.languages().is_empty() {
        // nothing to say anything with: no need for the speakers (the voice reports "not installed")
        return Ok((tts, Arc::new(Silent)));
    }
    let player: Arc<dyn Player> = speakers::Speakers::new()?;
    Ok((tts, player))
}

struct Silent;
impl Player for Silent {
    fn push(&self, _: Vec<f32>) {}
    fn clear(&self) {}
    fn busy(&self) -> bool { false }
    fn level(&self) -> f32 { 0.0 }
    fn close_if_idle(&self, _: f32) {}
}

/// 16-bit mono WAV.
pub fn write_wav(path: &Path, audio: &[f32], rate: u32) -> std::io::Result<()> {
    let data: Vec<u8> = audio.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut out = Vec::with_capacity(44 + data.len());
    out.extend(b"RIFF");
    out.extend((36 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    std::fs::write(path, out)
}

/// `Ultron.exe --check-voice`: says one sentence in each installed voice, times it and saves what Ultron
/// would say in `<out_dir>/voice-<lang>.wav` (no speakers needed).
pub fn check(models: &BTreeMap<String, PathBuf>, english: &Settings, french: &Settings, out_dir: &Path, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let mut piper = piper::Piper::new(models);
    let langs = piper.languages();
    for (lang, path) in models {
        say(&format!("{lang}: {}{}", path.display(), if path.exists() { "" } else { " (missing)" }));
    }
    if langs.is_empty() {
        anyhow::bail!("no voice installed in {}", models.values().next().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default());
    }
    for lang in langs {
        let t = Instant::now();
        piper.load(&lang)?;
        say(&format!("{lang}: loaded in {:.1}s", t.elapsed().as_secs_f32()));
        let text = if lang == "fr" {
            "Bonjour monsieur. Tous les systèmes sont prêts, à 14:30 précises."
        } else {
            "Good evening, sir. All systems are online, and your timer is set for five minutes."
        };
        let settings = if lang == "fr" { french } else { english };
        let length_scale = (1.0 / settings.speed.max(0.5)) * settings.pitch;
        let mut voice: Vec<f32> = Vec::new();
        let mut first: Option<f32> = None;
        let t = Instant::now();
        piper.synth(&clean_text(text, &lang), &lang, length_scale, &mut |audio, sr| {
            first.get_or_insert(t.elapsed().as_secs_f32());
            voice.extend(ultronize(&audio, sr, settings));
            true
        })?;
        let took = t.elapsed().as_secs_f32();
        let secs = voice.len() as f32 / OUT_SR as f32;
        say(&format!("{lang}: {secs:.1}s of speech made in {took:.1}s (first sentence ready after {:.1}s)", first.unwrap_or(took)));
        let wav = out_dir.join(format!("voice-{lang}.wav"));
        write_wav(&wav, &voice, OUT_SR)?;
        say(&format!("{lang}: saved {}", wav.display()));
    }
    Ok(())
}

/// What `ultron.exe --voice-test` was asked for (replaces scripts\voice_test.py).
pub struct Tune {
    pub settings: Settings,
    /// the French voice's settings (deeper by default)
    pub french: Settings,
    /// "en", "fr" or "both"
    pub lang: String,
    pub text: Option<String>,
    /// also the original voice, without the deep filter
    pub clean: bool,
    /// every voice in models\voices, not only the two in settings
    pub compare: bool,
    pub play: bool,
}

/// The sentence each language says when no text is given.
pub fn tune_line(lang: &str) -> &'static str {
    if lang == "fr" {
        "Bonsoir, monsieur. Tous les systèmes sont opérationnels. Votre minuteur est lancé."
    } else {
        "Good evening, sir. All systems are online. Your twenty-five minute timer is running."
    }
}

/// The voices to try: (name, language, file). `chosen` is the voice per language from settings.
pub fn tune_voices(voices_dir: &Path, chosen: &BTreeMap<String, PathBuf>, t: &Tune) -> Vec<(String, String, PathBuf)> {
    let mut out: Vec<(String, String, PathBuf)> = if t.compare {
        let mut files: Vec<PathBuf> = std::fs::read_dir(voices_dir).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "onnx")).collect();
        files.sort();
        files.into_iter().map(|p| {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let lang = if name.starts_with("fr") { "fr" } else { "en" }.to_string();
            (name, lang, p)
        }).collect()
    } else {
        chosen.iter().map(|(lang, p)| (p.file_stem().unwrap_or_default().to_string_lossy().to_string(), lang.clone(), p.clone())).collect()
    };
    out.retain(|(_, lang, p)| p.exists() && (t.lang == "both" || *lang == t.lang));
    out
}

/// `ultron.exe --voice-test`: says a sentence with the given settings, saves data\voice_samples\<voice>-ultron.wav
/// (and <voice>-clean.wav with --clean), plays it, and prints the values to put in settings.yaml.
pub fn tune(voices_dir: &Path, chosen: &BTreeMap<String, PathBuf>, t: &Tune, out_dir: &Path, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let voices = tune_voices(voices_dir, chosen, t);
    if voices.is_empty() {
        anyhow::bail!("no voice found in {}: run {} --setup", voices_dir.display(), ultron_core::platform::COMMAND);
    }
    std::fs::create_dir_all(out_dir)?;
    let line = |s: &Settings| format!("pitch {} speed {} bass {} metal {} reverb {} volume {}", s.pitch, s.speed, s.bass, s.metal, s.reverb, s.volume);
    say(&format!("Settings: {}", line(&t.settings)));
    if t.lang != "en" && t.french != t.settings {
        say(&format!("French voice: {}", line(&t.french)));
    }
    let speakers = if t.play { Some(speakers::Speakers::new()?) } else { None };
    let render = |piper: &mut piper::Piper, text: &str, lang: &str, s: &Settings| -> anyhow::Result<Vec<f32>> {
        let mut out = Vec::new();
        let length_scale = (1.0 / s.speed.max(0.5)) * s.pitch;
        piper.synth(&clean_text(text, lang), lang, length_scale, &mut |audio, sr| {
            out.extend(ultronize(&audio, sr, s));
            true
        })?;
        Ok(out)
    };
    for (name, lang, path) in voices {
        let mut piper = piper::Piper::new(&BTreeMap::from([(lang.clone(), path)]));
        piper.load(&lang)?;
        let text = t.text.clone().unwrap_or_else(|| tune_line(&lang).to_string());
        let s = if lang == "fr" { &t.french } else { &t.settings };
        let mut takes = Vec::new();
        if t.clean {
            let clean = Settings { pitch: 1.0, bass: 0.0, metal: 0.0, reverb: 0.0, ..*s };
            takes.push(("clean", "original", render(&mut piper, &text, &lang, &clean)?));
        }
        takes.push(("ultron", "Ultron", render(&mut piper, &text, &lang, s)?));
        for (suffix, what, audio) in takes {
            let wav = out_dir.join(format!("{name}-{suffix}.wav"));
            write_wav(&wav, &audio, OUT_SR)?;
            say(&format!("> {name} ({what}): saved {}", wav.display()));
            if let Some(sp) = &speakers {
                let secs = audio.len() as f32 / OUT_SR as f32;
                sp.push(audio);
                std::thread::sleep(std::time::Duration::from_secs_f32(secs + 0.3));
                while sp.busy() {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    say("Like it? Put these values in config/settings.yaml under voice:");
    let s = &t.settings;
    for (k, v) in [("pitch", s.pitch), ("speed", s.speed), ("bass", s.bass), ("metal", s.metal), ("reverb", s.reverb), ("volume", s.volume)] {
        say(&format!("  {k}: {v}"));
    }
    if t.lang != "en" && t.french != t.settings {
        say("  french:");
        let f = &t.french;
        for (k, v) in [("pitch", f.pitch), ("speed", f.speed), ("bass", f.bass), ("metal", f.metal), ("reverb", f.reverb), ("volume", f.volume)] {
            say(&format!("    {k}: {v}"));
        }
    }
    Ok(())
}
