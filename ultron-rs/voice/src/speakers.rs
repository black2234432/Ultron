//! The speakers (cpal: WASAPI on Windows): gapless playback of Ultron's voice, with a live loudness level for
//! the orb. One audio thread owns the sound device: it opens it when there is something to say and lets it go
//! after a few quiet seconds, as the Python version does.
use anyhow::Context as _;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::voice::{Player, OUT_SR};

struct Shared {
    buf: Mutex<VecDeque<f32>>, // mono, at the device's rate
    wake: Condvar,
    level: AtomicU32,          // f32 bits
    last_sound: Mutex<Instant>,
    idle_close: Mutex<f32>,    // seconds of silence before the device is let go
    rate: u32,
}

pub struct Speakers {
    shared: Arc<Shared>,
}

/// Linear resampling from OUT_SR to the device's rate (each push is a whole sentence ending in a fade-out).
fn resample(audio: &[f32], to: u32) -> Vec<f32> {
    if to == OUT_SR || audio.is_empty() {
        return audio.to_vec();
    }
    let n = (audio.len() as u64 * to as u64 / OUT_SR as u64) as usize;
    let step = OUT_SR as f64 / to as f64;
    (0..n).map(|i| {
        let t = i as f64 * step;
        let k = t as usize;
        let f = (t - k as f64) as f32;
        let a = audio[k.min(audio.len() - 1)];
        let b = audio[(k + 1).min(audio.len() - 1)];
        a + (b - a) * f
    }).collect()
}

fn fill<T: SizedSample + FromSample<f32>>(out: &mut [T], channels: usize, shared: &Shared) {
    let frames = out.len() / channels.max(1);
    let mut filled = 0usize;
    let mut sum = 0.0f32;
    {
        let mut buf = shared.buf.lock();
        for frame in out.chunks_mut(channels.max(1)) {
            let v = buf.pop_front();
            if v.is_some() {
                filled += 1;
            }
            let v = v.unwrap_or(0.0);
            sum += v * v;
            for s in frame.iter_mut() {
                *s = T::from_sample(v);
            }
        }
    }
    let rms = if filled > 0 { (sum / frames.max(1) as f32).sqrt() } else { 0.0 };
    let old = f32::from_bits(shared.level.load(Ordering::Relaxed));
    let level = 0.6 * old + 0.4 * (rms * 4.0).min(1.0);
    shared.level.store((if level < 1e-4 { 0.0 } else { level }).to_bits(), Ordering::Relaxed);
    if filled > 0 {
        *shared.last_sound.lock() = Instant::now();
    }
}

fn open(device: &cpal::Device, format: SampleFormat, config: StreamConfig, shared: Arc<Shared>) -> anyhow::Result<cpal::Stream> {
    let channels = config.channels as usize;
    let err = |e: cpal::Error| eprintln!("[voice] speakers: {e}");
    macro_rules! build {
        ($t:ty) => {{
            let sh = shared.clone();
            device.build_output_stream(config, move |data: &mut [$t], _: &cpal::OutputCallbackInfo| fill(data, channels, &sh), err, None)?
        }};
    }
    let stream = match format {
        SampleFormat::F32 => build!(f32),
        SampleFormat::I16 => build!(i16),
        SampleFormat::U16 => build!(u16),
        SampleFormat::I32 => build!(i32),
        other => anyhow::bail!("the speakers want {other:?} samples"),
    };
    stream.play()?;
    Ok(stream)
}

impl Speakers {
    /// Finds the default speakers (an error if there are none) and starts the audio thread.
    pub fn new() -> anyhow::Result<Arc<Self>> {
        let host = cpal::default_host();
        let device = host.default_output_device().context("no speakers found")?;
        let supported = device.default_output_config().context("the speakers can't be opened")?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let shared = Arc::new(Shared {
            buf: Mutex::new(VecDeque::new()), wake: Condvar::new(), level: AtomicU32::new(0),
            last_sound: Mutex::new(Instant::now()), idle_close: Mutex::new(3.0), rate: config.sample_rate,
        });
        let sh = shared.clone();
        std::thread::Builder::new().name("speakers".into()).spawn(move || {
            let mut stream: Option<cpal::Stream> = None;
            loop {
                {
                    let mut buf = sh.buf.lock();
                    if buf.is_empty() {
                        sh.wake.wait_for(&mut buf, Duration::from_millis(250));
                    }
                }
                let has_sound = !sh.buf.lock().is_empty();
                if has_sound && stream.is_none() {
                    *sh.last_sound.lock() = Instant::now();
                    match open(&device, format, config.clone(), sh.clone()) {
                        Ok(s) => stream = Some(s),
                        Err(e) => {
                            eprintln!("[voice] speakers: {e:#}");
                            sh.buf.lock().clear(); // nothing to play it on: don't let it pile up
                        }
                    }
                } else if !has_sound && stream.is_some()
                    && sh.last_sound.lock().elapsed().as_secs_f32() > *sh.idle_close.lock() {
                    stream = None; // let the device go
                    sh.level.store(0f32.to_bits(), Ordering::Relaxed);
                }
            }
        })?;
        Ok(Arc::new(Self { shared }))
    }
}

impl Player for Speakers {
    fn push(&self, audio: Vec<f32>) {
        let audio = resample(&audio, self.shared.rate);
        self.shared.buf.lock().extend(audio);
        self.shared.wake.notify_one();
    }
    fn clear(&self) {
        self.shared.buf.lock().clear();
        self.shared.level.store(0f32.to_bits(), Ordering::Relaxed);
    }
    fn busy(&self) -> bool {
        !self.shared.buf.lock().is_empty()
    }
    fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }
    fn close_if_idle(&self, seconds: f32) {
        *self.shared.idle_close.lock() = seconds;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(samples: Vec<f32>) -> Shared {
        Shared {
            buf: Mutex::new(samples.into()), wake: Condvar::new(), level: AtomicU32::new(0),
            last_sound: Mutex::new(Instant::now() - Duration::from_secs(60)), idle_close: Mutex::new(3.0), rate: 48000,
        }
    }

    #[test]
    fn the_device_callback_plays_the_queue() {
        let sh = shared(vec![0.5; 1000]);
        let mut out = vec![0i16; 2 * 600]; // stereo, 600 frames
        fill(&mut out, 2, &sh);
        assert_eq!(sh.buf.lock().len(), 400, "600 frames taken");
        assert_eq!(out[0], out[1], "the same sound on both sides");
        assert!(out[0] > 16000, "0.5 as 16-bit: {}", out[0]);
        let level = f32::from_bits(sh.level.load(Ordering::Relaxed));
        assert!((level - 0.4).abs() < 1e-6, "loud sound: the orb level jumps ({level})");
        assert!(sh.last_sound.lock().elapsed() < Duration::from_secs(1));
        let mut out = vec![0f32; 600];
        fill(&mut out, 1, &sh); // 400 left, then silence
        assert_eq!(out[399], 0.5);
        assert_eq!(out[400], 0.0);
        assert!(sh.buf.lock().is_empty());
        for _ in 0..40 {
            fill(&mut out, 1, &sh);
        }
        assert_eq!(f32::from_bits(sh.level.load(Ordering::Relaxed)), 0.0, "the level falls back to zero in silence");
    }

    #[test]
    fn resampling_keeps_the_duration() {
        let x: Vec<f32> = (0..22050).map(|i| (i as f32 / 100.0).sin()).collect();
        assert_eq!(resample(&x, 48000).len(), 48000);
        assert_eq!(resample(&x, 44100).len(), 44100);
        assert_eq!(resample(&x, 22050), x);
    }
}
