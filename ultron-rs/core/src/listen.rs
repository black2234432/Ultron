//! Ultron's ears (app/listen.py): record from the microphone and turn speech into text, offline.
//!
//! - Recording stops by itself when you stop talking (a simple energy detector that measures the room's noise
//!   first), or when you click the mic again.
//! - Speech-to-text: Whisper, French or English only: the language is picked between the two.
//!
//! The microphone and Whisper themselves are in ultron-voice; this file is the logic around them.
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

pub const SR: usize = 16000;
pub const FRAME: usize = 480; // 30 ms

/// Microphone frames (30 ms, 16 kHz) until `stop` is set; Err if the microphone can't be opened.
pub type Frames = Box<dyn Iterator<Item = Vec<f32>> + Send>;

pub trait Mic: Send + Sync {
    fn open(&self, stop: Arc<AtomicBool>) -> anyhow::Result<Frames>;
    /// Worth opening again when its sound ends (a real microphone, not a recording).
    fn comes_back(&self) -> bool {
        false
    }
}

/// Speech to text: (text, language).
pub trait Transcriber: Send + Sync {
    fn transcribe(&self, audio: &[f32]) -> anyhow::Result<(String, String)>;
}

/// Makes the transcriber (slow: it loads Whisper), in a background thread; again after each sleep (`doze`).
pub type TranscriberLoader = Box<dyn Fn(&Path, &Settings) -> anyhow::Result<Arc<dyn Transcriber>> + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Settings {
    pub model: String,
    pub max_seconds: f64,
    pub wait_seconds: f64,
    pub silence_seconds: f64,
    pub beam_size: i64,
    pub threads: usize,
    pub languages: Vec<String>,
}

impl Settings {
    /// listen: in settings.yaml (the keys listen.py knows; the others keep their defaults).
    pub fn from(cfg: &Value) -> Self {
        let f = |k: &str, d: f64| cfg.get(k).and_then(Value::as_f64).unwrap_or(d);
        let languages: Vec<String> = cfg.get("languages").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| vec!["fr".into(), "en".into()]);
        Self {
            model: cfg.get("model").and_then(Value::as_str).unwrap_or("small").to_string(),
            max_seconds: f("max_seconds", 15.0),
            wait_seconds: f("wait_seconds", 6.0),
            silence_seconds: f("silence_seconds", 0.9),
            beam_size: f("beam_size", 1.0) as i64,
            threads: f("threads", 4.0).max(1.0) as usize,
            languages,
        }
    }
}

/// Things Whisper sometimes "hears" in silence or noise.
static HALLUCINATIONS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(merci( beaucoup)?|thank you( for watching| very much)?|thanks for watching|sous-titr.*|.*amara\.org.*|subtitles by.*|you|bye|\.+|…)[\s.!?]*$").unwrap()
});

pub fn clean_transcript(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || HALLUCINATIONS.is_match(&text) {
        return String::new();
    }
    text
}

pub fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32).sqrt()
}

// ---------------------------------------------------------------------------------------------- endpointing

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    NoSpeech,
    Max,
}

/// The dashboard's own beep when he starts to listen (Hz): the microphone hears it too, and it isn't speech.
const BEEP: f32 = 660.0;

/// How loud 30 ms are, without the beep.
fn voice_rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let (mut c, mut s, mut all) = (0.0f32, 0.0f32, 0.0f32);
    for (i, x) in frame.iter().enumerate() {
        let (sin, cos) = (std::f32::consts::TAU * BEEP * i as f32 / SR as f32).sin_cos();
        c += x * cos;
        s += x * sin;
        all += x * x;
    }
    let n = frame.len() as f32;
    let beep = 2.0 * (c * c + s * s) / n;
    // only when it is nearly all of the sound: a voice keeps its own 660 Hz
    ((if beep > all * 0.6 { (all - beep).max(0.0) * 0.1 } else { all }) / n).sqrt()
}

/// The quietest speech worth hearing (a laptop's microphone turned low).
const FAINT: f32 = 0.0025;

/// Where the speech is in a row of 30 ms loudnesses: (first frame, after the last one), or None.
///
/// The room's noise is what the quiet moments sound like, wherever they are: he may be spoken to before he has heard
/// the room, and a fan may start in the middle.
pub fn speech_span(r: &[f32]) -> Option<(usize, usize)> {
    let mut s = r.to_vec();
    s.sort_by(f32::total_cmp);
    if s.len() < 6 {
        return None;
    }
    let noise = s[s.len() / 10].max(0.0005);
    let loud = s[s.len() - 5..].iter().sum::<f32>() / 5.0;
    if loud < FAINT.max(noise * 2.5) {
        return None;
    }
    let thr = (noise * loud).sqrt().max(noise * 1.6).min(loud * 0.3);
    // pieces of speech with short pauses in between; knocks and clicks are too short to be one
    let (mut best, mut from, mut last, mut n): (Option<(usize, usize)>, usize, usize, usize) = (None, 0, 0, 0);
    let mut close = |from: usize, last: usize, n: usize| if n >= 6 { best = Some((best.map_or(from, |b| b.0), last + 1)) };
    // (a key pressed is over after two of them)
    let on = |i: usize| r.get(i).is_some_and(|x| *x > thr);
    let run = |i: usize| (i.saturating_sub(2)..=i).any(|a| on(a) && on(a + 1) && on(a + 2));
    for i in (0..r.len()).filter(|i| on(*i) && run(*i)) {
        if n > 0 && i - last > 16 {
            close(from, last, n);
            n = 0;
        }
        if n == 0 {
            from = i;
        }
        last = i;
        n += 1;
    }
    close(from, last, n);
    best
}

/// How loud a room is by itself: its quietest moments in a recording of a second or more.
pub fn room_noise(audio: &[f32]) -> Option<f32> {
    let mut r: Vec<f32> = audio.chunks_exact(FRAME).map(voice_rms).collect();
    r.sort_by(f32::total_cmp);
    (r.len() >= 33).then(|| r[r.len() / 10])
}

/// Only the speech of a recording (0.2 s before it, 0.15 s after it), as loud as Ultron's models like it.
pub fn only_speech(audio: &[f32]) -> Vec<f32> {
    let r: Vec<f32> = audio.chunks(FRAME).map(voice_rms).collect();
    let Some((a, b)) = speech_span(&r) else { return Vec::new() };
    louder(&audio[a.saturating_sub(6) * FRAME..((b + 5) * FRAME).min(audio.len())])
}

/// A quiet recording made louder (never quieter).
pub fn louder(audio: &[f32]) -> Vec<f32> {
    let mut r: Vec<f32> = audio.chunks(FRAME).map(rms).collect();
    r.sort_by(f32::total_cmp);
    let loud = r.get(r.len() * 9 / 10).copied().unwrap_or(0.0);
    let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let k = (0.08 / loud.max(1e-5)).min(0.95 / peak.max(1e-5)).clamp(1.0, 40.0);
    audio.iter().map(|x| x * k).collect()
}

/// Decides when you started and stopped talking, from 30 ms frames.
pub struct Endpointer {
    silence_frames: usize,
    wait_frames: usize,
    max_frames: usize,
    least_frames: usize,
    r: Vec<f32>,
    pub started: bool,
    pub level: f32,
}

impl Endpointer {
    pub fn new(silence_seconds: f64, wait_seconds: f64, max_seconds: f64) -> Self {
        let fps = SR as f64 / FRAME as f64;
        Self {
            silence_frames: (silence_seconds * fps) as usize,
            wait_frames: (wait_seconds * fps) as usize,
            max_frames: (max_seconds * fps) as usize,
            least_frames: 0,
            r: Vec::new(),
            started: false,
            level: 0.0,
        }
    }

    /// A whole sentence is expected: with less than this, a silence is only a pause ("Ultron… open Spotify") for 2.5 s.
    pub fn at_least(mut self, seconds: f64) -> Self {
        self.least_frames = (seconds * SR as f64 / FRAME as f64) as usize;
        self
    }

    pub fn feed(&mut self, frame: &[f32]) -> Option<End> {
        let r = voice_rms(frame);
        self.level = 0.5 * self.level + 0.5 * (r * 12.0).min(1.0);
        self.r.push(r);
        let n = self.r.len();
        let span = speech_span(&self.r);
        self.started = span.is_some();
        if span.is_some_and(|(a, last)| n - last >= if last - a < self.least_frames { self.silence_frames.max(83) } else { self.silence_frames }) {
            return Some(End::Done);
        }
        // a word may be on its way at the end of the wait
        if (span.is_none() && n >= self.wait_frames) || n >= self.max_frames {
            return Some(if self.started { End::Max } else { End::NoSpeech });
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------- Listener

struct Live {
    status: &'static str,
    error: Option<String>,
    state: &'static str, // idle | listening | transcribing
    level: f32,
    seq: u64,
    result: Option<Value>,
    last_audio: Option<Arc<Vec<f32>>>,
}

/// Sound in, the words and their language out: another of the owner's PCs (home.rs).
pub type Away = Arc<dyn Fn(&[f32]) -> Option<(String, String)> + Send + Sync>;

/// Push-to-talk (listen.py's Listener): start(), stop(), cancel(), poll().
pub struct Listener {
    pub cfg: Settings,
    /// listen.device in settings.yaml: the microphone's name (or part of it); none = Windows' default
    pub device: Option<String>,
    model_dir: PathBuf,
    live: Mutex<Live>,
    /// None while it sleeps (`doze`)
    transcriber: Mutex<Option<Arc<dyn Transcriber>>>,
    /// when it was last needed
    used: Mutex<Instant>,
    /// the wake word path also uses Whisper: one at a time
    model_lock: Mutex<()>,
    mic: Mutex<Option<Arc<dyn Mic>>>,
    loader: Mutex<Option<Arc<TranscriberLoader>>>,
    /// another PC that listens for this one; None: this one does
    away: Mutex<Option<Away>>,
    /// how loud the room was between the words, the last time
    noise: Mutex<Option<f32>>,
    stop: Mutex<Arc<AtomicBool>>,
    cancel: Mutex<Arc<AtomicBool>>,
}

impl Listener {
    pub fn new(model_dir: &Path, cfg: &Value) -> Arc<Self> {
        let enabled = cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        Arc::new(Self {
            cfg: Settings::from(cfg),
            device: cfg.get("device").and_then(|d| d.as_str().map(str::to_string).or_else(|| d.as_i64().map(|n| n.to_string()))),
            model_dir: model_dir.to_path_buf(),
            live: Mutex::new(Live { status: if enabled { "idle" } else { "off" }, error: None, state: "idle", level: 0.0,
                                    seq: 0, result: None, last_audio: None }),
            transcriber: Mutex::new(None),
            used: Mutex::new(Instant::now()),
            model_lock: Mutex::new(()),
            mic: Mutex::new(None),
            loader: Mutex::new(None),
            away: Mutex::new(None),
            noise: Mutex::new(None),
            stop: Mutex::new(Arc::new(AtomicBool::new(false))),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        })
    }

    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }

    /// The app gives the microphone and how to load Whisper (the core has neither).
    pub fn set_parts(&self, mic: Arc<dyn Mic>, loader: TranscriberLoader) {
        *self.mic.lock() = Some(mic);
        *self.loader.lock() = Some(Arc::new(loader));
    }

    pub fn set_away(&self, f: Away) {
        *self.away.lock() = Some(f);
    }
    /// The room's own noise when he last listened. Only once.
    pub fn take_noise(&self) -> Option<f32> {
        self.noise.lock().take()
    }
    /// Understood on another PC if there is one for it now, else here.
    fn understand(&self, audio: &[f32]) -> anyhow::Result<(String, String)> {
        let away = self.away.lock().clone();
        if let Some(r) = away.and_then(|f| f(audio)) { return Ok(r) }
        let _one = self.model_lock.lock();
        let t = self.awake()?;
        let said = t.transcribe(audio);
        *self.used.lock() = Instant::now();
        said
    }

    /// The speech model, loaded again if it slept.
    fn awake(&self) -> anyhow::Result<Arc<dyn Transcriber>> {
        let mut held = self.transcriber.lock();
        *self.used.lock() = Instant::now();
        if let Some(t) = held.as_ref() { return Ok(t.clone()) }
        let load = self.loader.lock().clone().filter(|_| self.status() == "ready").ok_or_else(|| anyhow::anyhow!("no speech model"))?;
        let t = load(&self.model_dir, &self.cfg)?;
        println!("[listen] awake again in {:.1}s", self.used.lock().elapsed().as_secs_f32());
        *held = Some(t.clone());
        Ok(t)
    }
    /// Nobody has spoken for so long: the speech model (half a GB) leaves the memory. It is back in a second or two, while
    /// the owner is still talking (`rouse`).
    pub fn doze(&self, after: Duration) -> bool {
        if self.status() != "ready" || self.state() != "idle" || self.used.lock().elapsed() < after { return false }
        let Some(_one) = self.model_lock.try_lock() else { return false };
        let slept = self.transcriber.lock().take().is_some();
        if slept { println!("[listen] asleep: nobody spoke") }
        slept
    }
    /// The owner begins to speak: it will be needed in a moment.
    pub fn rouse(self: &Arc<Self>) {
        *self.used.lock() = Instant::now();
        // (busy: it is being loaded or in use)
        let asleep = self.transcriber.try_lock().is_some_and(|t| t.is_none());
        if !asleep || self.status() != "ready" { return }
        let me = self.clone();
        std::thread::Builder::new().name("whisper-load".into()).spawn(move || if let Err(e) = me.awake() { println!("[listen] {e}") }).ok();
    }

    pub fn status(&self) -> &'static str {
        self.live.lock().status
    }

    pub fn state(&self) -> &'static str {
        self.live.lock().state
    }

    pub fn last_audio(&self) -> Option<Arc<Vec<f32>>> {
        self.live.lock().last_audio.clone()
    }

    /// Loads Whisper in the background (status: loading -> ready / not_installed / error).
    pub fn load_async(self: &Arc<Self>) {
        let Some(loader) = self.loader.lock().clone() else { return };
        {
            let mut l = self.live.lock();
            if l.status != "idle" {
                return;
            }
            l.status = "loading";
        }
        let me = self.clone();
        std::thread::Builder::new().name("whisper-load".into()).spawn(move || {
            let t0 = Instant::now();
            match loader(&me.model_dir, &me.cfg) {
                Ok(t) => {
                    *me.transcriber.lock() = Some(t);
                    me.live.lock().status = "ready";
                    println!("[listen] speech model ready in {:.1}s", t0.elapsed().as_secs_f32());
                }
                Err(e) => {
                    let msg = e.to_string();
                    let mut l = me.live.lock();
                    l.status = if msg.starts_with("not installed") { "not_installed" } else { "error" };
                    println!("[listen] {msg}");
                    l.error = Some(msg);
                }
            }
        }).ok();
    }

    pub fn start(self: &Arc<Self>) -> Value {
        let seq = {
            let mut l = self.live.lock();
            if l.status != "ready" {
                return json!({"ok": false, "error": l.status});
            }
            if l.state != "idle" {
                return json!({"ok": false, "error": "busy"});
            }
            l.seq += 1;
            l.state = "listening";
            l.result = None;
            l.level = 0.0;
            l.seq
        };
        self.rouse();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        *self.stop.lock() = stop.clone();
        *self.cancel.lock() = cancel.clone();
        let me = self.clone();
        std::thread::Builder::new().name("listen".into()).spawn(move || me.session(seq, stop, cancel)).ok();
        json!({"ok": true, "seq": seq})
    }

    /// Stop recording now and transcribe what was said.
    pub fn stop(&self) {
        self.stop.lock().store(true, Ordering::SeqCst);
    }

    pub fn cancel(&self) {
        self.cancel.lock().store(true, Ordering::SeqCst);
        self.stop.lock().store(true, Ordering::SeqCst);
    }

    /// Transcribes a clip outside a session (used for "Ultron, <command>" in one breath).
    pub fn transcribe(&self, audio: &[f32]) -> (String, Option<String>) {
        if self.status() != "ready" {
            return (String::new(), None);
        }
        match self.understand(audio) {
            Ok((text, lang)) => (clean_transcript(&text), Some(lang)),
            Err(e) => {
                println!("[listen] {e}");
                (String::new(), None)
            }
        }
    }

    pub fn poll(&self) -> Value {
        let l = self.live.lock();
        json!({"state": l.state, "level": (l.level as f64 * 1000.0).round() / 1000.0, "seq": l.seq, "result": l.result})
    }

    pub fn snapshot(&self) -> Value {
        let l = self.live.lock();
        json!({"status": l.status, "error": l.error, "state": l.state, "model": self.cfg.model})
    }

    fn finish(&self, seq: u64, result: Value) {
        let mut l = self.live.lock();
        let mut r = json!({"seq": seq});
        if let (Some(o), Value::Object(extra)) = (r.as_object_mut(), result) {
            o.extend(extra);
        }
        l.result = Some(r);
        l.level = 0.0;
        l.state = "idle";
    }

    fn session(&self, seq: u64, stop: Arc<AtomicBool>, cancel: Arc<AtomicBool>) {
        let c = &self.cfg;
        let mut ep = Endpointer::new(c.silence_seconds, c.wait_seconds, c.max_seconds);
        let mut frames: Vec<f32> = Vec::new();
        let mic = self.mic.lock().clone();
        let opened = match mic {
            Some(m) => m.open(stop.clone()),
            None => Err(anyhow::anyhow!("no microphone")),
        };
        let mut reason = None;
        match opened {
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                return self.finish(seq, json!({"text": "", "lang": null, "reason": "mic_error", "error": e.to_string()}));
            }
            Ok(stream) => {
                for frame in stream {
                    frames.extend_from_slice(&frame);
                    let r = ep.feed(&frame);
                    self.live.lock().level = ep.level;
                    if r.is_some() {
                        reason = r;
                        break;
                    }
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        }
        let asked = stop.swap(true, Ordering::SeqCst);
        if cancel.load(Ordering::SeqCst) {
            return self.finish(seq, json!({"text": "", "lang": null, "reason": "cancelled"}));
        }
        // not one frame, or not even the hiss every microphone has: it is off, not the room quiet
        if frames.len() >= SR * 2 && frames.iter().all(|x| x.abs() < 0.00003) || frames.is_empty() && !asked {
            return self.finish(seq, json!({"text": "", "lang": null, "reason": "no_sound"}));
        }
        *self.noise.lock() = room_noise(&frames);
        if reason == Some(End::NoSpeech) || !ep.started {
            return self.finish(seq, json!({"text": "", "lang": null, "reason": "no_speech"}));
        }
        let audio = Arc::new(only_speech(&frames));
        {
            let mut l = self.live.lock();
            l.state = "transcribing";
            l.level = 0.0;
            l.last_audio = Some(audio.clone());
        }
        let t0 = Instant::now();
        let res = self.understand(&audio);
        match res {
            Ok((text, lang)) => {
                let text = clean_transcript(&text);
                let took = t0.elapsed().as_secs_f64();
                println!("[listen] {:.1}s of audio -> {took:.1}s: {text:?} ({lang})", audio.len() as f64 / SR as f64);
                let reason = if text.is_empty() { "no_speech" } else { "ok" };
                self.finish(seq, json!({"text": text, "lang": lang, "reason": reason, "seconds": (took * 100.0).round() / 100.0}));
            }
            Err(e) => self.finish(seq, json!({"text": "", "lang": null, "reason": "error", "error": e.to_string()})),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ears_sleep_and_wake_up() {
        struct Quiet;
        impl Mic for Quiet {
            fn open(&self, _: Arc<AtomicBool>) -> anyhow::Result<Frames> { Ok(Box::new(std::iter::empty())) }
        }
        struct Hears;
        impl Transcriber for Hears {
            fn transcribe(&self, _: &[f32]) -> anyhow::Result<(String, String)> { Ok(("open Steam".into(), "en".into())) }
        }
        static LOADED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let l = Listener::new(Path::new("nowhere"), &json!({}));
        assert!(!l.doze(Duration::ZERO)); // nothing is there yet
        l.set_parts(Arc::new(Quiet), Box::new(|_, _| { LOADED.fetch_add(1, Ordering::SeqCst); Ok(Arc::new(Hears) as Arc<dyn Transcriber>) }));
        l.load_async();
        let wait = |f: &dyn Fn() -> bool| (0..400).any(|_| f() || { std::thread::sleep(Duration::from_millis(5)); false });
        assert!(wait(&|| l.status() == "ready"));
        assert!(!l.doze(Duration::from_secs(60)) && l.doze(Duration::ZERO) && !l.doze(Duration::ZERO));
        // asleep he still says he is ready, and he understands: he wakes up for it
        assert!(l.status() == "ready" && l.transcriber.lock().is_none());
        assert_eq!((l.transcribe(&[0.0; 160]).0.as_str(), LOADED.load(Ordering::SeqCst)), ("open Steam", 2));
        // his name is heard: he is awake before the sentence ends, and only once
        assert!(l.doze(Duration::ZERO));
        l.rouse();
        assert!(wait(&|| l.transcriber.lock().is_some()));
        l.rouse();
        l.transcribe(&[0.0; 160]);
        assert_eq!(LOADED.load(Ordering::SeqCst), 3);
    }
    #[test]
    fn the_room_between_the_words() {
        let hum = |n: usize, a: f32| (0..n).map(|i| if i % 2 == 0 { a } else { -a }).collect::<Vec<f32>>();
        // two seconds of a room, one of a voice
        let mut a = hum(SR * 2, 0.01);
        a.extend(hum(SR, 0.3));
        let n = room_noise(&a).unwrap();
        assert!((n - room_noise(&hum(SR * 2, 0.01)).unwrap()).abs() < 0.0001 && n > 0.0, "{n}");
        assert_eq!(room_noise(&hum(SR / 2, 0.01)), None);
    }
}
