//! Frames and sound -> an .mp4 that every player opens (H.264 and AAC, encoded in Rust), or a moving .gif.
//! Frames come one at a time and are compressed at once, so that a long video never fills the memory.
use anyhow::{bail, Context as _};
use oxideav_aac::encoder::{EncoderConfig as SoundConfig, StreamEncoder};
use rusty_h264_common::YuvFrame;
use rusty_h264_encoder::{Encoder, EncoderConfig, Preset};
use std::path::Path;

/// Lower is sharper and larger (0 to 51).
const SHARP: u8 = 21;
/// Bits a second for the sound.
const SOUND: u32 = 96_000;

fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let n = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut b = Vec::with_capacity(n);
    b.extend((n as u32).to_be_bytes());
    b.extend(name);
    parts.iter().for_each(|p| b.extend(*p));
    b
}
fn be(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

/// The units of a stream, each after 00 00 01.
fn units(b: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..b.len().saturating_sub(2)).filter(|&i| b[i..i + 3] == [0, 0, 1]).map(|i| i + 3).collect();
    starts.iter().enumerate().map(|(n, &at)| {
        let u = &b[at..starts.get(n + 1).map_or(b.len(), |e| e - 3)];
        &u[..u.iter().rposition(|x| *x != 0).map_or(0, |p| p + 1)]
    }).filter(|u| !u.is_empty()).collect()
}

/// The stream's description, plus how its colours were made (or each player guesses, and some guess wrong).
fn colours(sps: &[u8]) -> Vec<u8> {
    let (mut bits, mut zeros) = (vec![], 0);
    for &b in sps {
        if zeros >= 2 && b == 3 { zeros = 0; continue }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        bits.extend((0..8).rev().map(|i| b >> i & 1));
    }
    // it ends with "nothing more to say" (0), then a 1 and zeros up to a whole byte
    let Some(end) = bits.iter().rposition(|b| *b == 1).filter(|e| *e > 0 && bits[e - 1] == 0) else { return sps.to_vec() };
    bits.truncate(end - 1);
    let mut put = |v: u32, n: u32| bits.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
    put(0b1001, 4); // more to say: not the shape of a point, not overscan, but the kind of video
    put(5, 3);
    put(0b01, 2); // not the full range; and the colours:
    for v in [1, 1, 6] { put(v, 8) }
    put(0, 6);
    put(1, 1);
    while !bits.len().is_multiple_of(8) { bits.push(0) }
    let mut out = vec![];
    let mut zeros = 0;
    for b in bits.chunks(8).map(|c| c.iter().fold(0u8, |a, b| a << 1 | b)) {
        if zeros >= 2 && b <= 3 { out.push(3); zeros = 0 }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

pub struct Film {
    encoder: Encoder,
    width: usize,
    height: usize,
    fps: u32,
    added: usize,
    sps: Vec<u8>,
    pps: Vec<Vec<u8>>,
    data: Vec<u8>,
    sizes: Vec<u32>,
    /// frames that a player can start from (1 is the first)
    whole: Vec<u32>,
}
impl Film {
    /// Width and height are even.
    pub fn new(width: usize, height: usize, fps: u32) -> anyhow::Result<Self> {
        if width.min(height) < 16 || width.max(height) > 4096 || width % 2 + height % 2 > 0 || fps == 0 || fps > 120 { bail!("a video can't have this size") }
        let mut c = EncoderConfig::new(width, height);
        c.qp = SHARP;
        c.preset = Preset::Balanced;
        c.framerate = fps as f32;
        c.gop_size = fps * 2; // so that jumping around in the video is quick
        c.min_keyint = fps.min(c.gop_size);
        c.lookahead = c.lookahead.min(fps); // fewer frames waiting in memory
        let encoder = Encoder::new(c).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(Self { encoder, width, height, fps, added: 0, sps: vec![], pps: vec![], data: vec![], sizes: vec![], whole: vec![] })
    }

    /// The next frame: red, green, blue for each point.
    pub fn add(&mut self, rgb: &[u8]) -> anyhow::Result<()> {
        let (w, h) = (self.width, self.height);
        if rgb.len() != w * h * 3 { bail!("this frame has another size") }
        let mut f = YuvFrame::black(w, h);
        for (y, p) in f.y.iter_mut().zip(rgb.chunks_exact(3)) {
            *y = (16.5 + 0.256_788 * p[0] as f32 + 0.504_129 * p[1] as f32 + 0.097_906 * p[2] as f32) as u8;
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let at = (y * 2 * w + x * 2) * 3;
                let [r, g, b] = [0, 1, 2].map(|c| [at, at + 3, at + w * 3, at + w * 3 + 3].iter().map(|i| rgb[i + c] as f32).sum::<f32>() / 4.0);
                f.u[y * w / 2 + x] = (128.5 - 0.148_223 * r - 0.290_993 * g + 0.439_216 * b) as u8;
                f.v[y * w / 2 + x] = (128.5 + 0.439_216 * r - 0.367_788 * g - 0.071_427 * b) as u8;
            }
        }
        self.added += 1;
        let out = self.encoder.try_encode(&f).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        self.keep(&out)
    }

    fn keep(&mut self, stream: &[u8]) -> anyhow::Result<()> {
        for u in units(stream) {
            match u[0] & 31 {
                7 if self.sps.is_empty() => self.sps = u.to_vec(),
                7 if self.sps != u => bail!("the video changed on the way"),
                8 if !self.pps.iter().any(|p| p == u) => self.pps.push(u.to_vec()),
                k @ (1 | 5) => {
                    self.data.extend((u.len() as u32).to_be_bytes());
                    self.data.extend(u);
                    self.sizes.push(u.len() as u32 + 4);
                    if k == 5 { self.whole.push(self.sizes.len() as u32) }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// `sound`: one channel (-1 to 1) and its rate. It stops with the picture.
    pub fn save(mut self, out: &Path, sound: Option<(&[f32], u32)>) -> anyhow::Result<()> {
        let last = self.encoder.try_flush().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        self.keep(&last)?;
        if self.added == 0 || self.sizes.len() != self.added || self.sps.len() < 4 || self.pps.is_empty() {
            bail!("the video didn't come out whole: {} frames of {}", self.sizes.len(), self.added);
        }
        let (n, w, h, fps) = (self.added as u32, self.width as u32, self.height as u32, self.fps);
        let ms = (n as u64 * 1000 / fps as u64) as u32;
        let sps = colours(&self.sps);
        let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xFF, 0xE1];
        avcc.extend((sps.len() as u16).to_be_bytes());
        avcc.extend(&sps);
        avcc.push(self.pps.len() as u8);
        for p in &self.pps {
            avcc.extend((p.len() as u16).to_be_bytes());
            avcc.extend(p);
        }
        if sps[1] >= 100 { avcc.extend([0xFD, 0xF8, 0xF8, 0]) }
        let mut name = [0; 32];
        name[..7].copy_from_slice(b"\x06Ultron");
        let avc1 = boxed(b"avc1", &[&be(&[0, 1, 0, 0, 0, 0, w << 16 | h, 0x48_0000, 0x48_0000, 0]), &[0, 1], &name, &[0, 24, 0xFF, 0xFF],
                                    &boxed(b"avcC", &[&avcc]), &boxed(b"colr", &[b"nclx", &[0, 1, 0, 1, 0, 6, 0]])]);
        let whole = boxed(b"stss", &[&be(&[0, self.whole.len() as u32]), &be(&self.whole)]);

        let sound = match sound {
            Some((s, rate)) if !s.is_empty() => Some(Sound::new(&s[..s.len().min((n as u64 * rate as u64 / fps as u64) as usize)], rate)?),
            _ => None,
        };
        let head = |at: u32| {
            let film = Track { id: 1, ms, scale: fps * 1000, each: 1000, skip: 0, long: n * 1000, kind: b"vide", about: &boxed(b"vmhd", &[&be(&[1, 0, 0])]), what: &avc1, more: &whole, sizes: &self.sizes, at, size: [w << 16, h << 16] };
            let mut tracks = film.boxed();
            if let Some(s) = &sound {
                tracks.extend(Track { id: 2, ms: ms.min((s.long as u64 * 1000 / s.rate as u64) as u32), scale: s.rate, each: 1024, skip: s.skip, long: s.sizes.len() as u32 * 1024, kind: b"soun", about: &boxed(b"smhd", &[&be(&[0, 0])]), what: &s.what,
                                      more: &[], sizes: &s.sizes, at: at + self.data.len() as u32, size: [0, 0] }.boxed());
            }
            let mvhd = boxed(b"mvhd", &[&be(&[0, 0, 0, 1000, ms, 0x10000, 0x0100_0000, 0, 0]), &be(&TURN), &be(&[0, 0, 0, 0, 0, 0, 3])]);
            [boxed(b"ftyp", &[b"isom", &be(&[512]), b"isomiso2avc1mp41"]), boxed(b"moov", &[&mvhd, &tracks])].concat()
        };
        let at = head(0).len() as u32 + 8;
        std::fs::write(out, [head(at), boxed(b"mdat", &[&self.data, sound.as_ref().map_or(&[], |s| &s.data)])].concat())?;
        Ok(())
    }
}

const TURN: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

struct Track<'a> {
    id: u32,
    /// how long it plays, and in its own units: how many a second, for each piece, before it starts, in all
    ms: u32,
    scale: u32,
    each: u32,
    skip: u32,
    long: u32,
    kind: &'a [u8; 4],
    about: &'a [u8],
    what: &'a [u8],
    more: &'a [u8],
    sizes: &'a [u32],
    at: u32,
    size: [u32; 2],
}
impl Track<'_> {
    fn boxed(&self) -> Vec<u8> {
        let n = self.sizes.len() as u32;
        let stbl = boxed(b"stbl", &[&boxed(b"stsd", &[&be(&[0, 1]), self.what]), &boxed(b"stts", &[&be(&[0, 1, n, self.each])]), self.more, &boxed(b"stsc", &[&be(&[0, 1, 1, n, 1])]),
                                    &boxed(b"stsz", &[&be(&[0, 0, n]), &be(self.sizes)]), &boxed(b"stco", &[&be(&[0, 1, self.at])])]);
        let dinf = boxed(b"dinf", &[&boxed(b"dref", &[&be(&[0, 1]), &boxed(b"url ", &[&be(&[1])])])]);
        let mdia = boxed(b"mdia", &[&boxed(b"mdhd", &[&be(&[0, 0, 0, self.scale, self.long, 0x55C4_0000])]), &boxed(b"hdlr", &[&be(&[0, 0]), self.kind, &be(&[0, 0, 0]), b"Ultron\0"]),
                                    &boxed(b"minf", &[self.about, &dinf, &stbl])]);
        let loud = if self.kind == b"soun" { 0x0100_0000 } else { 0 };
        let tkhd = boxed(b"tkhd", &[&be(&[3, 0, 0, self.id, 0, self.ms, 0, 0, 0, loud]), &be(&TURN), &be(&self.size)]);
        let edts = boxed(b"edts", &[&boxed(b"elst", &[&be(&[0, 1, self.ms, self.skip, 0x10000])])]);
        boxed(b"trak", &[&tkhd, &edts, &mdia])
    }
}

struct Sound { data: Vec<u8>, sizes: Vec<u32>, what: Vec<u8>, rate: u32, skip: u32, long: usize }
impl Sound {
    fn new(s: &[f32], rate: u32) -> anyhow::Result<Self> {
        let mut enc = StreamEncoder::new(SoundConfig::new(rate, 1, SOUND.min(rate * 5))).ok().context("a sound can't have this rate")?;
        let (mut data, mut sizes) = (vec![], vec![]);
        let mut keep = |u: Vec<u8>| { sizes.push(u.len() as u32); data.extend(u) };
        let bad = |e| anyhow::anyhow!("{e:?}");
        for c in s.chunks(enc.frame_len()) {
            let c: Vec<f64> = c.iter().map(|v| if v.is_finite() { v.clamp(-1.0, 1.0) as f64 } else { 0.0 }).collect();
            keep(enc.encode_access_unit_f64(&c).map_err(bad)?);
        }
        keep(enc.finish_access_unit().map_err(bad)?);
        let asc = enc.audio_specific_config().map_err(bad)?;
        let part = |tag: u8, b: &[&[u8]]| [&[tag, b.iter().map(|b| b.len()).sum::<usize>() as u8][..], &b.concat()].concat();
        let decoder = part(4, &[&[0x40, 0x15, 0, 0, 0], &be(&[SOUND, SOUND]), &part(5, &[&asc])]);
        let esds = boxed(b"esds", &[&be(&[0]), &part(3, &[&[0, 2, 0], &decoder, &part(6, &[&[2]])])]);
        let what = boxed(b"mp4a", &[&be(&[0, 1, 0, 0, 1 << 16 | 16, 0, rate << 16]), &esds]);
        Ok(Self { data, sizes, what, rate, skip: enc.priming_samples() as u32, long: s.len() })
    }
}

/// A moving picture that plays by itself everywhere, without sound: `every` how many hundredths of a second for each frame.
pub fn gif(out: &Path, frames: impl IntoIterator<Item = Vec<u8>>, width: usize, height: usize, every: u16) -> anyhow::Result<()> {
    let (w, h) = (u16::try_from(width)?, u16::try_from(height)?);
    let mut g = gif::Encoder::new(std::io::BufWriter::new(std::fs::File::create(out)?), w, h, &[])?;
    g.set_repeat(gif::Repeat::Infinite)?;
    for f in frames {
        if f.len() != width * height * 3 { bail!("this frame has another size") }
        let mut f = gif::Frame::from_rgb_speed(w, h, &f, 10);
        f.delay = every;
        g.write_frame(&f)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_file() {
        let d = tempfile::tempdir().unwrap();
        // to look at them with another program: ULTRON_TEST_FILM=a folder
        let dir = std::env::var_os("ULTRON_TEST_FILM").map_or(d.path().to_path_buf(), Into::into);
        // a size that isn't a multiple of 16, a square that moves, a note of one second and a half
        let (w, h, n) = (200, 120, 60);
        let frame = |n: usize| (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); if x / 20 == n / 6 && y / 20 == 2 { [255, 40, 40] } else { [x as u8, y as u8, 90] } }).collect::<Vec<u8>>();
        let tone: Vec<f32> = (0..24000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 16000.0).sin() * 0.4).collect();
        for (name, sound) in [("quiet.mp4", None), ("sound.mp4", Some((&tone[..], 16000)))] {
            let mut f = Film::new(w, h, 24).unwrap();
            (0..n).for_each(|n| f.add(&frame(n)).unwrap());
            f.save(&dir.join(name), sound).unwrap();
            let b = std::fs::read(dir.join(name)).unwrap();
            assert!(b.len() < w * h * 3 * n / 20, "it is compressed: {}", b.len());
            // the boxes are nested right, and the tables point at the first frame and the first sound
            let (mut at, mut names) = (0, vec![]);
            while at < b.len() {
                names.push(String::from_utf8_lossy(&b[at + 4..at + 8]).into_owned());
                at += u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            }
            assert_eq!((at, names.join(" ")), (b.len(), "ftyp moov mdat".into()));
            let firsts: Vec<usize> = (0..b.len() - 16).filter(|&i| &b[i..i + 4] == b"stco").map(|p| u32::from_be_bytes(b[p + 12..p + 16].try_into().unwrap()) as usize).collect();
            assert_eq!(firsts.len(), 1 + sound.is_some() as usize);
            assert_eq!((&b[firsts[0] - 4..firsts[0]], b[firsts[0] + 4] & 31), (&b"mdat"[..], 5));
        }
        let mut f = Film::new(64, 32, 8).unwrap();
        assert!(f.add(&[0; 9]).is_err() && f.save(&dir.join("no.mp4"), None).is_err());
        assert!(Film::new(63, 32, 8).is_err() && Film::new(0, 0, 8).is_err() && Film::new(64, 32, 0).is_err());
        gif(&dir.join("a.gif"), (0..6).map(|i| frame(i * 10)), w, h, 12).unwrap();
        assert!(std::fs::read(dir.join("a.gif")).unwrap().starts_with(b"GIF89a"));
    }
}
