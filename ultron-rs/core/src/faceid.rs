//! Face ID: Ultron opens for the owner's face, seen by the PC's own camera. Nothing leaves the PC, and no picture is kept:
//! only numbers that describe the face from the front, from both sides and from below (data\faceid.json).
//!
//! An ordinary camera has no depth sensor, so the depth comes from movement. The owner looks at the camera, then turns
//! the head the way Ultron asks (another way each time). On a photo or a screen, however it is held, every point stays on
//! one flat surface; on a head, the nose moves in front of the cheeks. `off_flat` measures that. The same face must be
//! seen from the front and from the side, and another model looks for the signs of a screen or of paper (`Look::real`).
//! The models that read the pictures: voice/src/face.rs. The camera: camera.rs. When Ultron asks for the face: faceguard.rs.
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How alike two faces must be, from the front and turned. 1,100 pairs of strangers: none above 0.40.
const FRONT: f32 = 0.50;
const TURNED: f32 = 0.45;
/// How sure the photo and screen model must be that the face is real, over the whole check. Real people: 0.69 and more;
/// phones and screens: under 0.40.
const REAL: f32 = 0.55;
/// How far the points must leave a flat surface, for the width of the face. Photos and screens stay under 0.055.
const DEPTH: f32 = 0.07;
/// How far to turn: the nose between the cheeks (0: in the middle, 1: at a cheek), and between the eyes and the mouth.
const SIDE: f32 = 0.60;
const UP: f32 = 0.20;
/// Eyes open: the height of the opening for its width. 191 computer-made faces looking ahead: open 0.25 and more, closed
/// 0.03 (under 0.1 for 95 of 100). Real people: 0.2 to 0.35, 0.15 for narrow eyes, so the owner's own eyes count too.
const OPEN: f32 = 0.11;
const OPEN_LEAST: f32 = 0.09;
/// One eye against the other: a wink is far under this, a head a little turned isn't.
const PAIR: f32 = 0.55;
/// Mouth closed: the gap between the lips for the width of the mouth. Closed: under 0.05; yawning, shouting: 0.3 and more.
const SHUT: f32 = 0.12;
/// Pictures needed for each step.
const LOOKS: usize = 4;
const TURNS: usize = 2;
/// Face ID stops after this many faces that aren't the owner's: the PIN then.
pub const TRIES: i64 = 3;

/// One picture from the camera: red, green, blue.
#[derive(Clone, Default)]
pub struct Frame { pub w: usize, pub h: usize, pub rgb: Vec<u8> }

impl Frame {
    /// How light it is, 0 to 1.
    pub fn light(&self) -> f32 {
        let n = self.rgb.len() / 97 + 1;
        self.rgb.iter().step_by(97).map(|v| *v as f32).sum::<f32>() / n as f32 / 255.0
    }
}

/// What the models see in one picture: the largest face.
#[derive(Clone, Default, Debug)]
pub struct Look {
    /// where it is: left, top, width, height
    pub face: [f32; 4],
    /// MediaPipe's 468 points
    pub points: Vec<[f32; 2]>,
    /// how open the right and the left eye are, each seen alone (None: turned away, or not measured)
    pub eyes: Option<[f32; 2]>,
    /// a real face (1), or paper or a screen (0)
    pub real: f32,
    /// whose it is: 128 numbers, length 1
    pub id: Vec<f32>,
    /// how many faces are in the picture
    pub faces: usize,
}

impl Look {
    fn open(&self) -> [f32; 2] { self.eyes.unwrap_or_else(|| eyes(&self.points)) }
}

pub trait Eyes: Send { fn look(&mut self, im: &Frame) -> anyhow::Result<Option<Look>>; }
pub trait Camera { /** the next picture (waits for it) */ fn next(&mut self) -> anyhow::Result<Frame>; }

/// The camera and the models, given by the desktop app.
pub struct Parts {
    pub cameras: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    /// opens the camera with this name (empty: the default one); called on the thread that uses it
    pub open: Box<dyn Fn(&str) -> anyhow::Result<Box<dyn Camera>> + Send + Sync>,
    pub eyes: Box<dyn Fn() -> anyhow::Result<Box<dyn Eyes>> + Send + Sync>,
    /// a small JPEG for the dashboard
    pub jpeg: Box<dyn Fn(&Frame) -> Vec<u8> + Send + Sync>,
    pub installed: Box<dyn Fn() -> bool + Send + Sync>,
}

// ------------------------------------------------------------------------------------------------- the geometry

/// Points that don't move with the mouth or the eyes: nose, forehead, corners of the eyes, cheeks, outline.
const BONES: [usize; 54] = [1, 4, 5, 6, 168, 197, 195, 2, 98, 327, 33, 133, 362, 263, 10, 151, 9, 8, 234, 454, 127, 356, 93, 323, 132, 361, 54, 284,
    103, 332, 67, 297, 109, 338, 21, 251, 162, 389, 50, 280, 205, 425, 117, 346, 123, 352, 48, 278, 115, 344, 122, 351, 129, 358];
const ALL: usize = 468;

fn along(p: &[[f32; 2]], from: [f32; 2], to: [f32; 2]) -> f32 {
    let (ax, ay) = (to[0] - from[0], to[1] - from[1]);
    ((p[1][0] - from[0]) * ax + (p[1][1] - from[1]) * ay) / (ax * ax + ay * ay).max(1e-6)
}
/// Where the nose is between the cheeks: 0 in the middle, more than 0 when the owner turns to their left.
fn sideways(p: &[[f32; 2]]) -> f32 { 2.0 * along(p, p[234], p[454]) - 1.0 }
/// Where the nose is between the eyes (0) and the mouth (1): smaller when the owner looks up.
fn upwards(p: &[[f32; 2]]) -> f32 {
    let mid = |a: usize, b: usize| [(p[a][0] + p[b][0]) / 2.0, (p[a][1] + p[b][1]) / 2.0];
    along(p, mid(33, 263), mid(61, 291))
}
fn apart(p: &[[f32; 2]], a: usize, b: usize) -> f32 { (p[a][0] - p[b][0]).hypot(p[a][1] - p[b][1]) }
/// How open the right and the left eye are.
pub fn eyes(p: &[[f32; 2]]) -> [f32; 2] {
    let eye = |c: [usize; 2], lids: [[usize; 2]; 3]| lids.iter().map(|l| apart(p, l[0], l[1])).sum::<f32>() / 3.0 / apart(p, c[0], c[1]).max(1e-3);
    [eye([33, 133], [[160, 144], [159, 145], [158, 153]]), eye([263, 362], [[387, 373], [386, 374], [385, 380]])]
}
fn mouth(p: &[[f32; 2]]) -> f32 { apart(p, 13, 14) / apart(p, 61, 291).max(1e-3) }
/// Not a face at rest (both eyes open, mouth closed): what to say. `own`: how open the owner's eyes usually are.
fn grimace(look: &Look, own: Option<f32>) -> Option<&'static str> {
    let p = &look.points;
    let [r, l] = look.open();
    let least = own.map_or(OPEN, |o| (o * 0.55).clamp(OPEN_LEAST, 0.2));
    if r.min(l) < least || r.min(l) < r.max(l) * PAIR { return Some("eyes") }
    (mouth(p) > SHUT).then_some("mouth")
}
fn width(p: &[[f32; 2]]) -> f32 { (p[454][0] - p[234][0]).hypot(p[454][1] - p[234][1]) }

/// The points that matter, around 0 and with a mean size of 1; and that size.
fn level(p: &[[f32; 2]]) -> (Vec<[f64; 2]>, f64) {
    let n = BONES.len() as f64;
    let m = [0, 1].map(|c| BONES.iter().map(|i| p[*i][c] as f64).sum::<f64>() / n);
    let q: Vec<[f64; 2]> = BONES.iter().map(|i| [p[*i][0] as f64 - m[0], p[*i][1] as f64 - m[1]]).collect();
    let s = (q.iter().map(|q| q[0].hypot(q[1])).sum::<f64>() / n).max(1e-9);
    (q.iter().map(|q| [q[0] / s, q[1] / s]).collect(), s)
}

/// How far the points of `b` are from any flat picture of `a`, for the width of the face: the best homography is taken
/// away (everything a flat thing can do in front of a camera: move, turn, tilt, come closer), what remains is depth.
fn off_flat(a: &[[f64; 2]], b: &[[f32; 2]]) -> f32 {
    let (y, size) = level(b);
    let mut m = [[0.0f64; 9]; 9];
    for (p, q) in a.iter().zip(&y) {
        let (u, v, s, t) = (p[0], p[1], q[0], q[1]);
        for r in [[u, v, 1.0, 0.0, 0.0, 0.0, -s * u, -s * v, -s], [0.0, 0.0, 0.0, u, v, 1.0, -t * u, -t * v, -t]] {
            for i in 0..9 { for j in 0..9 { m[i][j] += r[i] * r[j] } }
        }
    }
    let h = smallest(m);
    let sum: f64 = a.iter().zip(&y).map(|(p, q)| {
        let at = |i: usize| h[i] * p[0] + h[i + 1] * p[1] + h[i + 2];
        let w = at(6);
        let w = if w.abs() < 1e-9 { 1e-9 } else { w };
        (at(0) / w - q[0]).powi(2) + (at(3) / w - q[1]).powi(2)
    }).sum();
    ((sum / a.len() as f64).sqrt() * size) as f32 / width(b).max(1.0)
}

/// The eigenvector of the smallest eigenvalue of a symmetric matrix (Jacobi's rotations).
fn smallest(mut m: [[f64; 9]; 9]) -> [f64; 9] {
    let mut v: [[f64; 9]; 9] = std::array::from_fn(|i| std::array::from_fn(|j| f64::from(i == j)));
    for _ in 0..40 {
        let off: f64 = (0..9).flat_map(|i| (0..i).map(move |j| (i, j))).map(|(i, j)| m[i][j] * m[i][j]).sum();
        if off < 1e-22 { break }
        for p in 0..9 {
            for q in p + 1..9 {
                if m[p][q].abs() < 1e-300 { continue }
                let th = (m[q][q] - m[p][p]) / (2.0 * m[p][q]);
                let t = (if th >= 0.0 { 1.0 } else { -1.0 }) / (th.abs() + (th * th + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..9 { let (a, b) = (m[k][p], m[k][q]); m[k][p] = c * a - s * b; m[k][q] = s * a + c * b; }
                for k in 0..9 { let (a, b) = (m[p][k], m[q][k]); m[p][k] = c * a - s * b; m[q][k] = s * a + c * b; }
                for r in v.iter_mut() { let (a, b) = (r[p], r[q]); r[p] = c * a - s * b; r[q] = s * a + c * b; }
            }
        }
    }
    let i = (0..9).min_by(|a, b| m[*a][*a].total_cmp(&m[*b][*b])).unwrap_or(0);
    std::array::from_fn(|k| v[k][i])
}

fn alike(a: &[f32], b: &[f32]) -> f32 { if a.len() == b.len() { a.iter().zip(b).map(|(x, y)| x * y).sum() } else { -1.0 } }

fn mean_id(ids: &[Vec<f32>]) -> Vec<f32> {
    let mut m = vec![0.0; ids.first().map_or(0, Vec::len)];
    for i in ids { for (a, b) in m.iter_mut().zip(i) { *a += b } }
    let n = m.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
    m.iter().map(|v| v / n).collect()
}

// ------------------------------------------------------------------------------------------------- the owner's face

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way { Left, Right, Up }
pub const WAYS: [Way; 3] = [Way::Left, Way::Right, Way::Up];

impl Way {
    pub fn name(self) -> &'static str { match self { Way::Left => "left", Way::Right => "right", Way::Up => "up" } }
    /// How far the head has gone this way since it looked straight ahead: 1 is enough.
    fn gone(self, p: &[[f32; 2]], side0: f32, up0: f32) -> f32 {
        match self {
            Way::Left => (sideways(p) - side0) / SIDE,
            Way::Right => (side0 - sideways(p)) / SIDE,
            Way::Up => (up0 - upwards(p)) / UP,
        }
    }
}

/// The owner's face as numbers: from the front, and turned each way.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Owner { pub front: Vec<f32>, pub turned: [Vec<f32>; 3], pub since: String, /** how open the eyes usually are (None: learned before that counted) */ pub eyes: Option<f32> }

pub fn file(root: &Path) -> PathBuf { root.join("data").join("faceid.json") }

impl Owner {
    pub fn load(root: &Path) -> Option<Self> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(file(root)).ok()?).ok()?;
        let l = |k: &str| -> Option<Vec<f32>> {
            let l: Vec<f32> = v[k].as_array()?.iter().map(|x| x.as_f64().map(|x| x as f32)).collect::<Option<_>>()?;
            let size = l.iter().map(|v| v * v).sum::<f32>();
            (l.len() == 128 && (0.9..1.1).contains(&size)).then_some(l)
        };
        Some(Self { front: l("front")?, turned: [l("left")?, l("right")?, l("up")?], since: v["since"].as_str().unwrap_or("").into(),
            eyes: v["eyes"].as_f64().map(|e| e as f32).filter(|e| (0.05..1.0).contains(e)) })
    }
    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        let f = file(root);
        std::fs::create_dir_all(f.parent().unwrap_or(root))?;
        let new = f.with_extension("json.new");
        std::fs::write(&new, json!({"front": self.front, "left": self.turned[0], "right": self.turned[1], "up": self.turned[2], "since": self.since, "eyes": self.eyes}).to_string())?;
        std::fs::rename(new, f)?;
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------- the judge

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum No {
    /// another face, a photo or a screen, a movement that wasn't asked for
    Stranger, Fake, WrongWay,
    /// nobody, or too slow: not held against anyone
    Nobody, Slow,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    /// what to say, the way to turn, how far it all is (0 to 1)
    Go { say: &'static str, way: Option<Way>, done: f32 },
    Yes,
    No(No),
}

/// Judges one check, or learns the owner's face (`owner` is None): one picture after the other.
pub struct Judge {
    owner: Option<Owner>,
    ways: Vec<Way>,
    at: usize,
    /// straight ahead: the points (level), the nose's place, and the pictures it comes from
    ahead: Vec<(Vec<[f64; 2]>, f32, f32)>,
    ids: Vec<Vec<f32>>,
    front: Vec<Vec<f32>>,
    turned: [Vec<Vec<f32>>; 3],
    real: (f32, usize),
    others: usize,
    wrong: usize,
    flat: usize,
    last: Option<(f64, [f32; 4])>,
    start: Option<f64>,
    step: f64,
    /// the way was done: back to the middle first
    back: bool,
    far: f32,
    /// how open the eyes were, looking ahead
    eyes: Vec<f32>,
    /// pictures in a row with an eye closed or the mouth open (one or two: a blink)
    grimaces: usize,
}

impl Judge {
    pub fn new(owner: Option<Owner>, ways: Vec<Way>) -> Self {
        Self { owner, ways, at: 0, ahead: vec![], ids: vec![], front: vec![], turned: Default::default(), real: (0.0, 0), others: 0, wrong: 0, flat: 0,
               last: None, start: None, step: 0.0, back: false, far: 0.0, eyes: vec![], grimaces: 0 }
    }
    /// The two ways to turn, others each time. Learning: all of them.
    pub fn ways(learn: bool) -> Vec<Way> {
        if learn { return WAYS.to_vec() }
        let mut r = [0u8; 8];
        if getrandom::fill(&mut r).is_err() { return WAYS.to_vec() } // never something that can be guessed
        let r = u64::from_le_bytes(r) as usize;
        let first = r % 3;
        // two: with one, a photo cut out along the face passed a few times in 1,000
        vec![WAYS[first], WAYS[(first + 1 + (r / 3) % 2) % 3]]
    }

    fn go(&self, say: &'static str) -> Step {
        let (n, part) = (1.0 + self.ways.len() as f32, if self.ahead.len() < LOOKS { self.ahead.len() as f32 / LOOKS as f32 } else {
            1.0 + self.at as f32 + if self.back { 0.0 } else { self.far.clamp(0.0, 0.95) } });
        Step::Go { say, way: (self.ahead.len() >= LOOKS && !self.back).then(|| self.ways.get(self.at).copied()).flatten(), done: (part / n).min(0.98) }
    }

    /// Everything again: the face went away or another one took its place.
    fn again(&mut self) {
        let (owner, ways, start, real) = (self.owner.take(), std::mem::take(&mut self.ways), self.start, self.real);
        let others = self.others;
        *self = Self { start, real, others, ..Self::new(owner, ways) };
    }

    /// One more picture, at `t` seconds.
    pub fn see(&mut self, t: f64, look: Option<&Look>, light: f32) -> Step {
        let learn = self.owner.is_none();
        let start = *self.start.get_or_insert(t);
        let late = t - start > if learn { 60.0 } else { 20.0 };
        let Some(l) = look.filter(|l| l.points.len() >= ALL) else {
            if let Some((when, _)) = self.last { if t - when > 0.8 { self.last = None; self.again(); } }
            if late || (!learn && t - start > 12.0 && self.real.1 == 0) { return Step::No(No::Nobody) }
            return self.go(if light < 0.12 { "dark" } else { "look" });
        };
        if late { return Step::No(No::Slow) }
        // one face, near enough, that doesn't jump: someone else can't take over in the middle
        if let Some((_, f)) = self.last {
            let c = |f: &[f32; 4]| [f[0] + f[2] / 2.0, f[1] + f[3] / 2.0];
            let (a, b) = (c(&f), c(&l.face));
            let size = f[2].max(l.face[2]);
            if (a[0] - b[0]).hypot(a[1] - b[1]) > size * 0.9 || !(0.5..2.0).contains(&(l.face[3] / f[3].max(1.0))) { self.again(); }
        }
        self.last = Some((t, l.face));
        if l.faces > 1 { self.again(); return self.go("one") }
        if width(&l.points) < 60.0 && self.ahead.len() < LOOKS { return self.go("closer") }
        self.real.0 += l.real;
        self.real.1 += 1;
        let real = self.real.0 / self.real.1 as f32;
        if self.real.1 >= 15 && real < REAL - 0.1 { return Step::No(No::Fake) }

        let (side, up) = (sideways(&l.points), upwards(&l.points));
        // both eyes open and the mouth closed, whenever the owner looks ahead
        let rest = grimace(l, self.owner.as_ref().and_then(|o| o.eyes));
        self.grimaces = if rest.is_some() { self.grimaces + 1 } else { 0 };
        // 1. straight ahead
        if self.ahead.len() < LOOKS {
            if side.abs() > 0.3 || !(0.33..0.85).contains(&up) { self.ahead.clear(); self.ids.clear(); return self.go("straight") }
            // (another face is told so whatever it does)
            if let (Some(what), true) = (rest, self.owner.as_ref().is_none_or(|o| alike(&o.front, &l.id) >= FRONT)) {
                if self.grimaces < 3 { return self.go("look") }
                self.ahead.clear();
                self.ids.clear();
                self.eyes.clear();
                return self.go(what);
            }
            if let Some(o) = &self.owner {
                if alike(&o.front, &l.id) < FRONT {
                    // (in the dark, or with the lens covered, nobody looks like themselves)
                    if light < 0.1 { return self.go("dark") }
                    self.others += 1;
                    self.ahead.clear();
                    self.ids.clear();
                    return if self.others >= 12 { Step::No(No::Stranger) } else { self.go("look") };
                }
            }
            // the same face, still
            if self.ahead.last().is_some_and(|a| (a.1 - side).abs() > 0.12 || (a.2 - up).abs() > 0.08) { self.ahead.clear(); self.ids.clear(); }
            self.ahead.push((level(&l.points).0, side, up));
            self.ids.push(l.id.clone());
            self.eyes.extend(l.open());
            if self.ahead.len() == LOOKS { self.front = self.ids.clone(); self.ids.clear(); self.step = t; }
            return self.go("look");
        }
        let n = self.ahead.len() as f32;
        let (side0, up0) = (self.ahead.iter().map(|a| a.1).sum::<f32>() / n, self.ahead.iter().map(|a| a.2).sum::<f32>() / n);
        // 2. each way that was asked for, and back in between
        if self.back {
            if let Some(what) = rest.filter(|_| (side - side0).abs() < 0.3 && (up - up0).abs() < 0.13) {
                if t - self.step > 8.0 { return Step::No(No::Slow) }
                return self.go(if self.grimaces < 3 { "back" } else { what });
            }
            if (side - side0).abs() < 0.3 && (up - up0).abs() < 0.13 {
                let me = self.owner.as_ref().map_or_else(|| mean_id(&self.front), |o| o.front.clone());
                if alike(&me, &l.id) >= FRONT { self.ids.push(l.id.clone()); }
                if self.ids.len() >= 2 {
                    self.front.append(&mut self.ids);
                    self.back = false;
                    self.step = t;
                    self.far = 0.0;
                    if self.at == self.ways.len() { return if real >= REAL && self.real.1 >= 10 { Step::Yes } else { Step::No(No::Fake) } }
                }
            }
            if t - self.step > 8.0 { return Step::No(No::Slow) }
            return self.go("back");
        }
        let way = self.ways[self.at];
        self.far = way.gone(&l.points, side0, up0);
        // another way than the one asked for: a film of the owner, perhaps
        if !learn && WAYS.iter().any(|w| *w != way && w.gone(&l.points, side0, up0) > 1.0) && self.far < 0.6 {
            self.wrong += 1;
            if self.wrong >= 3 { return Step::No(No::WrongWay) }
        }
        let most = if way == Way::Up { 3.5 } else { 2.2 };
        if self.far >= 1.0 && self.far < most {
            let base = Self::middle(&self.ahead);
            if off_flat(&base, &l.points) < DEPTH {
                // it turned like a flat thing
                self.flat += 1;
                if self.flat >= if learn { 40 } else { 8 } { return Step::No(No::Fake) }
            } else {
                let side_of = |o: &Owner| alike(&o.turned[way as usize], &l.id) >= TURNED;
                let ok = match &self.owner { Some(o) => side_of(o), None => way == Way::Up || alike(&mean_id(&self.front), &l.id) >= 0.35 };
                if ok { self.ids.push(l.id.clone()) }
                if self.ids.len() >= if learn { LOOKS + 1 } else { TURNS } {
                    self.turned[way as usize].append(&mut self.ids);
                    self.at += 1;
                    self.back = true;
                    self.step = t;
                    return self.go("back");
                }
            }
        }
        if t - self.step > if learn { 20.0 } else { 8.0 } { return Step::No(No::Slow) }
        self.go(if self.far >= most { "less" } else { "turn" })
    }

    /// The pictures straight ahead as one.
    fn middle(a: &[(Vec<[f64; 2]>, f32, f32)]) -> Vec<[f64; 2]> {
        (0..BONES.len()).map(|i| [0, 1].map(|c| a.iter().map(|a| a.0[i][c]).sum::<f64>() / a.len() as f64)).collect()
    }

    /// What was learned (after `Step::Yes`).
    pub fn learned(&self) -> Owner {
        let mut e = self.eyes.clone();
        e.sort_by(f32::total_cmp);
        Owner { eyes: e.get(e.len() / 2).copied(), front: mean_id(&self.front), turned: std::array::from_fn(|i| mean_id(&self.turned[i])), since: chrono::Local::now().format("%Y-%m-%d").to_string() }
    }
}

// ------------------------------------------------------------------------------------------------- the camera at work

#[derive(Default)]
struct Shown { began: Option<Instant>, step: Option<Step>, picture: Vec<u8>, error: String, asked: Option<Instant>, learned: Option<Owner> }

/// One check (or one lesson) with the camera, on its own threads. It stops by itself when nobody asks about it any more.
pub struct Job { shown: Mutex<Shown>, stop: AtomicBool, pub learn: bool, /** the answer was used */ pub taken: AtomicBool }

impl Job {
    pub fn start(parts: Arc<Parts>, camera: String, owner: Option<Owner>) -> Arc<Self> {
        let learn = owner.is_none();
        let job = Arc::new(Self { shown: Mutex::new(Shown { began: Some(Instant::now()), asked: Some(Instant::now()), ..Default::default() }), stop: AtomicBool::new(false), learn, taken: AtomicBool::new(false) });
        let me = job.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.work(&parts, &camera, owner)));
            if let Err(e) = r.unwrap_or_else(|_| Err(anyhow::anyhow!("the camera stopped"))) { me.shown.lock().error = e.to_string(); }
            me.stop.store(true, SeqCst);
        });
        job
    }

    fn over(&self) -> bool { self.stop.load(SeqCst) || self.shown.lock().asked.is_some_and(|a| a.elapsed() > Duration::from_secs(4)) }

    fn work(&self, parts: &Parts, camera: &str, owner: Option<Owner>) -> anyhow::Result<()> {
        let mut cam = (parts.open)(camera)?;
        // the picture on the screen is live: the models look at the newest one, on another thread
        let newest: Mutex<Option<Frame>> = Mutex::new(None);
        let failed = Mutex::new(None);
        std::thread::scope(|s| {
            s.spawn(|| {
                let look = || -> anyhow::Result<()> {
                    let mut eyes = (parts.eyes)()?;
                    let mut judge = Judge::new(owner, Judge::ways(self.learn));
                    let began = Instant::now();
                    while !self.over() {
                        let Some(f) = newest.lock().take() else { std::thread::sleep(Duration::from_millis(5)); continue };
                        let seen = eyes.look(&f)?;
                        let step = judge.see(began.elapsed().as_secs_f64(), seen.as_ref(), f.light());
                        let end = !matches!(step, Step::Go { .. });
                        let mut sh = self.shown.lock();
                        if step == Step::Yes && self.learn { sh.learned = Some(judge.learned()); }
                        sh.step = Some(step);
                        if end { break }
                    }
                    Ok(())
                };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(look));
                if let Err(e) = r.unwrap_or_else(|_| Err(anyhow::anyhow!("Face ID's models stopped"))) { *failed.lock() = Some(e); }
                self.stop.store(true, SeqCst);
            });
            while !self.over() {
                match cam.next() {
                    Ok(f) => {
                        let p = (parts.jpeg)(&f);
                        self.shown.lock().picture = p;
                        *newest.lock() = Some(f);
                    }
                    Err(e) => { let mut l = failed.lock(); if l.is_none() { *l = Some(e) } drop(l); self.stop.store(true, SeqCst); }
                }
            }
        });
        failed.into_inner().map_or(Ok(()), Err)
    }

    pub fn stop(&self) { self.stop.store(true, SeqCst) }
    pub fn learned(&self) -> Option<Owner> { self.shown.lock().learned.take() }

    /// (how it ended, what the dashboard shows)
    pub fn status(&self) -> (Option<Step>, Value) {
        let mut s = self.shown.lock();
        s.asked = Some(Instant::now());
        if s.picture.is_empty() && s.error.is_empty() && s.began.is_some_and(|b| b.elapsed() > Duration::from_secs(12)) {
            s.error = "the camera doesn't answer".into();
            self.stop();
        }
        let picture = if s.picture.is_empty() { String::new() } else { format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&s.picture)) };
        let step = s.step.clone();
        let mut v = json!({"ok": true, "stage": "look", "say": "look", "way": null, "done": 0.0, "picture": picture});
        match &step {
            Some(Step::Go { say, way, done }) => { v["say"] = json!(say); v["way"] = json!(way.map(Way::name)); v["done"] = json!(done); }
            Some(Step::Yes) => { v["stage"] = json!("yes"); v["done"] = json!(1.0); }
            Some(Step::No(n)) => { v["stage"] = json!("no"); v["say"] = json!(match n {
                No::Stranger => "stranger", No::Fake => "fake", No::WrongWay => "wrong", No::Nobody => "nobody", No::Slow => "slow" }); }
            None if !s.error.is_empty() => { v["stage"] = json!("error"); v["error"] = json!(s.error); }
            None => {}
        }
        if !s.error.is_empty() && !matches!(step, Some(Step::Yes | Step::No(_))) { v["stage"] = json!("error"); v["error"] = json!(s.error); }
        (step.filter(|s| !matches!(s, Step::Go { .. })), v)
    }
}

/// A made-up head and a made-up camera, for the tests (here and in tests/face.rs).
#[doc(hidden)]
pub mod made_up {
    use super::*;
    /// Its 468 points in space (x to the right, y down, z to the camera), a little different for each index.
    fn head() -> Vec<[f32; 3]> {
        let mut p: Vec<[f32; 3]> = (0..ALL).map(|i| {
            let (a, r) = (i as f32 * 2.399, (i as f32 / ALL as f32).sqrt() * 0.95);
            let (x, y) = (r * a.cos(), r * a.sin());
            [x, y * 1.3, (1.0 - r * r).max(0.0).sqrt() * 0.9]
        }).collect();
        for (i, v) in [(1, [0.0, 0.1, 1.35]), (4, [0.0, 0.05, 1.33]), (5, [0.0, -0.05, 1.25]), (195, [0.0, -0.15, 1.15]), (197, [0.0, -0.25, 1.05]),
                       (6, [0.0, -0.35, 0.95]), (168, [0.0, -0.45, 0.88]), (2, [0.0, 0.25, 1.1]), (98, [-0.2, 0.2, 0.95]), (327, [0.2, 0.2, 0.95]), (234, [-1.0, 0.0, 0.0]), (454, [1.0, 0.0, 0.0]), (33, [-0.45, -0.35, 0.72]),
                       (263, [0.45, -0.35, 0.72]), (61, [-0.3, 0.55, 0.8]), (291, [0.3, 0.55, 0.8])] { p[i] = v; }
        // the eyelids and the lips: eyes open, mouth closed
        for (c, x) in [([133, 160, 144, 159, 145, 158, 153], -1.0f32), ([362, 387, 373, 386, 374, 385, 380], 1.0)] {
            p[c[0]] = [0.15 * x, -0.35, 0.8];
            for k in 0..3 {
                let at = (0.375 - 0.075 * k as f32) * x;
                p[c[1 + 2 * k]] = [at, -0.39, 0.8];
                p[c[2 + 2 * k]] = [at, -0.31, 0.8];
            }
        }
        (p[13], p[14]) = ([0.0, 0.545, 0.88], [0.0, 0.555, 0.88]);
        p
    }
    /// Turned by these angles (degrees; to the left of the person, and up), or only a picture of it (flat).
    pub fn points(left: f32, up: f32, flat: bool) -> Vec<[f32; 2]> {
        let (sy, cy) = left.to_radians().sin_cos();
        let (sx, cx) = up.to_radians().sin_cos();
        head().into_iter().map(|[x, y, z]| {
            let z = if flat { 0.0 } else { z };
            let (x, z) = (x * cy + z * sy, z * cy - x * sy);
            let (y, z) = (y * cx - z * sx, z * cx + y * sx);
            let k = 100.0 * 8.0 / (8.0 - z);
            [320.0 + x * k, 240.0 + y * k]
        }).collect()
    }
    /// Someone's 128 numbers: another person for another `n`.
    pub fn who(n: usize) -> Vec<f32> { (0..128).map(|i| f32::from(i == n)).collect() }
    /// The same face with its right eye, its left eye closed, or its mouth open.
    pub fn pulling(mut l: Look, right: bool, left: bool, open: bool) -> Look {
        let p = &mut l.points;
        for (closed, lids) in [(right, [[160, 144], [159, 145], [158, 153]]), (left, [[387, 373], [386, 374], [385, 380]])] {
            if closed { for [a, b] in lids { p[a] = [p[b][0], p[b][1] - 1.0]; } }
        }
        if open { p[14][1] += 40.0; }
        l
    }
    pub fn look(left: f32, up: f32, person: usize) -> Look {
        Look { face: [220.0, 110.0, 200.0, 260.0], points: points(left, up, false), eyes: None, real: 0.95, id: who(person), faces: 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::{made_up::*, *};

    fn owner(n: usize) -> Owner { Owner { front: who(n), turned: [who(n), who(n), who(n)], since: "2026-12-26".into(), eyes: None } }
    /// Where the head is while Ultron asks for `way`.
    fn toward(way: Option<Way>) -> (f32, f32) {
        match way { None => (0.0, 0.0), Some(Way::Left) => (32.0, 0.0), Some(Way::Right) => (-32.0, 0.0), Some(Way::Up) => (0.0, 34.0) }
    }
    /// Someone who does what Ultron asks, as `f` shows it.
    fn obey(mut j: Judge, f: impl Fn(f32, f32) -> Option<Look>) -> (Step, Judge) {
        let mut way = None;
        for n in 0..1000 {
            let (l, u) = toward(way);
            match j.see(n as f64 / 12.0, f(l, u).as_ref(), 0.5) { Step::Go { way: w, .. } => way = w, end => return (end, j) }
        }
        panic!("never ends")
    }

    #[test]
    fn a_head_is_not_flat() {
        let front = level(&points(0.0, 0.0, false)).0;
        assert!(off_flat(&front, &points(32.0, 0.0, false)) > DEPTH);
        assert!(off_flat(&front, &points(0.0, 34.0, false)) > DEPTH);
        assert!(off_flat(&front, &points(3.0, 2.0, false)) < DEPTH);
        // a photo, however it is held
        let photo = level(&points(0.0, 0.0, true)).0;
        for (l, u) in [(0.0, 0.0), (35.0, 0.0), (-60.0, 10.0), (20.0, 40.0), (65.0, -30.0)] {
            assert!(off_flat(&photo, &points(l, u, true)) < 0.002, "{l} {u}");
        }
    }

    #[test]
    fn the_owner_learns_then_opens() {
        let (end, j) = obey(Judge::new(None, Judge::ways(true)), |l, u| Some(look(l, u, 7)));
        assert_eq!(end, Step::Yes);
        let me = j.learned();
        assert!(alike(&me.front, &who(7)) > 0.99 && me.turned.iter().all(|t| alike(t, &who(7)) > 0.99));
        let dir = tempfile::tempdir().unwrap();
        me.save(dir.path()).unwrap();
        let me = Owner::load(dir.path()).unwrap();
        for a in WAYS { for b in WAYS { if a != b {
            assert_eq!(obey(Judge::new(Some(me.clone()), vec![a, b]), |l, u| Some(look(l, u, 7))).0, Step::Yes, "{a:?} {b:?}");
            // someone else
            assert_eq!(obey(Judge::new(Some(me.clone()), vec![a, b]), |l, u| Some(look(l, u, 8))).0, Step::No(No::Stranger));
        } } }
        // a damaged file is no face at all
        std::fs::write(file(dir.path()), r#"{"front": [1, 0]}"#).unwrap();
        assert!(Owner::load(dir.path()).is_none());
    }

    #[test]
    fn what_stays_out() {
        let j = || Judge::new(Some(owner(7)), vec![Way::Left, Way::Up]);
        // a screen
        assert_eq!(obey(j(), |l, u| Some(Look { real: 0.2, ..look(l, u, 7) })).0, Step::No(No::Fake));
        // a photo of the owner, turned as asked: it never moves like a head
        assert!(matches!(obey(j(), |l, u| Some(Look { points: points(l, u, true), ..look(0.0, 0.0, 7) })).0, Step::No(No::Slow | No::Fake)));
        // a film of the owner, turning the other way
        assert_eq!(obey(j(), |l, u| Some(look(-l, u, 7))).0, Step::No(No::WrongWay));
        // the owner in front, someone else for the turn
        assert_eq!(obey(j(), |l, u| Some(look(l, u, if l > 5.0 { 8 } else { 7 }))).0, Step::No(No::Slow));
        // nobody; someone who doesn't move; two people
        assert_eq!(obey(j(), |_, _| None).0, Step::No(No::Nobody));
        assert_eq!(obey(j(), |_, _| Some(look(0.0, 0.0, 7))).0, Step::No(No::Slow));
        assert_eq!(obey(j(), |l, u| Some(Look { faces: 2, ..look(l, u, 7) })).0, Step::No(No::Slow));
    }

    #[test]
    fn only_a_face_at_rest() {
        let last = |mut j: Judge, f: &dyn Fn(f32, f32) -> Look| {
            let (mut way, mut said) = (None, vec![]);
            for n in 0..1000 {
                let (l, u) = toward(way);
                match j.see(n as f64 / 12.0, Some(&f(l, u)), 0.5) { Step::Go { way: w, say, .. } => { way = w; said.push(say); } end => return (end, said) }
            }
            panic!("never ends")
        };
        for learn in [false, true] {
            let j = || Judge::new((!learn).then(|| Owner { eyes: Some(0.29), ..owner(7) }), vec![Way::Left, Way::Up, Way::Right]);
            for (r, l, m, hint) in [(true, false, false, "eyes"), (false, true, false, "eyes"), (true, true, false, "eyes"), (false, false, true, "mouth")] {
                // all along; then only at the end, once the head was turned
                let (end, said) = last(j(), &|a, b| pulling(look(a, b, 7), r, l, m));
                assert!(end == Step::No(No::Slow) && said.contains(&hint), "{hint} {end:?}");
                let turned = std::cell::Cell::new(false);
                let (end, said) = last(j(), &|a, b| { if a != 0.0 { turned.set(true) } if turned.get() && a == 0.0 { pulling(look(a, b, 7), r, l, m) } else { look(a, b, 7) } });
                assert!(end == Step::No(No::Slow) && said.contains(&hint), "{hint} at the end: {end:?}");
            }
            // a blink now and then is nothing
            let n = std::cell::Cell::new(0);
            assert_eq!(last(j(), &|a, b| { n.set(n.get() + 1); pulling(look(a, b, 7), n.get() % 5 < 2, n.get() % 5 < 2, false) }).0, Step::Yes);
        }
        // someone else is told so, eyes closed or not
        assert_eq!(last(Judge::new(Some(owner(7)), vec![Way::Left, Way::Up]), &|a, b| pulling(look(a, b, 8), true, true, false)).0, Step::No(No::Stranger));
    }

    #[test]
    fn another_face_starts_again() {
        let mut j = Judge::new(Some(owner(7)), vec![Way::Left, Way::Up]);
        for n in 0..LOOKS { j.see(n as f64 / 12.0, Some(&look(0.0, 0.0, 7)), 0.5); }
        assert!(matches!(j.see(0.5, Some(&look(0.0, 0.0, 7)), 0.5), Step::Go { way: Some(Way::Left), .. }));
        // the face jumps to another place: from the start
        let there = Look { face: [600.0, 110.0, 200.0, 260.0], ..look(32.0, 0.0, 7) };
        assert!(matches!(j.see(0.6, Some(&there), 0.5), Step::Go { way: None, .. }));
        assert!(j.ahead.is_empty());
    }

    #[test]
    fn the_ways_change() {
        let all: Vec<Vec<Way>> = (0..200).map(|_| Judge::ways(false)).collect();
        assert!(all.iter().all(|w| w.len() == 2 && w[0] != w[1]));
        for a in WAYS { for b in WAYS { if a != b { assert!(all.contains(&vec![a, b])) } } }
    }
}
