//! The painter's models, made ready on this PC: the original files (safetensors, from Hugging Face) + what Ultron was
//! trained on -> one file of 8-bit numbers, as the graphs in data/pictures.zip expect them.
use anyhow::{anyhow, bail, Context as _};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Anything weights can be read from.
pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Numbers next to each other in a row that share a scale (as in the graphs).
const BLOCK: usize = 128;

/// How numbers are written.
#[derive(Clone, Copy, PartialEq)]
enum Kind { Float, Half, /** 32 numbers of 8 bits and their scale (llama.cpp's Q8_0) */ Small }
impl Kind {
    fn bytes(self, n: u64) -> Option<u64> {
        match self { Kind::Float => n.checked_mul(4), Kind::Half => n.checked_mul(2), Kind::Small => (n % 32 == 0).then_some(n / 32 * 34) }
    }
}
/// How long each row is, when the file says it apart.
#[derive(Clone, Copy, PartialEq)]
enum Rows { AsWritten, One, At(u64) }
#[derive(Clone)]
struct Place { kind: Kind, shape: Vec<usize>, at: u64, len: u64, rows: Rows }

/// A file of weights (.safetensors, or any other with a list of places): names, shapes, and where each one is.
pub struct Tensors<R> {
    from: R,
    list: HashMap<String, Place>,
}
impl Tensors<std::fs::File> {
    pub fn open(p: &Path) -> anyhow::Result<Self> {
        Self::new(std::fs::File::open(p)?).with_context(|| format!("{} is damaged", p.file_name().unwrap_or_default().to_string_lossy()))
    }
}
impl<R: Read + Seek> Tensors<R> {
    pub fn new(mut from: R) -> anyhow::Result<Self> {
        let size = from.seek(SeekFrom::End(0))?;
        from.seek(SeekFrom::Start(0))?;
        let mut n = [0; 8];
        from.read_exact(&mut n)?;
        let n = u64::from_le_bytes(n);
        if n > 64 << 20 || n + 8 > size { bail!("not a safetensors file") }
        let mut head = vec![0; n as usize];
        from.read_exact(&mut head)?;
        let head: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&head)?;
        let mut list = HashMap::new();
        for (name, v) in head.into_iter().filter(|(k, _)| k != "__metadata__") {
            let kind = match v["dtype"].as_str() { Some("F16") => Kind::Half, Some("F32") => Kind::Float, _ => continue };
            let shape: Vec<usize> = v["shape"].as_array().context("no shape")?.iter().map(|d| d.as_u64().unwrap_or(0) as usize).collect();
            let at = |i: usize| v["data_offsets"][i].as_u64().context("no place");
            let (a, b) = (at(0)?, at(1)?);
            let len = shape.iter().try_fold(1u64, |n, d| n.checked_mul(*d as u64)).and_then(|n| kind.bytes(n)).context("too big")?;
            if b < a || b - a != len || b > size - n - 8 { bail!("{name} is cut off") }
            list.insert(name, Place { kind, shape, at: n + 8 + a, len, rows: Rows::AsWritten });
        }
        Ok(Self { from, list })
    }
    /// `places`: "name file kind shape place [rows]" on each line; only the lines of this `file` count.
    pub fn listed(mut from: R, places: &str, file: &str) -> anyhow::Result<Self> {
        let size = from.seek(SeekFrom::End(0))?;
        let mut list = HashMap::new();
        for l in places.lines() {
            let w: Vec<&str> = l.split(' ').collect();
            if w.get(1) != Some(&file) { continue }
            let read = || -> Option<Place> {
                let kind = match *w.get(2)? { "f" => Kind::Float, "h" => Kind::Half, "q" => Kind::Small, _ => return None };
                let shape = w.get(3)?.split('x').map(|d| d.parse().ok()).collect::<Option<Vec<usize>>>()?;
                let len = kind.bytes(shape.iter().try_fold(1u64, |n, d| n.checked_mul(*d as u64))?)?;
                let at: u64 = w.get(4)?.parse().ok()?;
                let rows = match w.get(5) { None => Rows::AsWritten, Some(&"1") => Rows::One, Some(p) => Rows::At(p.parse().ok()?) };
                let rows_end = if let Rows::At(p) = rows { p.checked_add(*shape.first()? as u64 * 4)? } else { 0 };
                (at.checked_add(len)?.max(rows_end) <= size).then_some(Place { kind, shape, at, len, rows })
            };
            list.insert(w[0].to_string(), read().with_context(|| format!("{file} is cut off ({})", w[0]))?);
        }
        Ok(Self { from, list })
    }
    pub fn has(&self, name: &str) -> bool {
        self.list.contains_key(name)
    }
    pub fn get(&mut self, name: &str) -> anyhow::Result<(Vec<usize>, Vec<f32>)> {
        let p = self.list.get(name).with_context(|| format!("no {name}"))?.clone();
        let raw = self.read(p.at, p.len)?;
        let floats = |raw: &[u8]| raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<f32>>();
        let mut v = match p.kind {
            Kind::Float => floats(&raw),
            Kind::Half => raw.chunks_exact(2).map(|c| wide(u16::from_le_bytes([c[0], c[1]]))).collect(),
            Kind::Small => raw.chunks_exact(34).flat_map(|c| { let s = wide(u16::from_le_bytes([c[0], c[1]])); c[2..].iter().map(move |b| *b as i8 as f32 * s) }).collect(),
        };
        if p.rows != Rows::AsWritten && !v.is_empty() {
            let rows = p.shape[0];
            let long = if let Rows::At(at) = p.rows { floats(&self.read(at, rows as u64 * 4)?) } else { vec![1.0; rows] };
            let row = v.len() / rows;
            for (r, long) in v.chunks_mut(row).zip(long) {
                let now = r.iter().map(|x| *x as f64 * *x as f64).sum::<f64>().sqrt();
                if now > 0.0 { r.iter_mut().for_each(|x| *x = (*x as f64 * long as f64 / now) as f32) }
            }
        }
        Ok((p.shape, v))
    }
    fn read(&mut self, at: u64, len: u64) -> anyhow::Result<Vec<u8>> {
        let mut raw = vec![0; len as usize];
        self.from.seek(SeekFrom::Start(at))?;
        self.from.read_exact(&mut raw)?;
        Ok(raw)
    }
}

/// The nearest 16-bit float.
fn half(v: f32) -> u16 {
    let (sign, a) = ((v.to_bits() >> 16 & 0x8000) as u16, v.abs());
    if !(a < 65520.0) { return sign | 0x7C00 }
    // below 2^-14 the steps are all 2^-24
    if a < 6.103_515_6e-5 { return sign | (a * 16_777_216.0).round_ties_even() as u16 }
    let e = (a.to_bits() >> 23) as i32 - 127;
    sign | (((e + 14) as u32 * 1024) + (a * 2f32.powi(10 - e)).round_ties_even() as u32) as u16
}

/// A 16-bit float.
fn wide(h: u16) -> f32 {
    let (sign, exp, man) = (((h >> 15) as u32) << 31, ((h >> 10) & 31) as u32, (h & 1023) as u32);
    match exp {
        0 => f32::from_bits(sign | (man as f32 / 16_777_216.0).to_bits()),
        31 => f32::from_bits(sign | 0x7F80_0000 | man << 13),
        _ => f32::from_bits(sign | (exp + 112) << 23 | man << 13),
    }
}

/// What a model learned after it was made (LoRA): `w += scale * up x down`.
pub struct Learned<R> {
    pub from: Tensors<R>,
    pub scale: f32,
}
impl<R: Read + Seek> Learned<R> {
    /// (up, down) for a weight, under the names people give them.
    fn names(&self, weight: &str) -> Option<(String, String, Option<String>)> {
        let w = weight.strip_suffix(".weight")?;
        let kohya = format!("lora_unet_{}", w.replace('.', "_"));
        [(format!("{kohya}.lora_up.weight"), format!("{kohya}.lora_down.weight"), Some(format!("{kohya}.alpha"))), (format!("{w}.up"), format!("{w}.down"), None)]
            .into_iter().find(|n| self.from.has(&n.0) && self.from.has(&n.1))
    }
    fn add(&mut self, weight: &str, w: &mut [f32], threads: usize) -> anyhow::Result<bool> {
        let Some((up, down, alpha)) = self.names(weight) else { return Ok(false) };
        let ((us, u), (ds, d)) = (self.from.get(&up)?, self.from.get(&down)?);
        let r = *ds.first().context("empty")?;
        if r == 0 || us.len() < 2 || us[1] != r || us[0] * (d.len() / r) != w.len() || u.len() != us[0] * r || w.is_empty() { bail!("{weight} doesn't fit") }
        let scale = self.scale * match alpha { Some(a) if self.from.has(&a) => self.from.get(&a)?.1[0] / r as f32, _ => 1.0 };
        let row = d.len() / r;
        each(threads, w, row, |i, out| {
            for k in 0..r {
                let f = u[i * r + k] * scale;
                out.iter_mut().zip(&d[k * row..]).for_each(|(o, d)| *o += f * d);
            }
        });
        Ok(true)
    }
}

/// `f(row, its numbers)` on several processor threads.
fn each(threads: usize, w: &mut [f32], row: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    let rows = (w.len() / row).div_ceil(threads.max(1)).max(1);
    std::thread::scope(|s| {
        for (n, part) in w.chunks_mut(rows * row).enumerate() {
            let f = &f;
            s.spawn(move || part.chunks_mut(row).enumerate().for_each(|(i, out)| f(n * rows + i, out)));
        }
    });
}

/// 8 bits for each number, a scale for each `block`: (numbers, scales).
fn small(w: &[f32], row: usize, block: usize, middle: i32) -> (Vec<u8>, Vec<f32>) {
    let blocks = row.div_ceil(block);
    let (mut q, mut s) = (Vec::with_capacity(w.len()), Vec::with_capacity(w.len() / block + 1));
    for r in w.chunks_exact(row) {
        for b in r.chunks(block) {
            let top = b.iter().fold(0f32, |m, v| m.max(v.abs())) / 127.0;
            let top = if top > 0.0 { top } else { 1.0 };
            s.push(top);
            q.extend(b.iter().map(|v| ((v / top).round_ties_even().clamp(-127.0, 127.0) as i32 + middle) as u8));
        }
        // the last block is filled up with zeros
        if blocks > 1 || block != row { q.resize(q.len() + blocks * block - row, middle as u8) }
    }
    (q, s)
}

/// Follows `recipe` ("size N", then "l|c|f|h name place place" for each weight) and writes `out`.
/// `tick(done, of)`: false stops there.
pub fn cook<R: Read + Seek, L: Read + Seek>(recipe: &str, from: &mut [Tensors<R>], learned: &mut [Learned<L>], out: &Path, threads: usize, tick: &mut dyn FnMut(usize, usize) -> bool) -> anyhow::Result<()> {
    let bad = || anyhow!("the recipe is damaged");
    let mut lines = recipe.lines();
    let size: u64 = lines.next().and_then(|l| l.strip_prefix("size ")).and_then(|n| n.parse().ok()).ok_or_else(bad)?;
    let lines: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    let part = out.with_extension("part");
    let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&part)?);
    f.get_ref().set_len(size).context("the disk is full")?;
    for (i, l) in lines.iter().enumerate() {
        if !tick(i, lines.len()) { bail!("cancelled") }
        let w: Vec<&str> = l.split(' ').collect();
        let place = |i: usize| w.get(i).and_then(|n| n.parse::<u64>().ok()).filter(|n| *n < size).ok_or_else(bad);
        let name = *w.get(1).ok_or_else(bad)?;
        let (shape, mut v) = from.iter_mut().find(|t| t.has(name)).with_context(|| format!("no {name}"))?.get(name)?;
        for l in learned.iter_mut() { l.add(name, &mut v, threads)?; }
        let row = v.len() / shape.first().copied().filter(|n| *n > 0).ok_or_else(bad)?;
        let floats = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let mut put = |at: u64, b: &[u8]| -> anyhow::Result<()> {
            if at + b.len() as u64 > size { bail!("the recipe is damaged") }
            f.seek(SeekFrom::Start(at))?;
            f.write_all(b).context("the disk is full")
        };
        match w[0] {
            "l" | "c" => {
                let (q, s) = if w[0] == "l" { small(&v, row, BLOCK, 128) } else { small(&v, row, row, 0) };
                put(place(2)?, &q)?;
                put(place(3)?, &floats(&s))?;
            }
            "f" => put(place(2)?, &floats(&v))?,
            "h" => put(place(2)?, &v.iter().flat_map(|x| half(*x).to_le_bytes()).collect::<Vec<u8>>())?,
            _ => bail!("the recipe is damaged"),
        }
    }
    f.into_inner().map_err(|e| anyhow!("the disk is full ({})", e.error()))?.sync_all()?;
    std::fs::rename(&part, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn file(list: &[(&str, &[usize], &[f32])]) -> Tensors<Cursor<Vec<u8>>> {
        let (mut head, mut data) = (serde_json::Map::new(), vec![]);
        for (n, s, v) in list {
            let a = data.len();
            data.extend(v.iter().flat_map(|x| x.to_le_bytes()));
            head.insert(n.to_string(), serde_json::json!({"dtype": "F32", "shape": s, "data_offsets": [a, data.len()]}));
        }
        let head = serde_json::to_vec(&head).unwrap();
        Tensors::new(Cursor::new([&(head.len() as u64).to_le_bytes()[..], &head, &data].concat())).unwrap()
    }

    #[test]
    fn weights_are_merged_and_made_small() {
        assert_eq!([wide(0x3C00), wide(0xC000), wide(0x0001), wide(0)], [1.0, -2.0, 5.960_464_5e-8, 0.0]);
        let mut from = [file(&[("a.weight", &[2, 3], &[1.0, 2.0, -4.0, 0.0, 0.0, 0.0]), ("b", &[2], &[5.0, 6.0])])];
        let mut learned = [Learned { from: file(&[("lora_unet_a.lora_up.weight", &[2, 1], &[0.0, 2.0]), ("lora_unet_a.lora_down.weight", &[1, 3], &[1.0, 0.0, 0.5]), ("lora_unet_a.alpha", &[], &[0.5])]), scale: 2.0 }];
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("w.bin");
        // row 0: 1 2 -4; row 1: 2 0 1
        cook("size 400\nl a.weight 0 256\nf b 320\nc a.weight 330 340\n", &mut from, &mut learned, &out, 2, &mut |_, _| true).unwrap();
        let b = std::fs::read(&out).unwrap();
        assert_eq!((b.len(), &b[..4], &b[128..132]), (400, &[128 + 32, 128 + 64, 1, 128][..], &[255, 128, 128 + 64, 128][..]));
        let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!([f(256), f(260), f(320), f(324)], [4.0 / 127.0, 2.0 / 127.0, 5.0, 6.0]);
        assert_eq!(&b[330..336], &[32, 64, 129, 127, 0, 64]);
        assert!(cook("size 400\nf b 399\n", &mut from, &mut learned, &out, 2, &mut |_, _| true).is_err());
        assert!(cook("size 400\nf nothing 0\n", &mut from, &mut learned, &out, 2, &mut |_, _| true).is_err());
        for v in [0.0f32, 1.0, -2.5, 0.1, 65504.0, 6.0e-5, 6.2e-5, -3.0e-8, 1e9, 2047.5] {
            let back = wide(half(v));
            assert!((back - v).abs() <= v.abs() * 0.0005 + 3e-8 || v == 1e9 && back.is_infinite(), "{v} {back}");
        }
        assert!((0..0x7C00).all(|h| half(wide(h)) == h));
        assert!(Tensors::new(Cursor::new(b"not a model at all".to_vec())).is_err());
    }

    #[test]
    fn weights_from_other_files() {
        // rows (3, 4) and (0, 2), their lengths 10 and 1 before them; then 32 small numbers with the scale 0.5
        let mut b: Vec<u8> = [10.0f32, 1.0, 3.0, 4.0, 0.0, 2.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        b.extend(half(0.5).to_le_bytes());
        b.extend((0..32).map(|i| (i - 16) as i8 as u8));
        let list = "w one f 2x2 8 0\nu one f 2x2 8 1\nq one q 32 24\nz two f 9 9999\n";
        let mut t = Tensors::listed(Cursor::new(b.clone()), list, "one").unwrap();
        assert_eq!(t.get("w").unwrap(), (vec![2, 2], vec![6.0, 8.0, 0.0, 1.0]));
        assert_eq!(t.get("u").unwrap().1, [0.6, 0.8, 0.0, 1.0]);
        assert_eq!(t.get("q").unwrap().1[..3], [-8.0, -7.5, -7.0]);
        assert!(!t.has("z") && Tensors::listed(Cursor::new(b), list, "two").is_err());
    }
}
