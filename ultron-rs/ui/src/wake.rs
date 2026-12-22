//! The volume slider: a row of bars that rise in a wake behind your finger, higher the faster you move.
//! A Rust version of React Bits' WakeSlider (reactbits.dev, by David Haz): same springs, same wave shape.
//! It only draws while something moves; at rest it costs nothing.
use crate::util::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, KeyboardEvent, PointerEvent};

const BARS: usize = 24;
const HEIGHT: f64 = 34.0; // full height of a bar, the top of the wake (px)
const REST: f64 = 8.0; // height at rest (px)
const SENSITIVITY: f64 = 0.7; // how easily speed raises the wake
const REACH: f64 = 6.0; // half-width of the wake at full speed, in bars
const SKEW: f64 = 0.6; // how much wider the wake is behind the finger than ahead
const GLIDE: f64 = 0.2; // seconds the handle takes to settle
const SMOOTHING: f64 = 40.0; // milliseconds of lag on the speed

const SETTLE: f64 = 9.23;
const FULL_SPEED: f64 = 320.0; // percent per second
const MIN_REACH: f64 = 1.5;

/// A spring of mass 1, moved in steps of at most 1 ms so it stays stable at any frame rate.
#[derive(Clone, Copy, Default)]
struct Spring {
    x: f64,
    v: f64,
}

impl Spring {
    fn step(&mut self, target: f64, stiffness: f64, damping: f64, dt: f64) {
        self.v += (stiffness * (target - self.x) - damping * self.v) * dt;
        self.x += self.v * dt;
    }
}

/// Where the slider is heading, where it is drawn, and how fast it moves (all in percent).
#[derive(Clone, Copy, Default)]
struct Motion {
    target: f64,
    head: Spring,
    speed: Spring,
}

impl Motion {
    fn jump(&mut self, pct: f64) {
        *self = Motion { target: pct, head: Spring { x: pct, v: 0.0 }, speed: Spring::default() };
    }

    /// Moves on by `dt` seconds; false once everything is at rest.
    fn advance(&mut self, dt: f64) -> bool {
        let (w, s) = (SETTLE / GLIDE, 2000.0 / SMOOTHING);
        let n = (dt / 0.001).ceil().max(1.0);
        for _ in 0..n as usize {
            self.head.step(self.target, w * w, 2.0 * w, dt / n);
            self.speed.step(self.head.v, s * s, 2.5 * s, dt / n);
        }
        let moving = (self.target - self.head.x).abs() > 0.01 || self.head.v.abs() > 0.1 || self.speed.x.abs() > 0.1;
        if !moving {
            self.jump(self.target);
        }
        moving
    }
}

/// Each bar: lit or not, and how far it is raised (0 at rest, 1 at the top).
fn shape(head: f64, speed: f64) -> [(bool, f64); BARS] {
    let h = head / 100.0 * BARS as f64 - 0.5;
    let a = (speed.abs() * SENSITIVITY / FULL_SPEED).clamp(0.0, 1.0);
    let amp = a * a * (3.0 - 2.0 * a);
    let dir = if speed < 0.0 { -1.0 } else { 1.0 };
    let r = MIN_REACH + (REACH - MIN_REACH) * amp;
    let (behind, ahead) = (r * (1.0 + SKEW), r * (1.0 - 0.5 * SKEW));
    let lit = (h + 0.5).round() - 1.0;
    std::array::from_fn(|i| {
        let d = i as f64 - h;
        let reach = if d * dir < 0.0 { behind } else { ahead };
        let lift = if d.abs() < reach { amp * (PI * d / (2.0 * reach)).cos().powi(2) } else { 0.0 };
        (i as f64 <= lit, lift)
    })
}

/// The value a key goes to, if it is one of the slider's keys.
fn key_value(key: &str, value: f64) -> Option<f64> {
    Some(match key {
        "ArrowRight" | "ArrowUp" => value + 1.0,
        "ArrowLeft" | "ArrowDown" => value - 1.0,
        "PageUp" => value + 10.0,
        "PageDown" => value - 10.0,
        "Home" => 0.0,
        "End" => 100.0,
        _ => return None,
    }.clamp(0.0, 100.0))
}

struct Slider {
    root: Element,
    bars: Vec<Element>,
    motion: Motion,
    last: f64,
    running: bool,
    /// nothing shown yet: the first volume appears in place, without a wave
    fresh: bool,
}

type Frame = Closure<dyn FnMut(f64)>;

thread_local! {
    static SLIDER: RefCell<Option<Slider>> = const { RefCell::new(None) };
    static FRAME: RefCell<Option<Frame>> = const { RefCell::new(None) };
    static VALUE: Cell<f64> = const { Cell::new(50.0) };
    static POINTER: Cell<Option<i32>> = const { Cell::new(None) };
    static OFF: Cell<bool> = const { Cell::new(false) };
}

fn with(f: impl FnOnce(&mut Slider)) {
    SLIDER.with(|s| if let Some(s) = s.borrow_mut().as_mut() { f(s) });
}

impl Slider {
    fn paint(&self) {
        for (bar, (on, lift)) in self.bars.iter().zip(shape(self.motion.head.x, self.motion.speed.x)) {
            toggle(bar, "on", on);
            style(bar, "height", &format!("{:.2}px", REST + lift * (HEIGHT - REST)));
        }
    }

    fn go(&mut self, pct: f64, instant: bool) {
        if instant || self.fresh || still() {
            self.fresh = false;
            self.motion.jump(pct);
            self.paint();
            return;
        }
        self.motion.target = pct;
        if !self.running {
            self.running = true;
            self.last = 0.0;
            next_frame();
        }
    }
}

fn still() -> bool {
    crate::hud::still()
}

fn next_frame() {
    FRAME.with(|f| if let Some(f) = f.borrow().as_ref() {
        let _ = win().request_animation_frame(f.as_ref().unchecked_ref());
    });
}

fn on_frame(now: f64) {
    with(|s| {
        let dt = if s.last > 0.0 { ((now - s.last) / 1000.0).clamp(0.0, 0.1) } else { 1.0 / 60.0 };
        s.last = now;
        s.running = s.motion.advance(dt);
        s.paint();
        if s.running {
            next_frame();
        }
    });
}

fn show(v: f64, instant: bool) {
    VALUE.set(v);
    with(|s| {
        let _ = s.root.set_attribute("aria-valuenow", &js_num(v));
        let _ = s.root.set_attribute("aria-valuetext", &format!("{}%", js_num(v)));
        s.go(v, instant);
    });
}

/// The volume shown, 0 to 100.
pub fn value() -> f64 {
    VALUE.get()
}

/// Is the user holding it?
pub fn dragging() -> bool {
    POINTER.get().is_some()
}

/// Show a volume that was changed somewhere else (Windows, a voice command).
pub fn set(v: f64) {
    let v = v.round().clamp(0.0, 100.0);
    if v != value() || SLIDER.with(|s| s.borrow().as_ref().is_some_and(|s| s.fresh)) {
        show(v, false);
    }
}

pub fn set_disabled(off: bool) {
    if OFF.replace(off) != off {
        with(|s| {
            let _ = s.root.set_attribute("aria-disabled", if off { "true" } else { "false" });
            let _ = s.root.set_attribute("tabindex", if off { "-1" } else { "0" });
        });
    }
}

/// Builds the slider inside `sel`; `changed` runs when the user moves it.
pub fn init(sel: &str, changed: impl Fn(f64) + Clone + 'static) {
    let root = el(sel);
    root.set_inner_html(&"<span class=\"wake-bar\"></span>".repeat(BARS));
    let bars = all_in(&root, ".wake-bar");
    let slider = Slider { root: root.clone(), bars, motion: Motion::default(), last: 0.0, running: false, fresh: true };
    slider.paint();
    SLIDER.set(Some(slider));
    FRAME.set(Some(Closure::new(on_frame)));

    let commit = {
        let changed = changed.clone();
        move |v: f64, instant: bool| {
            let v = v.round().clamp(0.0, 100.0);
            if v != value() {
                show(v, instant);
                changed(v);
            }
        }
    };
    let at = {
        let (root, commit) = (root.clone(), commit.clone());
        move |ev: &PointerEvent| {
            let r = root.get_bounding_client_rect();
            if r.width() > 0.0 {
                commit((ev.client_x() as f64 - r.left()) / r.width() * 100.0, false);
            }
        }
    };
    let (me, move_to) = (root.clone(), at.clone());
    listen_on(&root, "pointerdown", move |ev| {
        let ev: PointerEvent = ev.unchecked_into();
        if OFF.get() || ev.button() != 0 || dragging() {
            return;
        }
        POINTER.set(Some(ev.pointer_id()));
        let _ = me.set_pointer_capture(ev.pointer_id());
        move_to(&ev);
    });
    listen_on(&root, "pointermove", move |ev| {
        let ev: PointerEvent = ev.unchecked_into();
        if POINTER.get() == Some(ev.pointer_id()) {
            at(&ev);
        }
    });
    for kind in ["pointerup", "pointercancel", "lostpointercapture"] {
        listen_on(&root, kind, |ev| {
            if POINTER.get() == Some(ev.unchecked_into::<PointerEvent>().pointer_id()) {
                POINTER.set(None);
            }
        });
    }
    listen_on(&root, "keydown", move |ev| {
        let ev: KeyboardEvent = ev.unchecked_into();
        if OFF.get() || ev.ctrl_key() || ev.alt_key() || ev.meta_key() {
            return;
        }
        if let Some(v) = key_value(&ev.key(), value()) {
            ev.prevent_default();
            commit(v, true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_at_rest_and_lit_up_to_the_value() {
        for (pct, lit) in [(0.0, 0), (50.0, BARS / 2), (100.0, BARS)] {
            let bars = shape(pct, 0.0);
            assert_eq!(bars.iter().filter(|b| b.0).count(), lit, "{pct}%");
            assert!(bars.iter().all(|b| b.1 == 0.0));
        }
    }

    #[test]
    fn the_wake_trails_behind_the_finger() {
        let sum = |b: &[(bool, f64)]| b.iter().map(|b| b.1).sum::<f64>();
        let (right, left) = (shape(50.0, 600.0), shape(50.0, -600.0));
        let mid = BARS / 2;
        assert!(sum(&right[..mid]) > sum(&right[mid..]));
        assert!(sum(&left[..mid]) < sum(&left[mid..]));
        assert!(right.iter().all(|b| (0.0..=1.0).contains(&b.1)));
        assert!(sum(&shape(50.0, 100.0)) < sum(&right), "slower: smaller wake");
    }

    #[test]
    fn it_arrives_rises_on_the_way_and_stops() {
        for fps in [10.0, 24.0, 60.0, 144.0] {
            let mut m = Motion::default();
            m.jump(20.0);
            m.target = 80.0;
            let (mut frames, mut top) = (0, 0.0f64);
            while m.advance(1.0 / fps) {
                frames += 1;
                top = top.max(m.speed.x);
                assert!(m.head.x <= 80.5, "no overshoot");
                assert!((frames as f64) < fps * 2.0, "never settles at {fps} fps");
            }
            assert_eq!((m.head.x, m.speed.x), (80.0, 0.0));
            assert!(top > 100.0, "{fps} fps: {top}");
        }
    }

    #[test]
    fn keys() {
        assert_eq!(key_value("ArrowUp", 100.0), Some(100.0));
        assert_eq!(key_value("PageDown", 42.0), Some(32.0));
        assert_eq!(key_value("End", 3.0), Some(100.0));
        assert_eq!(key_value("a", 3.0), None);
    }
}
