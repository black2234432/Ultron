//! Whisper speech-to-text, offline (models\whisper: sherpa-onnx's export, `<size>-encoder.int8.onnx`,
//! `<size>-decoder.int8.onnx`, `<size>-tokens.txt`), run the way sherpa-onnx runs it: Whisper's log-mel
//! spectrogram, the encoder once, then the decoder word piece by word piece (greedy), French or English only.
use anyhow::{anyhow, Context as _};
use ort::session::Session;
use ort::value::{DynValue, Tensor};
use parking_lot::Mutex;
use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const N_FFT: usize = 400;
const HOP: usize = 160;
const MAX_FRAMES: usize = 3000;

/// Whisper's input: 10 ms frames of `bins` mel bands, as kaldi-native-fbank's whisper features (log10 not yet taken).
fn mel_power(audio: &[f32], bins: usize) -> Vec<Vec<f32>> {
    let window: Vec<f32> =
        (0..N_FFT).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N_FFT as f64).cos()) as f32).collect();
    // librosa's mel filters (Slaney scale and normalisation), 0 Hz to 8 kHz, over the 201 FFT bins
    let slaney = |f: f32| if f <= 1000.0 { f * 3.0 / 200.0 } else { 15.0 + 14.545_078_f32 * (f / 1000.0).ln() };
    let inverse = |m: f32| if m <= 15.0 { 200.0 / 3.0 * m } else { 1000.0 * ((m - 15.0) * 0.068_751_78_f32).exp() };
    let (lo, hi) = (slaney(0.0), slaney(8000.0));
    let delta = (hi - lo) / (bins + 1) as f32;
    let width = 16000.0 / N_FFT as f32;
    let banks: Vec<Vec<f32>> = (0..bins)
        .map(|b| {
            let (l, c, r) = (inverse(lo + b as f32 * delta), inverse(lo + (b + 1) as f32 * delta), inverse(lo + (b + 2) as f32 * delta));
            (0..=N_FFT / 2)
                .map(|i| {
                    let hz = width * i as f32;
                    if hz > l && hz < r {
                        let w = if hz <= c { (hz - l) / (c - l) } else { (r - hz) / (r - c) };
                        w * 2.0 / (r - l)
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect();
    let fft = FftPlanner::new().plan_fft_forward(N_FFT);
    let n = audio.len() as i64;
    let frames = (audio.len() + HOP / 2) / HOP;
    let mut spec = vec![Complex32::new(0.0, 0.0); N_FFT];
    (0..frames)
        .map(|f| {
            let start = (HOP * f + HOP / 2) as i64 - (N_FFT / 2) as i64;
            for (j, s) in spec.iter_mut().enumerate() {
                let mut k = start + j as i64;
                while k < 0 || k >= n {
                    k = if k < 0 { -k - 1 } else { 2 * n - 1 - k };
                }
                *s = Complex32::new(audio[k as usize] * window[j], 0.0);
            }
            fft.process(&mut spec);
            let power: Vec<f32> = spec[..=N_FFT / 2].iter().map(|c| c.norm_sqr()).collect();
            banks.iter().map(|w| w.iter().zip(&power).map(|(a, b)| a * b).sum()).collect()
        })
        .collect()
}

/// log10, at most 8 below the loudest, scaled as Whisper expects (sherpa-onnx's NormalizeWhisperFeatures).
fn normalise(frames: &mut [Vec<f32>]) {
    let mut max = f32::NEG_INFINITY;
    for v in frames.iter_mut().flatten() {
        *v = v.max(1e-10).log10();
        max = max.max(*v);
    }
    for v in frames.iter_mut().flatten() {
        *v = (v.max(max - 8.0) + 4.0) / 4.0;
    }
}

/// Whisper's spectrogram of a clip, ready for the encoder (public for the tests).
pub fn features(audio: &[f32], bins: usize) -> Vec<Vec<f32>> {
    let mut f = mel_power(audio, bins);
    f.truncate(MAX_FRAMES - 50);
    normalise(&mut f);
    f
}

fn find(dir: &Path, suffix: &str) -> Option<PathBuf> {
    let mut hits: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix))).collect();
    hits.sort();
    hits.into_iter().next()
}

pub struct Whisper {
    encoder: Mutex<Session>,
    decoder: Mutex<Session>,
    lookup: HashMap<Vec<u8>, i64>,
    tokens: Vec<Vec<u8>>,
    n_mels: usize,
    layers: usize,
    ctx: usize,
    state: usize,
    sot_sequence: Vec<i64>,
    eot: i64,
    no_timestamps: i64,
    languages: HashMap<String, i64>,
    pub name: String,
}

/// Is a Whisper model in this folder? (its size, e.g. "small")
pub fn installed(dir: &Path) -> Option<String> {
    let enc = find(dir, "-encoder.int8.onnx").or_else(|| find(dir, "-encoder.onnx"))?;
    let size = enc.file_name()?.to_string_lossy().split("-encoder").next()?.to_string();
    dir.join(format!("{size}-tokens.txt")).exists().then_some(size)
}

/// The size to load: the one asked for (listen.model) if its files are there, else any installed one.
pub fn pick_size(dir: &Path, want: Option<&str>) -> Option<String> {
    let has = |s: &str| dir.join(format!("{s}-tokens.txt")).exists()
        && ["int8.onnx", "onnx"].iter().any(|e| dir.join(format!("{s}-encoder.{e}")).exists());
    want.filter(|w| has(w)).map(str::to_string).or_else(|| installed(dir))
}

impl Whisper {
    /// `size`: "tiny", "base", "small", … (the files <size>-encoder/-decoder(.int8).onnx and <size>-tokens.txt).
    pub fn load(dir: &Path, size: Option<&str>, threads: usize) -> anyhow::Result<Self> {
        let size = pick_size(dir, size).ok_or_else(|| anyhow!("not installed: no Whisper model in {}", dir.display()))?;
        let pick = |part: &str| {
            let q = dir.join(format!("{size}-{part}.int8.onnx"));
            if q.exists() { q } else { dir.join(format!("{size}-{part}.onnx")) }
        };
        let encoder = crate::onnx::session(&pick("encoder"), threads)?;
        let decoder = crate::onnx::session(&pick("decoder"), threads)?;
        let meta = encoder.metadata()?;
        let get = |k: &str| meta.custom(k).ok_or_else(|| anyhow!("the Whisper model has no {k}"));
        let int = |k: &str| -> anyhow::Result<i64> { Ok(get(k)?.trim().parse()?) };
        let list = |k: &str| -> anyhow::Result<Vec<String>> {
            Ok(get(k)?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        };
        let codes = list("all_language_codes")?;
        let ids = list("all_language_tokens")?;
        let languages = codes.into_iter().zip(ids).map(|(c, i)| Ok((c, i.parse()?))).collect::<anyhow::Result<_>>()?;
        let text = std::fs::read_to_string(dir.join(format!("{size}-tokens.txt")))?;
        let mut tokens = Vec::new();
        for line in text.lines() {
            let (b64, id) = line.rsplit_once(' ').unwrap_or(("", line));
            let id: usize = id.trim().parse().context("tokens.txt")?;
            if tokens.len() <= id {
                tokens.resize(id + 1, Vec::new());
            }
            tokens[id] = base64(b64);
        }
        let (n_mels, layers, ctx, state) = (int("n_mels")? as usize, int("n_text_layer")? as usize, int("n_text_ctx")? as usize, int("n_text_state")? as usize);
        let sot_sequence = list("sot_sequence")?.iter().map(|v| v.parse()).collect::<Result<_, _>>()?;
        let (eot, no_timestamps) = (int("eot")?, int("no_timestamps")?);
        drop(meta);
        let lookup = tokens.iter().enumerate().take(eot as usize).filter(|(_, t)| !t.is_empty()).map(|(i, t)| (t.clone(), i as i64)).collect();
        let s = Self {
            lookup,
            n_mels,
            layers,
            ctx,
            state,
            sot_sequence,
            eot,
            no_timestamps,
            languages,
            tokens,
            encoder: Mutex::new(encoder),
            decoder: Mutex::new(decoder),
            name: size,
        };
        Ok(s)
    }

    fn decode_step(&self, tokens: Vec<i64>, kv: (DynValue, DynValue), cross: &(DynValue, DynValue), offset: i64)
                   -> anyhow::Result<(Vec<f32>, (DynValue, DynValue))> {
        let n = tokens.len();
        let mut decoder = self.decoder.lock();
        let mut out = decoder.run(ort::inputs![
            "tokens" => Tensor::from_array(([1usize, n], tokens))?,
            "in_n_layer_self_k_cache" => kv.0,
            "in_n_layer_self_v_cache" => kv.1,
            "n_layer_cross_k" => &cross.0,
            "n_layer_cross_v" => &cross.1,
            "offset" => Tensor::from_array(([1usize], vec![offset]))?])?;
        let (shape, logits) = out["logits"].try_extract_tensor::<f32>()?;
        let vocab = shape[2] as usize;
        let last = logits[logits.len() - vocab..].to_vec();
        let k = out.remove("out_n_layer_self_k_cache").ok_or_else(|| anyhow!("decoder output missing"))?;
        let v = out.remove("out_n_layer_self_v_cache").ok_or_else(|| anyhow!("decoder output missing"))?;
        Ok((last, (k, v)))
    }

    fn empty_cache(&self) -> anyhow::Result<(DynValue, DynValue)> {
        let shape = [self.layers, 1, self.ctx, self.state];
        let n = shape.iter().product();
        Ok((Tensor::from_array((shape, vec![0f32; n]))?.into_dyn(), Tensor::from_array((shape, vec![0f32; n]))?.into_dyn()))
    }

    /// The text of a clip (16 kHz, samples in [-1, 1]) and its language, picked among `languages`
    /// (e.g. ["fr", "en"]) unless `language` is given.
    pub fn transcribe(&self, audio: &[f32], language: Option<&str>, languages: &[String]) -> anyhow::Result<(String, String)> {
        self.transcribe_after(audio, language, languages, &|_| "")
    }

    /// The word pieces of a text (the longest that fit, one after the other).
    fn pieces(&self, text: &str) -> Vec<i64> {
        let (mut b, mut out) = (text.as_bytes(), Vec::new());
        while !b.is_empty() {
            let known = (1..=b.len().min(24)).rev().find_map(|n| self.lookup.get(&b[..n]).map(|id| (n, *id)));
            if let Some((_, id)) = known {
                out.push(id);
            }
            b = &b[known.map_or(1, |k| k.0)..];
        }
        out
    }

    /// The same, told what was "said before" (for each language): Whisper then expects these names, and writes "Ultron"
    /// where it would hear "I'll turn" or "autre on".
    pub fn transcribe_after(&self, audio: &[f32], language: Option<&str>, languages: &[String], before: &dyn Fn(&str) -> &'static str)
                            -> anyhow::Result<(String, String)> {
        let feats = features(audio, self.n_mels);
        let frames = feats.len();
        let total = (frames + 1000).min(MAX_FRAMES);
        // [1, n_mels, total]: the spectrogram, then silence (zeros) so Whisper sees the end
        let mut mel = vec![0f32; self.n_mels * total];
        for (t, f) in feats.iter().enumerate() {
            for (b, v) in f.iter().enumerate() {
                mel[b * total + t] = *v;
            }
        }
        let cross = {
            let mut encoder = self.encoder.lock();
            let mut out = encoder.run(ort::inputs!["mel" => Tensor::from_array(([1usize, self.n_mels, total], mel))?])?;
            let k = out.remove("n_layer_cross_k").ok_or_else(|| anyhow!("encoder output missing"))?;
            let v = out.remove("n_layer_cross_v").ok_or_else(|| anyhow!("encoder output missing"))?;
            (k, v)
        };
        let mut initial = self.sot_sequence.clone();
        let lang = match language {
            Some(l) => l.to_string(),
            None => {
                let (logits, _) = self.decode_step(vec![initial[0]], self.empty_cache()?, &cross, 0)?;
                let mut best: Option<(&String, f32)> = None;
                for l in languages {
                    if let Some(&id) = self.languages.get(l) {
                        let v = logits[id as usize];
                        if best.is_none_or(|(_, b)| v > b) {
                            best = Some((l, v));
                        }
                    }
                }
                best.map(|(l, _)| l.clone()).unwrap_or_else(|| "en".into())
            }
        };
        if initial.len() > 1 {
            initial[1] = *self.languages.get(&lang).ok_or_else(|| anyhow!("Whisper doesn't know {lang:?}"))?;
        }
        initial.push(self.no_timestamps);
        let said = self.pieces(before(&lang));
        if !said.is_empty() {
            // <|startofprev|> is two before <|notimestamps|> in every Whisper
            initial = [vec![self.no_timestamps - 2], said, initial].concat();
        }
        let (mut logits, mut kv) = self.decode_step(initial.clone(), self.empty_cache()?, &cross, 0)?;
        let mut offset = initial.len() as i64;
        let limit = ((frames as f64 / 100.0 * 6.0) as usize).min(self.ctx / 2);
        let mut out: Vec<i64> = Vec::new();
        let mut next = argmax(&logits);
        for _ in 0..limit {
            if next == self.eot {
                break;
            }
            out.push(next);
            let (l, k) = self.decode_step(vec![next], kv, &cross, offset)?;
            logits = l;
            kv = k;
            offset += 1;
            if offset >= self.ctx as i64 - 1 {
                break;
            }
            next = argmax(&logits);
        }
        let bytes: Vec<u8> = out.iter().filter_map(|&t| self.tokens.get(t as usize)).flatten().copied().collect();
        Ok((String::from_utf8_lossy(&bytes).trim().to_string(), lang))
    }
}

fn argmax(v: &[f32]) -> i64 {
    let mut best = 0;
    for (i, x) in v.iter().enumerate() {
        if *x > v[best] {
            best = i;
        }
    }
    best as i64
}

fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter_map(val) {
        acc = (acc << 6) | c as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}
