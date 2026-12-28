//! Part of Ultron (ultron.rs): "open Blender and create me a real dragon". He does it in front of the owner: his mouse, Blender's
//! own shortcuts, one step after the other. After each step he looks at what Blender really did (blender_link.py) and puts
//! right what went wrong, so the model is exact even when a key was missed. Esc, "stop" or another window in front ends it.
use super::*;
use crate::blender::{self, Ask, Fail, Link};
use crate::hands::{is_stop, Canvas};
use crate::motion;
use regex::Regex;
use std::sync::LazyLock;
use std::time::Duration;

static SHOW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s,]*\b(?:(?:and |et )?(?:show|let) me (?:see )?(?:how you do it|how|live|what you(?:'re| are) doing|you do it)|live|step by step|by hand|in front of (?:me|my face)|(?:with|using|by taking|taking) (?:my|the|your) (?:mouse|cursor|hands)|(?:with|using) (?:the |blender's )?(?:keyboard )?shortcuts?|(?:et )?montre[- ]moi comment(?: tu fais)?|en direct|devant moi|étape par étape|à la main|avec (?:ma|la|ta) souris|avec (?:mon|le|ton) curseur|(?:avec|en utilisant) (?:les |des )?raccourcis)\b(?:\s+and\b|\s+et\b)?").unwrap());
static MAKE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:create|make|build|model|sculpt|add|draw|design|generate|crée|cree|créer|fais|faire|construis|modélise|sculpte|ajoute|dessine|génère|fabrique)\b").unwrap());

const CTRL: u8 = 0x11;
const SHIFT: u8 = 0x10;
const ALT: u8 = 0x12;
const ENTER: u8 = 0x0D;
const TAB: u8 = 0x09;
const ESC: u8 = 0x1B;

// ------------------------------------------------------------------------------------------------- the dragon

type P3 = [f64; 3];
/// A point of the skeleton: where it is, how thick the body is there, and the point it grows from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bone(P3, f64, Option<usize>);

pub(crate) struct Dragon {
    pub bones: Vec<Bone>,
    /// what each stretch of points is: (its first point, English, French)
    pub parts: Vec<(usize, &'static str, &'static str)>,
    wrist: usize,
    fingers: [[usize; 2]; 3],
    spine: Vec<usize>,
}

fn lerp(a: P3, b: P3, t: f64) -> P3 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn sub(a: P3, b: P3) -> P3 {
    std::array::from_fn(|i| a[i] - b[i])
}
fn len(a: P3) -> f64 {
    a.iter().map(|x| x * x).sum::<f64>().sqrt()
}

/// Its right half (the mirror makes the other), looking towards -Y, 6 m from nose to tail.
pub(crate) fn dragon() -> Dragon {
    let mut d = Dragon { bones: vec![Bone([0.0, 0.0, 1.35], 0.46, None)], parts: vec![(0, "the chest", "le torse")], wrist: 0, fingers: [[0; 2]; 3], spine: vec![] };
    let mut grow = |from: usize, en, fr, pts: &[[f64; 4]]| -> Vec<usize> {
        let first = d.bones.len();
        d.parts.push((first, en, fr));
        for (i, p) in pts.iter().enumerate() { d.bones.push(Bone([p[0], p[1], p[2]], p[3], Some(if i == 0 { from } else { first + i - 1 }))) }
        (first..first + pts.len()).collect()
    };
    let neck = grow(0, "the neck and the head", "le cou et la tête", &[[0.0, -0.42, 1.55, 0.30], [0.0, -0.72, 1.90, 0.22], [0.0, -0.86, 2.30, 0.165], [0.0, -0.98, 2.66, 0.155], [0.0, -1.20, 2.90, 0.17],
        [0.0, -1.46, 2.90, 0.21], [0.0, -1.74, 2.80, 0.135], [0.0, -2.02, 2.73, 0.10]]);
    grow(neck[5], "the jaw", "la mâchoire", &[[0.0, -1.62, 2.68, 0.085], [0.0, -1.92, 2.57, 0.055]]);
    let body = grow(0, "the body and the tail", "le corps et la queue", &[[0.0, 0.45, 1.28, 0.38], [0.0, 0.90, 1.22, 0.33], [0.0, 1.30, 1.10, 0.22], [0.0, 1.75, 0.88, 0.16], [0.0, 2.25, 0.62, 0.12],
        [0.0, 2.80, 0.42, 0.09], [0.0, 3.35, 0.36, 0.06], [0.0, 3.85, 0.46, 0.035], [0.0, 4.25, 0.66, 0.015]]);
    grow(0, "the front legs", "les pattes avant", &[[0.34, -0.12, 1.10, 0.20], [0.46, -0.02, 0.72, 0.13], [0.48, -0.20, 0.34, 0.08], [0.48, -0.26, 0.09, 0.085], [0.48, -0.48, 0.05, 0.06]]);
    grow(body[1], "the back legs", "les pattes arrière", &[[0.36, 0.88, 1.05, 0.23], [0.52, 0.68, 0.68, 0.16], [0.54, 1.06, 0.36, 0.085], [0.54, 0.98, 0.09, 0.09], [0.54, 0.72, 0.05, 0.065]]);
    let arm = grow(0, "the wings", "les ailes", &[[0.26, 0.14, 1.66, 0.13], [0.80, 0.34, 2.35, 0.075], [1.55, 0.10, 3.05, 0.055]]);
    let f1 = grow(arm[2], "the wings", "les ailes", &[[2.55, 0.10, 3.05, 0.032], [3.55, 0.42, 2.62, 0.012]]);
    let f2 = grow(arm[2], "the wings", "les ailes", &[[2.25, 0.62, 2.55, 0.030], [2.95, 1.25, 1.90, 0.012]]);
    let f3 = grow(arm[2], "the wings", "les ailes", &[[1.70, 0.95, 2.25, 0.028], [2.00, 1.70, 1.45, 0.012]]);
    d.wrist = arm[2];
    d.fingers = [[f1[0], f1[1]], [f2[0], f2[1]], [f3[0], f3[1]]];
    d.spine = neck[..5].iter().rev().copied().chain([0]).chain(body).collect();
    d
}

impl Dragon {
    fn at(&self, i: usize) -> P3 {
        self.bones[i].0
    }
    fn json(&self) -> Value {
        json!(self.bones.iter().map(|b| json!([b.0[0], b.0[1], b.0[2], b.1, b.2.map_or(-1, |p| p as i64)])).collect::<Vec<_>>())
    }
    /// The skin of a wing, in four pieces: between the fingers, then down to the body.
    fn wing(&self) -> Vec<Vec<Vec<P3>>> {
        const N: usize = 8;
        let hub = self.at(self.wrist);
        let [f1, f2, f3] = self.fingers.map(|f| [hub, self.at(f[0]), self.at(f[1])]);
        let (elbow, shoulder, side) = (self.at(self.wrist - 1), self.at(self.wrist - 2), [0.24, 0.85, 1.42]);
        let along = |p: &[P3; 3], t: f64| if t < 0.5 { lerp(p[0], p[1], t * 2.0) } else { lerp(p[1], p[2], t * 2.0 - 1.0) };
        let piece = |a: [P3; 3], b: [P3; 3], sag: f64| (0..=N).map(|i| {
            let t = i as f64 / N as f64;
            (0..=N).map(|j| {
                let s = j as f64 / N as f64;
                let deep = (std::f64::consts::PI * s).sin();
                let mut p = lerp(lerp(along(&a, t), along(&b, t), s), hub, deep * sag * t * t);
                p[1] += 0.10 * deep * t;
                p
            }).collect()
        }).collect();
        vec![piece(f1, f2, 0.22), piece(f2, f3, 0.22), piece(f3, [hub, elbow, side], 0.25), vec![vec![elbow, elbow], vec![shoulder, side]]]
    }
    /// The spikes from the head to the tail: [where, which way, how long, how wide].
    fn spikes(&self) -> Vec<Value> {
        let mut out = vec![];
        for w in self.spine.windows(2).take(self.spine.len() - 2) {
            let (a, b) = (self.bones[w[0]], self.bones[w[1]]);
            for t in [0.0, 0.33, 0.66] {
                let (p, r) = (lerp(a.0, b.0, t), a.1 + (b.1 - a.1) * t);
                let d = sub(b.0, a.0);
                let l = len(d);
                // square to the back, on its outside, leaning towards the tail
                let up = [0.0, -d[2] / l, d[1] / l];
                let way: P3 = std::array::from_fn(|i| up[i] + d[i] / l * 0.55);
                out.push(json!([std::array::from_fn::<f64, 3, _>(|i| p[i] + up[i] * r * 1.6), way, 0.07 + 0.42 * r, 0.02 + 0.10 * r]));
            }
        }
        out
    }
    fn both(l: &[(P3, P3, f64, f64)]) -> Vec<Value> {
        l.iter().flat_map(|(at, way, long, wide)| [1.0, -1.0].map(|s| json!([[at[0] * s, at[1], at[2]], [way[0] * s, way[1], way[2]], long, wide]))).collect()
    }
    fn horns() -> Vec<Value> {
        Self::both(&[([0.12, -1.30, 3.06], [0.22, 0.95, 0.42], 0.62, 0.06), ([0.19, -1.32, 2.94], [0.42, 0.85, 0.10], 0.36, 0.042), ([0.17, -1.36, 2.76], [0.40, 0.80, -0.16], 0.24, 0.034),
                     ([0.06, -1.98, 2.85], [0.10, 0.25, 1.0], 0.11, 0.028), ([0.13, -1.60, 3.02], [0.20, 0.75, 0.40], 0.15, 0.034)])
    }
    fn claws() -> Vec<Value> {
        let mut l = vec![];
        for (x, y) in [(0.48, -0.53), (0.54, 0.67)] {
            for d in [-0.055, 0.0, 0.055] { l.push(([x + d, y, 0.05], [d * 1.5, -1.0, -0.28], 0.15, 0.026)) }
        }
        for y in [-1.72, -1.82, -1.92, -2.02] { l.push(([0.075, y, 2.66], [0.05, 0.0, -1.0], 0.085, 0.015)) }
        for y in [-1.72, -1.82, -1.92] { l.push(([0.05, y, 2.66], [0.05, 0.0, 1.0], 0.06, 0.012)) }
        Self::both(&l)
    }
}

/// The scales, the skin of the wings and the belly of a dragon in this colour.
fn colours(base: Option<&str>) -> [String; 3] {
    let Some(base) = base else { return ["#9c1c18".into(), "#b0381f".into(), "#c98a55".into()] };
    let c: [f64; 3] = std::array::from_fn(|i| u8::from_str_radix(&base[1 + i * 2..3 + i * 2], 16).unwrap_or(128) as f64);
    let to = |k: f64, light: f64| format!("#{}", c.iter().map(|x| format!("{:02x}", (x * k + (235.0 - x * k).max(0.0) * light) as u8)).collect::<String>());
    [to(0.85, 0.0), to(0.95, 0.12), to(0.9, 0.5)]
}

/// "create me a real red dragon", not "make my dragon fly" or "make a castle with a dragon".
fn wants_dragon(text: &str) -> bool {
    let w: Vec<String> = text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let (Some(verb), Some(d)) = (w.iter().position(|x| MAKE_RE.is_match(x)), w.iter().position(|x| x == "dragon")) else { return false };
    verb < d && d - verb < 9 && !w[verb..d].iter().any(|x| matches!(x.as_str(), "the" | "my" | "your" | "this" | "that" | "le" | "mon" | "ton" | "ce" | "with" | "and" | "on" | "for" | "of" | "avec" | "et" | "sur" | "pour" | "de"))
}

/// The first colour named in the request.
fn colour_in(text: &str) -> Option<String> {
    let w: Vec<String> = text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    (0..w.len()).find_map(|i| w.get(i..i + 2).and_then(|p| blender::colour(&p.join(" "))).or_else(|| blender::colour(&w[i])))
}

// ------------------------------------------------------------------------------------------------- his hands

enum Stop {
    /// Esc, "stop", the lock
    Asked,
    Broke(Fail),
}
impl From<Fail> for Stop {
    fn from(f: Fail) -> Self { Stop::Broke(f) }
}
type Did<T> = Result<T, Stop>;

struct Hand<'a> {
    link: &'a Link,
    hands: &'a Hands,
    stopped: &'a dyn Fn() -> bool,
    /// None: this desktop doesn't let him use the mouse, or the owner took another window. Then the link does it all.
    canvas: Option<Box<dyn Canvas>>,
    frame: [i32; 4],
    window: [f64; 2],
    view: [f64; 4],
    /// Blender's own words for the shapes, in the language it is in
    words: Vec<String>,
    /// how far to the right the new model is, beside what was there
    off: f64,
    lang: &'static str,
    /// steps done with the mouse and the keys, and those the link had to put right
    steps: usize,
    fixed: usize,
    /// one after the other; too many: the keys don't arrive as they should
    wrong: usize,
}

/// What Shift + A calls our shapes.
const SHAPES: &[(&str, &str)] = &[("plane", "Plane"), ("cube", "Cube"), ("circle", "Circle"), ("sphere", "UV Sphere"), ("cylinder", "Cylinder"), ("cone", "Cone"), ("torus", "Torus"), ("monkey", "Monkey")];

fn num(x: f64) -> String {
    let s = format!("{x:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}
/// "1.2 Tab 0 Tab -3": what Blender reads while something moves.
fn three(v: P3) -> [String; 3] {
    v.map(num)
}
fn vec3(v: &Value) -> P3 {
    std::array::from_fn(|i| v[i].as_f64().unwrap_or(0.0))
}

impl Hand<'_> {
    fn live(&self, ops: Vec<Value>) -> Did<Value> {
        if (self.stopped)() { return Err(Stop::Asked) }
        let ops: Vec<Value> = ops.into_iter().map(|mut o| { o["do"] = json!("live"); o }).collect();
        Ok(self.link.run(&ops, Duration::from_secs(90))?["live"].clone())
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    /// What he does now: over the 3D view, in Ultron's bar.
    fn tell(&self, keys: &str, en: &str, fr: &str) -> Did<()> {
        let text = t(self.lang, en, fr);
        self.hands.tell(&if keys.is_empty() { text.to_string() } else { format!("{keys} · {text}") });
        self.live(vec![json!({"op": "words", "keys": keys, "text": text})]).map(|_| ())
    }
    /// Does something with the mouse or the keys. false: he can't, or not any more.
    fn hand(&mut self, f: impl FnOnce(&mut dyn Canvas) -> Result<(), String>) -> Did<bool> {
        if (self.stopped)() { return Err(Stop::Asked) }
        let Some(c) = self.canvas.as_mut() else { return Ok(false) };
        if let Err(e) = f(&mut **c) {
            println!("[live] without the mouse from here: {e}");
            self.canvas = None;
            return Ok(false);
        }
        Ok(true)
    }
    fn press(&mut self, keys: &[u8]) -> Did<bool> {
        let r = self.hand(|c| c.press(keys));
        self.pause(70);
        r
    }
    fn write(&mut self, text: &str) -> Did<bool> {
        self.hand(|c| c.write(text))
    }
    /// A letter that starts a move (G, S, E...), its three numbers, Enter.
    fn numbers(&mut self, key: &[u8], v: &[String]) -> Did<bool> {
        if !self.press(key)? { return Ok(false) }
        for (i, x) in v.iter().enumerate() {
            if i > 0 { self.press(&[TAB])?; }
            self.write(x)?;
        }
        self.pause(60);
        self.press(&[ENTER])
    }
    /// A step was checked. When most of them go wrong, the link goes on alone: better than keys that do something else.
    fn count(&mut self, what: &str, right: bool) {
        if self.canvas.is_none() { return }
        if !right { println!("[live] put right: {what}") }
        self.steps += 1;
        self.wrong = if right { 0 } else { self.wrong + 1 };
        self.fixed += usize::from(!right);
        if self.wrong >= 4 {
            println!("[live] the keys don't do what they should here: the link goes on alone");
            self.canvas = None;
        }
    }

    /// The mouse goes there as a hand would. `at`: parts of the window.
    fn glide(&mut self, at: [f64; 2]) -> Did<bool> {
        // the inside of the window is at the bottom of its frame (a Mac counts the title in)
        let wide = self.frame[2] as f64;
        let high = wide * self.window[1] / self.window[0].max(1.0);
        let to = (self.frame[0] as f64 + at[0] * wide, self.frame[1] as f64 + (self.frame[3] as f64 - high).max(0.0) + at[1] * high);
        self.hand(|c| {
            let from = c.mouse();
            let (dx, dy) = (to.0 - from.0 as f64, to.1 - from.1 as f64);
            let n = (12.0 + dx.hypot(dy) / 28.0).min(40.0) as i32;
            for i in 1..=n {
                let x = i as f64 / n as f64;
                let x = x * x * (3.0 - 2.0 * x);
                c.point(((from.0 as f64 + dx * x).round() as i32, (from.1 as f64 + dy * x).round() as i32))?;
                std::thread::sleep(Duration::from_millis(11));
            }
            Ok(())
        })
    }
    fn look(&mut self, points: &[P3]) -> Did<Value> {
        let l = self.live(vec![json!({"op": "look", "points": points, "words": SHAPES.iter().map(|s| s.1).collect::<Vec<_>>()})])?;
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        self.window = [f(&l["window"][0]), f(&l["window"][1])];
        self.view = std::array::from_fn(|i| f(&l["view"][i]));
        self.words = l["words"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect();
        Ok(l)
    }
    /// Where a point of the model is in the window.
    fn seen(&mut self, p: P3) -> Did<Option<[f64; 2]>> {
        let l = self.look(&[[p[0] + self.off, p[1], p[2]]])?;
        Ok(Some(&l["places"][0]).filter(|p| p.is_array()).map(|p| [p[0].as_f64().unwrap_or(0.5), p[1].as_f64().unwrap_or(0.5)]))
    }
    /// The shortcuts go to the part of Blender under the mouse.
    fn over_view(&mut self, x: f64, y: f64) -> Did<bool> {
        let v = self.view;
        self.glide([v[0] + v[2] * x, v[1] + v[3] * y])
    }

    /// Shift + A, its name, Enter. The name of what came; None: it isn't there, and nothing else is.
    fn add(&mut self, shape: &str) -> Did<Option<String>> {
        let Some(i) = SHAPES.iter().position(|s| s.0 == shape) else { return Ok(None) };
        self.tell("Shift + A", &format!("Add: {}", SHAPES[i].1), &format!("Ajouter : {}", self.words.get(i).cloned().unwrap_or(SHAPES[i].1.into())))?;
        let before = self.look(&[])?;
        self.over_view(0.5, 0.42)?;
        if !self.press(&[SHIFT, b'A'])? { return Ok(None) }
        self.pause(260);
        self.press(&[b' '])?; // the menu's own search
        self.pause(320);
        let word = self.words.get(i).cloned().unwrap_or_default();
        self.write(&word)?;
        self.pause(280);
        self.press(&[ENTER])?;
        self.pause(120);
        let l = self.look(&[])?;
        let points = l["points"].as_u64().unwrap_or(0);
        let right = l["count"].as_u64() == before["count"].as_u64().map(|n| n + 1) && l["type"] == "MESH" && l["mode"] == "OBJECT"
            && match shape { "plane" => points == 4, "cube" => points == 8, "cone" => (9..=65).contains(&points), "circle" => points <= 64, "cylinder" => points <= 128 && points % 2 == 0, _ => points > 200 };
        self.count(&format!("add {shape}: {l}"), right);
        if right { return Ok(l["active"].as_str().map(str::to_string)) }
        // the menu, if it is still there, and whatever came instead
        if self.canvas.is_some() { self.escape()? }
        if l["count"].as_u64() > before["count"].as_u64() { self.live(vec![json!({"op": "drop", "name": l["active"]})])?; }
        Ok(None)
    }
    fn escape(&mut self) -> Did<()> {
        let hands = self.hands;
        hands.with_esc(|| self.press(&[ESC])).map(|_| ())
    }

    /// One shape, by hand: added, made as big as it has to be, turned, put in its place; then painted. Its name.
    fn shape(&mut self, add: &Value) -> Did<String> {
        let shape = add["shape"].as_str().unwrap_or("").to_string();
        let name = add["name"].as_str().unwrap_or(&shape).to_string();
        let by_hand = if self.canvas.is_some() && add["sides"].is_null() { self.add(&shape)?.is_some() } else { false };
        if !by_hand {
            self.tell("", &name, &name)?;
            let r = self.link.run(std::slice::from_ref(add), Duration::from_secs(60))?;
            return Ok(r["last"].as_str().unwrap_or(&name).to_string());
        }
        let to = self.live(vec![json!({"op": "aim", "add": add})])?;
        let (at, turn, size) = (vec3(&to["at"]), vec3(&to["turn"]), vec3(&to["size"]));
        if size.iter().any(|x| (x - 1.0).abs() > 0.0005) {
            self.tell("S", &format!("Size: {name}"), &format!("Taille : {name}"))?;
            let same = (size[0] - size[1]).abs() < 0.0005 && (size[0] - size[2]).abs() < 0.0005;
            if same { self.numbers(b"S", &[num(size[0])])?; } else { self.numbers(b"S", &three(size))?; }
        }
        for (axis, a) in [b'X', b'Y', b'Z'].iter().zip(turn).filter(|a| a.1.abs() > 0.05) {
            self.tell(&format!("R {}", *axis as char), &format!("Turn: {name}"), &format!("Rotation : {name}"))?;
            if self.press(b"R")? && self.press(&[*axis])? { self.write(&num(a))?; self.press(&[ENTER])?; }
        }
        if len(at) > 0.0005 {
            self.tell("G", &format!("Place: {name}"), &format!("Placer : {name}"))?;
            self.numbers(b"G", &three(at))?;
        }
        self.pause(60);
        let done = self.live(vec![json!({"op": "settle", "add": add, "at": at, "turn": turn, "size": size})])?;
        self.count(&name, done["right"] == true);
        Ok(done["name"].as_str().unwrap_or(&name).to_string())
    }

    /// The whole dragon. Its name in the scene.
    fn dragon(&mut self, colour: Option<&str>, parts: &mut Vec<String>) -> Did<()> {
        let d = dragon();
        let all = d.json();
        let [scales, wing, belly] = colours(colour);
        let bone = "#cdb48a";
        // the first point: a plane whose corners become one
        self.tell("", "A dragon starts with its skeleton", "Un dragon commence par son squelette")?;
        let mut take = None;
        if self.canvas.is_some() {
            if let Some(name) = self.add("plane")? {
                self.tell("G", "Up, where the chest will be", "En haut, là où sera le torse")?;
                self.numbers(b"G", &three(d.at(0)))?;
                self.tell("Tab", "Edit mode", "Mode édition")?;
                self.press(&[TAB])?;
                self.pause(200);
                let l = self.look(&[])?;
                if l["mode"] == "EDIT_MESH" && l["active"] == json!(name) {
                    self.tell("M · C", "Four corners become one point", "Quatre coins deviennent un seul point")?;
                    self.press(b"M")?;
                    self.pause(300);
                    self.press(b"C")?;
                    self.pause(150);
                }
                take = Some(name);
            }
        }
        let rig = |n: usize, pick: usize, take: &Option<String>| json!({"op": "rig", "name": "Dragon body", "points": all, "count": n, "pick": pick, "take": take});
        let made = self.live(vec![rig(1, 0, &take)])?;
        // (its thickness is Blender's own at first: the link sets that one, and the place, from the object to the point)
        let _ = made;
        if let (Some(old), true) = (&take, self.canvas.is_none()) { self.live(vec![json!({"op": "drop", "name": old})])?; }
        parts.push("Dragon body".into());
        let x = self.live(vec![json!({"op": "look"})])?;
        if x["xray"] != true {
            self.tell("Alt + Z", "See through, to work inside", "Voir à travers, pour travailler dedans")?;
            self.press(&[ALT, b'Z'])?;
            let r = self.live(vec![json!({"op": "xray", "on": true})])?["right"] == true;
            self.count("alt+z", r);
        }
        let mut here = 0;
        for i in 1..d.bones.len() {
            let Bone(at, thick, from) = d.bones[i];
            let from = from.unwrap_or(0);
            if let Some((_, en, fr)) = d.parts.iter().find(|p| p.0 == i) {
                self.tell("E", &format!("Extrude: {en}"), &format!("Extruder : {fr}"))?;
            }
            if from != here {
                // another limb: he clicks on the point it grows from
                let there = d.at(from);
                let mut right = false;
                if self.canvas.is_some() {
                    if let Some(p) = self.seen(there)? {
                        self.glide(p)?;
                        self.pause(60);
                        self.hand(|c| c.click())?;
                        self.pause(110);
                        right = self.live(vec![json!({"op": "picked", "point": there})])?["right"] == true;
                    }
                    self.count("click", right);
                }
                if !right { self.live(vec![rig(i, from, &None)])?; }
            }
            if self.canvas.is_some() {
                self.numbers(b"E", &three(sub(at, d.at(from))))?;
                let k = thick / d.bones[from].1;
                if (k - 1.0).abs() > 0.01 { self.numbers(&[CTRL, b'A'], &[num(k)])?; }
            }
            let right = self.live(vec![rig(i + 1, i, &None)])?["right"] == true;
            self.count(&format!("point {i}"), right);
            // the mouse follows the work
            if self.canvas.is_some() && i % 2 == 0 {
                if let Some(p) = self.seen(at)? { self.glide([p[0] + 0.012, p[1] + 0.02])?; }
            }
            if self.canvas.is_none() { self.pause(70) }
            here = i;
        }
        // from bones to a body
        self.tell("Tab", "The skeleton is done", "Le squelette est fini")?;
        self.over_view(0.5, 0.5)?;
        self.press(&[TAB])?;
        self.live(vec![json!({"op": "xray", "on": false})])?;
        self.tell("Ctrl + 3", "Smooth skin", "Une peau lisse")?;
        self.pause(200);
        let r = self.press(&[CTRL, b'3'])?;
        self.pause(300);
        let right = self.live(vec![json!({"op": "dress", "smooth": 3})])?["right"] == true;
        if r { self.count("ctrl+3", right) }
        self.tell("", "Scales and colours", "Des écailles et des couleurs")?;
        self.live(vec![json!({"op": "dress", "smooth": 3, "scales": 0.055, "color": scales, "belly": belly})])?;
        self.pause(500);
        self.tell("", "The skin of the wings", "La peau des ailes")?;
        for (i, rows) in d.wing().into_iter().enumerate() {
            let n = self.live(vec![json!({"op": "sheet", "name": "Wings", "rows": rows, "color": wing, "more": i > 0})])?;
            if i == 0 { parts.push(n["name"].as_str().unwrap_or("Wings").into()) }
            self.pause(260);
        }
        for (name, en, fr, cones, each) in [("Horns", "Horns", "Les cornes", Dragon::horns(), 2), ("Spikes", "Spikes along its back", "Des pointes sur le dos", d.spikes(), 3), ("Claws", "Claws and teeth", "Des griffes et des dents", Dragon::claws(), 6)] {
            self.tell("", en, fr)?;
            for (i, c) in cones.chunks(each).enumerate() {
                let n = self.live(vec![json!({"op": "spikes", "name": name, "cones": c, "color": bone, "more": i > 0})])?;
                if i == 0 { parts.push(n["name"].as_str().unwrap_or(name).into()) }
                self.pause(110);
            }
        }
        for (side, name) in [(1.0, "Eye 1"), (-1.0, "Eye 2")] {
            let at = self.live(vec![json!({"op": "near", "point": [side * 0.3, -1.62, 2.99]})])?["at"].clone();
            let n = self.shape(&json!({"do": "add", "shape": "sphere", "name": name, "at": at, "size": 0.085, "color": "#ffb000", "glow": 2.0, "rough": 0.1}))?;
            parts.push(n);
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------- the request

/// (the request without "live", "show me how"..., he was asked to show it)
fn plain(text: &str) -> (String, bool) {
    let out = SHOW_RE.replace_all(text, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = SHOW_RE.is_match(text);
    (out, shown)
}

impl Ultron {
    /// "open Blender and create me a real dragon", "make a house in Blender, live". (reply, action)
    pub(super) fn live_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        if from_phone_now() || is_stop(text) { return None }
        let (words, shown) = plain(text);
        let recent = self.modeler.recent();
        let ask = blender::ask(&words, recent, &self.blender().names.lock())?;
        let (words, moves) = if wants_dragon(&words) { motion::split(&words) } else { (words, None) };
        let dragon = wants_dragon(&words);
        // (a dragon: also when he has no sculptor for it, better than an AI putting cubes together)
        if !shown && !blender::opens(&words) && !(dragon && self.carver.maker.lock().is_none()) { return None }
        let builds = match &ask {
            Ask::Open => false,
            Ask::Think(_) => true,
            Ask::Do(a) => a.iter().any(|a| matches!(a["do"].as_str(), Some("add" | "build"))),
        };
        if !dragon && !builds { return None }
        if self.modeler.busy.load(Ordering::SeqCst) {
            return Some((t(lang, "I'm still working in Blender, sir. Say stop to cancel.", "Je travaille encore dans Blender, monsieur. Dites stop pour annuler.").into(), "blender"));
        }
        // (without any brain: blender_reply says so)
        if !dragon && matches!(ask, Ask::Think(_)) && self.brain.next_cloud().is_none() && !self.brain.usable() { return None }
        if self.show.watching() || !self.hands.take() {
            return Some((t(lang, "I'm already using the PC, sir. Say stop first.", "J'utilise déjà le PC, monsieur. Dites d'abord stop.").into(), "pc"));
        }
        let me = self.me.upgrade()?;
        self.store.log("pc", "Working in Blender with the mouse");
        self.in_background("blender", lang, move || {
            let hands = me.hands.clone();
            let locked = { let me = me.clone(); move || me.barred() || me.modeler.cancel.now() };
            hands.lend(&locked, || me.live_work(ask, dragon.then(|| colour_in(&words)), moves, lang)).unwrap_or_else(|| t(lang, "Something broke while I was working in Blender, sir. I stopped.", "Un problème est survenu dans Blender, monsieur. Je me suis arrêté.").into())
        });
        Some((t(lang, "Watch Blender, sir: I take the mouse and the keyboard, and I show you every shortcut. Escape stops me.",
            "Regardez Blender, monsieur : je prends la souris et le clavier, et je vous montre chaque raccourci. Échap m'arrête.").into(), "using the pc"))
    }

    /// `dragon`: Some(its colour, if one was named).
    fn live_work(&self, ask: Ask, dragon: Option<Option<String>>, moves: Option<motion::Motion>, lang: &'static str) -> String {
        let link = self.blender();
        let stopped = || self.hands.stopping() || self.stopped();
        let mut hand = Hand { link, hands: &self.hands, stopped: &stopped, canvas: None, frame: [0; 4], window: [1.0; 2], view: [0.0, 0.0, 1.0, 1.0], words: vec![], off: 0.0, lang, steps: 0, fixed: 0, wrong: 0 };
        let mut parts = vec![];
        let r = self.live_all(&mut hand, ask, &dragon, lang, &mut parts);
        let (steps, fixed, by_hand) = (hand.steps, hand.fixed, hand.canvas.is_some());
        println!("[live] {steps} steps by hand, {fixed} put right");
        let r = r.and_then(|said| {
            if let Some(said) = said { return Ok(said) }
            if dragon.is_some() { hand.live(vec![json!({"op": "gather", "name": "Dragon", "parts": parts})])?; }
            if moves.is_some() { link.run(&[motion::action("last", moves)], Duration::from_secs(120))?; }
            hand.live(vec![json!({"op": "end", "turn": true, "show": true})])?;
            let mut s = if dragon.is_some() { t(lang, "Your dragon is ready, sir. Take a look at it from every side.", "Votre dragon est prêt, monsieur. Regardez-le sous tous les angles.") }
                else { t(lang, "It's done, sir, in front of you.", "C'est fait, monsieur, devant vous.") }.to_string();
            if steps == 0 { s += t(lang, " This PC didn't let me use the mouse in Blender, so I worked through my link.", " Ce PC ne m'a pas laissé utiliser la souris dans Blender, je suis donc passé par ma liaison.") }
            else if !by_hand { s += t(lang, " I finished it through my link, without the mouse.", " Je l'ai terminé par ma liaison, sans la souris.") }
            s += t(lang, " Say \"save it\", \"render it\" or \"delete it\".", " Dites « enregistre », « fais un rendu » ou « supprime-le ».");
            Ok(s)
        });
        match r {
            Ok(s) => s,
            Err(stop) => {
                // whatever happens, Blender is left clean
                let _ = link.run(&[json!({"do": "live", "op": "gather", "name": "Dragon", "parts": parts}), json!({"do": "live", "op": "end"})], Duration::from_secs(20));
                match stop {
                    Stop::Asked => t(lang, "I stopped, sir. What I made is still in Blender; say \"delete it\" and it goes away.", "Je me suis arrêté, monsieur. Ce que j'ai fait est encore dans Blender ; dites « supprime-le » pour l'effacer.").into(),
                    Stop::Broke(f) => super::modeler::fail(&f, lang),
                }
            }
        }
    }

    /// Ok(Some(..)): what to say instead, nothing was made.
    fn live_all(&self, hand: &mut Hand, ask: Ask, dragon: &Option<Option<String>>, lang: &'static str, parts: &mut Vec<String>) -> Did<Option<String>> {
        let link = self.blender();
        self.hands.tell(t(lang, "Opening Blender…", "J'ouvre Blender…"));
        self.blender_where();
        let fresh = link.start()?;
        self.store.log("app", "Blender");
        let actions = match ask {
            _ if dragon.is_some() => vec![],
            Ask::Do(a) => a,
            Ask::Think(task) => match self.blender_think(&task, fresh, lang)? { Ok(a) => a, Err(said) => return Ok(Some(said)) },
            Ask::Open => return Ok(None),
        };
        if (hand.stopped)() { return Err(Stop::Asked) }
        if fresh { link.run(&[json!({"do": "fresh"})], Duration::from_secs(60))?; }
        // his mouse, if this desktop has one for him
        let pid = link.pid().filter(|p| *p != 0);
        if let (Some(maker), Some(pid)) = (self.hands.maker(), pid) {
            match (maker.canvas)().and_then(|mut c| c.front(pid).map(|f| (c, f))) {
                Ok((c, f)) => { hand.canvas = Some(c); hand.frame = f }
                Err(e) => println!("[live] no mouse: {e}"),
            }
        }
        if fresh && hand.canvas.is_some() { hand.escape()? } // Blender's welcome picture
        let far = if dragon.is_some() { json!({"op": "ready", "turn": [72, 0, 38], "look": [0.35, 0.6, 1.5], "far": 9.8, "wide": 5.0}) } else { json!({"op": "ready", "turn": [66, 0, 38], "look": [0.0, 0.0, 0.8], "far": 7.5, "wide": 2.5}) };
        hand.off = hand.live(vec![far])?["off"].as_f64().unwrap_or(0.0);
        hand.look(&[])?;
        hand.over_view(0.5, 0.42)?;
        if let Some(colour) = dragon {
            hand.dragon(colour.as_deref(), parts)?;
            return Ok(None);
        }
        for a in &actions {
            match a["do"].as_str() {
                Some("add") => { hand.shape(a)?; }
                Some("build") => {
                    let mut names = vec![];
                    for p in a["parts"].as_array().into_iter().flatten() {
                        // its place is inside the model, not beside what is there
                        let mut p = p.clone();
                        let off = hand.off;
                        if p["at"].is_null() && p["on"].is_null() && p["by"].is_null() { p["at"] = json!([0.0, 0.0, 0.0]) }
                        if let Some(x) = p["at"][0].as_f64() { p["at"][0] = json!(x + off) }
                        names.push(hand.shape(&p)?);
                    }
                    let mut g = a.clone();
                    g["op"] = json!("gather");
                    g["parts"] = json!(names);
                    hand.live(vec![g])?;
                }
                _ => {
                    if (hand.stopped)() { return Err(Stop::Asked) }
                    link.run(std::slice::from_ref(a), Duration::from_secs(300))?;
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_dragon() {
        let d = dragon();
        assert!(d.bones.iter().enumerate().skip(1).all(|(i, b)| b.2.is_some_and(|p| p < i) && b.1 > 0.0 && b.0[0] >= 0.0));
        assert!(d.bones.len() > 35 && d.spikes().len() > 30 && d.wing().len() == 4);
        // the spikes are on the outside of the back
        assert!(d.spikes().iter().all(|s| s[1][2].as_f64().unwrap() > -0.6));
        assert_eq!((num(0.0), num(-0.0001), num(1.5), num(-0.42), num(2.0)), ("0".into(), "0".into(), "1.5".into(), "-0.42".into(), "2".into()));
        assert_eq!((colour_in("a real dark blue dragon"), colour_in("a dragon")), (Some("#0a1a58".into()), None));
        assert!(colours(Some("#18a030")).iter().all(|c| blender::colour(c).is_some()));
    }
    #[test]
    fn hears_that_he_must_show_it() {
        assert_eq!(plain("make a house in Blender, live"), ("make a house in Blender".into(), true));
        assert_eq!(plain("create a table in Blender using shortcuts and show me how"), ("create a table in Blender".into(), true));
        assert_eq!(plain("fais une maison dans Blender devant moi"), ("fais une maison dans Blender".into(), true));
        assert!(!plain("make a house in Blender").1);
        for t in ["create me a real dragon", "make a big blue dragon, in Blender", "crée-moi un vrai dragon"] { assert!(wants_dragon(t), "{t}") }
        for t in ["make my dragon fly", "make the dragon green", "a dragon", "make a castle with a dragon", "color the dragon"] { assert!(!wants_dragon(t), "{t}") }
    }
}
