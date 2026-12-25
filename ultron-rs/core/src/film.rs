//! Frames -> an .mp4 every player opens (H.264, each frame whole and untouched: larger, but no video library needed).
use anyhow::bail;
use std::path::Path;

struct Bits(Vec<u8>, u8);
impl Bits {
    fn put(&mut self, v: u32, n: u8) {
        for i in (0..n).rev() {
            if self.1 == 0 { self.0.push(0); self.1 = 8 }
            self.1 -= 1;
            *self.0.last_mut().expect("a byte") |= ((v >> i & 1) as u8) << self.1;
        }
    }
    /// numbers written shorter when they are small (Exp-Golomb)
    fn ue(&mut self, v: u32) {
        let n = 32 - (v + 1).leading_zeros() as u8;
        self.put(0, n - 1);
        self.put(v + 1, n);
    }
    fn end(mut self) -> Vec<u8> {
        self.put(1, 1);
        // no 00 00 0x inside a unit
        let mut out = Vec::with_capacity(self.0.len() + 16);
        let mut zeros = 0;
        for b in self.0 {
            if zeros >= 2 && b <= 3 { out.push(3); zeros = 0 }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.push(b);
        }
        out
    }
}
fn unit(kind: u8) -> Bits {
    Bits(vec![kind], 0)
}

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

/// `frames`: red, green, blue for each point; width and height are multiples of 16.
pub fn save(out: &Path, frames: &[Vec<u8>], width: usize, height: usize, fps: u32) -> anyhow::Result<()> {
    let (mw, mh) = (width / 16, height / 16);
    if mw * mh == 0 || width % 16 + height % 16 > 0 || width > 4096 || height > 4096 || fps == 0 || frames.is_empty() || frames.iter().any(|f| f.len() != width * height * 3) {
        bail!("these frames don't make a video");
    }
    let mut sps = unit(0x67);
    for b in [66, 0xC0, 40] { sps.put(b, 8) }
    for v in [0, 0, 2, 1] { sps.ue(v) }
    sps.put(0, 1);
    sps.ue(mw as u32 - 1);
    sps.ue(mh as u32 - 1);
    sps.put(0b1101, 4); // whole frames, 8x8, not cropped, about the colours:
    sps.put(0b001, 3);
    sps.put(5, 3);
    sps.put(0b01, 2);
    for v in [1, 1, 6] { sps.put(v, 8) }
    sps.put(0, 6);
    let sps = sps.end();
    let mut pps = unit(0x68);
    pps.ue(0);
    pps.ue(0);
    pps.put(0, 2);
    for _ in 0..3 { pps.ue(0) }
    pps.put(0, 3);
    for _ in 0..3 { pps.ue(0) }
    pps.put(0b100, 3);
    let pps = pps.end();

    let mut data = vec![];
    let mut sizes = vec![];
    for (n, f) in frames.iter().enumerate() {
        let at = |x: usize, y: usize| { let i = (y * width + x) * 3; [f[i] as f32, f[i + 1] as f32, f[i + 2] as f32] };
        let mut b = unit(0x65);
        for v in [0, 7, 0] { b.ue(v) }
        b.put(0, 4);
        b.ue(n as u32 % 2);
        b.put(0, 2);
        b.ue(0);
        b.ue(1);
        for my in 0..mh {
            for mx in 0..mw {
                b.ue(25);
                b.1 = 0; // the points start on a whole byte
                let (x0, y0) = (mx * 16, my * 16);
                for y in y0..y0 + 16 {
                    for x in x0..x0 + 16 {
                        let [r, g, l] = at(x, y);
                        b.0.push((16.5 + 0.256_788 * r + 0.504_129 * g + 0.097_906 * l) as u8);
                    }
                }
                for k in [[-0.148_223, -0.290_993, 0.439_216], [0.439_216, -0.367_788, -0.071_427f32]] {
                    for y in (y0..y0 + 16).step_by(2) {
                        for x in (x0..x0 + 16).step_by(2) {
                            let s: f32 = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)].iter().map(|p| p[0] * k[0] + p[1] * k[1] + p[2] * k[2]).sum();
                            b.0.push((128.5 + s / 4.0) as u8);
                        }
                    }
                }
            }
        }
        let b = b.end();
        sizes.push(b.len() as u32 + 4);
        data.extend((b.len() as u32).to_be_bytes());
        data.extend(b);
    }

    let n = frames.len() as u32;
    let (w, h) = (width as u32, height as u32);
    let turn = be(&[0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);
    let avcc = boxed(b"avcC", &[&[1, 66, 0xC0, 40, 0xFF, 0xE1], &(sps.len() as u16).to_be_bytes(), &sps, &[1], &(pps.len() as u16).to_be_bytes(), &pps]);
    let mut name = [0; 32];
    name[..7].copy_from_slice(b"\x06Ultron");
    let avc1 = boxed(b"avc1", &[&be(&[0, 1, 0, 0, 0, 0, w << 16 | h, 0x48_0000, 0x48_0000, 0]), &[0, 1], &name, &[0, 24, 0xFF, 0xFF], &avcc]);
    let head = |at: u32| {
        let stbl = boxed(b"stbl", &[&boxed(b"stsd", &[&be(&[0, 1]), &avc1]), &boxed(b"stts", &[&be(&[0, 1, n, 1000])]), &boxed(b"stsc", &[&be(&[0, 1, 1, n, 1])]),
                                    &boxed(b"stsz", &[&be(&[0, 0, n]), &be(&sizes)]), &boxed(b"stco", &[&be(&[0, 1, at])])]);
        let dinf = boxed(b"dinf", &[&boxed(b"dref", &[&be(&[0, 1]), &boxed(b"url ", &[&be(&[1])])])]);
        let minf = boxed(b"minf", &[&boxed(b"vmhd", &[&be(&[1, 0, 0])]), &dinf, &stbl]);
        let mdia = boxed(b"mdia", &[&boxed(b"mdhd", &[&be(&[0, 0, 0, fps * 1000, n * 1000, 0x55C4_0000])]), &boxed(b"hdlr", &[&be(&[0, 0]), b"vide", &be(&[0, 0, 0]), b"Ultron\0"]), &minf]);
        let tkhd = boxed(b"tkhd", &[&be(&[3, 0, 0, 1, 0, n * 1000, 0, 0, 0, 0]), &turn, &be(&[w << 16, h << 16])]);
        let mvhd = boxed(b"mvhd", &[&be(&[0, 0, 0, fps * 1000, n * 1000, 0x10000, 0x0100_0000, 0, 0]), &turn, &be(&[0, 0, 0, 0, 0, 0, 2])]);
        [boxed(b"ftyp", &[b"isom", &be(&[512]), b"isomiso2avc1mp41"]), boxed(b"moov", &[&mvhd, &boxed(b"trak", &[&tkhd, &mdia])])].concat()
    };
    let at = head(0).len() as u32 + 8;
    std::fs::write(out, [head(at), boxed(b"mdat", &[&data])].concat())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_file() {
        let d = tempfile::tempdir().unwrap();
        let out = std::env::var_os("ULTRON_TEST_FILM").map_or(d.path().join("a.mp4"), Into::into);
        let frame = |n: usize| (0..32 * 64 * 3).map(|i| if i / 3 % 64 / 8 == n { 255 } else { (i % 3 * 90) as u8 }).collect::<Vec<u8>>();
        save(&out, &(0..8).map(frame).collect::<Vec<_>>(), 64, 32, 8).unwrap();
        let b = std::fs::read(&out).unwrap();
        // the boxes are nested right, and the table points at the first frame
        let (mut at, mut names) = (0, vec![]);
        while at < b.len() {
            names.push(String::from_utf8_lossy(&b[at + 4..at + 8]).into_owned());
            at += u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        }
        assert_eq!((at, names.join(" ")), (b.len(), "ftyp moov mdat".into()));
        let p = b.windows(4).position(|w| w == b"stco").unwrap();
        let first = u32::from_be_bytes(b[p + 12..p + 16].try_into().unwrap()) as usize;
        assert_eq!((&b[first - 4..first], b[first + 4]), (&b"mdat"[..], 0x65));
        assert!(save(&out, &[vec![0; 9]], 64, 32, 8).is_err() && save(&out, &[], 64, 32, 8).is_err());
    }
}
