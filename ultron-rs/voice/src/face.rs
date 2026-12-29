//! Face ID's eyes: finds the face in a camera picture (YuNet), its 468 points (MediaPipe's face mesh), whether it looks
//! like a photo or a screen (MiniFASNet), and whose it is (SFace). Everything on this PC's processor.
//! What is done with all that: core/src/faceid.rs.
use crate::onnx::session;
use crate::sculptor::e;
use anyhow::{bail, Context as _};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use ultron_core::faceid::{Eyes, Frame, Look, Parts};

/// The files, in models\faceid.
pub const FIND: &str = "face_detection_yunet_2023mar.onnx";
pub const POINTS: &str = "face_landmarks_detector.onnx";
pub const LIVE: &str = "minifasnet_v2.onnx";
pub const WHO: &str = "face_recognition_sface_2021dec.onnx";

/// The picture YuNet looks at, and how sure it must be.
const SIDE: usize = 640;
const SURE: f32 = 0.7;
/// Where the eyes, the nose and the corners of the mouth go in the 112x112 picture SFace reads.
const PLACES: [[f32; 2]; 5] = [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];

pub struct Reader { find: Session, mesh: Session, real: Session, who: Session }

/// A part of a picture as `w` x `h` points: `m` says where each of them is in the picture (x = a*u + b*v + c, y = d*u + e*v + f).
fn part(im: &Frame, m: [f32; 6], w: usize, h: usize) -> Vec<[f32; 3]> {
    // smaller than in the picture: the mean of several points for each one
    let n = (m[0].hypot(m[3]).max(m[1].hypot(m[4])).round() as usize).clamp(1, 6);
    let at = |x: f32, y: f32| -> [f32; 3] {
        if x < -0.5 || y < -0.5 || x > im.w as f32 - 0.5 || y > im.h as f32 - 0.5 { return [0.0; 3] }
        let (x, y) = (x.clamp(0.0, im.w as f32 - 1.0), y.clamp(0.0, im.h as f32 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1, fx, fy) = ((x0 + 1).min(im.w - 1), (y0 + 1).min(im.h - 1), x - x0 as f32, y - y0 as f32);
        let p = |x: usize, y: usize, c: usize| im.rgb[(y * im.w + x) * 3 + c] as f32;
        std::array::from_fn(|c| (p(x0, y0, c) * (1.0 - fx) + p(x1, y0, c) * fx) * (1.0 - fy) + (p(x0, y1, c) * (1.0 - fx) + p(x1, y1, c) * fx) * fy)
    };
    let mut out = Vec::with_capacity(w * h);
    for v in 0..h {
        for u in 0..w {
            let mut s = [0.0; 3];
            for j in 0..n {
                for i in 0..n {
                    let (u, v) = (u as f32 + (i as f32 + 0.5) / n as f32 - 0.5, v as f32 + (j as f32 + 0.5) / n as f32 - 0.5);
                    let p = at(m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]);
                    for c in 0..3 { s[c] += p[c] }
                }
            }
            out.push(s.map(|c| c / (n * n) as f32));
        }
    }
    out
}

/// [1, 3, h, w]: each colour apart, in this order.
fn planes(p: &[[f32; 3]], order: [usize; 3], by: f32) -> Vec<f32> {
    order.iter().flat_map(|c| p.iter().map(move |p| p[*c] * by)).collect()
}

fn run(s: &mut Session, shape: [usize; 4], v: Vec<f32>) -> anyhow::Result<Vec<(String, Vec<f32>)>> {
    let out = s.run(ort::inputs![Tensor::from_array((shape, v)).map_err(e)?]).map_err(e)?;
    out.iter().map(|(n, v)| Ok((n.to_string(), v.try_extract_tensor::<f32>().map_err(e)?.1.to_vec()))).collect()
}

/// The turn, size and place that bring `from` closest to `to`: x' = a*x - b*y + c, y' = b*x + a*y + d.
fn closest(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let mean = |p: &[[f32; 2]; 5]| [0, 1].map(|i| p.iter().map(|p| p[i]).sum::<f32>() / 5.0);
    let (f, t) = (mean(from), mean(to));
    let (mut a, mut b, mut n) = (0.0, 0.0, 0.0);
    for (p, q) in from.iter().zip(to) {
        let (x, y, u, v) = (p[0] - f[0], p[1] - f[1], q[0] - t[0], q[1] - t[1]);
        a += x * u + y * v;
        b += x * v - y * u;
        n += x * x + y * y;
    }
    let (a, b) = (a / n, b / n);
    [a, b, t[0] - a * f[0] + b * f[1], t[1] - b * f[0] - a * f[1]]
}

struct Found { score: f32, at: [f32; 4], five: [[f32; 2]; 5] }

impl Reader {
    pub fn load(dir: &Path, threads: usize) -> anyhow::Result<Self> {
        let s = |n: &str| session(&dir.join(n), threads);
        Ok(Self { find: s(FIND)?, mesh: s(POINTS)?, real: s(LIVE)?, who: s(WHO)? })
    }

    /// The faces in the picture, the largest first.
    fn find(&mut self, im: &Frame) -> anyhow::Result<Vec<Found>> {
        let k = im.w.max(im.h) as f32 / SIDE as f32;
        let p = part(im, [k, 0.0, 0.5 * k - 0.5, 0.0, k, 0.5 * k - 0.5], SIDE, SIDE);
        let out = run(&mut self.find, [1, 3, SIDE, SIDE], planes(&p, [2, 1, 0], 1.0))?;
        let get = |n: String| out.iter().find(|o| o.0 == n).map(|o| &o.1).with_context(|| format!("no {n}"));
        let mut all: Vec<Found> = vec![];
        for step in [8usize, 16, 32] {
            let (cls, obj, bx, kps) = (get(format!("cls_{step}"))?, get(format!("obj_{step}"))?, get(format!("bbox_{step}"))?, get(format!("kps_{step}"))?);
            let (n, s) = (SIDE / step, step as f32);
            for i in 0..n * n {
                let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
                if score < SURE { continue }
                let (c, r) = ((i % n) as f32, (i / n) as f32);
                let (w, h) = (bx[i * 4 + 2].exp() * s * k, bx[i * 4 + 3].exp() * s * k);
                let (x, y) = ((c + bx[i * 4]) * s * k, (r + bx[i * 4 + 1]) * s * k);
                all.push(Found { score, at: [x - w / 2.0, y - h / 2.0, w, h],
                    five: std::array::from_fn(|j| [(kps[i * 10 + j * 2] + c) * s * k, (kps[i * 10 + j * 2 + 1] + r) * s * k]) });
            }
        }
        all.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut keep: Vec<Found> = vec![];
        for f in all {
            let same = |g: &Found| {
                let w = (f.at[0] + f.at[2]).min(g.at[0] + g.at[2]) - f.at[0].max(g.at[0]);
                let h = (f.at[1] + f.at[3]).min(g.at[1] + g.at[3]) - f.at[1].max(g.at[1]);
                let both = w.max(0.0) * h.max(0.0);
                both / (f.at[2] * f.at[3] + g.at[2] * g.at[3] - both) > 0.3
            };
            if !keep.iter().any(same) { keep.push(f) }
        }
        keep.sort_by(|a, b| (b.at[2] * b.at[3]).total_cmp(&(a.at[2] * a.at[3])));
        Ok(keep)
    }
}

impl Reader {
    /// The 478 points (x, y, depth) of the face in a picture of 256x256.
    fn points(&mut self, p: &[[f32; 3]]) -> anyhow::Result<Vec<f32>> {
        let out = run(&mut self.mesh, [1, 256, 256, 3], p.iter().flatten().map(|v| v / 255.0).collect())?;
        Ok(out.into_iter().find(|o| o.1.len() == 1434).context("no points")?.1)
    }
}

impl Eyes for Reader {
    /// The face in front of the camera (the largest).
    fn look(&mut self, im: &Frame) -> anyhow::Result<Option<Look>> {
        if im.rgb.len() != im.w * im.h * 3 || im.w < 64 || im.h < 64 { bail!("not a picture") }
        let faces = self.find(im)?;
        let Some(f) = faces.first() else { return Ok(None) };
        let [x, y, w, h] = f.at;
        // the points: a square around the face, turned so that the eyes are level
        let (r, l) = (f.five[0], f.five[1]);
        let turn = (l[1] - r[1]).atan2(l[0] - r[0]);
        let side = w.max(h) * 1.5;
        let (s, c, k) = (turn.sin(), turn.cos(), side / 256.0);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let m = [c * k, -s * k, cx - 128.0 * k * (c - s), s * k, c * k, cy - 128.0 * k * (s + c)];
        let p = part(im, m, 256, 256);
        let pts = self.points(&p)?;
        // the model draws both eyes nearly alike, even when one winks: each half of the face with its own mirror image
        // then shows how open its eye really is
        let mid = (pts[133 * 3] + pts[362 * 3]) / 2.0;
        let mut eyes = [0.0; 2];
        if (pts[3] - mid).abs() < 0.15 * (pts[454 * 3] - pts[234 * 3]).abs() {
            for (half, open) in eyes.iter_mut().enumerate() {
                let q: Vec<[f32; 3]> = (0..256 * 256).map(|i| {
                    let (x, y) = (i % 256, i / 256);
                    let other = if half == 0 { x as f32 > mid } else { (x as f32) < mid };
                    let x = if other { (2.0 * mid - x as f32).round().clamp(0.0, 255.0) as usize } else { x };
                    p[y * 256 + x]
                }).collect();
                let two: Vec<[f32; 2]> = self.points(&q)?.chunks(3).take(468).map(|p| [p[0], p[1]]).collect();
                *open = ultron_core::faceid::eyes(&two)[half];
            }
        }
        let points = pts.chunks(3).take(468).map(|p| [m[0] * p[0] + m[1] * p[1] + m[2], m[3] * p[0] + m[4] * p[1] + m[5]]).collect();
        // a photo, a screen? the face and what is around it, kept inside the picture
        let grow = 2.7f32.min((im.h as f32 - 1.0) / h).min((im.w as f32 - 1.0) / w);
        let (bw, bh) = (w * grow, h * grow);
        let left = (cx - bw / 2.0).clamp(0.0, (im.w as f32 - bw).max(0.0));
        let top = (cy - bh / 2.0).clamp(0.0, (im.h as f32 - bh).max(0.0));
        let (kx, ky) = (bw / 80.0, bh / 80.0);
        let p = part(im, [kx, 0.0, left + 0.5 * kx - 0.5, 0.0, ky, top + 0.5 * ky - 0.5], 80, 80);
        // (0 to 255, and the second class is "real", as in the program it was trained with)
        let r = run(&mut self.real, [1, 3, 80, 80], planes(&p, [2, 1, 0], 1.0))?.remove(0).1;
        let top = r.iter().copied().fold(f32::MIN, f32::max);
        let real = (r[1] - top).exp() / r.iter().map(|v| (v - top).exp()).sum::<f32>();
        // whose face
        let id = {
            let [a, b, c, d] = closest(&PLACES, &f.five);
            let p = part(im, [a, -b, c, b, a, d], 112, 112);
            let v = run(&mut self.who, [1, 3, 112, 112], planes(&p, [0, 1, 2], 1.0))?.remove(0).1;
            let n = v.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
            v.iter().map(|v| v / n).collect()
        };
        Ok(Some(Look { face: f.at, eyes: (eyes[0] > 0.0).then_some(eyes), points, real, id, faces: faces.iter().filter(|g| g.at[2] > f.at[2] * 0.5).count() }))
    }
}

/// The middle of the picture, 320x320, as a JPEG: what the dashboard shows.
fn small(im: &Frame) -> Vec<u8> {
    let side = im.w.min(im.h) as f32;
    let k = side / 320.0;
    let p = part(im, [k, 0.0, (im.w as f32 - side) / 2.0 + 0.5 * k - 0.5, 0.0, k, (im.h as f32 - side) / 2.0 + 0.5 * k - 0.5], 320, 320);
    let rgb: Vec<u8> = p.iter().flatten().map(|v| v.round() as u8).collect();
    let mut out = vec![];
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 72).encode(&rgb, 320, 320, image::ExtendedColorType::Rgb8);
    out
}

/// What Ultron needs for Face ID on this PC: its cameras and the models in models\faceid.
pub fn parts(root: &Path) -> Parts {
    let dir = root.join("models").join("faceid");
    let at = dir.clone();
    Parts {
        cameras: Box::new(ultron_core::camera::names),
        open: Box::new(ultron_core::camera::open),
        eyes: Box::new(move || Ok(Box::new(Reader::load(&dir, 2)?))),
        jpeg: Box::new(small),
        installed: Box::new(move || [FIND, POINTS, LIVE, WHO].iter().all(|f| at.join(f).is_file())),
    }
}

/// `ultron.exe --check-face`
pub fn check(root: &Path, camera: &str, say: &mut dyn FnMut(&str)) -> anyhow::Result<()> {
    let p = parts(root);
    let names = (p.cameras)();
    say(&format!("cameras: {}", if names.is_empty() { "none".into() } else { names.join(", ") }));
    if (p.installed)() {
        let t = std::time::Instant::now();
        let mut e = Reader::load(&root.join("models").join("faceid"), 2)?;
        say(&format!("models loaded in {} ms", t.elapsed().as_millis()));
        // a grey picture: nobody in it; then each of the other models on it
        let im = Frame { w: 640, h: 480, rgb: vec![128; 640 * 480 * 3] };
        let t = std::time::Instant::now();
        let faces = e.find(&im)?.len();
        run(&mut e.mesh, [1, 256, 256, 3], vec![0.5; 256 * 256 * 3])?;
        run(&mut e.real, [1, 3, 80, 80], vec![128.0; 3 * 80 * 80])?;
        run(&mut e.who, [1, 3, 112, 112], vec![128.0; 3 * 112 * 112])?;
        say(&format!("one picture read in {} ms, faces in an empty picture: {faces}", t.elapsed().as_millis()));
        let t = std::time::Instant::now();
        say(&format!("picture for the dashboard: {} bytes in {} ms", small(&im).len(), t.elapsed().as_millis()));
    } else {
        say("models: not downloaded yet");
    }
    let mut c = (p.open)(camera)?;
    let mut f = c.next()?;
    let t = std::time::Instant::now();
    for _ in 0..15 { f = c.next()?; }
    say(&format!("camera: {}x{}, {:.0} pictures a second, light {:.0} %", f.w, f.h, 15.0 / t.elapsed().as_secs_f64(), f.light() * 100.0));
    Ok(())
}
