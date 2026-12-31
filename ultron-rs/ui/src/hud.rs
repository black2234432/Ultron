//! Ultron's HUD around the orb: tick ring, counter-rotating arcs, a radar sweep while listening or thinking,
//! and voice bars that follow the sound. Drawn on a 2D canvas at 24 frames a second (cheap for the laptop's
//! graphics chip), paused in the top bar, while the window is hidden, and with "reduce motion".
use crate::util::*;
use std::cell::RefCell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d as Ctx, HtmlCanvasElement};

thread_local! {
    static COLOUR: std::cell::Cell<[u8; 3]> = const { std::cell::Cell::new([255, 40, 40]) };
}

/// The dashboard's main colour changed (skin.rs).
pub fn set_colour(c: [u8; 3]) {
    COLOUR.set(c);
}

/// The dashboard's main colour.
pub fn colour() -> [u8; 3] {
    COLOUR.get()
}

fn rgba(a: f64) -> String {
    rgba_of(a, COLOUR.get())
}

fn rgba_of(a: f64, c: [u8; 3]) -> String {
    format!("rgba({},{},{},{})", c[0], c[1], c[2], js_num(a))
}

/// What the dashboard is doing, from the page's classes.
pub fn body_state() -> &'static str {
    if body_has("locked") {
        "locked"
    } else if body_has("speaking") {
        "speaking"
    } else if body_has("listening") {
        "listening"
    } else if body_has("thinking") || body_has("understanding") || body_has("searching") {
        "thinking"
    } else {
        "idle"
    }
}

/// Frames per second: 24, or `window.ULTRON_FPS` when set. While the owner works in another program: 8, unless he speaks.
/// During a game: 2, and 8 when he speaks. On the battery: 12, and 8 when it is nearly empty.
/// Behind the lock screen: 8.
pub fn fps() -> f64 {
    let full = get_global("ULTRON_FPS").as_f64().filter(|f| *f > 0.0).unwrap_or(24.0);
    match (body_has("game"), body_has("speaking") || body_has("listening")) {
        (true, false) => full / 12.0,
        (true, true) => full / 3.0,
        (false, false) if body_has("calm") || body_has("lowbat") => full / 3.0,
        // behind the lock screen
        (false, false) if body_has("locked") && body_has("mode-full") => full / 3.0,
        // on the battery
        (false, false) if body_has("saving") => full / 2.0,
        _ => full,
    }
}

/// Count a drawn frame in `window[name]` (the speed check reads it).
pub fn count_frame(name: &str) {
    let n = get_global(name).as_f64().unwrap_or(0.0);
    set_global(name, &JsValue::from_f64(n + 1.0));
}

/// The voice level ultron.exe reports (None: nobody is being followed).
pub fn ultron_level() -> Option<f64> {
    crate::talk::level()
}

/// "reduce motion" is on in Windows.
pub fn still() -> bool {
    win().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|m| m.matches())
}

/// Is the next picture due? (The screen shows pictures at its own moments, so a little early counts too.)
pub fn due(now: f64, last: f64, step: f64) -> bool {
    now - last >= step - (step * 0.4).min(20.0)
}

type Frames = Vec<Box<dyn FnMut(f64)>>;
thread_local! {
    static FRAMES: RefCell<Frames> = const { RefCell::new(vec![]) };
}

/// Call `f(now)` for every picture, `fps()` times a second and at least 8. Everything that moves is drawn at the same
/// moments: each picture makes the whole glass window be put together again, however little changed.
pub fn every_frame(f: impl FnMut(f64) + 'static) {
    let first = FRAMES.with_borrow_mut(|all| { all.push(Box::new(f)); all.len() == 1 });
    if first { next_frame(0.0) }
}

/// Asks the browser for the picture that is due at `at`, and only shortly before: until then it can rest.
fn next_frame(at: f64) {
    let ask = move || {
        let draw = Closure::once_into_js(move |now: f64| {
            FRAMES.with_borrow_mut(|all| all.iter_mut().for_each(|f| f(now)));
            let step = 1000.0 / fps().max(8.0);
            // counting from when it was due, not drawn, really gives 24
            next_frame(if now - at > step { now + step } else { at + step });
        });
        let _ = win().request_animation_frame(draw.unchecked_ref());
    };
    let rest = at - perf_now() - 12.0;
    if rest > 4.0 { timeout(rest as i32, ask); } else { ask() }
}

/// What drifts slowly behind the glass, and the record that turns while music plays: moved here instead of by the
/// style sheet, which would do it 60 times a second.
struct Drift {
    blobs: Vec<web_sys::HtmlElement>,
    art: Option<web_sys::HtmlElement>,
    moved: f64,
}

/// For each blob: seconds there and back, where to (hundredths of the window's width and height), and how much larger.
const DRIFTS: [(f64, f64, f64, f64); 3] = [(26.0, 4.0, 5.0, 0.1), (32.0, 6.0, -6.0, -0.1), (38.0, 4.0, 5.0, 0.1)];

impl Drift {
    fn new() -> Self {
        let find = |s: &str| q(s).and_then(|e| e.dyn_into().ok());
        Self { blobs: [".b1", ".b2", ".b3"].iter().filter_map(|s| find(s)).collect(), art: find(".np-art"), moved: -1e9 }
    }
    fn frame(&mut self, now: f64) {
        if self.art.as_ref().is_some_and(|a| a.matches(".np.playing .has-art").unwrap_or(false)) {
            let a = self.art.as_ref().map(|a| a.style());
            let _ = a.map(|s| s.set_property("rotate", &format!("{:.1}deg", (now / 14_000.0 * 360.0) % 360.0)));
        }
        // four times a second is a point or less at a time; not at all while the PC is needed elsewhere
        if now - self.moved < 240.0 || ["calm", "saving", "lowbat", "game"].iter().any(|c| body_has(c)) { return }
        self.moved = now;
        for (b, (secs, x, y, more)) in self.blobs.iter().zip(DRIFTS) {
            let k = (1.0 - (now / 1000.0 / secs * TAU).cos()) / 2.0;
            let _ = b.style().set_property("transform", &format!("translate({:.2}vw,{:.2}vh) scale({:.4})", x * k, y * k, 1.0 + more * k));
        }
    }
}

struct Hud {
    canvas: HtmlCanvasElement,
    ctx: Ctx,
    w: f64,
    h: f64,
    dpr: f64,
    last: f64,
    t: f64,
    opened: f64,
    was_hidden: bool,
    sweep: f64,
    spin_a: f64,
    spin_b: f64,
    level: f64,
    energy: f64,
    bars: [f64; 72],
    last_draw: f64,
    wait_until: f64,
    drift: Drift,
}

impl Hud {
    fn resize(&mut self) {
        let r = self.canvas.get_bounding_client_rect();
        self.dpr = win().device_pixel_ratio().clamp(0.0, 1.5);
        if self.dpr == 0.0 {
            self.dpr = 1.0;
        }
        self.w = r.width().max(1.0);
        self.h = r.height().max(1.0);
        self.canvas.set_width((self.w * self.dpr).round() as u32);
        self.canvas.set_height((self.h * self.dpr).round() as u32);
    }

    fn arc(&self, r: f64, a0: f64, a1: f64, width: f64, color: &str) {
        let c = &self.ctx;
        c.begin_path();
        let _ = c.arc(0.0, 0.0, r, a0, a1);
        c.set_line_width(width);
        c.set_stroke_style_str(color);
        c.stroke();
    }

    fn line(&self, a: f64, r0: f64, r1: f64) {
        let c = &self.ctx;
        c.begin_path();
        c.move_to(a.cos() * r0, a.sin() * r0);
        c.line_to(a.cos() * r1, a.sin() * r1);
    }

    fn draw(&mut self, now: f64) {
        let dt = if self.last > 0.0 { ((now - self.last) / 1000.0).min(0.2) } else { 1.0 / fps() };
        self.last = now;
        self.t += dt;
        let st = body_state();
        // how lively: idle 0, thinking 0.6, listening / speaking 1
        let target = match st { "speaking" | "listening" => 1.0, "thinking" => 0.6, "locked" => 0.15, _ => 0.0 };
        self.energy += (target - self.energy) * (dt * 4.0).min(1.0);
        let want = ultron_level().unwrap_or(if st == "speaking" { 0.35 + 0.25 * (now / 90.0).sin() } else { 0.0 });
        self.level += (want - self.level) * (dt * if want > self.level { 14.0 } else { 5.0 }).min(1.0);
        self.spin_a += dt * (0.08 + 0.5 * self.energy);
        self.spin_b -= dt * (0.05 + 0.35 * self.energy);
        self.sweep += dt * if st == "thinking" { 3.2 } else { 2.0 };
        // the ring draws itself in when the dashboard opens
        let grow = ((now - self.opened) / 900.0).min(1.0);
        let ease = 1.0 - (1.0 - grow).powi(3);
        let (energy, spin_a, spin_b) = (self.energy, self.spin_a, self.spin_b);

        let c = self.ctx.clone();
        let _ = c.set_transform(self.dpr, 0.0, 0.0, self.dpr, 0.0, 0.0);
        c.clear_rect(0.0, 0.0, self.w, self.h);
        let _ = c.translate(self.w / 2.0, self.h / 2.0);
        let r = self.w.min(self.h) / 2.0;
        let alpha = if st == "locked" { 0.35 } else { 0.55 + 0.35 * energy };

        // 1. tick ring (every 5th tick longer), turning slowly
        c.save();
        let _ = c.rotate(spin_a * 0.4);
        let ticks = 120;
        let shown = (ticks as f64 * ease).floor() as usize;
        for i in 0..shown {
            let a = i as f64 / ticks as f64 * TAU;
            let (long, mid) = (i % 10 == 0, i % 5 == 0);
            self.line(a, r * 0.93, r * if long { 0.86 } else if mid { 0.89 } else { 0.91 });
            c.set_line_width(if long { 1.6 } else { 1.0 });
            c.set_stroke_style_str(&rgba(if long { 0.8 } else { 0.35 } * alpha));
            c.stroke();
        }
        c.restore();

        // 2. two broken arcs turning against each other
        c.save();
        let _ = c.rotate(spin_a);
        for k in 0..3 {
            let a0 = k as f64 / 3.0 * TAU;
            self.arc(r * 0.82, a0, a0 + TAU * 0.22 * ease, 2.0, &rgba(0.75 * alpha));
        }
        c.restore();
        c.save();
        let _ = c.rotate(spin_b);
        for k in 0..4 {
            let a0 = k as f64 / 4.0 * TAU + 0.3;
            self.arc(r * 0.76, a0, a0 + TAU * 0.09 * ease, 4.0, &rgba_of(0.45 * alpha, COLOUR.get().map(|c| c.saturating_sub(45))));
        }
        c.restore();

        // 3. radar sweep while listening or thinking
        if energy > 0.05 && st != "speaking" {
            let span = 0.9;
            let a = self.sweep % TAU;
            if let Some(g) = conic_gradient(&c, a - span) {
                let _ = g.add_color_stop(0.0, &rgba(0.0));
                let _ = g.add_color_stop((span / TAU) as f32, &rgba(0.28 * energy));
                let _ = g.add_color_stop((span / TAU + 0.001) as f32, &rgba(0.0));
                c.begin_path();
                c.move_to(0.0, 0.0);
                let _ = c.arc(0.0, 0.0, r * 0.9, a - span, a);
                c.close_path();
                c.set_fill_style_canvas_gradient(&g);
                c.fill();
            }
            self.arc(r * 0.9, a - 0.02, a, 2.5, &rgba(0.9 * energy));
        }

        // 4. voice bars around the ring, following the sound
        let n = self.bars.len();
        let loud = self.level.max(0.04 * energy);
        for i in 0..n {
            let fi = i as f64;
            let wobble = 0.55 + 0.45 * (self.t * 7.0 + fi * 1.7).sin() * (self.t * 3.1 + fi * 0.6).sin();
            self.bars[i] += (loud * wobble - self.bars[i]) * (dt * 12.0).min(1.0);
        }
        if loud > 0.01 {
            c.save();
            let _ = c.rotate(-PI / 2.0);
            for (i, b) in self.bars.iter().enumerate() {
                let a = i as f64 / n as f64 * TAU;
                let len = r * if st == "speaking" { 0.24 } else { 0.14 } * b;
                if len < 0.5 {
                    continue;
                }
                let r0 = r * 0.95;
                self.line(a, r0, r0 + len);
                c.set_line_width(2.0);
                c.set_line_cap("round");
                c.set_stroke_style_str(&rgba(0.35 + 0.6 * b));
                c.stroke();
            }
            c.restore();
        }

        // 5. four corner brackets, like a target lock
        c.save();
        let _ = c.rotate(PI / 4.0 + spin_b * 0.2);
        for _ in 0..4 {
            let _ = c.rotate(TAU / 4.0);
            self.arc(r * 0.99, -0.06 * ease, 0.06 * ease, 1.5, &rgba(0.6 * alpha));
        }
        c.restore();
    }

    fn frame(&mut self, now: f64) {
        if now < self.wait_until {
            return;
        }
        let hidden = doc().hidden() || !body_has("mode-full") || self.canvas.offset_parent().is_none();
        if hidden || still() {
            // "reduce motion": the ring stays, still
            if !hidden && self.was_hidden {
                self.resize();
                self.opened = -1e9;
                self.last = 0.0;
                self.draw(now);
            }
            self.was_hidden = hidden;
            self.last = 0.0;
            self.wait_until = now + 250.0;
            return;
        }
        if self.was_hidden {
            self.was_hidden = false;
            self.resize();
            self.opened = now;
        }
        if due(now, self.last_draw, 1000.0 / fps()) {
            self.last_draw = now;
            self.draw(now);
            self.drift.frame(now);
            count_frame("__hudFrames");
        }
    }
}

/// `ctx.createConicGradient(start, 0, 0)` (web-sys doesn't have it yet); None on an old WebView.
fn conic_gradient(c: &Ctx, start: f64) -> Option<web_sys::CanvasGradient> {
    let f: js_sys::Function = js_sys::Reflect::get(c, &"createConicGradient".into()).ok()?.dyn_into().ok()?;
    f.call3(c, &start.into(), &0.0.into(), &0.0.into()).ok()?.dyn_into().ok()
}

pub fn start() {
    let Some(canvas) = q("#hudCanvas").and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok()) else { return };
    let Some(ctx) = canvas.get_context("2d").ok().flatten().and_then(|c| c.dyn_into::<Ctx>().ok()) else { return };
    let hud = Rc::new(RefCell::new(Hud {
        canvas: canvas.clone(), ctx, w: 0.0, h: 0.0, dpr: 1.0, last: 0.0, t: 0.0, opened: 0.0, was_hidden: true,
        sweep: 0.0, spin_a: 0.0, spin_b: 0.0, level: 0.0, energy: 0.0, bars: [0.0; 72], last_draw: 0.0, wait_until: 0.0, drift: Drift::new(),
    }));
    let h = hud.clone();
    let on_resize = Closure::<dyn FnMut()>::new(move || {
        if let Ok(mut me) = h.try_borrow_mut() {
            me.resize();
        }
    });
    if let Ok(ro) = web_sys::ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
        ro.observe(&canvas);
        std::mem::forget(ro);
    }
    on_resize.forget();
    every_frame(move |now| hud.borrow_mut().frame(now));
}
