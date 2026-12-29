//! Ultron's ears, put together for the app: Whisper (models\whisper), the "Ultron" keyword spotter
//! (models\wake) and voice ID (models\voiceid), handed to `ultron_core::listen` and `ultron_core::guard`.
use crate::kws::{self, KeywordModel, KwsStream};
use crate::mic::{Microphone, Resampler};
use crate::speaker_id::{SpeakerModel, MODEL};
use crate::whisper::{self, Whisper};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;
use ultron_core::guard::{self, Parts, Speaker, Spotter, SpotterFactory};
use ultron_core::listen::{clean_transcript, Mic, Settings, Transcriber, TranscriberLoader, SR};
use ultron_core::voice::Tts;

struct Ears {
    whisper: Whisper,
    languages: Vec<String>,
}

impl Transcriber for Ears {
    fn transcribe(&self, audio: &[f32]) -> anyhow::Result<(String, String)> {
        self.whisper.transcribe_after(audio, None, &self.languages, &expected)
    }
}

/// What people say to Ultron: his name, and those of the programs he opens.
pub fn expected(lang: &str) -> &'static str {
    match lang {
        "fr" => " Ultron, lance Discord et Steam. Mets ma playlist sur Spotify. Ultron, qui es-tu ? Ferme Blender.",
        _ => " Ultron, launch Discord and Steam. Play my playlist on Spotify. Ultron, who are you? Close Blender.",
    }
}

/// Handed to `Listener::set_parts`: loads Whisper (listen.model in settings.yaml) from models\whisper.
pub fn whisper_loader() -> TranscriberLoader {
    Box::new(|dir: &Path, cfg: &Settings| {
        let whisper = Whisper::load(dir, Some(&cfg.model), cfg.threads)?;
        if whisper.name != cfg.model {
            println!("[listen] Whisper {} not in {}: using {}", cfg.model, dir.display(), whisper.name);
        }
        Ok(Arc::new(Ears { whisper, languages: cfg.languages.clone() }) as Arc<dyn Transcriber>)
    })
}

impl Speaker for SpeakerModel {
    fn embed(&self, audio: &[f32]) -> anyhow::Result<Vec<f32>> {
        SpeakerModel::embed(self, audio)
    }
}

struct KwsSpotter {
    model: Arc<KeywordModel>,
    stream: KwsStream,
}

impl Spotter for KwsSpotter {
    fn feed(&mut self, frame: &[f32]) -> bool {
        self.stream.accept(frame).unwrap_or_else(|e| {
            eprintln!("[wake] {e}");
            false
        })
    }
    fn reset(&mut self) {
        self.stream = self.model.stream();
    }
}

/// Keyword spotters for a threshold; the model is loaded once per threshold.
pub fn spotter_factory(wake_dir: PathBuf, threads: usize) -> SpotterFactory {
    let cache: Mutex<HashMap<u32, Arc<KeywordModel>>> = Mutex::default();
    Arc::new(move |th: f32| {
        let model = {
            let mut c = cache.lock();
            match c.get(&th.to_bits()) {
                Some(m) => m.clone(),
                None => {
                    let m = Arc::new(KeywordModel::load(&wake_dir, th, threads)?);
                    c.insert(th.to_bits(), m.clone());
                    m
                }
            }
        };
        let stream = model.stream();
        Ok(Box::new(KwsSpotter { model, stream }) as Box<dyn Spotter>)
    })
}

/// Handed to `Gatekeeper::set_parts`: the microphone, CAM++ and the keyword spotter.
pub fn guard_parts(root: &Path, mic: Arc<dyn Mic>, threads: usize) -> Parts {
    let speaker = root.join("models").join("voiceid").join(MODEL);
    let wake = root.join("models").join("wake");
    let installed = speaker.exists() && kws::model_dir(&wake).is_some();
    Parts {
        mic,
        speaker: Box::new(move || Ok(Arc::new(SpeakerModel::load(&speaker, threads)?) as Arc<dyn Speaker>)),
        spotter: spotter_factory(wake, threads),
        installed,
    }
}

fn resample(audio: &[f32], from: u32) -> Vec<f32> {
    let mut r = Resampler::new(from);
    let mut out = r.process(audio);
    out.extend(r.process(&vec![0.0; from as usize / 10])); // flush the filter
    out
}

/// `Ultron.exe --check-ears [seconds]`: loads the three models and times them on a sentence said by Ultron's own
/// voice ("Ultron, what time is it?"), then records you for a few seconds and writes what it understood.
pub fn check(root: &Path, cfg: &Settings, device: Option<String>, voices: &std::collections::BTreeMap<String, PathBuf>,
             seconds: f32, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let models = root.join("models");
    let mics = crate::mic::names();
    say(&format!("microphones: {}", if mics.is_empty() { "none found".into() } else { mics.join(" | ") }));
    let t = Instant::now();
    let w = Whisper::load(&models.join("whisper"), Some(&cfg.model), cfg.threads)?;
    say(&format!("Whisper {}: loaded in {:.1}s ({} threads)", w.name, t.elapsed().as_secs_f32(), cfg.threads));
    let ears = Ears { whisper: w, languages: cfg.languages.clone() };
    let t = Instant::now();
    let speaker = SpeakerModel::load(&models.join("voiceid").join(MODEL), 1);
    match &speaker {
        Ok(_) => say(&format!("voice ID: loaded in {:.1}s", t.elapsed().as_secs_f32())),
        Err(e) => say(&format!("voice ID: {e}")),
    }
    let spot = spotter_factory(models.join("wake"), 1);
    let t = Instant::now();
    let mut kws = spot(guard::KWS_DEFAULT_THRESHOLD);
    match &kws {
        Ok(_) => say(&format!("\"Ultron\" keyword spotter: loaded in {:.1}s", t.elapsed().as_secs_f32())),
        Err(e) => say(&format!("\"Ultron\" keyword spotter: {e}")),
    }
    let mut try_clip = |name: &str, audio: &[f32], say: &mut dyn FnMut(&str)| -> anyhow::Result<()> {
        let secs = audio.len() as f32 / SR as f32;
        let t = Instant::now();
        let (text, lang) = ears.transcribe(audio)?;
        say(&format!("{name}: {secs:.1}s of audio -> {:.1}s: {:?} ({lang})", t.elapsed().as_secs_f32(), clean_transcript(&text)));
        if let Ok(k) = kws.as_mut() {
            say(&format!("{name}: \"Ultron\" heard by the keyword spotter: {}", guard::detect(k.as_mut(), audio)));
        }
        if let Ok(s) = &speaker {
            let t = Instant::now();
            s.embed(audio)?;
            say(&format!("{name}: voiceprint in {:.2}s", t.elapsed().as_secs_f32()));
        }
        Ok(())
    };
    // 1. Ultron's own voice, if installed: a known sentence, no microphone needed
    let mut piper = crate::piper::Piper::new(voices);
    if piper.languages().contains(&"en".to_string()) {
        piper.load("en")?;
        let mut audio = Vec::new();
        let mut rate = 22050;
        piper.synth("Ultron, what time is it?", "en", 1.0, &mut |a, sr| {
            audio.extend(a);
            rate = sr;
            true
        })?;
        let mut clip = vec![0.0f32; SR / 4];
        clip.extend(resample(&audio, rate));
        clip.extend(vec![0.0f32; SR / 2]);
        try_clip("Ultron's voice", &clip, say)?;
    } else {
        say("no English voice in models/voices: skipping the spoken test sentence");
    }
    // 2. you, through the microphone
    if seconds > 0.0 {
        say(&format!("recording {seconds:.0}s: say \"Ultron, what time is it?\""));
        let stop = Arc::new(AtomicBool::new(false));
        let mic = Microphone { device };
        let frames = mic.open(stop.clone())?;
        let want = (seconds * SR as f32) as usize;
        let mut audio = Vec::with_capacity(want);
        for f in frames {
            audio.extend(f);
            if audio.len() >= want {
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let peak = audio.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        say(&format!("microphone: {:.1}s recorded, loudest {peak:.2}{}", audio.len() as f32 / SR as f32,
                     if peak < 0.02 { " (very quiet: is the right microphone chosen, and allowed in the privacy settings?)" } else { "" }));
        let wav = root.join("data").join("ears-mic.wav");
        crate::write_wav(&wav, &audio, SR as u32)?;
        say(&format!("microphone: saved {}", wav.display()));
        try_clip("you", &audio, say)?;
    }
    Ok(())
}

/// Is Whisper there (for the dashboard's "not installed" hint)?
pub fn whisper_installed(root: &Path) -> bool {
    whisper::installed(&root.join("models").join("whisper")).is_some()
}
