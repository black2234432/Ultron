//! Bad sound, made from good sound: what a laptop's microphone hears in a real room.
#![allow(dead_code)]

/// Random numbers that are the same each time.
pub struct Dice(u64);
impl Dice {
    pub fn new(seed: u64) -> Self { Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1) }
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

pub fn loud(a: &[f32]) -> f32 { (a.iter().map(|x| x * x).sum::<f32>() / a.len().max(1) as f32).sqrt() }
/// How loud the speech itself is: the loudest tenth of the 30 ms pieces.
fn speech(a: &[f32]) -> f32 {
    let mut r: Vec<f32> = a.chunks(480).map(loud).collect();
    r.sort_by(f32::total_cmp);
    r[(r.len() * 9 / 10).min(r.len() - 1)]
}

/// Sounds of a room, `n` samples, with a mean loudness of 1.
pub fn room(kind: &str, n: usize, seed: u64) -> Vec<f32> {
    let mut d = Dice::new(seed);
    let mut v: Vec<f32> = match kind {
        "hiss" => (0..n).map(|_| d.next()).collect(),
        // a fan: low noise and the hum of the mains
        "fan" => { let mut low = 0.0; (0..n).map(|i| { low = 0.97 * low + 0.03 * d.next(); let t = i as f32 / 16000.0;
            low * 6.0 + 0.15 * (t * 100.0 * std::f32::consts::TAU).sin() + 0.08 * d.next() }).collect() }
        // a keyboard: short knocks
        "keys" => { let mut left = 0.0f32; let mut next = 2000usize; (0..n).map(|i| { if i == next { left = 1.0; next += 1800 + ((d.next() + 1.0) * 1800.0) as usize; }
            left *= 0.993; left * d.next() }).collect() }
        // music: chords with a beat
        "music" => (0..n).map(|i| { let t = i as f32 / 16000.0; let bar = (t * 2.0) as usize;
            let root = [220.0f32, 174.6, 261.6, 196.0][bar / 2 % 4]; let e = (-(t * 2.0).fract() * 3.0).exp();
            [1.0f32, 1.26, 1.5, 2.0].iter().map(|k| (t * root * k * std::f32::consts::TAU).sin()).sum::<f32>() * (0.4 + e) + if (t * 2.0).fract() < 0.06 { d.next() * 3.0 } else { 0.0 } }).collect(),
        _ => panic!("no such room: {kind}"),
    };
    let l = loud(&v).max(1e-9);
    v.iter_mut().for_each(|x| *x /= l);
    v
}

/// The sound with something else in the room, `db` quieter than the voice.
pub fn with(a: &[f32], other: &[f32], db: f32) -> Vec<f32> {
    let k = speech(a) * 10f32.powf(-db / 20.0) / loud(other).max(1e-9);
    a.iter().zip(other.iter().cycle()).map(|(x, y)| x + y * k).collect()
}

pub const FAULTS: [&str; 12] = ["clean", "quiet", "too loud", "echo", "cheap microphone", "fan", "hiss", "keyboard", "music", "cut out", "fast", "far away"];

/// `a` as it sounds with this fault.
pub fn fault(a: &[f32], kind: &str, seed: u64) -> Vec<f32> {
    let n = a.len();
    match kind {
        "clean" => a.to_vec(),
        "quiet" => { let k = 0.04 / speech(a).max(1e-6); a.iter().map(|x| x * k).collect() }
        "too loud" => { let k = 0.45 / speech(a).max(1e-6); a.iter().map(|x| (x * k).clamp(-1.0, 1.0)).collect() }
        "echo" => {
            // a bare room: a tail of 0.35 s
            let mut d = Dice::new(seed);
            let taps: Vec<(usize, f32)> = (0..60).map(|i| { let t = 0.004 + 0.35 * (i as f32 + 0.5 * d.next()).max(0.0) / 60.0;
                ((t * 16000.0) as usize, d.next() * 0.45 * (-t * 9.0).exp()) }).collect();
            (0..n).map(|i| a[i] + taps.iter().filter(|t| t.0 <= i).map(|t| a[i - t.0] * t.1).sum::<f32>()).collect()
        }
        "cheap microphone" => {
            // 300 to 3,400 Hz and 8 bits
            let (mut lo, mut l1, mut l2) = (0.0, 0.0, 0.0);
            a.iter().map(|x| { lo += 0.11 * (x - lo); let h = x - lo; l1 += 0.73 * (h - l1); l2 += 0.73 * (l1 - l2); (l2 * 128.0).round() / 128.0 }).collect()
        }
        "fan" => with(a, &room("fan", n, seed), 12.0),
        "hiss" => with(a, &room("hiss", n, seed), 15.0),
        "keyboard" => with(a, &room("keys", n, seed), 12.0),
        "music" => with(a, &room("music", n, seed), 12.0),
        // the driver loses 40 ms now and then
        "cut out" => { let mut d = Dice::new(seed); let mut b = a.to_vec(); let mut i = 4000; while i + 640 < n { b[i..i + 640].fill(0.0); i += 9000 + ((d.next() + 1.0) * 4000.0) as usize; } b }
        "fast" => (0..(n as f32 / 1.2) as usize).map(|i| { let x = i as f32 * 1.2; let k = x as usize; let f = x - k as f32; a[k] * (1.0 - f) + a[(k + 1).min(n - 1)] * f }).collect(),
        "far away" => with(&fault(&fault(a, "echo", seed), "quiet", seed), &room("fan", n, seed), 14.0),
        _ => panic!("no such fault: {kind}"),
    }
}
