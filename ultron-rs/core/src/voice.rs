//! Ultron's deep voice, as in the Python version (`app/voice.py`): Piper speaks each sentence a little fast,
//! then `ultronize` plays it back slower (pitch and chest size go down together), adds bass, a metallic ring
//! and a short room echo. Sentences are streamed one by one, so Ultron starts talking quickly.
//!
//! The Piper model and the speakers come from `ultron-voice` (`Voice::set_loader`); everything else is here,
//! so it can be tested without a sound card or a voice file.
use parking_lot::{Condvar, Mutex};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

/// Playback sample rate.
pub const OUT_SR: u32 = 22050;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub pitch: f32,  // < 1 = deeper. 0.84 ≈ 3 semitones down, 0.79 ≈ 4
    pub speed: f32,  // > 1 = faster speech
    pub bass: f32,   // 0..1 low-end boost
    pub metal: f32,  // 0..1 metallic / robotic colour
    pub reverb: f32, // 0..1 room echo
    pub volume: f32, // 0..1
}
pub const DEFAULTS: Settings = Settings { pitch: 0.84, speed: 1.3, bass: 0.35, metal: 0.30, reverb: 0.20, volume: 0.90 };
/// The French voice is a little deeper and fuller than the English one by default.
pub const FRENCH_PITCH: f32 = 0.76;
pub const FRENCH_BASS: f32 = 0.55;

impl Settings {
    /// `cfg` is the `voice:` part of settings.yaml.
    pub fn from_cfg(cfg: &Value) -> Self {
        let f = |k: &str, d: f32| cfg.get(k).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(d);
        Settings {
            pitch: f("pitch", DEFAULTS.pitch), speed: f("speed", DEFAULTS.speed), bass: f("bass", DEFAULTS.bass),
            metal: f("metal", DEFAULTS.metal), reverb: f("reverb", DEFAULTS.reverb), volume: f("volume", DEFAULTS.volume),
        }
    }
    /// The French voice: the values under `voice: french:`, else its own deeper pitch and bass, else the main values.
    pub fn french_from_cfg(cfg: &Value) -> Self {
        let base = Self::from_cfg(cfg);
        let fr = cfg.get("french").cloned().unwrap_or(Value::Null);
        let f = |k: &str, d: f32| fr.get(k).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(d);
        Settings {
            pitch: f("pitch", FRENCH_PITCH), speed: f("speed", base.speed), bass: f("bass", FRENCH_BASS),
            metal: f("metal", base.metal), reverb: f("reverb", base.reverb), volume: f("volume", base.volume),
        }
    }
}

// ----------------------------------------------------------------------------- DSP

fn lowpass_fir(cutoff: f64, sr: f64, taps: usize) -> Vec<f32> {
    let mid = (taps - 1) as f64 / 2.0;
    let h: Vec<f64> = (0..taps)
        .map(|i| {
            let n = i as f64 - mid;
            let x = 2.0 * cutoff / sr * n;
            let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
            let hamming = 0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (taps - 1) as f64).cos();
            sinc * hamming
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

/// numpy's convolve(x, h, mode="same").
fn convolve_same(x: &[f32], h: &[f32]) -> Vec<f32> {
    let (n, m) = (x.len() as isize, h.len() as isize);
    let start = (m - 1) / 2;
    (0..n)
        .map(|i| {
            let k = i + start; // index in the full convolution
            let lo = (k - (n - 1)).max(0);
            let hi = k.min(m - 1);
            let mut acc = 0.0f32;
            for j in lo..=hi {
                acc += h[j as usize] * x[(k - j) as usize];
            }
            acc
        })
        .collect()
}

fn delayed(x: &[f32], samples: usize, i: usize) -> f32 {
    if i >= samples { x[i - samples] } else { 0.0 }
}

/// Turn a clean voice (-1..1 at `sr`) into Ultron's voice at OUT_SR: the same steps as `ultronize` in voice.py.
pub fn ultronize(x: &[f32], sr: u32, s: &Settings) -> Vec<f32> {
    ultronize_at(x, sr, s, OUT_SR, 0.18)
}

pub fn ultronize_at(x: &[f32], sr: u32, s: &Settings, out_sr: u32, tail: f64) -> Vec<f32> {
    if x.is_empty() {
        return Vec::new();
    }
    let out = out_sr as f64;
    // 1. pitch + formants down: read the audio as if it were recorded at sr*pitch, resample to out_sr
    let src_rate = sr as f64 * s.pitch as f64;
    let n_out = ((x.len() as f64 * out / src_rate).round_ties_even() as usize).max(1);
    let step = src_rate / out;
    let last = x.len() - 1;
    let mut y: Vec<f32> = (0..n_out)
        .map(|i| {
            let t = i as f64 * step;
            if t >= last as f64 {
                return x[last];
            }
            let k = t.floor() as usize;
            let f = t - k as f64;
            (x[k] as f64 + (x[k + 1] as f64 - x[k] as f64) * f) as f32
        })
        .collect();
    // room for the echo to ring out
    y.resize(y.len() + (out * tail) as usize, 0.0);

    // 2. bass boost: add a low-passed copy
    if s.bass > 0.0 {
        let low = convolve_same(&y, &lowpass_fir(220.0, out, 129));
        let g = 1.6 * s.bass;
        for (v, l) in y.iter_mut().zip(low) {
            *v += g * l;
        }
    }
    // 3. metal: short feed-forward comb (resonant "helmet" ring) + a touch of ring modulation
    if s.metal > 0.0 {
        let d = (out * 0.0062) as usize;
        let g = 0.55 * s.metal;
        let (g2, g3) = (g * g, g * g * g);
        let src = y.clone();
        for (i, v) in y.iter_mut().enumerate() {
            let comb = src[i] + g * delayed(&src, d, i) + g2 * delayed(&src, 2 * d, i) + g3 * delayed(&src, 3 * d, i);
            let ring = src[i] * ((2.0 * std::f64::consts::PI * 52.0 * (i as f64 / out)).sin() as f32);
            *v = (1.0 - 0.35 * s.metal) * comb + 0.35 * s.metal * ring;
        }
    }
    // 4. reverb: a few decaying early reflections
    if s.reverb > 0.0 {
        let taps: Vec<(usize, f32)> = [(23, 0.55), (37, 0.45), (53, 0.38), (79, 0.3), (113, 0.22), (151, 0.15)]
            .iter()
            .map(|&(ms, g)| ((out * ms as f64 / 1000.0) as usize, g))
            .collect();
        let src = y.clone();
        let k = 0.55 * s.reverb;
        for (i, v) in y.iter_mut().enumerate() {
            let wet: f32 = taps.iter().map(|&(d, g)| g * delayed(&src, d, i)).sum();
            *v += k * wet;
        }
    }
    // 5. level: normalise, soft-clip, gentle fade-out
    let peak = y.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let peak = if peak == 0.0 { 1.0 } else { peak };
    let norm = 1.15f32.tanh();
    let gain = s.volume * 0.92;
    for v in y.iter_mut() {
        *v = (1.15 * *v / peak).tanh() / norm * gain;
    }
    let fade = y.len().min((out * 0.03) as usize);
    let n = y.len();
    for j in 0..fade {
        let w = if fade > 1 { 1.0 - j as f32 / (fade - 1) as f32 } else { 1.0 };
        y[n - fade + j] *= w;
    }
    y
}

// ----------------------------------------------------------------------------- text

static EMOJI: LazyLock<Regex> = LazyLock::new(|| Regex::new("[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{FE0F}]").unwrap());
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*_#`>|~]+").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{1,2}):(\d{2})\b").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Make text pleasant to speak: no markdown, no emojis, French-friendly times.
pub fn clean_text(text: &str, lang: &str) -> String {
    let t = EMOJI.replace_all(text, "");
    let t = MARKS.replace_all(&t, " ");
    let t = LINK.replace_all(&t, "");
    let mut t = t.replace(['«', '»'], "").replace(['·', '→'], ",");
    if lang == "fr" {
        t = TIME
            .replace_all(&t, |c: &regex::Captures| {
                let h: u32 = c[1].parse().unwrap_or(0);
                let m = if &c[2] != "00" { &c[2] } else { "" };
                format!("{h} heures {m}").trim().to_string()
            })
            .into_owned();
    }
    SPACES.replace_all(&t, " ").trim().to_string()
}

// ----------------------------------------------------------------------------- engines

/// Text to speech (Piper in the app): one chunk of audio per sentence, handed to `out` as soon as it is ready.
/// `out` returns false to stop (Ultron was interrupted).
pub trait Tts: Send {
    fn languages(&self) -> Vec<String>;
    fn load(&mut self, lang: &str) -> anyhow::Result<()>;
    fn synth(&mut self, text: &str, lang: &str, length_scale: f32, out: &mut dyn FnMut(Vec<f32>, u32) -> bool) -> anyhow::Result<()>;
}

/// The speakers: gapless playback of OUT_SR mono audio, with a live loudness level for the orb.
pub trait Player: Send + Sync {
    fn push(&self, audio: Vec<f32>);
    fn clear(&self);
    fn busy(&self) -> bool;
    fn level(&self) -> f32;
    /// Let the sound device go after a few quiet seconds.
    fn close_if_idle(&self, seconds: f32);
}

/// (voice files by language) -> the voice engine and the speakers.
pub type Loader = Box<dyn FnOnce(&BTreeMap<String, PathBuf>) -> anyhow::Result<(Box<dyn Tts>, Arc<dyn Player>)> + Send>;

/// Softer, or louder without ever going over the top (the loudest parts are pressed together).
pub fn at_loudness(mut x: Vec<f32>, how: f32) -> Vec<f32> {
    if how < 1.0 { for v in &mut x { *v *= how } } else if how > 1.0 { for v in &mut x { *v = (*v * how * 1.3).tanh() * 0.97 } }
    x
}

// ----------------------------------------------------------------------------- Voice

struct Jobs {
    queue: VecDeque<(u64, String, String)>,
}

/// What the dashboard uses: say(), stop(), speaking, level, snapshot.
pub struct Voice {
    pub settings: Settings,
    /// the French voice's own settings (deeper by default)
    pub french: Settings,
    models: BTreeMap<String, PathBuf>,
    status: Mutex<(&'static str, Option<String>)>, // off | idle | loading | not_installed | ready | error
    loader: Mutex<Option<Loader>>,
    jobs: Mutex<Jobs>,
    wake: Condvar,
    generation: AtomicU64,
    synth_active: AtomicBool,
    player: OnceLock<Arc<dyn Player>>,
    /// how loud, for the room he is in (around.rs); 1: as set
    loudness: Mutex<f32>,
}

impl Voice {
    /// `cfg` is the `voice:` part of settings.yaml.
    pub fn new(models_dir: &Path, cfg: &Value) -> Arc<Self> {
        let settings = Settings::from_cfg(cfg);
        let french = Settings::french_from_cfg(cfg);
        let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let file = |k: &str, d: &str| models_dir.join(cfg.get(k).and_then(Value::as_str).unwrap_or(d));
        let models = BTreeMap::from([
            ("en".to_string(), file("en", "en_GB-alan-medium.onnx")),
            ("fr".to_string(), file("fr", "fr_FR-tom-medium.onnx")),
        ]);
        Arc::new(Self {
            settings, french, models,
            status: Mutex::new((if enabled { "idle" } else { "off" }, None)),
            loader: Mutex::new(None),
            jobs: Mutex::new(Jobs { queue: VecDeque::new() }),
            wake: Condvar::new(),
            generation: AtomicU64::new(0),
            synth_active: AtomicBool::new(false),
            player: OnceLock::new(),
            loudness: Mutex::new(1.0),
        })
    }

    /// The voice files, by language (they may not exist).
    pub fn models(&self) -> BTreeMap<String, PathBuf> {
        self.models.clone()
    }

    pub fn set_loader(&self, loader: Loader) {
        *self.loader.lock() = Some(loader);
    }

    pub fn status(&self) -> &'static str {
        self.status.lock().0
    }

    pub fn ready(&self) -> bool {
        self.status() == "ready"
    }

    /// Loads the voices in the background, then speaks what `say` queues.
    pub fn start(self: &Arc<Self>) {
        let Some(loader) = self.loader.lock().take() else { return };
        {
            let mut st = self.status.lock();
            if st.0 != "idle" {
                return;
            }
            *st = ("loading", None);
        }
        let me = self.clone();
        std::thread::Builder::new().name("voice".into()).spawn(move || me.run(loader)).ok();
    }

    fn init(&self, loader: Loader) -> Option<Box<dyn Tts>> {
        let result = loader(&self.models).and_then(|(mut tts, player)| {
            let langs = tts.languages();
            if langs.is_empty() {
                return Ok(None);
            }
            for lang in &langs {
                tts.load(lang)?; // warm up so the first sentence is fast
            }
            let _ = self.player.set(player);
            Ok(Some(tts))
        });
        match result {
            Ok(Some(tts)) => {
                *self.status.lock() = ("ready", None);
                Some(tts)
            }
            Ok(None) => {
                *self.status.lock() = ("not_installed", None);
                None
            }
            Err(e) => {
                println!("[voice] {e:#}");
                *self.status.lock() = ("error", Some(format!("{e:#}")));
                None
            }
        }
    }

    fn run(&self, loader: Loader) {
        let Some(mut tts) = self.init(loader) else { return };
        let player = self.player.get().expect("set in init").clone();
        loop {
            let job = {
                let mut jobs = self.jobs.lock();
                if jobs.queue.is_empty() {
                    self.wake.wait_for(&mut jobs, Duration::from_secs(1));
                }
                let job = jobs.queue.pop_front();
                if job.is_some() {
                    self.synth_active.store(true, Ordering::SeqCst);
                }
                job
            };
            let Some((gen, text, lang)) = job else {
                player.close_if_idle(3.0);
                continue;
            };
            if gen == self.generation.load(Ordering::SeqCst) {
                let s = self.settings_for(&lang);
                let how = *self.loudness.lock();
                let length_scale = (1.0 / s.speed.max(0.5)) * s.pitch;
                let mut out = |audio: Vec<f32>, sr: u32| {
                    if gen != self.generation.load(Ordering::SeqCst) {
                        return false;
                    }
                    player.push(at_loudness(ultronize(&audio, sr, &s), how));
                    true
                };
                if let Err(e) = tts.synth(&clean_text(&text, &lang), &lang, length_scale, &mut out) {
                    println!("[voice] synth failed: {e:#}");
                }
            }
            self.synth_active.store(false, Ordering::SeqCst);
        }
    }

    /// The settings for one language's voice.
    pub fn settings_for(&self, lang: &str) -> Settings {
        if lang == "fr" { self.french } else { self.settings }
    }

    pub fn set_loudness(&self, how: f32) {
        *self.loudness.lock() = how;
    }

    pub fn speaking(&self) -> bool {
        self.ready()
            && (self.synth_active.load(Ordering::SeqCst)
                || self.player.get().is_some_and(|p| p.busy())
                || !self.jobs.lock().queue.is_empty())
    }

    pub fn level(&self) -> f32 {
        if self.ready() { self.player.get().map_or(0.0, |p| p.level()) } else { 0.0 }
    }

    /// Speak `text`, interrupting anything Ultron is currently saying.
    pub fn say(&self, text: &str, lang: &str) -> bool {
        if !self.ready() || text.trim().is_empty() {
            return false;
        }
        self.stop();
        let gen = self.generation.load(Ordering::SeqCst);
        self.jobs.lock().queue.push_back((gen, text.to_string(), lang.to_string()));
        self.wake.notify_one();
        true
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.jobs.lock().queue.clear();
        if let Some(p) = self.player.get() {
            p.clear();
        }
    }

    pub fn snapshot(&self) -> Value {
        let (status, error) = self.status.lock().clone();
        let voices: serde_json::Map<String, Value> = self.models.iter()
            .filter(|(_, p)| p.exists())
            .map(|(k, p)| (k.clone(), json!(p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())))
            .collect();
        json!({"status": status, "error": error, "voices": voices})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn louder_and_softer() {
        // like speech: loud for a moment, quieter most of the time
        let x: Vec<f32> = (0..20000).map(|i| (i as f32 * 0.07).sin() * 0.8 * (-((i % 4000) as f32) / 900.0).exp()).collect();
        let loud = |v: &[f32]| (v.iter().map(|a| a * a).sum::<f32>() / v.len() as f32).sqrt();
        assert_eq!(at_loudness(x.clone(), 1.0), x);
        let (soft, up) = (at_loudness(x.clone(), 0.55), at_loudness(x.clone(), 1.6));
        assert!((loud(&soft) / loud(&x) - 0.55).abs() < 0.01);
        assert!(loud(&up) > loud(&x) * 1.3 && up.iter().all(|a| a.abs() < 0.98));
    }
}
