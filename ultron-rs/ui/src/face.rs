//! Ultron's face in the small bar (the dashboard closed): he looks around, listens, talks with his own loudness, sleeps
//! when he is locked, and concentrates while he works on something long (a video, a picture, a download, your PC).
//! A small 2D canvas: 24 frames a second while he does something, 12 when he only waits, none in the full dashboard.
use crate::app::{app, mode};
use crate::hud::{every_frame, fps, rgba, still};
use crate::util::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::f64::consts::{PI, TAU};
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d as Ctx, HtmlCanvasElement};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mood { Waiting, Working, Thinking, Listening, Talking, Asking, Asleep, Done }

/// How the face is at one moment. Everything goes smoothly from one pose to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    /// where he looks: -1..1
    look: (f64, f64),
    /// how open the eyes are: 0..1
    eyes: f64,
    /// eyebrows: -1 raised, 1 frowning
    brow: f64,
    mouth: f64,
    glow: f64,
    /// the ring that turns around him while he works
    ring: f64,
    /// the head leans: radians
    lean: f64,
}
impl Pose {
    fn towards(self, to: Pose, k: f64) -> Pose {
        let m = |a: f64, b: f64| a + (b - a) * k;
        Pose { look: (m(self.look.0, to.look.0), m(self.look.1, to.look.1)), eyes: m(self.eyes, to.eyes), brow: m(self.brow, to.brow),
               mouth: m(self.mouth, to.mouth), glow: m(self.glow, to.glow), ring: m(self.ring, to.ring), lean: m(self.lean, to.lean) }
    }
}

/// A blink now and then (`t`: seconds): 1 open, 0 closed.
fn blink(t: f64) -> f64 {
    let every = 4.3;
    // two of them close together from time to time
    let near = |at: f64| ((t % every - at) / 0.09).abs().min(1.0);
    if (t / every) as i64 % 3 == 2 { near(1.0).min(near(1.35)) } else { near(1.0) }
}

/// Where he looks when nothing happens: a new place every few seconds.
fn wander(t: f64) -> (f64, f64) {
    const TO: [(f64, f64); 8] = [(0.0, 0.0), (0.7, 0.1), (0.0, 0.0), (-0.8, 0.0), (-0.3, 0.5), (0.0, 0.0), (0.5, -0.4), (0.0, 0.1)];
    TO[(t / 2.6) as usize % TO.len()]
}

fn pose(mood: Mood, t: f64, level: f64) -> Pose {
    let rest = Pose { look: (0.0, 0.0), eyes: blink(t), brow: 0.0, mouth: 0.0, glow: 0.65 + 0.12 * (t * 1.7).sin(), ring: 0.0, lean: 0.0 };
    match mood {
        Mood::Waiting => Pose { look: wander(t), lean: 0.03 * (t * 0.5).sin(), ..rest },
        // eyes on the work: along a line, back quickly, a little lower each time; every so often he looks up at you
        Mood::Working => {
            let up = t % 11.0 > 9.8;
            let x = (t * 0.9).fract();
            let x = if x < 0.8 { x / 0.8 * 2.0 - 1.0 } else { 1.0 - (x - 0.8) / 0.2 * 2.0 };
            let look = if up { (0.0, -0.1) } else { (x * 0.8, 0.35 + 0.35 * ((t * 0.9).floor() % 3.0)) };
            Pose { look, eyes: rest.eyes * if up { 0.95 } else { 0.6 }, brow: if up { 0.0 } else { 0.8 }, mouth: if up { 0.0 } else { 0.12 + 0.1 * (t * 7.0).sin().abs() },
                   glow: 0.85 + 0.15 * (t * 4.0).sin(), ring: 1.0, lean: 0.05 * (t * 0.9).sin() }
        }
        Mood::Thinking => Pose { look: (0.6 * (t * 0.8).sin(), -0.7), eyes: rest.eyes * 0.8, brow: 0.3, glow: 0.85, ring: 0.5, lean: 0.08, ..rest },
        Mood::Listening => Pose { eyes: rest.eyes, brow: -0.6, glow: 0.8 + 0.2 * level, lean: -0.08, ..rest },
        Mood::Talking => Pose { look: (0.25 * (t * 0.9).sin(), 0.0), mouth: (0.12 + level * 1.1).min(1.0), glow: 0.75 + 0.25 * level, lean: 0.04 * (t * 2.1).sin(), ..rest },
        Mood::Asking => Pose { brow: -1.0, glow: 0.8 + 0.2 * (t * 5.0).sin(), lean: 0.12, ..rest },
        Mood::Asleep => Pose { eyes: 0.0, glow: 0.3 + 0.12 * (t * 1.1).sin(), lean: 0.06, ..rest },
        Mood::Done => Pose { eyes: rest.eyes, brow: -0.8, mouth: 0.25, glow: 1.0, ..rest },
    }
}

thread_local! {
    /// until when he is glad that a job is finished
    static DONE: Cell<f64> = const { Cell::new(0.0) };
}

/// What the bar says about a long job; None: a job without words of its own.
fn told(w: &Value) -> Option<String> {
    let what = match w.str("what").as_str() {
        "video" => "Making your video",
        "picture" => "Painting your picture",
        "model" => "Sculpting your model",
        "library" => "Looking in my library",
        "blender" => "Working in Blender",
        "design" => "Changing the dashboard",
        "download" => return Some(match w.opt_num("percent") { Some(p) => format!("Downloading… {}%", p.round()), None => "Downloading…".into() }),
        _ => return None,
    };
    Some(match w.opt_num("seconds") { Some(s) => format!("{what} · {}", mmss(s)), None => format!("{what}…") })
}

/// The refresh every second: is he on a long job?
pub fn work(s: &Value) {
    let line = told(s.at("working"));
    let was = body_has("working");
    body_toggle("working", line.is_some());
    set_text("#barWork", line.as_deref().unwrap_or(""));
    if was && line.is_none() && !s.on("locked") {
        DONE.set(perf_now() + 4000.0);
    }
}

fn mood(now: f64) -> Mood {
    let state = app().state.borrow();
    if app().listening.get() || body_has("listening") { Mood::Listening }
    else if body_has("speaking") { Mood::Talking }
    else if state.on("locked") { Mood::Asleep }
    else if body_has("hands-ask") { Mood::Asking }
    else if body_has("thinking") || body_has("understanding") { Mood::Thinking }
    else if body_has("working") || body_has("hands") || body_has("searching") { Mood::Working }
    else if now < DONE.get() { Mood::Done }
    else { Mood::Waiting }
}

/// `half`: half the canvas, in its own points.
fn draw(c: &Ctx, half: f64, p: Pose, t: f64) {
    c.clear_rect(0.0, 0.0, half * 2.0, half * 2.0);
    c.save();
    let _ = c.translate(half, half);
    let _ = c.scale(half, half);
    c.set_line_cap("round");
    c.set_line_join("round");
    if p.ring > 0.02 {
        for (r, from, long, w) in [(0.94, t * 2.6, 1.5, 0.05), (0.94, t * 2.6 + PI, 1.5, 0.05), (0.84, -t * 1.7, 0.8, 0.03)] {
            c.set_stroke_style_str(&rgba(p.ring * 0.9));
            c.set_line_width(w);
            c.begin_path();
            let _ = c.arc(0.0, 0.0, r, from % TAU, from % TAU + long);
            c.stroke();
        }
    }
    let _ = c.rotate(p.lean);
    let line = |points: &[(f64, f64)], close: bool| {
        c.begin_path();
        for (i, (x, y)) in points.iter().enumerate() {
            if i == 0 { c.move_to(*x, *y) } else { c.line_to(*x, *y) }
        }
        if close { c.close_path() }
    };
    // the helmet
    line(&[(0.0, -0.74), (0.36, -0.66), (0.57, -0.3), (0.53, 0.2), (0.33, 0.6), (0.14, 0.76), (-0.14, 0.76), (-0.33, 0.6), (-0.53, 0.2), (-0.57, -0.3), (-0.36, -0.66)], true);
    let metal = c.create_linear_gradient(-0.5, -0.7, 0.4, 0.8);
    for (at, colour) in [(0.0, "#d9dde2"), (0.35, "#83888f"), (0.7, "#3b3e44"), (1.0, "#1c1d21")] { let _ = metal.add_color_stop(at, colour); }
    c.set_fill_style_canvas_gradient(&metal);
    c.fill();
    c.set_line_width(0.035);
    c.set_stroke_style_str("rgba(255,255,255,.35)");
    c.stroke();
    // the dark face in it, and the lines of the metal
    line(&[(0.0, -0.3), (0.42, -0.27), (0.42, 0.12), (0.26, 0.5), (0.11, 0.65), (-0.11, 0.65), (-0.26, 0.5), (-0.42, 0.12), (-0.42, -0.27)], true);
    c.set_fill_style_str("rgba(12,6,8,.93)");
    c.fill();
    c.set_stroke_style_str("rgba(10,10,14,.6)");
    line(&[(0.0, -0.7), (0.0, -0.36)], false);
    c.stroke();
    // eyes: a slanted light that opens and closes, with a bright point where he looks
    c.set_shadow_color(&rgba(p.glow.clamp(0.0, 1.0)));
    c.set_shadow_blur(half * 0.28 * p.glow);
    let (dx, dy) = (p.look.0 * 0.055, p.look.1 * 0.035);
    let open = 0.018 + 0.105 * p.eyes;
    let slant = 0.05 + 0.04 * p.brow;
    for side in [-1.0, 1.0] {
        let at = |x: f64, y: f64| (side * x + dx, y - 0.04 + dy);
        line(&[at(0.09, slant - open * 0.5), at(0.35, -slant - open), at(0.36, -slant + open * 0.35), at(0.2, slant + open), at(0.1, slant + open * 0.7)], true);
        c.set_fill_style_str(&rgba(0.35 + 0.65 * p.glow.clamp(0.0, 1.0)));
        c.fill();
        if p.eyes > 0.25 {
            c.begin_path();
            let _ = c.arc(side * 0.225 + dx * 2.1, -0.04 + dy * 1.9, 0.05 * p.eyes.sqrt(), 0.0, TAU);
            c.set_fill_style_str("rgba(255,244,236,.95)");
            c.fill();
        }
    }
    // the mouth: bars of light, higher when he talks
    c.set_shadow_blur(half * 0.12 * p.glow);
    c.set_stroke_style_str(&rgba(0.5 + 0.5 * p.mouth.clamp(0.0, 1.0)));
    c.set_line_width(0.045);
    for i in -2..=2i32 {
        let x = i as f64 * 0.078;
        let tall = 0.012 + 0.13 * p.mouth * (1.0 - 0.22 * i.abs() as f64) * (0.65 + 0.35 * (t * 17.0 + i as f64 * 1.9).sin());
        line(&[(x, 0.4 - tall), (x, 0.4 + tall)], false);
        c.stroke();
    }
    c.restore();
}

struct Face { canvas: HtmlCanvasElement, ctx: Ctx, pose: Pose, last: f64, mood: Mood }
impl Face {
    fn frame(&mut self, now: f64) {
        if mode() != "bar" { return }
        let mood = mood(now);
        let quiet = matches!(mood, Mood::Waiting | Mood::Asleep);
        // "reduce motion": the face only changes with what he does
        let still = still();
        if still && mood == self.mood && self.last > 0.0 { return }
        // the screen draws 60 times a second: counting from when a picture was due, not drawn, really gives 24
        let step = 1000.0 / if quiet { fps() / 2.0 } else { fps() };
        let late = now - self.last - step;
        if late < 0.0 { return }
        let dt = ((now - self.last) / 1000.0).min(0.2);
        (self.last, self.mood) = (if late > step { now } else { self.last + step }, mood);
        let side = self.canvas.client_width() as f64 * win().device_pixel_ratio().max(1.0);
        if side < 1.0 { self.last = 0.0; return }
        if self.canvas.width() != side.round() as u32 {
            self.canvas.set_width(side.round() as u32);
            self.canvas.set_height(side.round() as u32);
        }
        // Windows' own voice has no loudness to read: he moves his lips anyway
        let t = now / 1000.0;
        let level = crate::talk::level().unwrap_or(0.35 + 0.3 * (t * 11.0).sin());
        self.pose = if still { pose(mood, 0.0, 0.4) } else { self.pose.towards(pose(mood, t, level.clamp(0.0, 1.0)), 1.0 - (-dt * 16.0).exp()) };
        draw(&self.ctx, side.round() / 2.0, self.pose, if still { 0.0 } else { t });
        crate::hud::count_frame("__faceFrames");
    }
}

pub fn start() {
    let Some(canvas) = q("#face").and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok()) else { return };
    let Some(ctx) = canvas.get_context("2d").ok().flatten().and_then(|c| c.dyn_into::<Ctx>().ok()) else { return };
    let face = RefCell::new(Face { canvas, ctx, pose: pose(Mood::Waiting, 0.0, 0.0), last: 0.0, mood: Mood::Waiting });
    every_frame(move |now| face.borrow_mut().frame(now));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_the_bar_says() {
        assert_eq!(told(&json!({"what": "video", "seconds": 135.0})).unwrap(), "Making your video · 02:15");
        assert_eq!(told(&json!({"what": "download", "percent": 37.4})).unwrap(), "Downloading… 37%");
        assert_eq!(told(&json!({"what": "download", "percent": null})).unwrap(), "Downloading…");
        assert_eq!(told(&json!({"what": "design"})).unwrap(), "Changing the dashboard…");
        assert!(told(&Value::Null).is_none());
    }

    #[test]
    fn every_mood_has_its_face() {
        for i in 0..4000 {
            let t = i as f64 * 0.05;
            for m in [Mood::Waiting, Mood::Working, Mood::Thinking, Mood::Listening, Mood::Talking, Mood::Asking, Mood::Asleep, Mood::Done] {
                let p = pose(m, t, 1.0);
                assert!((0.0..=1.0).contains(&p.eyes) && (0.0..=1.0).contains(&p.mouth) && (0.0..=1.01).contains(&p.glow) && p.look.0.abs() <= 1.0 && p.look.1.abs() <= 1.1, "{m:?} {t} {p:?}");
            }
            assert_eq!(pose(Mood::Asleep, t, 0.0).eyes, 0.0);
            assert_eq!((pose(Mood::Working, t, 0.0).ring, pose(Mood::Waiting, t, 0.0).ring), (1.0, 0.0));
        }
        assert!(pose(Mood::Talking, 0.0, 0.9).mouth > pose(Mood::Talking, 0.0, 0.1).mouth + 0.5);
        assert!(blink(0.0) == 1.0 && blink(1.0) < 0.01 && blink(2.0) == 1.0);
    }
}
