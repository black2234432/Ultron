//! Kaldi filterbank features, as sherpa-onnx computes them (kaldi-native-fbank) for the keyword spotter and voice ID:
//! 25 ms frames every 10 ms, "povey" window, pre-emphasis 0.97, 512-point FFT, 80 mel bands from 20 Hz to 7600 Hz,
//! natural log, frames centred on the signal (snip_edges = false, the edges are mirrored).
//! Samples are in [-1, 1] (what sherpa-onnx calls normalize_samples).
use std::collections::VecDeque;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

pub const SR: usize = 16000;
const LEN: usize = 400; // 25 ms
const SHIFT: usize = 160; // 10 ms
const NFFT: usize = 512;

struct Tables {
    window: Vec<f32>,
    /// for each band: (first FFT bin, weights)
    banks: Vec<(usize, Vec<f32>)>,
    fft: Arc<dyn Fft<f32>>,
}

fn tables(bins: usize) -> Tables {
    let window = (0..LEN)
        .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (LEN - 1) as f64).cos()).powf(0.85) as f32)
        .collect();
    let mel = |f: f64| 1127.0 * (1.0 + f / 700.0).ln();
    let (lo, hi) = (mel(20.0), mel(SR as f64 / 2.0 - 400.0));
    let delta = (hi - lo) / (bins + 1) as f64;
    let width = SR as f64 / NFFT as f64;
    let banks = (0..bins)
        .map(|b| {
            let (left, centre, right) = (lo + b as f64 * delta, lo + (b + 1) as f64 * delta, lo + (b + 2) as f64 * delta);
            let mut first = None;
            let mut w = Vec::new();
            for i in 0..NFFT / 2 {
                let m = mel(width * i as f64);
                if m > left && m < right {
                    let v = if m <= centre { (m - left) / (centre - left) } else { (right - m) / (right - centre) };
                    first.get_or_insert(i);
                    w.push(v as f32);
                }
            }
            (first.unwrap_or(0), w)
        })
        .collect();
    Tables { window, banks, fft: FftPlanner::new().plan_fft_forward(NFFT) }
}

/// Streaming features: feed samples as they come; frames come out as soon as their 25 ms are there.
pub struct Fbank {
    t: Tables,
    /// samples not needed any more were dropped: `offset` is the index of buf[0] in the whole signal
    buf: Vec<f32>,
    offset: usize,
    done: usize,
    finished: bool,
    ready: VecDeque<Vec<f32>>,
}

impl Fbank {
    pub fn new(bins: usize) -> Self {
        Self { t: tables(bins), buf: Vec::new(), offset: 0, done: 0, finished: false, ready: VecDeque::new() }
    }

    fn total(&self) -> usize {
        self.offset + self.buf.len()
    }

    /// How many frames the signal so far gives (Kaldi's NumFrames with snip_edges = false).
    fn frames_possible(&self) -> usize {
        let n = self.total();
        let mut frames = (n + SHIFT / 2) / SHIFT;
        if self.finished {
            return frames;
        }
        while frames > 0 && first_sample(frames - 1) + LEN as i64 > n as i64 {
            frames -= 1;
        }
        frames
    }

    pub fn accept(&mut self, samples: &[f32]) {
        self.buf.extend_from_slice(samples);
        self.compute();
    }

    /// No more samples: the last frames are made with the end of the signal mirrored.
    pub fn finish(&mut self) {
        self.finished = true;
        self.compute();
    }

    pub fn pop(&mut self) -> Option<Vec<f32>> {
        self.ready.pop_front()
    }

    pub fn len(&self) -> usize {
        self.ready.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ready.is_empty()
    }

    fn compute(&mut self) {
        let target = self.frames_possible();
        let n = self.total() as i64;
        let mut win = vec![0f32; LEN];
        let mut spec = vec![Complex32::new(0.0, 0.0); NFFT];
        while self.done < target {
            let start = first_sample(self.done);
            for (j, w) in win.iter_mut().enumerate() {
                let mut s = start + j as i64;
                while s < 0 || s >= n {
                    s = if s < 0 { -s - 1 } else { 2 * n - 1 - s };
                }
                *w = self.buf[s as usize - self.offset];
            }
            self.ready.push_back(self.frame(&mut win, &mut spec));
            self.done += 1;
        }
        // drop what no later frame needs (the start is kept for the mirror at the very beginning)
        if self.done > 0 {
            let keep_from = first_sample(self.done).max(0) as usize;
            if keep_from > self.offset {
                let cut = (keep_from - self.offset).min(self.buf.len());
                self.buf.drain(..cut);
                self.offset += cut;
            }
        }
    }

    fn frame(&self, win: &mut [f32], spec: &mut [Complex32]) -> Vec<f32> {
        let mean = win.iter().sum::<f32>() / LEN as f32;
        win.iter_mut().for_each(|x| *x -= mean);
        for i in (1..LEN).rev() {
            win[i] -= 0.97 * win[i - 1];
        }
        win[0] -= 0.97 * win[0];
        for (i, s) in spec.iter_mut().enumerate() {
            *s = Complex32::new(if i < LEN { win[i] * self.t.window[i] } else { 0.0 }, 0.0);
        }
        self.t.fft.process(spec);
        self.t.banks.iter()
            .map(|(first, w)| {
                let e: f32 = w.iter().enumerate().map(|(k, v)| v * spec[first + k].norm_sqr()).sum();
                e.max(f32::EPSILON).ln()
            })
            .collect()
    }
}

/// Kaldi's first sample of a frame, frames centred on multiples of 10 ms.
fn first_sample(frame: usize) -> i64 {
    (SHIFT * frame + SHIFT / 2) as i64 - (LEN / 2) as i64
}

/// All the frames of a whole clip.
pub fn fbank(samples: &[f32], bins: usize) -> Vec<Vec<f32>> {
    let mut f = Fbank::new(bins);
    f.accept(samples);
    f.finish();
    f.ready.into_iter().collect()
}
