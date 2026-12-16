//! Ultron's deep voice in Rust: Piper voice models (espeak-ng for phonemes, ONNX Runtime for the model)
//! and the speakers. The rest of the voice (the deep filter, the queue) is `ultron_core::voice`.
pub mod ears;
pub mod espeak;
pub mod fbank;
pub mod kws;
pub mod mic;
pub mod onnx;
pub mod speaker_id;
pub mod whisper;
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
pub fn check(models: &BTreeMap<String, PathBuf>, settings: &Settings, out_dir: &Path, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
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
