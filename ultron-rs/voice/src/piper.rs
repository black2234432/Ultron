//! Piper voice models (`models\voices\*.onnx` + `.onnx.json`), run with ONNX Runtime the way piper-tts does:
//! phonemes -> ids (^ _ p1 _ p2 _ ... $), the model gives the sound of one sentence, normalised to its peak.
use crate::espeak;
use anyhow::{anyhow, bail, Context as _};
use ort::session::Session;
use ort::value::Tensor;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use ultron_core::voice::Tts;

/// What voice.py asks Piper for (SynthesisConfig): a little variation in tone and rhythm.
pub const NOISE_SCALE: f32 = 0.6;
pub const NOISE_W: f32 = 0.8;

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

fn env() -> anyhow::Result<&'static ort::environment::Environment> {
    ENV.get_or_init(|| ort::init().with_name("ultron-voice").build().map_err(|e| e.to_string()))
        .as_ref().map_err(|e| anyhow!("ONNX Runtime didn't start: {e}"))
}

pub struct PiperVoice {
    session: Session,
    ids: HashMap<String, Vec<i64>>,
    pub espeak_voice: String,
    pub sample_rate: u32,
    speaker: Option<i64>,
}

impl PiperVoice {
    /// Loads `voice.onnx` with its `voice.onnx.json`. espeak-ng must be started (espeak::start).
    pub fn load(onnx: &Path, threads: usize) -> anyhow::Result<Self> {
        let name = onnx.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let json_path = PathBuf::from(format!("{}.json", onnx.display()));
        let cfg: Value = serde_json::from_str(
            &std::fs::read_to_string(&json_path).with_context(|| format!("{} is missing", json_path.display()))?,
        ).with_context(|| format!("{} is not valid", json_path.display()))?;
        if cfg["phoneme_type"].as_str().is_some_and(|t| t != "espeak") {
            bail!("{name}: only espeak voices are supported");
        }
        let espeak_voice = cfg["espeak"]["voice"].as_str().context("no espeak voice in the .json")?.to_string();
        let sample_rate = cfg["audio"]["sample_rate"].as_u64().unwrap_or(22050) as u32;
        let ids: HashMap<String, Vec<i64>> = cfg["phoneme_id_map"].as_object().context("no phoneme_id_map in the .json")?
            .iter().map(|(k, v)| (k.clone(), v.as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()))
            .collect();
        for needed in ["^", "_", "$"] {
            if !ids.contains_key(needed) {
                bail!("{name}: phoneme_id_map has no {needed:?}");
            }
        }
        let speaker = (cfg["num_speakers"].as_u64().unwrap_or(1) > 1).then_some(0);
        let session = Session::builder(env()?).map_err(|e| anyhow!("{e}"))?
            .with_intra_threads(threads.max(1)).map_err(|e| anyhow!("{e}"))?
            .commit_from_file(onnx).map_err(|e| anyhow!("couldn't read {name}: {e}"))?;
        Ok(Self { session, ids, espeak_voice, sample_rate, speaker })
    }

    /// Phonemes to model ids: ^ _ then each phoneme followed by _, then $ (unknown phonemes are skipped).
    pub fn ids(&self, phonemes: &[String]) -> Vec<i64> {
        let mut out = Vec::with_capacity(phonemes.len() * 2 + 3);
        out.extend(&self.ids["^"]);
        out.extend(&self.ids["_"]);
        for p in phonemes {
            if let Some(id) = self.ids.get(p) {
                out.extend(id);
                out.extend(&self.ids["_"]);
            }
        }
        out.extend(&self.ids["$"]);
        out
    }

    /// The model's raw sound for these ids (-1..1, not normalised).
    pub fn audio(&mut self, ids: &[i64], length_scale: f32, noise: f32, noise_w: f32) -> anyhow::Result<Vec<f32>> {
        let n = ids.len();
        let input = Tensor::from_array(([1usize, n], ids.to_vec()))?;
        let lengths = Tensor::from_array(([1usize], vec![n as i64]))?;
        let scales = Tensor::from_array(([3usize], vec![noise, length_scale, noise_w]))?;
        let outputs = match self.speaker {
            Some(sid) => {
                let sid = Tensor::from_array(([1usize], vec![sid]))?;
                self.session.run(ort::inputs!["input" => input, "input_lengths" => lengths, "scales" => scales, "sid" => sid])?
            }
            None => self.session.run(ort::inputs!["input" => input, "input_lengths" => lengths, "scales" => scales])?,
        };
        let (_, data) = outputs[0].try_extract_tensor::<f32>()?;
        Ok(data.to_vec())
    }

    /// One chunk of sound per sentence, normalised to its peak as piper-tts does (normalize_audio).
    pub fn synth(&mut self, text: &str, length_scale: f32, noise: f32, noise_w: f32,
                 out: &mut dyn FnMut(Vec<f32>, u32) -> bool) -> anyhow::Result<()> {
        for phonemes in espeak::phonemize(&self.espeak_voice, text)? {
            if phonemes.is_empty() {
                continue;
            }
            let ids = self.ids(&phonemes);
            let mut audio = self.audio(&ids, length_scale, noise, noise_w)?;
            let peak = audio.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            if peak < 1e-8 {
                audio.iter_mut().for_each(|v| *v = 0.0);
            } else {
                audio.iter_mut().for_each(|v| *v = (*v / peak).clamp(-1.0, 1.0));
            }
            if !out(audio, self.sample_rate) {
                break;
            }
        }
        Ok(())
    }
}

/// Ultron's two voices (English, French), loaded on first use; espeak-ng's data is unpacked next to them.
pub struct Piper {
    models: BTreeMap<String, PathBuf>,
    loaded: HashMap<String, PiperVoice>,
    threads: usize,
}

impl Piper {
    pub fn new(models: &BTreeMap<String, PathBuf>) -> Self {
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let models = models.iter().filter(|(_, p)| p.exists()).map(|(k, p)| (k.clone(), p.clone())).collect();
        Self { models, loaded: HashMap::new(), threads: (cpus / 2).max(1) }
    }

    fn voice(&mut self, lang: &str) -> anyhow::Result<&mut PiperVoice> {
        let lang = if self.models.contains_key(lang) { lang.to_string() } else {
            self.models.keys().next().cloned().context("no voice installed")?
        };
        if !self.loaded.contains_key(&lang) {
            let path = &self.models[&lang];
            espeak::start(path.parent().unwrap_or(Path::new(".")))?;
            self.loaded.insert(lang.clone(), PiperVoice::load(path, self.threads)?);
        }
        Ok(self.loaded.get_mut(&lang).unwrap())
    }
}

impl Tts for Piper {
    fn languages(&self) -> Vec<String> {
        self.models.keys().cloned().collect()
    }
    fn load(&mut self, lang: &str) -> anyhow::Result<()> {
        self.voice(lang).map(|_| ())
    }
    fn synth(&mut self, text: &str, lang: &str, length_scale: f32, out: &mut dyn FnMut(Vec<f32>, u32) -> bool) -> anyhow::Result<()> {
        self.voice(lang)?.synth(text, length_scale, NOISE_SCALE, NOISE_W, out)
    }
}
