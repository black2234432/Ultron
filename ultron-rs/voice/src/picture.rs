//! Pictures and short videos from words, on this PC's processor (no graphics card, no internet).
//! Pictures: DreamShaper 8 + Hyper-SD, 4 steps, 512x512. Videos: DreamShaper 8 + AnimateDiff-Lightning, 2 steps,
//! 16 frames of 512x320, from the words (more movement) or from a picture (one step: the same picture comes to life). Each model is in a few pieces that run one after the other, so that 8 GB of memory is enough.
//! Used by core/src/picture.rs.
use crate::onnx::lean;
use crate::sculptor::{e, noise, read, run};
use anyhow::{bail, Context as _};
use image::RgbImage;
use ort::session::Session;
use ort::value::{DynValue, Tensor};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use ultron_core::film;
use ultron_core::picture::{Job, IMAGE, VIDEO};
use ultron_core::sculptor::VAE;

const FRAMES: usize = 16;
/// The part of a square picture that a frame of the video is.
const TALL: usize = 40;
const FPS: u32 = 8;
/// From a picture: the step it starts at (later: closer to the picture, less movement), and how much closer the camera comes.
const START: usize = 649;
const CLOSER: f64 = 0.12;

/// Handed to `ultron_core::picture` by the desktop app.
pub fn make(job: &Job) -> anyhow::Result<Vec<f32>> {
    let words = read(job.sculptor, job.words, job.threads)?;
    if job.stop.now() { bail!("cancelled") }
    if job.video {
        let clean = dream(job, words)?;
        let one = 4 * TALL * 64;
        let mut frames = vec![];
        let mut vae = crate::onnx::session(&job.sculptor.join(VAE), job.threads)?;
        for f in 0..FRAMES {
            if job.stop.now() { bail!("cancelled") }
            // [4, frames, tall, 64] -> one frame, with its last line repeated below to make the square the decoder wants
            let square = (0..4 * 64 * 64).map(|i| {
                let (c, y, x) = (i / 4096, (i / 64 % 64).min(TALL - 1), i % 64);
                clean[c * FRAMES * TALL * 64 + f * TALL * 64 + y * 64 + x]
            }).collect();
            let mut im = decode(&mut vae, square)?.into_raw();
            im.truncate(512 * TALL * 8 * 3);
            frames.push(im);
        }
        debug_assert_eq!(clean.len(), one * FRAMES);
        film::save(job.out, &frames, 512, TALL * 8, FPS)?;
        Ok(vec![])
    } else {
        let clean = draw(job, words)?;
        let mut vae = crate::onnx::session(&job.sculptor.join(VAE), job.threads)?;
        decode(&mut vae, clean.clone())?.save(job.out)?;
        Ok(clean)
    }
}

/// How much of the picture is left at a step (0..1000), when noise is added evenly (`even`) or as Stable Diffusion does.
fn left(step: usize, even: bool) -> f64 {
    let (a, b) = (0.00085f64, 0.012f64);
    (0..=step).map(|i| {
        let t = i as f64 / 999.0;
        1.0 - if even { a + (b - a) * t } else { (a.sqrt() + (b.sqrt() - a.sqrt()) * t).powi(2) }
    }).product()
}

/// A picture, still small: [4, 64, 64].
fn draw(job: &Job, words: Vec<f32>) -> anyhow::Result<Vec<f32>> {
    const STEPS: [usize; 4] = [999, 749, 499, 249];
    let mut model = Pieces::open(job.dir, IMAGE, job.threads, true)?;
    let mut x = noise(job.seed, 4 * 64 * 64);
    for (i, step) in STEPS.iter().enumerate() {
        let guess = model.guess(&[1, 4, 64, 64], &x, *step, &words, job)?;
        let a = left(*step, false);
        let next = STEPS.get(i + 1).map_or(1.0, |s| left(*s, false));
        for (x, g) in x.iter_mut().zip(guess) {
            let clean = (*x as f64 - (1.0 - a).sqrt() * g as f64) / a.sqrt();
            *x = (next.sqrt() * clean + (1.0 - next).sqrt() * g as f64) as f32;
        }
    }
    Ok(x)
}

/// A video, still small: [4, 16, 40, 64].
fn dream(job: &Job, words: Vec<f32>) -> anyhow::Result<Vec<f32>> {
    let sigma = |s: usize| ((1.0 - left(s, true)) / left(s, true)).sqrt();
    let (from, steps) = match job.start {
        Some(p) => (Some(p), vec![(START, sigma(START), 0.0)]),
        None => (None, vec![(999, sigma(999), sigma(499)), (499, sigma(499), 0.0)]),
    };
    let mut model = Pieces::open(job.dir, VIDEO, job.threads, false)?;
    let mut x: Vec<f64> = noise(job.seed, 4 * FRAMES * TALL * 64).into_iter().map(|n| n as f64 * steps[0].1).collect();
    if let Some(p) = from {
        if p.len() != 4 * 64 * 64 { bail!("that picture can't move") }
        for (i, x) in x.iter_mut().enumerate() {
            *x += closer(&p[i / (FRAMES * TALL * 64) * 4096..][..4096], i / (TALL * 64) % FRAMES, i / 64 % TALL, i % 64);
        }
    }
    for (step, now, next) in steps {
        let small: Vec<f32> = x.iter().map(|x| (x / (now * now + 1.0).sqrt()) as f32).collect();
        let guess = model.guess(&[1, 4, FRAMES, TALL, 64], &small, step, &words, job)?;
        x.iter_mut().zip(guess).for_each(|(x, g)| *x += (next - now) * g as f64);
    }
    Ok(x.into_iter().map(|x| x as f32).collect())
}

/// A point of the picture in this frame, as the camera slowly comes closer.
fn closer(p: &[f32], frame: usize, y: usize, x: usize) -> f64 {
    let zoom = 1.0 + CLOSER * frame as f64 / (FRAMES - 1) as f64;
    let at = |v: usize, n: usize| {
        let v = ((v as f64 - (n - 1) as f64 / 2.0) / zoom + 31.5).clamp(0.0, 62.999);
        (v as usize, v.fract())
    };
    let ((y, fy), (x, fx)) = (at(y, TALL), at(x, 64));
    let g = |a: usize, b: usize| p[(y + a) * 64 + x + b] as f64;
    (g(0, 0) * (1.0 - fy) + g(1, 0) * fy) * (1.0 - fx) + (g(0, 1) * (1.0 - fy) + g(1, 1) * fy) * fx
}

/// TAESD: small -> 512x512.
fn decode(vae: &mut Session, small: Vec<f32>) -> anyhow::Result<RgbImage> {
    if small.iter().any(|v| !v.is_finite()) { bail!("nothing came out") }
    let p = run(vae, vec![("latent", Tensor::from_array(([1usize, 4, 64, 64], small)).map_err(e)?.into_dyn())], "image")?;
    Ok(RgbImage::from_fn(512, 512, |x, y| image::Rgb([0, 1, 2].map(|c| ((p[c * 512 * 512 + (y * 512 + x) as usize] / 2.0 + 0.5).clamp(0.0, 1.0) * 255.0) as u8))))
}

/// A model in pieces: name.0.onnx, name.1.onnx... What one leaves is what the next ones need.
struct Pieces {
    files: Vec<PathBuf>,
    /// kept in memory between two steps, or read again each time (a video needs the room)
    kept: Option<Vec<Session>>,
    threads: usize,
}
impl Pieces {
    fn open(dir: &Path, name: &str, threads: usize, keep: bool) -> anyhow::Result<Self> {
        let files: Vec<PathBuf> = (0..).map(|n| dir.join(format!("{name}.{n}.onnx"))).take_while(|f| f.is_file()).collect();
        if files.is_empty() { bail!("the painter isn't there") }
        let kept = if keep { Some(files.iter().map(|f| lean(f, threads)).collect::<anyhow::Result<_>>()?) } else { None };
        Ok(Self { files, kept, threads })
    }
    /// The noise the model sees in `x`.
    fn guess(&mut self, shape: &[usize], x: &[f32], step: usize, words: &[f32], job: &Job) -> anyhow::Result<Vec<f32>> {
        let t = |s: &[usize], v: Vec<f32>| anyhow::Ok(Tensor::from_array((s.to_vec(), v)).map_err(e)?.into_dyn());
        let mut have: HashMap<String, DynValue> = HashMap::from([("x".into(), t(shape, x.to_vec())?), ("t".into(), t(&[1], vec![step as f32])?), ("c".into(), t(&[1, 77, 768], words.to_vec())?)]);
        for i in 0..self.files.len() {
            if job.stop.now() { bail!("cancelled") }
            let mut fresh;
            let s = match &mut self.kept {
                Some(k) => &mut k[i],
                None => { fresh = lean(&self.files[i], self.threads)?; &mut fresh }
            };
            let mut give = vec![];
            for n in s.inputs() {
                let v = have.get(n.name()).with_context(|| format!("no {}", n.name()))?;
                give.push((n.name().to_string(), v.view()));
            }
            let made: Vec<(String, DynValue)> = s.run(give).map_err(e)?.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
            if i + 1 == self.files.len() {
                let (_, v) = made.into_iter().next().context("no answer")?;
                return Ok(v.try_extract_tensor::<f32>().map_err(e)?.1.to_vec());
            }
            have.extend(made);
        }
        bail!("no answer")
    }
}

#[cfg(test)]
mod tests {
    use super::{closer, left};

    #[test]
    fn the_camera_comes_closer() {
        let p: Vec<f32> = (0..4096).map(|i| (i % 64) as f32).collect();
        // the first frame is the middle of the picture; the last one is wider
        assert!((closer(&p, 0, 0, 10) - 10.0).abs() < 1e-9 && (closer(&p, 15, 20, 0) - (31.5 - 31.5 / 1.12)).abs() < 1e-6);
        let tall: Vec<f32> = (0..4096).map(|i| (i / 64) as f32).collect();
        assert!((closer(&tall, 0, 0, 5) - 12.0).abs() < 1e-9 && closer(&tall, 0, 39, 63) == 51.0);
    }

    #[test]
    fn noise_left_at_each_step() {
        // the numbers of diffusers' schedulers
        for (s, even, v) in [(999, false, 0.004660), (499, false, 0.277670), (999, true, 0.001579), (499, true, 0.161812)] {
            let got = left(s, even);
            assert!((got - v).abs() < v * 0.001, "{s} {even}: {got}");
        }
    }
}
