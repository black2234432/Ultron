//! Ultron only obeys you (app/guard.py).
//!
//! 1. Wake word "Ultron". Two detectors listen at the same time: an English keyword spotter, and a match
//!    against *your own* "Ultron" recordings made during voice set-up (so a French pronunciation works too).
//!    Only the start of a sentence counts: "Ultron, open Spotify" wakes him, "I watched Ultron yesterday" doesn't.
//! 2. Voice ID: a speaker model turns speech into a voiceprint; each request is compared with yours.
//!    The voiceprint is stored only in data\voiceprint.npz (the same file as the Python version).
//! 3. The strike rule is in ultron.rs: an unknown voice locks the dashboard until you speak; after 3 failed
//!    voice checks in a row only the PIN can unlock it.
//!
//! The models themselves are in ultron-voice; this file is the logic around them.
use crate::listen::{only_speech, rms, Endpointer, End, Mic, FRAME, SR};
use parking_lot::Mutex;
use rustfft::num_complex::Complex;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, LazyLock};

pub const KWS_DEFAULT_THRESHOLD: f32 = 0.15;

/// What you read during voice set-up. "wake" = the word alone; "cmd" starts with it; "other" doesn't.
pub const ENROLL_PROMPTS: [(&str, &str); 7] = [
    ("wake", "Ultron"),
    ("wake", "Ultron"),
    ("wake", "Ultron"),
    ("cmd", "Ultron, what's the weather in Rabat today?"),
    ("cmd", "Ultron, mets un minuteur de dix minutes, s'il te plaît."),
    ("other", "I'd like to listen to some music while I work tonight."),
    ("other", "Bonjour, c'est moi. Tu reconnais ma voix maintenant ?"),
];

fn num(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| v.is_number()).and_then(Value::as_f64)
}

// ---------------------------------------------------------------------------------------------- the models

/// Speech -> voiceprint (not normalised: the guard does it).
pub trait Speaker: Send + Sync {
    fn embed(&self, audio: &[f32]) -> anyhow::Result<Vec<f32>>;
}

/// Streaming "Ultron" detector.
pub trait Spotter: Send {
    /// Feeds 30 ms; true if "Ultron" was just heard.
    fn feed(&mut self, frame: &[f32]) -> bool;
    /// Starts listening afresh (a new stream).
    fn reset(&mut self);
}

/// Makes a spotter for a threshold (they differ per person: set during voice set-up).
pub type SpotterFactory = Arc<dyn Fn(f32) -> anyhow::Result<Box<dyn Spotter>> + Send + Sync>;

/// Offline check of a whole clip (used to calibrate during voice set-up).
pub fn detect(kws: &mut dyn Spotter, audio: &[f32]) -> bool {
    kws.reset();
    let mut a = vec![0.0f32; 4000];
    a.extend_from_slice(audio);
    a.extend(std::iter::repeat_n(0.0, 8000));
    let hit = a.chunks(FRAME).any(|f| kws.feed(f));
    kws.reset();
    hit
}

fn normalise(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt() + 1e-9;
    v.iter_mut().for_each(|x| *x /= n);
    v
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// ---------------------------------------------------------------------------------------------- features

const N_FFT: usize = 512;
const N_MELS: usize = 26;

/// 26 triangles from 60 to 7600 Hz on the 2595·log10 mel scale, as guard.py's _mel_bank.
static MEL: LazyLock<Vec<Vec<f64>>> = LazyLock::new(|| {
    let mel = |f: f64| 2595.0 * (1.0 + f / 700.0).log10();
    let hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(60.0), mel(7600.0));
    let bins: Vec<i64> = (0..N_MELS + 2)
        .map(|i| {
            let m = lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64;
            ((N_FFT + 1) as f64 * hz(m) / SR as f64).floor() as i64
        })
        .collect();
    let mut fb = vec![vec![0.0; N_FFT / 2 + 1]; N_MELS];
    for i in 1..=N_MELS {
        let (a, b, c) = (bins[i - 1], bins[i], bins[i + 1]);
        for k in a..b {
            fb[i - 1][k as usize] = (k - a) as f64 / (b - a) as f64;
        }
        for k in b..c {
            fb[i - 1][k as usize] = (c - k) as f64 / (c - b) as f64;
        }
    }
    fb
});

/// c1..c12 of a 26-point DCT-II.
static DCT: LazyLock<Vec<Vec<f64>>> = LazyLock::new(|| {
    (1..=12)
        .map(|k| (0..N_MELS).map(|n| (std::f64::consts::PI / 26.0 * (n as f64 + 0.5) * k as f64).cos()).collect())
        .collect()
});

static FFT: LazyLock<Arc<dyn rustfft::Fft<f64>>> = LazyLock::new(|| rustfft::FftPlanner::new().plan_fft_forward(N_FFT));

/// 12 cepstral coefficients per 10 ms, mean-normalised (frames x 12), as guard.py's mfcc.
pub fn mfcc(audio: &[f32]) -> Vec<Vec<f64>> {
    cepstra(audio, 0.0)
}

/// The same for recognising the word: what is far quieter than the voice (music, a fan, hiss) is taken as silence.
fn word(audio: &[f32]) -> Vec<Vec<f64>> {
    cepstra(audio, 0.003)
}

fn cepstra(audio: &[f32], floor: f64) -> Vec<Vec<f64>> {
    let mut a = audio.to_vec();
    if a.len() < 400 {
        a.resize(400, 0.0);
    }
    let mut p = Vec::with_capacity(a.len());
    p.push(a[0]);
    p.extend(a.windows(2).map(|w| w[1] - 0.97 * w[0]));
    let n = 1 + (p.len() - 400) / 160;
    let window: Vec<f64> = (0..400).map(|i| 0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / 399.0).cos()).collect();
    let mut mels: Vec<Vec<f64>> = Vec::with_capacity(n);
    let mut buf = vec![Complex::new(0.0, 0.0); N_FFT];
    for f in 0..n {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex::new(if i < 400 { p[160 * f + i] as f64 * window[i] } else { 0.0 }, 0.0);
        }
        FFT.process(&mut buf);
        let power: Vec<f64> = buf[..N_FFT / 2 + 1].iter().map(|c| c.norm_sqr()).collect();
        mels.push(MEL.iter().map(|t| t.iter().zip(&power).map(|(w, p)| w * p).sum()).collect());
    }
    let mut loud: Vec<f64> = mels.iter().map(|m| m.iter().sum::<f64>() / N_MELS as f64).collect();
    loud.sort_by(f64::total_cmp);
    let floor = 1e-8 + floor * loud[loud.len() * 9 / 10];
    let mut out: Vec<Vec<f64>> = mels.iter().map(|m| {
        let l: Vec<f64> = m.iter().map(|x| (x + floor).ln()).collect();
        DCT.iter().map(|d| d.iter().zip(&l).map(|(x, y)| x * y).sum()).collect()
    }).collect();
    for k in 0..12 {
        let mean = out.iter().map(|c| c[k]).sum::<f64>() / n as f64;
        out.iter_mut().for_each(|c| c[k] -= mean);
    }
    out
}

/// Cuts leading/trailing silence (keeps 60 ms around the speech).
pub fn trim(audio: &[f32]) -> &[f32] {
    trim_rel(audio, 0.12)
}

pub fn trim_rel(a: &[f32], rel: f64) -> &[f32] {
    if a.len() < FRAME {
        return a;
    }
    let n = a.len() / 160;
    let rms: Vec<f64> = a[..n * 160].chunks(160).map(|b| (b.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / 160.0).sqrt()).collect();
    let thr = (rms.iter().cloned().fold(0.0, f64::max) * rel).max(0.008);
    let on: Vec<usize> = (0..n).filter(|&i| rms[i] > thr).collect();
    let (Some(&first), Some(&last)) = (on.first(), on.last()) else { return &a[..0] };
    let (s, e) = (first.saturating_sub(6), (last + 7).min(n));
    &a[s * 160..e * 160]
}

/// How well `utt` *begins* with `template` (lower = closer). Open end on the utterance.
///
/// Note: as in guard.py, a row's horizontal moves read the row before it was written, so they never win:
/// only the first row moves sideways. Kept as is, since the saved match distances were measured that way.
pub fn dtw_start(template: &[Vec<f64>], utt: &[Vec<f64>]) -> f64 {
    let (n, m) = (template.len(), utt.len());
    if n < 5 || m < 5 {
        return f64::INFINITY;
    }
    let m = m.min((n as f64 * 2.2) as usize);
    let cost = |i: usize, j: usize| template[i].iter().zip(&utt[j]).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt();
    let mut prev: Vec<f64> = Vec::with_capacity(m);
    let mut acc = 0.0;
    for j in 0..m {
        acc += cost(0, j);
        prev.push(acc);
    }
    for i in 1..n {
        let row: Vec<f64> = (0..m).map(|j| cost(i, j) + if j == 0 { prev[0] } else { prev[j].min(prev[j - 1]) }).collect();
        prev = row;
    }
    let lo = ((n as f64 * 0.55) as usize).max(1);
    (lo..m).map(|j| prev[j] / (n + j + 1) as f64).fold(f64::INFINITY, f64::min)
}

/// How well `utt` begins with `template`, said faster or slower (lower = closer). Each beginning is compared whole, with
/// its own mean taken away: what follows the word, the room and the microphone then count for little.
pub fn begins_with(template: &[Vec<f64>], utt: &[Vec<f64>]) -> f64 {
    if template.len() < 5 {
        return f64::INFINITY;
    }
    let centred = |a: &[Vec<f64>]| -> Vec<Vec<f64>> {
        let mean: Vec<f64> = (0..12).map(|k| a.iter().map(|r| r[k]).sum::<f64>() / a.len() as f64).collect();
        a.iter().map(|r| r.iter().zip(&mean).map(|(x, m)| x - m).collect()).collect()
    };
    let t = centred(template);
    let mut lens: Vec<usize> = [0.7, 0.85, 1.0, 1.2, 1.45].iter().map(|k| ((t.len() as f64 * k) as usize).min(utt.len())).filter(|l| l * 2 >= t.len()).collect();
    lens.dedup();
    lens.iter().map(|l| dtw_whole(&t, &centred(&utt[..*l]))).fold(f64::INFINITY, f64::min)
}

/// The mean distance along the best path between two sounds.
fn dtw_whole(a: &[Vec<f64>], b: &[Vec<f64>]) -> f64 {
    let far = (f64::INFINITY, 1.0);
    let mut prev = vec![far; b.len() + 1];
    prev[0] = (0.0, 0.0);
    for x in a {
        let mut row = vec![far; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            let d = x.iter().zip(y).map(|(p, q)| (p - q).powi(2)).sum::<f64>().sqrt();
            let ways = [(prev[j].0 + 2.0 * d, prev[j].1 + 2.0), (prev[j + 1].0 + d, prev[j + 1].1 + 1.0), (row[j].0 + d, row[j].1 + 1.0)];
            row[j + 1] = ways.into_iter().min_by(|p, q| p.0.total_cmp(&q.0)).unwrap_or(far);
        }
        prev = row;
    }
    prev[b.len()].0 / prev[b.len()].1
}

// ---------------------------------------------------------------------------------------------- the voiceprint file

pub struct Voiceprint {
    pub profile: Vec<f32>,
    pub templates: Vec<Vec<Vec<f64>>>,
    pub meta: Map<String, Value>,
}

impl Voiceprint {
    pub fn new(profile: Vec<f32>, templates: Vec<Vec<Vec<f64>>>, meta: Map<String, Value>) -> Self {
        Self { profile: normalise(profile), templates, meta }
    }

    pub fn similarity(&self, emb: &[f32]) -> f32 {
        dot(&self.profile, emb)
    }

    pub fn wake_distance(&self, audio: &[f32]) -> f64 {
        let t = trim(audio);
        let t = &t[..t.len().min((SR as f64 * 2.2) as usize)];
        // a voice learned by an earlier Ultron has its limit measured the earlier way
        let new = self.meta.get("match_kind").and_then(Value::as_i64) == Some(2);
        let (feats, how) = if new { (word(t), begins_with as fn(&[Vec<f64>], &[Vec<f64>]) -> f64) } else { (mfcc(t), dtw_start as _) };
        self.templates.iter().map(|t| how(t, &feats)).fold(f64::INFINITY, f64::min)
    }

    pub fn wake_seconds(&self) -> f64 {
        num(self.meta.get("wake_seconds")).unwrap_or(0.8)
    }

    /// A numpy .npz (what np.savez writes): profile (float32), meta (a JSON string), t0, t1, … (float64).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp.npz");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&tmp)?);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            let mut put = |name: &str, bytes: Vec<u8>| -> anyhow::Result<()> {
                z.start_file(format!("{name}.npy"), opts)?;
                z.write_all(&bytes)?;
                Ok(())
            };
            put("profile", npy::f32s(&self.profile))?;
            put("meta", npy::text(&Value::Object(self.meta.clone()).to_string()))?;
            for (i, t) in self.templates.iter().enumerate() {
                put(&format!("t{i}"), npy::matrix(t))?;
            }
            z.finish()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        if !path.exists() {
            return Ok(None);
        }
        let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let mut files = std::collections::HashMap::new();
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = f.name()?.trim_end_matches(".npy").to_string();
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes)?;
            files.insert(name, npy::parse(&bytes)?);
        }
        let get = |k: &str| files.get(k).ok_or_else(|| anyhow::anyhow!("{k} missing"));
        let profile = get("profile")?.floats.iter().map(|&x| x as f32).collect();
        let meta = match serde_json::from_str(get("meta")?.text.as_deref().unwrap_or(""))? {
            Value::Object(m) => m,
            _ => anyhow::bail!("meta is not a dictionary"),
        };
        let mut keys: Vec<(usize, &String)> = files.keys().filter_map(|k| Some((k.strip_prefix('t')?.parse().ok()?, k))).collect();
        keys.sort();
        let templates = keys.into_iter().map(|(_, k)| files[k].rows()).collect();
        Ok(Some(Self::new(profile, templates, meta)))
    }
}

/// Just enough of numpy's .npy format for the voiceprint.
mod npy {
    use anyhow::{bail, Context as _};

    pub struct Array {
        pub shape: Vec<usize>,
        pub floats: Vec<f64>,
        pub text: Option<String>,
    }

    impl Array {
        pub fn rows(&self) -> Vec<Vec<f64>> {
            let cols = self.shape.get(1).copied().unwrap_or(1).max(1);
            self.floats.chunks(cols).map(<[f64]>::to_vec).collect()
        }
    }

    fn file(descr: &str, shape: &str, data: &[u8]) -> Vec<u8> {
        let mut header = format!("{{'descr': '{descr}', 'fortran_order': False, 'shape': {shape}, }}");
        let total = 10 + header.len() + 1;
        header.push_str(&" ".repeat((64 - total % 64) % 64));
        header.push('\n');
        let mut out = b"\x93NUMPY\x01\x00".to_vec();
        out.extend((header.len() as u16).to_le_bytes());
        out.extend(header.bytes());
        out.extend(data);
        out
    }

    pub fn f32s(v: &[f32]) -> Vec<u8> {
        file("<f4", &format!("({},)", v.len()), &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
    }

    pub fn matrix(m: &[Vec<f64>]) -> Vec<u8> {
        let cols = m.first().map_or(12, Vec::len);
        file("<f8", &format!("({}, {cols})", m.len()), &m.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
    }

    /// A 0-d unicode array, as np.array(str) makes (UTF-32).
    pub fn text(s: &str) -> Vec<u8> {
        let n = s.chars().count().max(1);
        let mut data: Vec<u8> = s.chars().flat_map(|c| (c as u32).to_le_bytes()).collect();
        data.resize(n * 4, 0);
        file(&format!("<U{n}"), "()", &data)
    }

    fn field<'a>(header: &'a str, key: &str) -> anyhow::Result<&'a str> {
        let i = header.find(&format!("'{key}':")).with_context(|| format!("no {key}"))? + key.len() + 3;
        Ok(header[i..].trim_start())
    }

    pub fn parse(b: &[u8]) -> anyhow::Result<Array> {
        if b.len() < 10 || &b[..6] != b"\x93NUMPY" {
            bail!("not a .npy file");
        }
        let (len, start) = if b[6] == 1 { (u16::from_le_bytes([b[8], b[9]]) as usize, 10) } else { (u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as usize, 12) };
        let header = std::str::from_utf8(&b[start..start + len])?;
        let data = &b[start + len..];
        let descr = field(header, "descr")?.trim_start_matches('\'');
        let descr = &descr[..descr.find('\'').context("descr")?];
        if field(header, "fortran_order")?.starts_with("True") {
            bail!("fortran order is not supported");
        }
        let shape = field(header, "shape")?;
        let shape: Vec<usize> = shape[1..shape.find(')').context("shape")?].split(',').filter_map(|s| s.trim().parse().ok()).collect();
        let mut out = Array { shape, floats: Vec::new(), text: None };
        match descr {
            "<f4" => out.floats = data.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect(),
            "<f8" => out.floats = data.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect(),
            d if d.starts_with("<U") => {
                out.text = Some(data.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).take_while(|&c| c != 0)
                    .filter_map(char::from_u32).collect());
            }
            d => bail!("unsupported array type {d}"),
        }
        Ok(out)
    }
}

/// How alike two voices must be. 58 people reading (English and French), 58 x 57 pairs of strangers: 1 in 100 above 0.36,
/// 1 in 500 above 0.44; the owner, 1.5 s of speech in a clean or a noisy room: nearly always above both.
const SURE_LOW: f64 = 0.36;
const SURE_HIGH: f64 = 0.42;
/// Under this, it is someone else; between this and the threshold he isn't sure, and asks again.
const STRANGER: f64 = 0.25;

/// The same words in a bare room, next to a fan, with hiss, and through a cheap microphone.
fn elsewhere(a: &[f32], seed: u64) -> [Vec<f32>; 4] {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut dice = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    };
    let loud = { let mut r: Vec<f32> = a.chunks(FRAME).map(rms).collect(); r.sort_by(f32::total_cmp); r.get(r.len() * 9 / 10).copied().unwrap_or(0.0) };
    let taps: Vec<(usize, f32)> = (0..40).map(|i| { let t = 0.004 + 0.35 * i as f32 / 40.0; ((t * SR as f32) as usize, dice() * 0.5 * (-t * 9.0).exp()) }).collect();
    let bare = (0..a.len()).map(|i| a[i] + taps.iter().filter(|t| t.0 <= i).map(|t| a[i - t.0] * t.1).sum::<f32>()).collect();
    let mut low = 0.0;
    // (0.07: how loud this low noise is before it is set 12 dB under the voice)
    let fan = a.iter().map(|v| { low = 0.97 * low + 0.03 * dice(); v + low * loud * 0.25 / 0.07 }).collect();
    let hiss = a.iter().map(|v| v + dice() * loud * 0.18 / 0.577).collect();
    let (mut l, mut l1, mut l2) = (0.0, 0.0, 0.0);
    let cheap = a.iter().map(|v| { l += 0.11 * (v - l); l1 += 0.73 * (v - l - l1); l2 += 0.73 * (l1 - l2); l2 }).collect();
    [bare, fan, hiss, cheap]
}

/// Turns the set-up recordings (in ENROLL_PROMPTS order) into a calibrated voiceprint.
pub fn build_voiceprint(clips: &[Vec<f32>], speaker: &dyn Speaker, kws_factory: Option<&SpotterFactory>) -> anyhow::Result<Voiceprint> {
    let pick = |kind: &str| -> Vec<Vec<f32>> {
        clips.iter().zip(ENROLL_PROMPTS).filter(|(_, p)| p.0 == kind).map(|(c, _)| trim(c).to_vec()).collect()
    };
    let (wake, cmds, others) = (pick("wake"), pick("cmd"), pick("other"));

    // voiceprint: every sentence + all the "Ultron"s glued together, as they are, as they would sound in another room or
    // through a cheaper microphone, and in pieces of one second (a request is often no longer than that)
    let mut parts: Vec<Vec<f32>> = cmds.iter().chain(&others).cloned().collect();
    parts.push(wake.concat());
    let embed = |p: &[f32]| speaker.embed(p).map(normalise);
    let embs = parts.iter().map(|p| embed(p)).collect::<anyhow::Result<Vec<_>>>()?;
    let mean = |v: &[&Vec<f32>]| -> Vec<f32> { (0..v[0].len()).map(|k| v.iter().map(|e| e[k]).sum::<f32>() / v.len() as f32).collect() };
    let mut all = embs.clone();
    for (i, p) in parts.iter().enumerate() {
        for room in elsewhere(&p[..p.len().min(3 * SR)], i as u64 + 1) {
            all.push(embed(&room)?);
        }
        for piece in p.chunks_exact(SR).take(4) {
            all.push(embed(piece)?);
        }
    }
    let profile = mean(&all.iter().collect::<Vec<_>>());
    let loo: Vec<f64> = (0..embs.len())
        .map(|i| {
            let rest: Vec<&Vec<f32>> = embs.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, e)| e).collect();
            dot(&embs[i], &normalise(mean(&rest))) as f64
        })
        .collect();
    let consistency = loo.iter().cloned().fold(f64::INFINITY, f64::min);
    let threshold = (consistency - 0.2).clamp(SURE_LOW, SURE_HIGH);

    // "Ultron" templates and how close they are to each other vs to other sentences
    let head = |x: &Vec<f32>| word(&x[..x.len().min((SR as f64 * 2.2) as usize)]);
    // (each word as it is, from the other end of the room, and too loud for the microphone)
    let mut templates: Vec<Vec<Vec<f64>>> = wake.iter().map(|w| word(w)).collect();
    templates.extend(wake.iter().enumerate().map(|(i, w)| word(&elsewhere(w, i as u64 + 1)[0])));
    templates.extend(wake.iter().map(|w| {
        let peak = w.iter().fold(0.0f32, |m, x| m.max(x.abs())) * 0.25;
        word(&w.iter().map(|x| x.clamp(-peak, peak)).collect::<Vec<_>>())
    }));
    let nearest = |x: &Vec<f32>, but: usize| {
        let h = head(x);
        templates.iter().enumerate().filter(|(i, _)| i % wake.len() != but).map(|(_, t)| begins_with(t, &h)).fold(f64::INFINITY, f64::min)
    };
    let pos: Vec<f64> = wake.iter().enumerate().map(|(i, w)| nearest(w, i)).chain(cmds.iter().map(|c| nearest(c, usize::MAX))).collect();
    let neg: Vec<f64> = others.iter().map(|x| nearest(x, usize::MAX)).collect();
    let pmax = pos.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let nmin = neg.iter().cloned().fold(f64::INFINITY, f64::min);
    let matched = if pmax < nmin { (pmax + nmin) / 2.0 } else { nmin * 0.97 };

    // can the English keyword spotter hear *your* "Ultron"? find the strictest setting that does
    let (mut kws_threshold, mut kws_hits) = (Value::Null, 0);
    let heard: Vec<&Vec<f32>> = wake.iter().chain(&cmds).collect();
    if let Some(factory) = kws_factory {
        for th in [0.3, 0.25, 0.2, 0.15, 0.1, 0.07] {
            let Ok(mut kws) = factory(th as f32) else { break };
            let hits = heard.iter().filter(|w| detect(kws.as_mut(), w)).count();
            if hits >= 2.max(heard.len().saturating_sub(2)) {
                (kws_threshold, kws_hits) = (json!(th), hits);
                break;
            }
        }
    }
    let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
    let wake_seconds = wake.iter().map(|w| w.len() as f64 / SR as f64).sum::<f64>() / wake.len() as f64;
    let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let meta = json!({
        "created": created, "threshold": threshold, "consistency": r3(consistency),
        "match": matched, "match_kind": 2, "match_pos": r3(pmax), "match_neg": r3(nmin),
        "kws_threshold": kws_threshold, "kws_hits": kws_hits, "kws_total": heard.len(),
        "wake_seconds": wake_seconds,
    });
    let Value::Object(meta) = meta else { unreachable!() };
    Ok(Voiceprint::new(profile, templates, meta))
}

// ---------------------------------------------------------------------------------------------- always-on watcher

/// What the watcher found: the utterance and which detector fired.
pub struct Wake {
    pub audio: Vec<f32>,
    pub kws: bool,
    pub matched: bool,
}

pub type OnWake = Arc<dyn Fn(Wake) + Send + Sync>;
pub type Paused = Arc<dyn Fn() -> bool + Send + Sync>;
pub type Matcher = Arc<dyn Fn(&[f32]) -> bool + Send + Sync>;

/// Cuts the microphone stream into utterances and reports the ones that start with "Ultron".
pub struct WakeWatcher {
    pub kws: Mutex<Option<Box<dyn Spotter>>>,
    silence_frames: usize,
    max_frames: usize,
    stop: Arc<AtomicBool>,
    pub level: Mutex<f32>,
    pub error: Mutex<Option<String>>,
    pub running: AtomicBool,
    /// his name was heard and the sentence goes on: what it needs may get ready
    pub heard: Mutex<Option<Heard>>,
}
pub type Heard = Arc<dyn Fn() + Send + Sync>;

impl WakeWatcher {
    pub fn new(kws: Option<Box<dyn Spotter>>, silence_seconds: f64, max_seconds: f64) -> Arc<Self> {
        let fps = SR as f64 / FRAME as f64;
        Arc::new(Self {
            kws: Mutex::new(kws),
            silence_frames: (silence_seconds * fps) as usize,
            max_frames: (max_seconds * fps) as usize,
            stop: Arc::new(AtomicBool::new(false)),
            level: Mutex::new(0.0),
            error: Mutex::new(None),
            running: AtomicBool::new(false),
            heard: Mutex::new(None),
        })
    }

    pub fn start(self: &Arc<Self>, mic: Arc<dyn Mic>, on_wake: OnWake, paused: Paused, matcher: Matcher) {
        let (tx, rx) = sync_channel::<Wake>(2);
        let stop = self.stop.clone();
        std::thread::Builder::new().name("wake-worker".into()).spawn(move || {
            while let Ok(w) = rx.recv() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                on_wake(w);
            }
        }).ok();
        let me = self.clone();
        std::thread::Builder::new().name("wake".into()).spawn(move || loop {
            me.run(mic.clone(), tx.clone(), paused.clone(), matcher.clone());
            // a microphone taken out, or asleep: try again until it is back
            if !mic.comes_back() || me.stop.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
        }).ok();
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn reset(&self) {
        if let Some(k) = self.kws.lock().as_mut() {
            k.reset();
        }
    }

    fn run(&self, mic: Arc<dyn Mic>, jobs: SyncSender<Wake>, paused: Paused, matcher: Matcher) {
        self.running.store(true, Ordering::SeqCst);
        let frames = match mic.open(self.stop.clone()) {
            Ok(f) => {
                *self.error.lock() = None;
                f
            }
            Err(e) => {
                println!("[wake] microphone: {e}");
                *self.error.lock() = Some(e.to_string());
                self.running.store(false, Ordering::SeqCst);
                return;
            }
        };
        // how loud the last 6 s were: the quiet moments among them are the room (a fan may start at any time)
        let mut past: VecDeque<f32> = VecDeque::with_capacity(200);
        let mut pre: VecDeque<Vec<f32>> = VecDeque::with_capacity(15); // 450 ms before speech starts
        let mut utt: Option<Vec<Vec<f32>>> = None;
        let (mut loud, mut quiet) = (0usize, 0usize);
        let mut kws_at: Option<f64> = None;
        let mut was_paused = false;
        for frame in frames {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            if paused() {
                if !was_paused {
                    (utt, loud, quiet, kws_at) = (None, 0, 0, None);
                    pre.clear();
                    self.reset();
                }
                was_paused = true;
                continue;
            }
            was_paused = false;
            let r = rms(&frame);
            {
                let mut level = self.level.lock();
                *level = 0.6 * *level + 0.4 * (r * 12.0).min(1.0);
            }
            if past.len() == 200 {
                past.pop_front();
            }
            past.push_back(r);
            let mut s: Vec<f32> = past.iter().copied().collect();
            s.sort_by(f32::total_cmp);
            let noise = s[s.len() / 10].max(0.0005);
            // (half of the time louder than that: music, not words)
            let thr = (noise * 3.0).max(s[s.len() / 2] * 1.4).max(0.003);
            let hit = self.kws.lock().as_mut().is_some_and(|k| k.feed(&frame));
            if hit { if let Some(f) = self.heard.lock().as_ref() { f() } }
            let Some(u) = utt.as_mut() else {
                if pre.len() == 15 {
                    pre.pop_front();
                }
                pre.push_back(frame);
                if r > thr {
                    loud += 1;
                } else {
                    loud = 0;
                }
                if hit {
                    kws_at = Some(0.0);
                }
                // (the first 0.6 s only tell him how the room sounds)
                if loud >= 3 && past.len() >= 20 {
                    utt = Some(pre.drain(..).collect());
                    quiet = 0;
                }
                continue;
            };
            u.push(frame);
            if hit && kws_at.is_none() {
                kws_at = Some((u.len() * FRAME) as f64 / SR as f64);
            }
            // quiet again: much less than the words themselves. A key pressed (one or two frames) isn't a word
            let mut l: Vec<f32> = past.iter().rev().take(u.len()).copied().collect();
            l.sort_by(f32::total_cmp);
            let words = l[l.len() * 9 / 10];
            let low = (noise * words).sqrt().max(noise * 1.6).min(words * 0.3);
            loud = if r < low { 0 } else { loud + 1 };
            quiet = if loud >= 3 { 0 } else { quiet + 1 };
            if quiet >= self.silence_frames || u.len() >= self.max_frames {
                let keep = u.len() - quiet.saturating_sub(5);
                let audio = only_speech(&u[..keep].concat());
                if audio.is_empty() {
                    (utt, loud, quiet, kws_at) = (None, 0, 0, None);
                    self.reset();
                    continue;
                }
                // the spotter reports a little after the word ends: accept hits in the first ~2.2 s
                let kws = kws_at.is_some_and(|t| t <= 2.2);
                let matched = !kws && matcher(&audio);
                if kws || matched {
                    if let Err(TrySendError::Disconnected(_)) = jobs.try_send(Wake { audio, kws, matched }) {
                        break;
                    }
                }
                (utt, loud, quiet, kws_at) = (None, 0, 0, None);
                self.reset();
            }
        }
        self.running.store(false, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------------------------- one-clip recorder (voice set-up)

struct Rec {
    state: &'static str, // idle | recording
    level: f32,
    result: Option<Value>,
    audio: Option<(usize, Vec<f32>)>,
    seq: u64,
}

pub struct ClipRecorder {
    rec: Mutex<Rec>,
    stop: Mutex<Arc<AtomicBool>>,
}

impl ClipRecorder {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            rec: Mutex::new(Rec { state: "idle", level: 0.0, result: None, audio: None, seq: 0 }),
            stop: Mutex::new(Arc::new(AtomicBool::new(false))),
        })
    }

    fn start(self: &Arc<Self>, mic: Arc<dyn Mic>, index: usize, kind: &'static str) -> Option<u64> {
        let seq = {
            let mut r = self.rec.lock();
            if r.state != "idle" {
                return None;
            }
            r.seq += 1;
            (r.state, r.result, r.level) = ("recording", None, 0.0);
            r.seq
        };
        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.lock() = stop.clone();
        let me = self.clone();
        std::thread::Builder::new().name("enroll-rec".into()).spawn(move || me.run(mic, stop, seq, index, kind)).ok();
        Some(seq)
    }

    fn cancel(&self) {
        self.stop.lock().store(true, Ordering::SeqCst);
    }

    fn run(&self, mic: Arc<dyn Mic>, stop: Arc<AtomicBool>, seq: u64, index: usize, kind: &str) {
        let mut ep = Endpointer::new(1.0, 6.0, 12.0).at_least(if kind == "wake" { 0.0 } else { 1.8 });
        let mut audio = Vec::new();
        match mic.open(stop.clone()) {
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                let mut r = self.rec.lock();
                r.result = Some(json!({"seq": seq, "index": index, "ok": false, "reason": "mic_error", "error": e.to_string()}));
                r.state = "idle";
                return;
            }
            Ok(frames) => {
                for f in frames {
                    audio.extend_from_slice(&f);
                    let end: Option<End> = ep.feed(&f);
                    self.rec.lock().level = ep.level;
                    if end.is_some() || stop.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
        }
        stop.store(true, Ordering::SeqCst);
        let speech = only_speech(&audio);
        let need = if kind == "wake" { 0.3 } else { 1.0 };
        // (0.35 s of the room around the words)
        let secs = (speech.len() as f64 / SR as f64 - 0.35).max(0.0);
        let mut res = if speech.is_empty() {
            let silent = audio.iter().all(|x| x.abs() < 0.00003);
            json!({"ok": false, "reason": if silent { "no_sound" } else { "too_short" }})
        } else if secs < need {
            json!({"ok": false, "reason": "too_short"})
        } else if kind == "wake" && secs > 3.0 {
            json!({"ok": false, "reason": "too_long"})
        } else {
            json!({"ok": true, "reason": "ok", "seconds": (secs * 100.0).round() / 100.0})
        };
        res["seq"] = json!(seq);
        res["index"] = json!(index);
        let mut r = self.rec.lock();
        if res["ok"] == true {
            r.audio = Some((index, speech));
        }
        r.result = Some(res);
        (r.level, r.state) = (0.0, "idle");
    }
}

// ---------------------------------------------------------------------------------------------- everything together

/// How to load the speaker model (slow), in a background thread.
pub type SpeakerLoader = Box<dyn FnOnce() -> anyhow::Result<Arc<dyn Speaker>> + Send>;

/// What the app gives the guard: the microphone and the models (the core has neither).
pub struct Parts {
    pub mic: Arc<dyn Mic>,
    pub speaker: SpeakerLoader,
    pub spotter: SpotterFactory,
    /// models\voiceid and models\wake are there
    pub installed: bool,
}

struct State {
    status: &'static str,
    error: Option<String>,
    enrolling: bool,
    clips: Vec<Option<Vec<f32>>>,
}

/// Owns the wake watcher, the speaker model and the voiceprint. The lock rules are in ultron.rs.
pub struct Gatekeeper {
    pub wake_cfg: Value,
    pub id_cfg: Value,
    print_path: PathBuf,
    state: Mutex<State>,
    speaker: Mutex<Option<Arc<dyn Speaker>>>,
    print: Arc<Mutex<Option<Arc<Voiceprint>>>>,
    watcher: Mutex<Option<Arc<WakeWatcher>>>,
    recorder: Arc<ClipRecorder>,
    mic: Mutex<Option<Arc<dyn Mic>>>,
    spotter: Mutex<Option<SpotterFactory>>,
    loader: Mutex<Option<(SpeakerLoader, bool)>>,
    heard: Mutex<Option<Heard>>,
}

fn with_defaults(cfg: &Value, defaults: Value) -> Value {
    let mut d = defaults;
    if let (Some(o), Some(c)) = (d.as_object_mut(), cfg.as_object()) {
        for (k, v) in c {
            o.insert(k.clone(), v.clone());
        }
    }
    d
}

impl Gatekeeper {
    pub fn new(root: &Path, wake_cfg: &Value, id_cfg: &Value) -> Arc<Self> {
        let wake_cfg = with_defaults(wake_cfg, json!({"enabled": true, "silence_seconds": 0.7, "max_seconds": 10.0, "threads": 1,
                                                      "kws_threshold": "auto", "match": "auto"}));
        let id_cfg = with_defaults(id_cfg, json!({"enabled": true, "threshold": "auto", "max_strikes": 3}));
        let print_path = root.join("data").join("voiceprint.npz");
        let print = match Voiceprint::load(&print_path) {
            Ok(p) => p.map(Arc::new),
            Err(e) => {
                println!("[guard] voiceprint unreadable: {e}"); // corrupt file: set up again
                None
            }
        };
        let status = if wake_cfg["enabled"].as_bool().unwrap_or(true) { "idle" } else { "off" };
        Arc::new(Self {
            wake_cfg,
            id_cfg,
            print_path,
            state: Mutex::new(State { status, error: None, enrolling: false, clips: vec![None; ENROLL_PROMPTS.len()] }),
            speaker: Mutex::new(None),
            print: Arc::new(Mutex::new(print)),
            watcher: Mutex::new(None),
            recorder: ClipRecorder::new(),
            mic: Mutex::new(None),
            spotter: Mutex::new(None),
            loader: Mutex::new(None),
            heard: Mutex::new(None),
        })
    }

    pub fn set_parts(&self, parts: Parts) {
        *self.mic.lock() = Some(parts.mic);
        *self.spotter.lock() = Some(parts.spotter);
        *self.loader.lock() = Some((parts.speaker, parts.installed));
    }

    /// Called as soon as his name is heard, while the owner still speaks. Before `start`.
    pub fn set_heard(&self, f: Heard) {
        *self.heard.lock() = Some(f);
    }

    pub fn max_strikes(&self) -> u32 {
        num(self.id_cfg.get("max_strikes")).unwrap_or(3.0).max(1.0) as u32
    }

    pub fn status(&self) -> &'static str {
        self.state.lock().status
    }

    // -- lifecycle
    pub fn start(self: &Arc<Self>, on_wake: OnWake, paused: Paused) {
        if self.status() == "off" {
            return;
        }
        let Some((loader, installed)) = self.loader.lock().take() else { return };
        if !installed {
            self.state.lock().status = "not_installed";
            return;
        }
        self.state.lock().status = "loading";
        let me = self.clone();
        std::thread::Builder::new().name("guard-load".into()).spawn(move || {
            let res = loader().and_then(|speaker| {
                *me.speaker.lock() = Some(speaker);
                let mic = me.mic.lock().clone().ok_or_else(|| anyhow::anyhow!("no microphone"))?;
                let w = WakeWatcher::new(me.make_kws(), num(me.wake_cfg.get("silence_seconds")).unwrap_or(0.7),
                                         num(me.wake_cfg.get("max_seconds")).unwrap_or(10.0));
                *w.heard.lock() = me.heard.lock().clone();
                let m = me.clone();
                w.start(mic, on_wake, paused, Arc::new(move |a: &[f32]| m.matches(a)));
                *me.watcher.lock() = Some(w);
                Ok(())
            });
            let mut s = me.state.lock();
            match res {
                Ok(()) => {
                    s.status = "ready";
                    let note = if me.enrolled() { "" } else { " (voice ID not set up yet)" };
                    println!("[guard] wake word + voice ID ready{note}");
                }
                Err(e) => {
                    println!("[guard] {e}");
                    (s.status, s.error) = ("error", Some(e.to_string()));
                }
            }
        }).ok();
    }

    pub fn stop(&self) {
        if let Some(w) = self.watcher.lock().as_ref() {
            w.stop();
        }
    }

    fn make_kws(&self) -> Option<Box<dyn Spotter>> {
        let factory = self.spotter.lock().clone()?;
        let th = num(self.wake_cfg.get("kws_threshold"))
            .or_else(|| self.print.lock().as_ref().and_then(|p| num(p.meta.get("kws_threshold")).filter(|v| *v != 0.0)))
            .unwrap_or(KWS_DEFAULT_THRESHOLD as f64);
        match factory(th as f32) {
            Ok(k) => Some(k),
            Err(e) => {
                println!("[guard] keyword spotter off: {e}"); // the personal match still works
                None
            }
        }
    }

    fn matches(&self, audio: &[f32]) -> bool {
        let Some(vp) = self.print.lock().clone() else { return false };
        if vp.templates.is_empty() {
            return false;
        }
        let limit = num(self.wake_cfg.get("match")).filter(|v| *v != 0.0).or_else(|| num(vp.meta.get("match"))).unwrap_or(0.0);
        limit > 0.0 && vp.wake_distance(audio) <= limit
    }

    // -- voice ID
    pub fn enrolled(&self) -> bool {
        self.print.lock().is_some()
    }

    pub fn wake_seconds(&self) -> f64 {
        self.print.lock().as_ref().map_or(0.8, |p| p.wake_seconds())
    }

    pub fn id_active(&self) -> bool {
        self.id_cfg["enabled"].as_bool().unwrap_or(true) && self.enrolled() && self.speaker.lock().is_some()
    }

    pub fn threshold(&self) -> f64 {
        num(self.id_cfg.get("threshold"))
            // (voices learned before could ask for up to 0.5: too much for a short request)
            .or_else(|| self.print.lock().as_ref().map(|p| num(p.meta.get("threshold")).unwrap_or(0.4).min(SURE_HIGH)))
            .unwrap_or(0.4)
    }

    /// Some(true) = you, Some(false) = someone else, None = voice ID not available (everyone accepted).
    pub fn verify(&self, audio: &[f32]) -> (Option<bool>, Option<f64>) {
        if !self.id_active() {
            return (None, None);
        }
        let (Some(speaker), Some(vp)) = (self.speaker.lock().clone(), self.print.lock().clone()) else { return (None, None) };
        let mut speech = trim(audio);
        if (speech.len() as f64) < 0.4 * SR as f64 {
            speech = audio;
        }
        match speaker.embed(speech) {
            Ok(e) => {
                let score = vp.similarity(&normalise(e)) as f64;
                (Some(score >= self.threshold()), Some((score * 1000.0).round() / 1000.0))
            }
            Err(e) => {
                println!("[guard] {e}");
                (None, None)
            }
        }
    }

    /// A "no" that may well be the owner after all: nearly alike, or too few words to know. He asks again.
    pub fn unsure(&self, audio: &[f32], score: Option<f64>) -> bool {
        score.is_some_and(|s| s < self.threshold() && (s >= STRANGER || trim(audio).len() < SR))
    }

    // -- voice set-up
    pub fn enroll_begin(&self) -> Value {
        if self.speaker.lock().is_none() {
            return json!({"ok": false, "error": self.status()});
        }
        let mut s = self.state.lock();
        s.enrolling = true;
        s.clips = vec![None; ENROLL_PROMPTS.len()];
        let prompts: Vec<Value> = ENROLL_PROMPTS.iter().map(|(k, t)| json!({"kind": k, "text": t})).collect();
        json!({"ok": true, "prompts": prompts})
    }

    pub fn enroll_record(&self, index: i64) -> Value {
        if !self.state.lock().enrolling || !(0..ENROLL_PROMPTS.len() as i64).contains(&index) {
            return json!({"ok": false, "error": "not_enrolling"});
        }
        let Some(mic) = self.mic.lock().clone() else { return json!({"ok": false, "error": "mic_error"}) };
        match self.recorder.start(mic, index as usize, ENROLL_PROMPTS[index as usize].0) {
            Some(seq) => json!({"ok": true, "seq": seq}),
            None => json!({"ok": false, "error": "busy"}),
        }
    }

    pub fn enroll_status(&self) -> Value {
        let mut r = self.recorder.rec.lock();
        let mut s = self.state.lock();
        if let Some((i, audio)) = r.audio.take() {
            if s.enrolling {
                s.clips[i] = Some(audio);
            }
        }
        let done: Vec<bool> = s.clips.iter().map(Option::is_some).collect();
        json!({"state": r.state, "level": (r.level as f64 * 1000.0).round() / 1000.0, "result": r.result, "done": done})
    }

    pub fn enroll_finish(&self) -> Value {
        self.enroll_status();
        let clips: Option<Vec<Vec<f32>>> = self.state.lock().clips.iter().cloned().collect();
        let Some(clips) = clips else { return json!({"ok": false, "error": "incomplete"}) };
        let Some(speaker) = self.speaker.lock().clone() else { return json!({"ok": false, "error": self.status()}) };
        let factory = self.spotter.lock().clone();
        let vp = match build_voiceprint(&clips, speaker.as_ref(), factory.as_ref()) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e.to_string()}),
        };
        if let Err(e) = vp.save(&self.print_path) {
            return json!({"ok": false, "error": e.to_string()});
        }
        let m = vp.meta.clone();
        *self.print.lock() = Some(Arc::new(vp));
        if let Some(w) = self.watcher.lock().as_ref() {
            *w.kws.lock() = self.make_kws(); // retuned to your pronunciation
        }
        let mut s = self.state.lock();
        s.enrolling = false;
        s.clips = vec![None; ENROLL_PROMPTS.len()];
        let th = num(m.get("threshold")).unwrap_or(0.4);
        json!({"ok": true, "threshold": (th * 100.0).round() / 100.0, "consistency": m["consistency"],
               "kws_hits": m["kws_hits"], "kws_total": m["kws_total"]})
    }

    pub fn enroll_cancel(&self) {
        self.recorder.cancel();
        let mut s = self.state.lock();
        s.enrolling = false;
        s.clips = vec![None; ENROLL_PROMPTS.len()];
    }

    pub fn enrolling(&self) -> bool {
        self.state.lock().enrolling
    }

    pub fn forget(&self) {
        *self.print.lock() = None;
        let _ = std::fs::remove_file(&self.print_path);
    }

    pub fn snapshot(&self) -> Value {
        let w = self.watcher.lock().clone();
        let s = self.state.lock();
        let mic_error = w.as_ref().and_then(|w| w.error.lock().clone());
        json!({
            "status": if mic_error.is_some() { "mic_error" } else { s.status },
            "error": s.error.clone().or(mic_error),
            "enrolled": self.enrolled(),
            "id_on": self.id_active(),
            "kws": w.as_ref().is_some_and(|w| w.kws.lock().is_some()),
            "enrolling": s.enrolling,
        })
    }
}
