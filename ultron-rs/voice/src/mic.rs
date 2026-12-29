//! The microphone (cpal: WASAPI on Windows), as Ultron's ears want it: mono, 16 kHz, 30 ms frames.
//!
//! Windows' shared mode gives the device's own rate (usually 48 kHz), so the sound is mixed down to one channel
//! and resampled with a band-limited (windowed-sinc) filter. One thread owns the device while someone listens.
use anyhow::{anyhow, Context as _};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;
use ultron_core::listen::{Frames, Mic, FRAME, SR};

/// Any rate -> 16 kHz, streaming. Each output sample is the input seen through a low-pass (7.2 kHz) sinc.
pub struct Resampler {
    step: f64, // input samples per output sample
    buf: Vec<f32>,
    pos: f64,
    half: usize,
    table: Vec<f32>,
}

const PHASES: usize = 64;

impl Resampler {
    pub fn new(from: u32) -> Self {
        let step = from as f64 / SR as f64;
        let fc = 0.45 / step.max(1.0); // cut-off, in cycles per input sample
        let half = ((8.0 * step).ceil() as usize).max(8);
        let n = 2 * half * PHASES + 1;
        let table = (0..n)
            .map(|i| {
                let x = i as f64 / PHASES as f64 - half as f64;
                let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * 2.0 * fc * x).sin() / (std::f64::consts::PI * 2.0 * fc * x) };
                let w = x / half as f64; // Blackman over [-1, 1]
                let blackman = 0.42 + 0.5 * (std::f64::consts::PI * w).cos() + 0.08 * (2.0 * std::f64::consts::PI * w).cos();
                (2.0 * fc * sinc * blackman) as f32
            })
            .collect();
        Self { step, buf: Vec::new(), pos: half as f64, half, table }
    }

    fn kernel(&self, x: f64) -> f32 {
        let t = (x + self.half as f64) * PHASES as f64;
        let i = t.floor();
        if i < 0.0 || i as usize + 1 >= self.table.len() {
            return 0.0;
        }
        let (k, f) = (i as usize, (t - i) as f32);
        self.table[k] + (self.table[k + 1] - self.table[k]) * f
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.step == 1.0 {
            return input.to_vec();
        }
        self.buf.extend_from_slice(input);
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        while self.pos + (self.half as f64) + 1.0 < self.buf.len() as f64 {
            let c = self.pos.floor() as usize;
            let mut acc = 0.0f32;
            for k in c + 1 - self.half..=c + self.half {
                acc += self.buf[k] * self.kernel(self.pos - k as f64);
            }
            out.push(acc);
            self.pos += self.step;
        }
        let drop = (self.pos.floor() as usize).saturating_sub(self.half);
        self.buf.drain(..drop);
        self.pos -= drop as f64;
        out
    }
}

/// The microphone set in settings.yaml (listen.device): its name, part of it, or its number; none = the default.
pub struct Microphone {
    pub device: Option<String>,
}

fn pick(device: Option<&str>) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();
    let Some(want) = device.map(str::trim).filter(|d| !d.is_empty() && *d != "null") else {
        return host.default_input_device().context("no microphone found");
    };
    let devices: Vec<cpal::Device> = host.input_devices().context("no microphone found")?.collect();
    let name = |d: &cpal::Device| d.description().map(|x| x.name().to_string()).unwrap_or_default();
    if let Ok(i) = want.parse::<usize>() {
        return devices.into_iter().nth(i).ok_or_else(|| anyhow!("no microphone number {i}"));
    }
    let low = want.to_lowercase();
    devices.into_iter().find(|d| name(d).to_lowercase().contains(&low)).ok_or_else(|| anyhow!("no microphone called {want:?}"))
}

/// Names of the microphones Windows knows (for --check-ears).
pub fn names() -> Vec<String> {
    cpal::default_host().input_devices().map(|ds| ds.filter_map(|d| d.description().ok().map(|x| x.name().to_string())).collect()).unwrap_or_default()
}

struct Stream {
    rx: Receiver<Vec<f32>>,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    resampler: Resampler,
    pending: Vec<f32>,
    ready: std::collections::VecDeque<Vec<f32>>,
    /// half seconds without any sound from the device
    nothing: u32,
}

impl Iterator for Stream {
    type Item = Vec<f32>;
    fn next(&mut self) -> Option<Vec<f32>> {
        loop {
            if let Some(f) = self.ready.pop_front() {
                return Some(f);
            }
            if self.stop.load(Ordering::SeqCst) {
                return None;
            }
            match self.rx.recv_timeout(Duration::from_millis(500)) {
                Ok(chunk) => {
                    self.nothing = 0;
                    self.pending.extend(self.resampler.process(&chunk));
                    while self.pending.len() >= FRAME {
                        self.ready.push_back(self.pending.drain(..FRAME).collect());
                    }
                }
                // (waiting on would leave the dashboard at "Recording…" for ever)
                Err(RecvTimeoutError::Timeout) if self.nothing < 8 => self.nothing += 1,
                Err(RecvTimeoutError::Timeout) => {
                    println!("[mic] the microphone sends nothing");
                    return None;
                }
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

fn build<T: SizedSample>(device: &cpal::Device, config: &cpal::StreamConfig, tx: std::sync::mpsc::Sender<Vec<f32>>) -> anyhow::Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let stream = device.build_input_stream(
        config.clone(),
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mono: Vec<f32> = data.chunks(channels.max(1))
                .map(|f| f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / f.len() as f32)
                .collect();
            let _ = tx.send(mono);
        },
        |e| eprintln!("[listen] microphone: {e}"),
        None,
    )?;
    Ok(stream)
}

impl Mic for Microphone {
    fn comes_back(&self) -> bool {
        true
    }

    fn open(&self, stop: Arc<AtomicBool>) -> anyhow::Result<Frames> {
        let (tx, rx) = channel::<Vec<f32>>();
        let (ready_tx, ready_rx) = channel::<anyhow::Result<u32>>();
        let done = Arc::new(AtomicBool::new(false));
        let (s, d) = (stop.clone(), done.clone());
        let device = self.device.clone();
        std::thread::Builder::new().name("microphone".into()).spawn(move || {
            let opened = (|| -> anyhow::Result<(cpal::Stream, u32)> {
                let dev = pick(device.as_deref())?;
                let supported = dev.default_input_config().context("the microphone can't be opened")?;
                let (format, config) = (supported.sample_format(), supported.config());
                let stream = match format {
                    SampleFormat::F32 => build::<f32>(&dev, &config, tx)?,
                    SampleFormat::I16 => build::<i16>(&dev, &config, tx)?,
                    SampleFormat::U16 => build::<u16>(&dev, &config, tx)?,
                    SampleFormat::I32 => build::<i32>(&dev, &config, tx)?,
                    other => anyhow::bail!("the microphone gives {other:?} samples"),
                };
                stream.play().context("the microphone can't start (privacy settings?)")?;
                Ok((stream, config.sample_rate))
            })();
            match opened {
                Ok((stream, rate)) => {
                    let _ = ready_tx.send(Ok(rate));
                    while !s.load(Ordering::SeqCst) && !d.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(stream); // let the device go
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })?;
        let rate = ready_rx.recv_timeout(Duration::from_secs(10)).map_err(|_| anyhow!("the microphone didn't answer"))??;
        Ok(Box::new(Stream { rx, stop, done, resampler: Resampler::new(rate), pending: Vec::new(), nothing: 0, ready: Default::default() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin()).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn speech_passes_and_too_high_is_removed() {
        for rate in [48000, 44100, 32000, 22050] {
            // in pieces, as the device delivers it
            let resample = |x: &[f32]| { let mut r = Resampler::new(rate); x.chunks(441).flat_map(|c| r.process(c)).collect::<Vec<f32>>() };
            let out = resample(&tone(rate, 440.0, 1.0));
            assert!((out.len() as i64 - SR as i64).abs() < 40, "{rate}: {} samples for one second", out.len());
            let mid = &out[2000..14000];
            assert!((rms(mid) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01, "{rate}: 440 Hz keeps its loudness ({})", rms(mid));
            // the 440 Hz tone comes out as 440 Hz: compare with a clean 16 kHz tone (best alignment)
            let want = tone(SR as u32, 440.0, 1.0);
            let best = (0..40).map(|lag| mid.iter().zip(&want[2000 - 20 + lag..]).map(|(a, b)| a * b).sum::<f32>() / mid.len() as f32).fold(0.0, f32::max);
            assert!(best > 0.49, "{rate}: the shape is kept ({best})");
            if rate > 20000 {
                let high = resample(&tone(rate, 9500.0, 1.0));
                assert!(rms(&high[2000..14000]) < 0.02, "{rate}: 9.5 kHz must not fold back into speech ({})", rms(&high[2000..14000]));
            }
        }
        let mut same = Resampler::new(16000);
        assert_eq!(same.process(&[0.1, 0.2]), vec![0.1, 0.2]);
    }
}
