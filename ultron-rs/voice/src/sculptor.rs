//! The sculptor: words or a photo -> a coloured 3D model, on this PC's processor (no graphics card, no internet).
//! Words are first drawn (SDXS, one step), the thing is cut out of its background (U2-Net small), and TripoSR
//! works out its shape, the hidden sides too. One model is in memory at a time. Used by core/src/sculptor.rs.
use crate::onnx::session;
use anyhow::{anyhow, bail, Context as _};
use image::{imageops, DynamicImage, ImageDecoder as _, ImageReader, Rgb32FImage, RgbaImage};
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::Path;
use ultron_core::sculptor::{Want, Mesh, Stop, CUT, DECODER, ENCODER, MERGES, PAINTER, READ, SEE, TEXT, VAE, VOCAB};
use ultron_core::studio::{Artist, Sketch, Try, LOOKS};

/// Points on each side of the grid the shape is read on.
const GRID: usize = 144;
/// Half the side of the cube TripoSR works in, and the density that is the surface.
const REACH: f32 = 0.87;
const SURFACE: f32 = 25.0;

/// Handed to `ultron_core::sculptor` by the desktop app.
pub fn make(dir: &Path, from: &Want, picture: &Path, threads: usize, stop: &Stop) -> anyhow::Result<Mesh> {
    let check = || if stop.now() { bail!("cancelled") } else { Ok(()) };
    let image = match from {
        Want::Words(w) => paint(dir, w, &[Try { look: 0, seed: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64) }], threads, stop)?.remove(0),
        Want::Photo(p) => open(p)?,
    };
    check()?;
    let cut = if image.pixels().any(|p| p.0[3] < 128) { image } else { cut_out(dir, &image, threads)? };
    let ready = frame(&cut)?;
    let _ = DynamicImage::ImageRgba8(cut).save(picture);
    check()?;
    let codes = {
        let mut enc = session(&dir.join(ENCODER), threads)?;
        run(&mut enc, vec![("image", Tensor::from_array(([1usize, 3, 512, 512], ready)).map_err(e)?.into_dyn())], "scene_codes")?
    };
    check()?;
    let mut dec = session(&dir.join(DECODER), threads)?;
    let codes = Tensor::from_array(([1usize, 3, 40, 64, 64], codes)).map_err(e)?;
    let step = 2.0 * REACH / (GRID - 1) as f32;
    let mut field = Vec::with_capacity(GRID * GRID * GRID);
    for x in 0..GRID {
        check()?;
        let mut p = Vec::with_capacity(GRID * GRID * 3);
        for y in 0..GRID {
            for z in 0..GRID {
                p.extend([x, y, z].map(|i| i as f32 * step - REACH));
            }
        }
        field.extend(ask(&mut dec, &codes, p)?.0);
    }
    let mut mesh = surface(&field, GRID, SURFACE);
    if mesh.points.len() < 50 {
        bail!("no shape came out of the picture");
    }
    for p in &mut mesh.points {
        *p = p.map(|v| v * step - REACH);
    }
    mesh.drop_crumbs();
    for part in mesh.points.chunks(1 << 15) {
        let c = ask(&mut dec, &codes, part.iter().flatten().copied().collect())?.1;
        mesh.colors.extend(c.chunks_exact(3).map(|c| [0, 1, 2].map(|i| (c[i].clamp(0.0, 1.0) * 255.0).round() as u8)));
    }
    mesh.stand();
    Ok(mesh)
}

pub(crate) fn e(e: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("{e}")
}

pub(crate) fn run(s: &mut Session, inputs: Vec<(&str, ort::value::DynValue)>, output: &str) -> anyhow::Result<Vec<f32>> {
    let inputs: Vec<(String, ort::value::DynValue)> = inputs.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
    let out = s.run(inputs).map_err(e)?;
    Ok(out.get(output).with_context(|| format!("no {output}"))?.try_extract_tensor::<f32>().map_err(e)?.1.to_vec())
}

/// (density, colours) at some points.
fn ask(dec: &mut Session, codes: &Tensor<f32>, points: Vec<f32>) -> anyhow::Result<(Vec<f32>, Vec<f32>)> {
    let points = Tensor::from_array(([1usize, points.len() / 3, 3], points)).map_err(e)?;
    let out = dec.run(ort::inputs!["scene_codes" => codes, "points" => points]).map_err(e)?;
    let get = |n: &str| anyhow::Ok(out.get(n).context("no answer")?.try_extract_tensor::<f32>().map_err(e)?.1.to_vec());
    Ok((get("density")?, get("color")?))
}

/// A photo from the owner, the right way up, not larger than needed.
fn open(p: &Path) -> anyhow::Result<RgbaImage> {
    let mut d = ImageReader::open(p)?.with_guessed_format()?.into_decoder().context("I can't read that picture (PNG, JPEG or WebP)")?;
    let turn = d.orientation().ok();
    let mut im = DynamicImage::from_decoder(d)?;
    if let Some(t) = turn {
        im.apply_orientation(t);
    }
    if im.width().max(im.height()) > 1024 {
        im = im.resize(1024, 1024, imageops::FilterType::Triangle);
    }
    Ok(im.to_rgba8())
}

/// SDXS: one step from noise to a 512x512 picture.
fn paint(dir: &Path, words: &str, tries: &[Try], threads: usize, stop: &Stop) -> anyhow::Result<Vec<RgbaImage>> {
    let (vocab, merges) = (std::fs::read_to_string(dir.join(VOCAB))?, std::fs::read_to_string(dir.join(MERGES))?);
    let mut read: HashMap<usize, Vec<f32>> = HashMap::new();
    {
        let mut s = session(&dir.join(TEXT), threads)?;
        for t in tries {
            if read.contains_key(&t.look) { continue }
            let ids = tokens(&vocab, &merges, &LOOKS[t.look % LOOKS.len()].1.replace("{}", words))?;
            read.insert(t.look, run(&mut s, vec![("input_ids", Tensor::from_array(([1usize, 77], ids)).map_err(e)?.into_dyn())], "last_hidden_state")?);
        }
    }
    const SIGMA: f32 = 14.614_647;
    let mut clean = vec![];
    {
        let mut s = session(&dir.join(PAINTER), threads)?;
        for t in tries {
            if stop.now() { bail!("cancelled") }
            let x: Vec<f32> = noise(t.seed, 4 * 64 * 64).into_iter().map(|n| n * SIGMA).collect();
            let small: Vec<f32> = x.iter().map(|v| v / (SIGMA * SIGMA + 1.0).sqrt()).collect();
            let words = read[&t.look].clone();
            let float = s.inputs().iter().any(|i| i.name() == "timestep" && i.dtype().tensor_type() == Some(ort::value::TensorElementType::Float32));
            let when = if float { Tensor::from_array(([1usize], vec![999f32])).map_err(e)?.into_dyn() } else { Tensor::from_array(([1usize], vec![999i64])).map_err(e)?.into_dyn() };
            let eps = run(&mut s, vec![("sample", Tensor::from_array(([1usize, 4, 64, 64], small)).map_err(e)?.into_dyn()), ("timestep", when),
                             ("encoder_hidden_states", Tensor::from_array(([1usize, 77, 768], words)).map_err(e)?.into_dyn())], "out_sample")?;
            clean.push(x.iter().zip(&eps).map(|(x, n)| x - SIGMA * n).collect::<Vec<f32>>());
        }
    }
    let mut s = session(&dir.join(VAE), threads)?;
    clean.into_iter().map(|c| {
        if stop.now() { bail!("cancelled") }
        let p = run(&mut s, vec![("latent", Tensor::from_array(([1usize, 4, 64, 64], c)).map_err(e)?.into_dyn())], "image")?;
        Ok(RgbaImage::from_fn(512, 512, |x, y| {
            let at = |c: usize| ((p[c * 512 * 512 + (y * 512 + x) as usize] / 2.0 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            image::Rgba([at(0), at(1), at(2), 255])
        }))
    }).collect()
}

/// The painter and its judge, for ultron_core::studio.
pub struct Painter;

impl Artist for Painter {
    fn draw(&self, dir: &Path, words: &str, tries: &[Try], out: &Path, threads: usize, stop: &Stop) -> anyhow::Result<Vec<Sketch>> {
        let mut made = vec![];
        for (i, im) in paint(dir, words, tries, threads, stop)?.iter().enumerate() {
            let cut = cut_out(dir, im, threads)?;
            let file = out.join(format!("{i}.png"));
            cut.save(&file)?;
            made.push((Sketch { file, shows: 0.0, edge: edge(&cut) }, cut));
        }
        if tries.len() > 1 {
            let read = self.read(dir, words, threads)?;
            let mut s = session(&dir.join(SEE), threads)?;
            for (m, cut) in &mut made {
                // nothing left of it: the worst one
                m.shows = frame(cut).map_or(Ok(0.0), |f| look(&mut s, &f).map(|v| v.iter().zip(&read).map(|(a, b)| a * b).sum()))?;
            }
        }
        Ok(made.into_iter().map(|m| m.0).collect())
    }

    fn see(&self, dir: &Path, picture: &Path, small: &Path, threads: usize) -> anyhow::Result<Vec<f32>> {
        let im = open(picture)?;
        DynamicImage::ImageRgba8(im.clone()).thumbnail(112, 112).save(small)?;
        // a photo is looked at whole: what is around a thing helps to recognise it
        let seen = if im.pixels().any(|p| p.0[3] < 128) { frame(&im)? } else {
            let sq = imageops::resize(&im, 512, 512, imageops::FilterType::CatmullRom);
            (0..3).flat_map(|c| sq.pixels().map(move |p| p.0[c] as f32 / 255.0)).collect()
        };
        look(&mut session(&dir.join(SEE), threads)?, &seen)
    }

    fn read(&self, dir: &Path, words: &str, threads: usize) -> anyhow::Result<Vec<f32>> {
        let mut ids = tokens(&std::fs::read_to_string(dir.join(VOCAB))?, &std::fs::read_to_string(dir.join(MERGES))?, &format!("a photo of a {words}"))?;
        // this model doesn't want the empty places
        let end = ids.iter().position(|i| *i == 49407).map_or(77, |i| i + 1);
        ids.truncate(end);
        let mut s = session(&dir.join(READ), threads)?;
        Ok(unit(run(&mut s, vec![("input_ids", Tensor::from_array(([1usize, end], ids)).map_err(e)?.into_dyn())], "text_embeds")?))
    }
}

fn unit(v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.into_iter().map(|x| x / n).collect()
}

/// CLIP looks at a framed 512x512 picture.
fn look(s: &mut Session, framed: &[f32]) -> anyhow::Result<Vec<f32>> {
    const N: usize = 512 * 512;
    let im = Rgb32FImage::from_fn(512, 512, |x, y| { let i = (y * 512 + x) as usize; image::Rgb([framed[i], framed[N + i], framed[2 * N + i]]) });
    let im = imageops::resize(&im, 224, 224, imageops::FilterType::CatmullRom);
    let mut x = vec![0f32; 3 * 224 * 224];
    for (i, p) in im.pixels().enumerate() {
        for c in 0..3 {
            x[c * 224 * 224 + i] = (p.0[c].clamp(0.0, 1.0) - [0.481_454_66, 0.457_827_5, 0.408_210_73][c]) / [0.268_629_54, 0.261_302_6, 0.275_777_1][c];
        }
    }
    Ok(unit(run(s, vec![("pixel_values", Tensor::from_array(([1usize, 3, 224, 224], x)).map_err(e)?.into_dyn())], "image_embeds")?))
}

/// The part of the picture's edge that the thing touches: it is cut off there.
fn edge(im: &RgbaImage) -> f32 {
    let (w, h) = im.dimensions();
    let on = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)])).filter(|(x, y)| im.get_pixel(*x, *y).0[3] > 127).count();
    on as f32 / (2 * (w + h)) as f32
}

/// Normal noise (splitmix64 and Box-Muller).
pub(crate) fn noise(mut seed: u64, n: usize) -> Vec<f32> {
    let mut next = || {
        seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    };
    (0..n).map(|_| ((-2.0 * (1.0 - next()).ln()).sqrt() * (std::f64::consts::TAU * next()).cos()) as f32).collect()
}

/// Words -> what the painters understand: 77 x 768 numbers.
pub(crate) fn read(dir: &Path, words: &str, threads: usize) -> anyhow::Result<Vec<f32>> {
    let ids = tokens(&std::fs::read_to_string(dir.join(VOCAB))?, &std::fs::read_to_string(dir.join(MERGES))?, words)?;
    run(&mut session(&dir.join(TEXT), threads)?, vec![("input_ids", Tensor::from_array(([1usize, 77], ids)).map_err(e)?.into_dyn())], "last_hidden_state")
}

/// CLIP's word pieces: 77 numbers.
fn tokens(vocab: &str, merges: &str, text: &str) -> anyhow::Result<Vec<i64>> {
    let vocab: HashMap<String, i64> = serde_json::from_str(vocab)?;
    let rank: HashMap<(&str, &str), usize> = merges.lines().skip(1).enumerate().filter_map(|(i, l)| Some((l.split_once(' ')?, i))).collect();
    let mut out = vec![49406];
    let text = text.to_lowercase();
    let kind = |c: char| if c.is_ascii_lowercase() { 0 } else if c.is_ascii_digit() { 1 } else if c.is_ascii_graphic() { 2 } else { 3 };
    let c: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let k = kind(c[i]);
        let mut j = i + 1;
        while k != 1 && j < c.len() && kind(c[j]) == k { j += 1 }
        let word = &c[i..j];
        i = j;
        if k == 3 { continue } // spaces, and letters the painter doesn't know
        let mut p: Vec<String> = word.iter().map(char::to_string).collect();
        p.last_mut().expect("a word").push_str("</w>");
        while let Some((_, at)) = p.windows(2).enumerate().filter_map(|(i, w)| Some((*rank.get(&(w[0].as_str(), w[1].as_str()))?, i))).min() {
            let b = p.remove(at + 1);
            p[at].push_str(&b);
        }
        out.extend(p.iter().filter_map(|p| vocab.get(p)));
    }
    out.truncate(76);
    out.resize(77, 49407);
    Ok(out)
}

/// U2-Net small: the thing in the picture, its background made transparent.
fn cut_out(dir: &Path, im: &RgbaImage, threads: usize) -> anyhow::Result<RgbaImage> {
    let small = imageops::resize(im, 320, 320, imageops::FilterType::Lanczos3);
    let top = small.pixels().flat_map(|p| p.0[..3].to_vec()).max().unwrap_or(1).max(1) as f32;
    let mut x = vec![0f32; 3 * 320 * 320];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            x[c * 320 * 320 + i] = (p.0[c] as f32 / top - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c];
        }
    }
    let mut s = session(&dir.join(CUT), threads)?;
    let (input, output) = (s.inputs()[0].name().to_string(), s.outputs()[0].name().to_string());
    let m = run(&mut s, vec![(&input, Tensor::from_array(([1usize, 3, 320, 320], x)).map_err(e)?.into_dyn())], &output)?;
    let (lo, hi) = m.iter().take(320 * 320).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let mask = image::GrayImage::from_fn(320, 320, |x, y| image::Luma([((m[(y * 320 + x) as usize] - lo) / (hi - lo).max(1e-6) * 255.0) as u8]));
    let mask = imageops::resize(&mask, im.width(), im.height(), imageops::FilterType::Triangle);
    let mask = biggest(mask);
    let mut out = im.clone();
    for (p, m) in out.pixels_mut().zip(mask.pixels()) {
        p.0[3] = m.0[0];
    }
    Ok(out)
}

/// Only the largest piece of a mask, with its soft edge: crumbs around it would shrink the thing in the frame.
fn biggest(mut m: image::GrayImage) -> image::GrayImage {
    let (w, h) = (m.width() as usize, m.height() as usize);
    let mut piece = vec![0u32; w * h];
    let (mut best, mut n) = ((0, 0), 0);
    for s in 0..w * h {
        if piece[s] != 0 || m.as_raw()[s] < 24 { continue }
        n += 1;
        piece[s] = n;
        let (mut todo, mut size) = (vec![s], 0);
        while let Some(i) = todo.pop() {
            size += 1;
            let (x, y) = (i % w, i / w);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && piece[j] == 0 && m.as_raw()[j] >= 24 {
                    piece[j] = n;
                    todo.push(j);
                }
            }
        }
        best = best.max((size, n));
    }
    for (p, id) in m.pixels_mut().zip(piece) {
        if id != best.1 { p.0[0] = 0 }
    }
    m
}

/// The thing in the middle of a grey 512x512 picture, filling 85 % of it, as TripoSR learned them.
fn frame(im: &RgbaImage) -> anyhow::Result<Vec<f32>> {
    let (mut a, mut b) = ((u32::MAX, u32::MAX), (0, 0));
    for (x, y, p) in im.enumerate_pixels() {
        if p.0[3] > 127 {
            a = (a.0.min(x), a.1.min(y));
            b = (b.0.max(x), b.1.max(y));
        }
    }
    if a.0 == u32::MAX || (b.0 - a.0).min(b.1 - a.1) < 8 {
        bail!("I can't see one clear thing in the picture");
    }
    let (w, h) = (b.0 - a.0 + 1, b.1 - a.1 + 1);
    let side = (w.max(h) as f32 / 0.85) as u32;
    let (ox, oy) = ((side - w) / 2, (side - h) / 2);
    let square = Rgb32FImage::from_fn(side, side, |x, y| {
        if x < ox || y < oy || x >= ox + w || y >= oy + h {
            return image::Rgb([0.5; 3]);
        }
        let p = im.get_pixel(x - ox + a.0, y - oy + a.1).0.map(|v| v as f32 / 255.0);
        image::Rgb([0, 1, 2].map(|c| p[c] * p[3] + 0.5 * (1.0 - p[3])))
    });
    let sq = imageops::resize(&square, 512, 512, imageops::FilterType::CatmullRom);
    let mut out = vec![0f32; 3 * 512 * 512];
    for (i, p) in sq.pixels().enumerate() {
        for c in 0..3 {
            out[c * 512 * 512 + i] = p.0[c].clamp(0.0, 1.0);
        }
    }
    Ok(out)
}

/// The surface where `field` crosses `level` (naive surface nets: one point per crossed cell, squares cut in two).
fn surface(field: &[f32], n: usize, level: f32) -> Mesh {
    let at = |x: usize, y: usize, z: usize| field[(x * n + y) * n + z] - level;
    let mut cell = vec![u32::MAX; n * n * n];
    let mut m = Mesh::default();
    for x in 0..n - 1 {
        for y in 0..n - 1 {
            for z in 0..n - 1 {
                let corner = |i: usize| [x + (i >> 2 & 1), y + (i >> 1 & 1), z + (i & 1)];
                let v: [f32; 8] = std::array::from_fn(|i| { let [a, b, c] = corner(i); at(a, b, c) });
                let inside = v.iter().filter(|v| **v > 0.0).count();
                if inside == 0 || inside == 8 { continue }
                let (mut sum, mut k) = ([0f32; 3], 0f32);
                for i in 0..8usize {
                    for bit in [1usize, 2, 4] {
                        let j = i | bit;
                        if j == i || (v[i] > 0.0) == (v[j] > 0.0) { continue }
                        let t = v[i] / (v[i] - v[j]);
                        let (a, b) = (corner(i), corner(j));
                        for d in 0..3 {
                            sum[d] += a[d] as f32 + t * (b[d] as f32 - a[d] as f32);
                        }
                        k += 1.0;
                    }
                }
                cell[(x * n + y) * n + z] = m.points.len() as u32;
                m.points.push(sum.map(|s| s / k));
            }
        }
    }
    // each crossed edge of the grid joins the points of the four cells around it
    let id = |p: [usize; 3]| cell[(p[0] * n + p[1]) * n + p[2]];
    for x in 0..n - 1 {
        for y in 0..n - 1 {
            for z in 0..n - 1 {
                let here = at(x, y, z) > 0.0;
                for d in 0..3 {
                    let (u, w) = ((d + 1) % 3, (d + 2) % 3);
                    let p = [x, y, z];
                    if p[u] == 0 || p[w] == 0 { continue }
                    let mut q = p;
                    q[d] += 1;
                    if (at(q[0], q[1], q[2]) > 0.0) == here { continue }
                    let back = |du: usize, dw: usize| { let mut c = p; c[u] -= du; c[w] -= dw; id(c) };
                    let s = [back(1, 1), back(0, 1), back(0, 0), back(1, 0)];
                    if s.contains(&u32::MAX) { continue }
                    let s = if here { s } else { [s[3], s[2], s[1], s[0]] };
                    m.faces.push([s[0], s[1], s[2]]);
                    m.faces.push([s[0], s[2], s[3]]);
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ball_is_closed_and_faces_out() {
        let n = 24;
        let c = (n - 1) as f32 / 2.0;
        let field: Vec<f32> = (0..n * n * n).map(|i| {
            let p = [i / n / n, i / n % n, i % n].map(|v| v as f32 - c);
            8.0 - (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
        }).collect();
        let m = surface(&field, n, 0.0);
        assert!(m.points.iter().all(|p| (p.iter().map(|v| (v - c) * (v - c)).sum::<f32>().sqrt() - 8.0).abs() < 0.3));
        // every side of a triangle is shared by one other, walked the other way: no hole
        let mut sides = std::collections::HashSet::new();
        for f in &m.faces {
            for i in 0..3 { assert!(sides.insert((f[i], f[(i + 1) % 3]))) }
        }
        assert!(sides.iter().all(|(a, b)| sides.contains(&(*b, *a))));
        // the volume is that of the ball, and positive: the faces look outwards
        let v: f32 = m.faces.iter().map(|f| {
            let [a, b, d] = f.map(|i| m.points[i as usize].map(|v| v - c));
            (a[0] * (b[1] * d[2] - b[2] * d[1]) + a[1] * (b[2] * d[0] - b[0] * d[2]) + a[2] * (b[0] * d[1] - b[1] * d[0])) / 6.0
        }).sum();
        assert!((v / 2144.7 - 1.0).abs() < 0.05, "{v}");
    }

    #[test]
    fn words_become_pieces() {
        let vocab = r#"{"re": 5, "d</w>": 6, "red</w>": 7, "cat</w>": 8, ",</w>": 9}"#;
        let merges = "#version\nr e\nre d</w>\nc a\nca t</w>\n";
        let t = tokens(vocab, merges, "Red  cat, é").unwrap();
        assert_eq!((&t[..5], t.len()), (&[49406, 7, 8, 9, 49407][..], 77));
    }

    #[test]
    fn a_picture_of_nothing() {
        assert!(frame(&RgbaImage::new(64, 64)).is_err());
        let mut im = RgbaImage::new(64, 64);
        for x in 10..30 { for y in 10..50 { im.put_pixel(x, y, image::Rgba([255, 0, 0, 255])) } }
        let f = frame(&im).unwrap();
        assert!((f[0] - 0.5).abs() < 0.01 && f[256 * 512 + 256] > 0.95);
    }

    /// The painter and its judge, for real. ULTRON_TEST_PHOTOS=<a photo of a cat>,<of a cup>,<of a rocket>
    #[test]
    fn the_real_judge() {
        let (Some(dir), Some(photos)) = (std::env::var_os("ULTRON_TEST_SCULPTOR").map(std::path::PathBuf::from), std::env::var("ULTRON_TEST_PHOTOS").ok()) else { return };
        let out = tempfile::tempdir().unwrap();
        let studio = ultron_core::studio::Studio::open(out.path()).unwrap();
        for p in photos.split(',') {
            let id = studio.add("IMG_1", "", 0, Path::new(p), None, Some(p)).unwrap();
            studio.seen(id, &Painter.see(&dir, Path::new(p), &studio.small(id), 4).unwrap());
        }
        let find = |w: &str| studio.shown(&Painter.read(&dir, w, 4).unwrap()).map(|w| w.id);
        for w in ["cat", "coffee cup", "rocket", "horse", "car", "dragon", "dog", "tiger", "plane", "house"] {
            let r = Painter.read(&dir, w, 4).unwrap();
            println!("{w}: {:?}", photos.split(',').map(|p| Painter.see(&dir, Path::new(p), &studio.small(99), 4).unwrap().iter().zip(&r).map(|(a, b)| a * b).sum::<f32>()).collect::<Vec<_>>());
        }
        println!("cat {:?}, coffee cup {:?}, rocket {:?}, horse {:?}, car {:?}, dragon {:?}", find("cat"), find("coffee cup"), find("rocket"), find("horse"), find("car"), find("dragon"));
        assert_eq!([find("cat"), find("coffee cup"), find("rocket"), find("horse"), find("car"), find("dragon")], [Some(1), Some(2), Some(3), None, None, None]);
        studio.add("car", "sports car", 0, Path::new(photos.split(',').next().unwrap()), None, None);
        let (words, tries) = studio.to_practise().unwrap();
        let t = std::time::Instant::now();
        let made = Painter.draw(&dir, &words, &tries, &studio.desk(), 4, &Stop::default()).unwrap();
        println!("{} pictures in {:.1} s: {:?}", made.len(), t.elapsed().as_secs_f32(), made.iter().map(|m| (m.shows, m.edge)).collect::<Vec<_>>());
        assert!(made.iter().all(|m| m.shows > 0.2 && m.shows < 0.45));
        studio.practised(&words, &tries, &made, 1);
        assert!(studio.best(&words).is_some());
    }

    /// With the real models: ULTRON_TEST_SCULPTOR=<their folder> ULTRON_TEST_OUT=<where the .glb and pictures go>
    #[test]
    fn the_real_sculptor() {
        let Some(dir) = std::env::var_os("ULTRON_TEST_SCULPTOR").map(std::path::PathBuf::from) else { return };
        let out = std::path::PathBuf::from(std::env::var_os("ULTRON_TEST_OUT").expect("ULTRON_TEST_OUT"));
        for (name, from) in std::env::var("ULTRON_TEST_THINGS").unwrap_or("red dragon".into()).split(',').map(|w| (w.replace(['/', '.'], "_"), if Path::new(w).is_file() { Want::Photo(w.into()) } else { Want::Words(w.into()) })) {
            let t = std::time::Instant::now();
            let m = make(&dir, &from, &out.join(format!("{name}.png")), 4, &Stop::default()).unwrap();
            println!("{name}: {} points, {} faces in {:.1} s", m.points.len(), m.faces.len(), t.elapsed().as_secs_f32());
            assert!(m.points.len() > 500 && m.colors.len() == m.points.len());
            std::fs::write(out.join(format!("{name}.glb")), m.glb()).unwrap();
            std::fs::write(out.join(format!("{name}.mesh")), m.raw()).unwrap();
        }
    }
}
