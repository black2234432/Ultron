//! Pictures and videos from words, on this PC's processor (no graphics card, no internet).
//! Pictures: DreamShaper 8 + Hyper-SD, 4 steps, 512x512. Videos: DreamShaper 8 + AnimateDiff-Lightning, 2 steps for the
//! first 16 frames, from the words (more movement) or from a picture (one step: the same picture comes to life), then one
//! step for every 12 more, which go on from the last ones. Real-ESRGAN makes everything twice as large and sharp, and RIFE
//! finds what moved between two frames, for 24 a second. Each model is in a few pieces that run one after the other, so
//! that 8 GB of memory is enough. Used by core/src/picture.rs; the sound: sound.rs.
use crate::onnx::lean;
use crate::sculptor::{e, noise, read, run};
use anyhow::{bail, Context as _};
use image::RgbImage;
use ort::session::Session;
use ort::value::{DynValue, Tensor};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use ultron_core::film::{self, Film};
use ultron_core::picture::{keys, Job, FPS, FRAMES, IMAGE, KNOWN, SHARP, SMOOTH, VIDEO};
use ultron_core::sculptor::VAE;

/// The step it starts at from a picture, or to go on (later: closer to the picture, less movement), and how much closer
/// the camera comes in 16 frames.
const START: usize = 649;
const CLOSER: f64 = 0.12;
/// Frames of the file for each one of the model's: 24 a second. A GIF: 16.
const EACH: usize = 3;
const EACH_GIF: usize = 2;

/// Handed to `ultron_core::picture` by the desktop app.
pub fn make(job: &Job) -> anyhow::Result<Vec<f32>> {
    let words = read(job.sculptor, job.words, job.threads)?;
    if job.stop.now() { bail!("cancelled") }
    if job.video {
        let clean = dream(job, words)?;
        // the sound first: what it needs in memory is given back before the frames
        let sound = match job.sound {
            Some(w) => Some(crate::sound::make(job.dir, w, job.seconds as f32, job.seed, job.threads, job.stop)?),
            None => None,
        };
        show(job, &clean, sound)?;
        Ok(vec![])
    } else {
        let clean = draw(job, words)?;
        let im = {
            let mut vae = crate::onnx::session(&job.sculptor.join(VAE), job.threads)?;
            Plane::of(&decode(&mut vae, clean.clone())?, 512, 512)
        };
        if job.stop.now() { bail!("cancelled") }
        let big = im.sharper(&mut lean(&job.dir.join(SHARP), job.threads)?)?;
        RgbImage::from_raw(big.w as u32, big.h as u32, big.bytes()).context("nothing came out")?.save(job.out)?;
        Ok(clean)
    }
}

/// Numbers from 0 to 1 (or movements) for each point: [channels, h, w].
struct Plane { v: Vec<f32>, w: usize, h: usize }
impl Plane {
    /// The top left part of a picture.
    fn of(im: &RgbImage, w: usize, h: usize) -> Self {
        let mut v = vec![0.0; 3 * w * h];
        for y in 0..h { for x in 0..w { for c in 0..3 { v[(c * h + y) * w + x] = im.get_pixel(x as u32, y as u32).0[c] as f32 / 255.0 } } }
        Self { v, w, h }
    }
    fn bytes(&self) -> Vec<u8> {
        let n = self.w * self.h;
        (0..n * 3).map(|i| (self.v[i % 3 * n + i / 3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect()
    }
    /// Twice as large.
    fn sharper(&self, model: &mut Session) -> anyhow::Result<Self> {
        let v = run(model, vec![("x", Tensor::from_array(([1, 3, self.h, self.w], self.v.clone())).map_err(e)?.into_dyn())], "y")?;
        if v.len() != self.v.len() * 4 || v.iter().any(|v| !v.is_finite()) { bail!("nothing came out") }
        Ok(Self { v, w: self.w * 2, h: self.h * 2 })
    }
    /// All the channels at a point between the points; outside, what is at the edge.
    fn at<const N: usize>(&self, x: f32, y: f32) -> [f32; N] {
        let (x, y) = (x.clamp(0.0, (self.w - 1) as f32), y.clamp(0.0, (self.h - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1, fx, fy) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1), x.fract(), y.fract());
        std::array::from_fn(|c| {
            let g = |x: usize, y: usize| self.v[(c * self.h + y) * self.w + x];
            (g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx) * (1.0 - fy) + (g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx) * fy
        })
    }
}

/// What moved between two frames: for each point where it was in the first and in the second (x, y, x, y), and how much
/// of the first is seen there.
fn moved(model: &mut Session, a: &Plane, b: &Plane) -> anyhow::Result<Plane> {
    let both: Vec<f32> = a.v.iter().chain(&b.v).copied().collect();
    let v = run(model, vec![("x", Tensor::from_array(([1, 6, a.h, a.w], both)).map_err(e)?.into_dyn())], "y")?;
    if v.len() != 5 * a.w * a.h { bail!("nothing came out") }
    Ok(Plane { v, w: a.w, h: a.h })
}

/// The frame at `t` (0 to 1) between two, as bytes. `by` can be smaller than they are.
fn between(a: &Plane, b: &Plane, by: &Plane, t: f32, threads: usize) -> Vec<u8> {
    let times = a.w as f32 / by.w as f32;
    let mut out = vec![0u8; a.w * a.h * 3];
    let rows = a.h.div_ceil(threads.max(1));
    std::thread::scope(|s| {
        for (part, out) in out.chunks_mut(rows * a.w * 3).enumerate() {
            s.spawn(move || for (i, p) in out.chunks_exact_mut(3).enumerate() {
                let (x, y) = ((i % a.w) as f32, (part * rows + i / a.w) as f32);
                let [ax, ay, bx, by_, k] = by.at::<5>((x + 0.5) / times - 0.5, (y + 0.5) / times - 0.5);
                let (ta, tb) = (2.0 * t * times, 2.0 * (1.0 - t) * times);
                let (a, b) = (a.at::<3>(x + ax * ta, y + ay * ta), b.at::<3>(x + bx * tb, y + by_ * tb));
                let (ka, kb) = (k * (1.0 - t), (1.0 - k) * t);
                let k = if ka + kb > 1e-6 { ka / (ka + kb) } else { 1.0 - t };
                for c in 0..3 { p[c] = ((a[c] * k + b[c] * (1.0 - k)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }
            });
        }
    });
    out
}

/// The small frames -> the file.
fn show(job: &Job, clean: &[f32], sound: Option<Vec<f32>>) -> anyhow::Result<()> {
    let (w, h) = job.shape.size();
    let (sw, sh, gif) = (w / 8, h / 8, job.out.extension().is_some_and(|e| e == "gif"));
    let n = clean.len() / (4 * sw * sh);
    let each = if gif { EACH_GIF } else { EACH };
    let mut vae = crate::onnx::session(&job.sculptor.join(VAE), job.threads)?;
    let mut smooth = lean(&job.dir.join(SMOOTH), job.threads)?;
    let mut sharp = if gif { None } else { Some(lean(&job.dir.join(SHARP), job.threads)?) };
    let mut film = if gif { None } else { Some(Film::new(w * 2, h * 2, (FPS * each) as u32)?) };
    let mut still = vec![];
    let mut put = |f: Vec<u8>| match &mut film {
        Some(m) => m.add(&f),
        None => { still.push(f); Ok(()) }
    };
    let mut before: Option<(Plane, Plane)> = None;
    for f in 0..n {
        if job.stop.now() { bail!("cancelled") }
        // the decoder wants a square: the last line and the last column are repeated
        let square = (0..4 * 64 * 64).map(|i| {
            let (c, y, x) = (i / 4096, (i / 64 % 64).min(sh - 1), (i % 64).min(sw - 1));
            clean[((c * n + f) * sh + y) * sw + x]
        }).collect();
        let small = Plane::of(&decode(&mut vae, square)?, w, h);
        let big = match &mut sharp { Some(s) => small.sharper(s)?, None => Plane { v: small.v.clone(), w, h } };
        if let Some((s, b)) = &before {
            let by = moved(&mut smooth, s, &small)?;
            put(b.bytes())?;
            for i in 1..each { put(between(b, &big, &by, i as f32 / each as f32, job.threads))? }
        }
        before = Some((small, big));
    }
    // the very last one isn't shown: so many seconds, exactly
    match film {
        Some(m) => m.save(job.out, sound.as_deref().map(|s| (s, ultron_core::sound::RATE))),
        None => film::gif(job.out, still, w, h, (100 / (FPS * EACH_GIF)) as u16),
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

/// A video, still small: [4, frames, tall, wide].
fn dream(job: &Job, words: Vec<f32>) -> anyhow::Result<Vec<f32>> {
    let sigma = |s: usize| ((1.0 - left(s, true)) / left(s, true)).sqrt();
    let (w, h) = job.shape.size();
    let (w, h, n) = (w / 8, h / 8, keys(job.seconds));
    let one = w * h;
    let mut model = Pieces::open(job.dir, &format!("{VIDEO}{}", job.shape.graphs()), job.threads, false)?;
    let mut steps = |mut x: Vec<f64>, steps: &[(usize, f64, f64)]| -> anyhow::Result<Vec<f32>> {
        for &(step, now, next) in steps {
            let small: Vec<f32> = x.iter().map(|x| (x / (now * now + 1.0).sqrt()) as f32).collect();
            let guess = model.guess(&[1, 4, FRAMES, h, w], &small, step, &words, job)?;
            x.iter_mut().zip(guess).for_each(|(x, g)| *x += (next - now) * g as f64);
        }
        if x.iter().any(|x| !x.is_finite()) { bail!("nothing came out") }
        Ok(x.into_iter().map(|x| x as f32).collect())
    };
    let grain = |part: usize, sigma: f64| noise(job.seed.wrapping_add(part as u64 * 7919), 4 * FRAMES * one).into_iter().map(move |n| n as f64 * sigma);
    let on = [(START, sigma(START), 0.0)];
    let first = match job.start {
        Some(p) => {
            if p.len() != 4 * 64 * 64 { bail!("that picture can't move") }
            let x = grain(0, on[0].1).enumerate().map(|(i, x)| x + closer(&p[i / (FRAMES * one) * 4096..][..4096], (64, 64), (w, h), i / one % FRAMES, i / w % h, i % w)).collect();
            steps(x, &on)?
        }
        None => steps(grain(0, sigma(999)).collect(), &[(999, sigma(999), sigma(499)), (499, sigma(499), 0.0)])?,
    };
    // [frame][channel][points], so that more can be added at the end
    let turn = |v: &[f32], n: usize| -> Vec<f32> { (0..n * 4 * one).map(|i| v[((i / one % 4) * n + i / (4 * one)) * one + i % one]).collect() };
    let mut all = turn(&first, FRAMES);
    let look = looks(&all, one);
    let mut part = 1;
    while all.len() / (4 * one) < n {
        let known = all.len() - KNOWN * 4 * one;
        let last = all[all.len() - 4 * one..].to_vec();
        let x = grain(part, on[0].1).enumerate().map(|(i, x)| {
            let (c, f, p) = (i / (FRAMES * one), i / one % FRAMES, i % one);
            x + if f < KNOWN { all[known + (f * 4 + c) * one + p] as f64 } else { closer(&last[c * one..][..one], (w, h), (w, h), f + 1 - KNOWN, p / w, p % w) }
        }).collect();
        let mut new = turn(&steps(x, &on)?, FRAMES);
        same_looks(&mut new, look, one);
        // it takes over in the middle of the frames both have: a fade would show two pictures at once, and what
        // `moved` finds between the two makes the change a movement
        all.truncate(known + KNOWN / 2 * 4 * one);
        all.extend(&new[KNOWN / 2 * 4 * one..]);
        part += 1;
    }
    all.truncate(n * 4 * one);
    Ok((0..all.len()).map(|i| all[((i / one % n) * 4 + i / (n * one)) * one + i % one]).collect())
}

/// The average and the contrast of each of the four channels.
fn looks(v: &[f32], one: usize) -> [(f32, f32); 4] {
    std::array::from_fn(|c| {
        let all = || v.chunks_exact(4 * one).flat_map(|f| &f[c * one..][..one]);
        let n = (v.len() / 4) as f32;
        let m = all().sum::<f32>() / n;
        (m, (all().map(|v| (v - m) * (v - m)).sum::<f32>() / n).sqrt())
    })
}
/// Each part adds a little contrast: without this a long video would end up garish.
fn same_looks(v: &mut [f32], look: [(f32, f32); 4], one: usize) {
    let now = looks(v, one);
    for (i, v) in v.iter_mut().enumerate() {
        let c = i / one % 4;
        // the light may change on the way, the contrast little
        *v = (*v - now[c].0) * (look[c].1 / now[c].1.max(1e-6)).clamp(0.8, 1.05) + now[c].0;
    }
}

/// A point of a picture (`from`: its size) in this frame, as the camera slowly comes closer. The frame shows the middle of it.
fn closer(p: &[f32], from: (usize, usize), to: (usize, usize), frame: usize, y: usize, x: usize) -> f64 {
    let zoom = 1.0 + CLOSER * frame as f64 / (FRAMES - 1) as f64;
    let at = |v: usize, to: usize, from: usize| {
        let v = ((v as f64 - (to - 1) as f64 / 2.0) / zoom + (from - 1) as f64 / 2.0).clamp(0.0, (from - 1) as f64 - 1e-3);
        (v as usize, v.fract())
    };
    let ((y, fy), (x, fx)) = (at(y, to.1, from.1), at(x, to.0, from.0));
    let g = |a: usize, b: usize| p[(y + a) * from.0 + x + b] as f64;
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
    use super::*;

    #[test]
    fn the_camera_comes_closer() {
        let p: Vec<f32> = (0..4096).map(|i| (i % 64) as f32).collect();
        let see = |p: &[f32], f, y, x| closer(p, (64, 64), (64, 40), f, y, x);
        // the first frame is the middle of the picture; the last one is wider
        assert!((see(&p, 0, 0, 10) - 10.0).abs() < 1e-9 && (see(&p, 15, 20, 0) - (31.5 - 31.5 / 1.12)).abs() < 1e-6);
        let tall: Vec<f32> = (0..4096).map(|i| (i / 64) as f32).collect();
        assert!((see(&tall, 0, 0, 5) - 12.0).abs() < 1e-9 && see(&tall, 0, 39, 63) == 51.0);
        assert!((closer(&p, (64, 64), (40, 64), 0, 0, 0) - 12.0).abs() < 1e-9);
    }

    #[test]
    fn a_frame_between_two() {
        // a bright column that moves 8 points to the right in the large frames (4 in the small ones)
        let col = |at: usize| Plane { v: (0..3 * 32 * 16).map(|i| ((i % 32) / 2 == at / 2) as u8 as f32).collect(), w: 32, h: 16 };
        let (a, b) = (col(8), col(16));
        // half of the way back to the first, half of the way on to the second
        let by = Plane { v: (0..5 * 16 * 8).map(|i| [-2.0, 0.0, 2.0, 0.0, 0.5][i / 128]).collect(), w: 16, h: 8 };
        for threads in [1, 3] {
            let mid = between(&a, &b, &by, 0.5, threads);
            let row: Vec<u8> = (0..32).map(|x| mid[(5 * 32 + x) * 3]).collect();
            assert!(row[12] == 255 && row[13] == 255 && row.iter().filter(|v| **v > 0).count() == 2, "{row:?}");
        }
        assert_eq!(between(&a, &b, &by, 0.0, 2), a.bytes());
    }

    #[test]
    fn a_long_video_keeps_its_looks() {
        let one = 6;
        let mut v: Vec<f32> = (0..2 * 4 * one).map(|i| (i % 2) as f32 * 2.0 - 1.0 + (i / one % 4) as f32).collect();
        let first = looks(&v, one);
        assert_eq!(first[3], (3.0, 1.0));
        v.iter_mut().for_each(|v| *v *= 1.1);
        same_looks(&mut v, first, one);
        assert!((looks(&v, one)[3].1 - 1.0).abs() < 1e-5 && (looks(&v, one)[3].0 - 3.3).abs() < 1e-5);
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
