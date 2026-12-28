//! Ultron's avatar in the small bar (the dashboard closed): a soft little thing with two eyes, another one for each thing
//! he does. A ghost waits, a brain thinks, a camera makes your video, a bell rings for your timer; one melts into the next.
//!
//! The outlines, where the eyes sit, and how he blinks, looks around and hops come from Open Bot Avatar by Dominik Scholz
//! (https://github.com/dominikscholz/open-bot-avatar, MIT, see docs/licenses/open-bot-avatar.txt). Drawing them is Ultron's
//! own: an outline becomes a field of distances to its edge, the field a rounded body with fur, and each point of the small
//! picture looks for that body along its line of sight. No graphics card: about ten thousand points, 24 times a second while
//! he does something, 12 while he waits, none in the full dashboard.
use crate::app::{app, mode};
use crate::hud::{colour, every_frame, fps, still};
use crate::util::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::rc::Rc;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasRenderingContext2d as Ctx, HtmlCanvasElement, ImageData, Path2d};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape { Ghost, Cat, Shield, Bunny, Chat, Brain, Magnifier, Question, Controller, Camera, Palette, Egg, Book, Rocket, Brush, Cloud, Sprout, Star,
             Hat, Mug, Bulb, Headphones, Bell, Phone, Calendar, Umbrella, Barbell, Bull }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing { Waiting, Dozing, Locked, Listening, Talking, Thinking, Searching, Asking, Pc, Video, Picture, Model, Library, Blender, Design, Download, Learning, Done,
             Coding, Briefing, Home, Music, Ringing, Phoning, Planning, Weather, Waking, Trouble }
use Doing::*;

/// The outline in a box of 100 by 100, and the eyes: x, y, the distance between them, their size.
fn outline(s: Shape) -> (&'static str, [f64; 4]) {
    match s {
        // drawn with a thick line; no eyes
        Shape::Question => ("M32 34A18 17 0 1 1 57 48Q50 53 50 62M50 83L50 83.1", [50.0, 32.0, 16.0, 0.0]),
        Shape::Ghost => ("M24 50C24 28 35 12 50 12C65 12 76 28 76 50L77 80C77 85 73 88 68 88C63 88 61 84 59 81C57 84 54 88 50 88C46 88 43 84 41 81C39 84 37 88 32 88C27 88 23 85 23 80Z", [50.0, 42.0, 16.0, 1.15]),
        Shape::Cat => ("M50 23C68 23 82 30 82 45C82 58 68 65 50 65C32 65 18 58 18 45C18 30 32 23 50 23ZM24 42C21 32 20 22 22 15C23 11 26 10 29 12C34 16 39 21 44 28L36 42ZM64 42L56 28C61 21 66 16 71 12C74 10 77 11 78 15C80 22 79 32 76 42ZM38 56L62 56C70 56 74 66 74 76C74 83 70 86 63 86L37 86C30 86 26 83 26 76C26 66 30 56 38 56ZM70 72C77 74 81 70 80 64C79 60 81 57 84 58C87 59 88.5 63 88 68C87 77 80 83 70 81Z", [50.0, 43.0, 17.0, 1.1]),
        Shape::Shield => ("M50 14C60 18 72 18 82 16Q86 16 86 20L86 46C86 64 72 78 54 86.5Q50 88.5 46 86.5C28 78 14 64 14 46L14 20Q14 16 18 16C28 18 40 18 50 14Z", [50.0, 42.0, 17.0, 1.15]),
        Shape::Bunny => ("M50 40C68 40 80 50 80 64C80 78 68 86 50 86C32 86 20 78 20 64C20 50 32 40 50 40ZM30 46C26 36 24 24 26 16C28 10 34 10 37 15C40 22 42 34 42 44ZM58 44C58 34 61 22 66 15C69 10 76 11 76 17C76 25 74 36 70 46Z", [50.0, 62.0, 17.0, 1.15]),
        Shape::Chat => ("M28 14H72C82 14 90 22 90 32V54C90 64 82 72 72 72H42L25 86C23.5 87.3 21.5 86 22.3 84L27 71.5C17 70 10 63 10 54V32C10 22 18 14 28 14Z", [50.0, 42.0, 18.0, 1.25]),
        Shape::Brain => ("M14 50C10 42 14 32 22 30C24 21 34 17 41 21C46 15 56 15 61 20C68 16 78 20 79 28C87 30 91 39 88 47C92 54 89 64 81 66C80 71 76 74 71 73C67 75 64 74 62 72C61 74 61 76 61.5 78C62 81 59 82.5 57 81.5C55.5 80.5 55 78 54 76C53 74 50 72.5 47 72.5C42 74 38 72 36 70C30 73 20 71 18 64C12 62 10 56 14 50Z", [50.0, 45.0, 17.0, 1.15]),
        Shape::Magnifier => ("M41 12A29 29 0 0 1 64.44 58.08L68.50 62.13A8 8 0 0 1 75.65 64.33L87.67 76.36A8 8 0 0 1 76.36 87.67L64.33 75.65A8 8 0 0 1 62.13 68.50L58.08 64.44A29 29 0 1 1 41 12Z", [41.0, 40.0, 17.0, 1.15]),
        Shape::Controller => ("M28 22C38 20 44 23 50 23C56 23 62 20 72 22C84 24 90 34 91 48C92 62 91 76 82 80C75 83 69 78 66 72C63 67 58 66 50 66C42 66 37 67 34 72C31 78 25 83 18 80C9 76 8 62 9 48C10 34 16 24 28 22Z", [50.0, 42.0, 16.0, 1.05]),
        Shape::Camera => ("M17 34H20V31C20 29 21 28 23 28H27C29 28 30 29 30 31V34H36L40 23C41 21 42 20 44 20H56C58 20 59 21 60 23L64 34H83C87.5 34 91 37.5 91 42V72C91 76.5 87.5 80 83 80H17C12.5 80 9 76.5 9 72V42C9 37.5 12.5 34 17 34Z", [50.0, 54.0, 17.0, 1.1]),
        Shape::Palette => ("M46 18C70 16 90 28 90 48C90 68 74 84 52 84C42 84 36 80 34 74C32 68 36 64 32 60C28 56 22 62 16 58C10 54 10 46 12 40C16 26 30 19 46 18ZM20 42A6.5 8 0 1 0 33 42A6.5 8 0 1 0 20 42Z", [58.0, 46.0, 17.0, 1.15]),
        Shape::Egg => ("M50 10C66 10 82 34 82 58C82 76 68 88 50 88C32 88 18 76 18 58C18 34 34 10 50 10Z", [50.0, 54.0, 17.0, 1.2]),
        Shape::Book => ("M12 32C12 29 14 27 17 26C30 21.5 42 23 50 31C58 23 70 21.5 83 26C86 27 88 29 88 32V64H89C90.7 64 92 65.3 92 67V75C92 77 90.5 78 88.5 77.5C76 75 60 76 50 84C40 76 24 75 11.5 77.5C9.5 78 8 77 8 75V67C8 65.3 9.3 64 11 64H12Z", [50.0, 51.0, 18.0, 1.1]),
        Shape::Rocket => ("M46 10C48 8.5 52 8.5 54 10C64 17 71 29 71 44V69C71 74 68 77 63 77H37C32 77 29 74 29 69V44C29 29 36 17 46 10ZM65 50L70.5 52C79 57 87 68 87 81C87 85.5 84 88 80.5 86.5L65 76ZM35 76L19.5 86.5C16 88 13 85.5 13 81C13 68 21 57 29.5 52L35 50ZM41 74H59C60 82 56 88 50 91C44 88 40 82 41 74Z", [50.0, 46.0, 15.0, 1.05]),
        Shape::Brush => ("M77.2 8.5C80.3 8.7 82.3 10.2 83.4 13.1C84 14.5 83.3 16.2 82.3 17.6L65.9 40.8L56.2 33.7L73.2 11C74.2 9.6 75.6 8.5 77.2 8.5ZM55.4 26.8L72.8 39.4C74.2 40.4 74.5 42.2 73.5 43.6L66.6 53C65.6 54.4 63.8 54.7 62.4 53.7L45.1 41C43.7 40 43.4 38.2 44.4 36.8L51.2 27.4C52.2 26 54 25.8 55.4 26.8ZM48.4 38.7L63.7 49.8C67.9 57.1 66.8 65.9 61.8 72.9C54.7 82.6 41.2 86.6 25.2 85.1C22.2 85 20 82.9 21 79.9C24.6 71.4 21.1 57.1 28.2 47.4C33.3 40.4 40.8 37.4 48.4 38.7Z", [44.0, 59.0, 16.0, 1.05]),
        Shape::Cloud => ("M24 76C14 76 9 69 9 61C9 52 15 46 23 45.5C25 33 36 24 49 24C61 24 70 31 73 41C83 41 91 49 91 59C91 69 83 76 74 76Z", [50.0, 54.0, 17.0, 1.15]),
        Shape::Sprout => ("M49.5 19H50.5A3 3 0 0 1 53.5 22V46H46.5V22A3 3 0 0 1 49.5 19ZM49 38C36 41 22.5 36 17.6 23.4A1.4 1.4 0 0 1 18.4 21.6C29 17.5 41.5 21.5 49 34ZM51 30C57 14.5 72 8.5 82.6 11.8A1.4 1.4 0 0 1 83.5 13.4C80.5 27.5 66 35.5 51 34ZM24 44H76A4 4 0 0 1 80 48V54A4 4 0 0 1 76 58H24A4 4 0 0 1 20 54V48A4 4 0 0 1 24 44ZM24 56H76L71 84C70.4 87.5 68 90 64.5 90H35.5C32 90 29.6 87.5 29 84Z", [50.0, 71.0, 16.0, 1.05]),
        Shape::Star => ("M53.7 17.95L62 31.2Q64.1 34.6 68 35.6L83.1 39.3Q89.9 41 85.4 46.4L75.4 58.3Q72.8 61.4 73.1 65.4L74.2 81Q74.7 88 68.2 85.4L53.7 79.5Q50 78 46.3 79.5L31.8 85.4Q25.3 88 25.8 81L26.9 65.4Q27.2 61.4 24.6 58.3L14.6 46.4Q10.1 41 16.9 39.3L32 35.6Q35.9 34.6 38 31.2L46.3 17.95Q50 12 53.7 17.95Z", [50.0, 52.0, 16.0, 1.1]),
        Shape::Hat => ("M50 72C72 72 92 75 92 80C92 85 72 87 50 87C28 87 8 85 8 80C8 75 28 72 50 72ZM50 14.73C60.78 18.98 67.14 27.15 69.44 38L77.5 76Q78 80 74 80L26 80Q22 80 22.5 76L30.56 38C32.86 27.15 39.22 18.98 50 14.73ZM41.58 19.5C44.5 17.2 47.97 15.34 52 14C62 10.5 72 9 81 11A3.2 3.2 0 0 1 81 17.4C75.5 18.2 67.96 31 69.44 38L64 30L56 22L48 20Z", [50.0, 54.0, 15.0, 1.05]),
        Shape::Mug => ("M22 20H62C67 20 70 23 70 28V72C70 80 64 86 56 86H28C20 86 14 80 14 72V28C14 23 17 20 22 20ZM68 36C80 34 87 42 87 53C87 64 80 72 68 70ZM69 45L69 61C75.5 62 79 58.5 79 53C79 47.5 76 44 69 45Z", [42.0, 49.0, 16.0, 1.15]),
        Shape::Bulb => ("M36 72V66C36 60 18 55 18 40A32 32 0 0 1 82 40C82 55 64 60 64 66V72ZM36 68H64V77A4 4 0 0 1 60 81H40A4 4 0 0 1 36 77ZM43 78H57V84A4 4 0 0 1 53 88H47A4 4 0 0 1 43 84Z", [50.0, 40.0, 17.0, 1.2]),
        Shape::Barbell => ("M12 41H12A4 4 0 0 1 16 45V55A4 4 0 0 1 12 59H12A4 4 0 0 1 8 55V45A4 4 0 0 1 12 41ZM18 29H18A4 4 0 0 1 22 33V67A4 4 0 0 1 18 71H18A4 4 0 0 1 14 67V33A4 4 0 0 1 18 29ZM26 17H26A5 5 0 0 1 31 22V78A5 5 0 0 1 26 83H26A5 5 0 0 1 21 78V22A5 5 0 0 1 26 17ZM38 33H62A10 10 0 0 1 72 43V57A10 10 0 0 1 62 67H38A10 10 0 0 1 28 57V43A10 10 0 0 1 38 33ZM74 17H74A5 5 0 0 1 79 22V78A5 5 0 0 1 74 83H74A5 5 0 0 1 69 78V22A5 5 0 0 1 74 17ZM82 29H82A4 4 0 0 1 86 33V67A4 4 0 0 1 82 71H82A4 4 0 0 1 78 67V33A4 4 0 0 1 82 29ZM88 41H88A4 4 0 0 1 92 45V55A4 4 0 0 1 88 59H88A4 4 0 0 1 84 55V45A4 4 0 0 1 88 41Z", [50.0, 50.0, 15.0, 1.05]),
        Shape::Bull => ("M40 28L60 28C70 28 76 36 76 48L76 62C76 74 66 84 50 84C34 84 24 74 24 62L24 48C24 36 30 28 40 28ZM32 40C22 38 15 32 15 24C15 18 18 13 22 10C25 8 28 10 27 13C25 18 24 22 28 26C31 29 36 30 42 30ZM58 30C64 30 69 29 72 26C76 22 75 18 73 13C72 10 75 8 78 10C82 13 85 18 85 24C85 32 78 38 68 40ZM29 55C23 56 17 55 12 52C9 50 8 47 10 45C14 41 22 40 28 42ZM72 42C78 40 86 41 90 45C92 47 91 50 88 52C83 55 77 56 71 55Z", [50.0, 52.0, 17.0, 1.15]),
        // Ultron's own, in the same way
        Shape::Headphones => ("M50 29A27 27 0 1 1 50 83A27 27 0 1 1 50 29ZM10 50A40 40 0 0 1 90 50L80 50A30 30 0 0 0 20 50ZM14 46H18A7 7 0 0 1 25 53V67A7 7 0 0 1 18 74H14A7 7 0 0 1 7 67V53A7 7 0 0 1 14 46ZM82 46H86A7 7 0 0 1 93 53V67A7 7 0 0 1 86 74H82A7 7 0 0 1 75 67V53A7 7 0 0 1 82 46Z", [50.0, 55.0, 16.0, 1.1]),
        Shape::Bell => ("M50 9A7 7 0 0 1 57 16L57 18C70 21 78 32 78 46V60L86 69C89 73 87 78 82 78H18C13 78 11 73 14 69L22 60V46C22 32 30 21 43 18L43 16A7 7 0 0 1 50 9ZM39 74H61A11 14 0 0 1 39 74Z", [50.0, 48.0, 17.0, 1.15]),
        Shape::Phone => ("M34 40H66C74 40 78 46 80 54L86 78C87 84 84 88 78 88H22C16 88 13 84 14 78L20 54C22 46 26 40 34 40ZM20 14H80A12 12 0 0 1 92 26V33A6 6 0 0 1 86 39H76A6 6 0 0 1 70 33H30A6 6 0 0 1 24 39H14A6 6 0 0 1 8 33V26A12 12 0 0 1 20 14ZM39 28H61V46H39Z", [50.0, 64.0, 18.0, 1.1]),
        Shape::Calendar => ("M24 20H76A10 10 0 0 1 86 30V76A10 10 0 0 1 76 86H24A10 10 0 0 1 14 76V30A10 10 0 0 1 24 20ZM32 7A6 6 0 0 1 38 13V26H26V13A6 6 0 0 1 32 7ZM68 7A6 6 0 0 1 74 13V26H62V13A6 6 0 0 1 68 7Z", [50.0, 52.0, 18.0, 1.2]),
        Shape::Umbrella => ("M50 10A42 42 0 0 1 92 52C92 57 87 57 84 54C79 49 73 49 69 54C66 57 58 57 55 54V78A13 13 0 0 1 29 78A5 5 0 0 1 39 78A3 3 0 0 0 45 78V54C42 57 34 57 31 54C27 49 21 49 16 54C13 57 8 57 8 52A42 42 0 0 1 50 10Z", [50.0, 35.0, 17.0, 1.1]),
    }
}

fn shape(d: Doing) -> Shape {
    match d {
        Waiting => Shape::Ghost,
        Dozing => Shape::Cat,
        Locked => Shape::Shield,
        Listening => Shape::Bunny,
        Talking => Shape::Chat,
        Thinking => Shape::Brain,
        Searching => Shape::Magnifier,
        Asking => Shape::Question,
        Pc => Shape::Controller,
        Video => Shape::Camera,
        Picture => Shape::Palette,
        Model => Shape::Egg,
        Library => Shape::Book,
        Blender => Shape::Rocket,
        Design => Shape::Brush,
        Download => Shape::Cloud,
        Learning => Shape::Sprout,
        Done => Shape::Star,
        Coding => Shape::Hat,
        Briefing => Shape::Mug,
        Home => Shape::Bulb,
        Music => Shape::Headphones,
        Ringing => Shape::Bell,
        Phoning => Shape::Phone,
        Planning => Shape::Calendar,
        Weather => Shape::Umbrella,
        Waking => Shape::Barbell,
        Trouble => Shape::Bull,
    }
}

// ------------------------------------------------------------------ how he moves

/// How he is at one moment; everything goes smoothly from one pose to the next. Angles in radians, `lift` in the outline's points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    yaw: f64, pitch: f64, roll: f64, lift: f64, sx: f64, sy: f64,
    look: (f64, f64),
    /// 1 open, 0 closed
    open: f64,
    /// 1: happy eyes (an arch), -1: asleep (a bowl), 0: plain
    arc: f64,
    mouth: f64,
}
impl Pose {
    fn towards(self, to: Pose, k: f64) -> Pose {
        let m = |a: f64, b: f64| a + (b - a) * k;
        Pose { yaw: m(self.yaw, to.yaw), pitch: m(self.pitch, to.pitch), roll: m(self.roll, to.roll), lift: m(self.lift, to.lift), sx: m(self.sx, to.sx), sy: m(self.sy, to.sy),
               look: (m(self.look.0, to.look.0), m(self.look.1, to.look.1)), open: m(self.open, to.open), arc: m(self.arc, to.arc), mouth: m(self.mouth, to.mouth) }
    }
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The same "random" number, 0 to 1, for the same n.
fn noise(n: i64) -> f64 {
    let mut h = (n as u32).wrapping_mul(0x9e37_79b1) ^ 0x5bd1_e995;
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    (h ^ (h >> 16)) as f64 / 4_294_967_296.0
}

/// A blink every four seconds or so, sometimes two: 1 open, 0 closed.
fn blink(t: f64) -> f64 {
    let slot = (t / 4.2).floor() as i64;
    let start = slot as f64 * 4.2 + 0.4 + noise(slot * 2) * 2.9;
    let one = |at: f64| { let u = (t - at) / 0.2; if u > 0.0 && u < 1.0 { (u * TAU / 2.0).sin() } else { 0.0 } };
    1.0 - one(start).max(if noise(slot * 2 + 1) > 0.75 { one(start + 0.34) } else { 0.0 })
}

/// Eyes that jump from one place to the next every `slot` seconds; `at` gives the places.
fn glance(t: f64, slot: f64, at: impl Fn(i64) -> (f64, f64)) -> (f64, f64) {
    let k = (t / slot).floor();
    let (a, b, e) = (at(k as i64 - 1), at(k as i64), smooth((t - k * slot) / 0.14));
    (a.0 + (b.0 - a.0) * e, a.1 + (b.1 - a.1) * e)
}

/// `t`: seconds, `age`: seconds since he started this, `level`: how loud the voice is, 0 to 1.
fn pose(d: Doing, t: f64, age: f64, level: f64) -> Pose {
    let wave = |period: f64, phase: f64| (TAU * t / period + phase).sin();
    // the calm pose: he breathes, sways, blinks and looks around
    let rest = Pose {
        yaw: -0.28 + 0.09 * wave(6.1, 0.0), pitch: 0.18 + 0.05 * wave(4.7, 1.0), roll: 0.03 * wave(5.3, 2.0), lift: -1.0 + wave(3.4, 1.6),
        sx: 1.0 - 0.008 * wave(3.4, -1.6), sy: 1.0 + 0.014 * wave(3.4, -1.6),
        look: glance(t, 1.9, |k| if noise(1000 + k * 3) < 0.4 { (0.0, 0.0) } else { ((noise(1001 + k * 3) - 0.5) * 1.6, (noise(1002 + k * 3) - 0.5) * 0.9) }),
        open: blink(t), arc: 0.0, mouth: 0.0,
    };
    // eyes on the work, mostly down
    let busy = Pose { look: glance(t, 0.62, |k| ((noise(2001 + k * 3) - 0.5) * 1.8, 0.15 + noise(2002 + k * 3) * 0.7)), ..rest };
    // little hops: 1 at the top; `land` when he touches the ground
    let hop = |period: f64| { let p = (t / period).fract(); (4.0 * p * (1.0 - p), (1.0 - p.min(1.0 - p) / 0.12).clamp(0.0, 1.0)) };
    match d {
        Waiting => rest,
        Dozing => Pose { yaw: -0.2, pitch: 0.24, roll: 0.09 + 0.02 * wave(6.0, 0.0), lift: 1.5 + wave(4.6, 0.0), sx: 1.0 - 0.02 * wave(4.6, 0.0), sy: 0.97 + 0.035 * wave(4.6, 0.0), look: (0.0, 0.4), open: 1.0, arc: -1.0, mouth: 0.0 },
        Locked => Pose { yaw: 0.25 * wave(7.0, 0.0), look: (0.0, 0.0), open: 1.0, arc: -1.0, ..rest },
        // leans in, ears up; they shake with your voice
        Listening => Pose { yaw: -0.15, roll: -0.12 + 0.04 * wave(3.0, 0.0), look: (0.0, -0.1), sy: 1.03 + 0.1 * level, sx: 1.0 - 0.05 * level, ..rest },
        Talking => Pose { yaw: 0.22 * wave(3.1, 0.0), roll: 0.05 * wave(2.3, 1.0), lift: -3.0 * level, look: (0.2 * wave(3.1, 0.0), 0.0), mouth: (0.15 + level).min(1.0), sy: 1.0 + 0.07 * level, ..rest },
        Thinking => Pose { yaw: 0.18 + 0.12 * wave(5.0, 0.0), pitch: 0.28, roll: -0.1 + 0.05 * wave(3.1, 0.0), look: (0.6 + 0.3 * wave(3.6, 0.0), -0.9), open: rest.open * 0.8, sx: 1.0 + 0.025 * wave(1.3, 0.0), sy: 1.0 + 0.025 * wave(1.3, 1.6), ..rest },
        // the glass goes round over the page
        Searching => Pose { yaw: 0.45 * wave(2.6, 0.0), pitch: 0.1 + 0.25 * wave(2.6, 1.57), roll: 0.12 * wave(2.6, 0.8), lift: 3.0 * wave(2.6, 1.57), look: (0.9 * wave(2.6, 0.0), 0.5 * wave(2.6, 1.57)), ..rest },
        Asking => { let (air, land) = hop(0.9); Pose { yaw: 0.5 * wave(1.8, 0.0), roll: 0.1 * wave(1.8, 0.6), lift: -6.0 * air, sy: 1.0 - 0.1 * land, sx: 1.0 + 0.08 * land, ..rest } }
        // pressing the buttons
        Pc => Pose { yaw: 0.2 * wave(1.7, 0.0), roll: 0.13 * wave(0.85, 0.0), pitch: 0.3, lift: 1.5 * wave(0.42, 0.0), ..busy },
        // follows the scene; every four seconds the shutter
        Video => { let shot = (1.0 - (age % 4.0 - 0.2).abs() / 0.16).max(0.0); Pose { yaw: 0.6 * wave(5.0, 0.0), roll: 0.05 * wave(2.5, 0.0), look: (0.8 * wave(5.0, 0.3), 0.0), open: rest.open.min(1.0 - shot), sx: 1.0 + 0.07 * shot, sy: 1.0 - 0.07 * shot, ..rest } }
        Picture => Pose { yaw: 0.3 * wave(2.2, 0.0), roll: 0.16 * wave(1.1, 0.0), lift: 1.8 * wave(1.1, 1.0), ..busy },
        // something in the egg wants out
        Model => { let shake = smooth((age % 2.4 - 1.4) / 0.2) * (1.0 - smooth((age % 2.4 - 2.1) / 0.3)); Pose { roll: 0.13 * shake * wave(0.21, 0.0), yaw: 0.25 * wave(4.8, 0.0), sy: 1.0 + 0.03 * shake, ..busy } }
        // reads line by line
        Library => { let x = (t * 0.7).fract(); Pose { yaw: -0.1 + 0.1 * wave(4.0, 0.0), pitch: 0.3, look: (if x < 0.85 { x / 0.85 * 2.0 - 1.0 } else { 1.0 - (x - 0.85) / 0.15 * 2.0 }, 0.4), ..rest } }
        Blender => Pose { yaw: 0.35 * wave(3.0, 0.0), roll: 0.07 * wave(0.5, 0.0), lift: -2.5 + 3.5 * wave(1.6, 0.0), sy: 1.02 + 0.03 * wave(0.25, 0.0), ..busy },
        Design => Pose { yaw: 0.25 * wave(1.6, 0.0), roll: 0.26 * wave(0.8, 0.0), lift: 1.5 * wave(0.8, 1.6), ..busy },
        Download => Pose { lift: -1.0 + 4.0 * wave(1.5, 0.0), sy: 1.0 + 0.06 * wave(1.5, 1.6), sx: 1.0 - 0.05 * wave(1.5, 1.6), look: (0.0, 0.8), ..rest },
        Learning => Pose { yaw: 0.2 * wave(4.0, 0.0), roll: 0.09 * wave(2.0, 0.0), sy: 1.0 + 0.05 * wave(2.0, 0.0), look: (0.3 * wave(2.0, 0.0), -0.3), ..rest },
        // one whole turn, then happy hops
        Done => { let (air, land) = hop(0.92); Pose { yaw: -0.1 - TAU * (1.0 - smooth(age / 1.1)), roll: 0.08 * wave(1.84, 0.0), lift: -6.0 * air, sy: 1.0 - 0.1 * land, sx: 1.0 + 0.08 * land, arc: 1.0, open: 1.0, look: (0.0, 0.0), ..rest } }
        // spells: the hat nods over the lines he writes
        Coding => Pose { yaw: 0.22 * wave(3.4, 0.0), roll: 0.1 * wave(1.7, 0.0), pitch: 0.28, lift: 1.2 * wave(0.85, 0.0), ..busy },
        // a sip every four seconds
        Briefing => { let sip = smooth((age % 4.0 - 1.6) / 0.5) * (1.0 - smooth((age % 4.0 - 3.0) / 0.5)); Pose { roll: -0.24 * sip, lift: -3.0 * sip, arc: if sip > 0.5 { 1.0 } else { 0.0 }, ..rest } }
        // on, off, on
        Home => { let (air, land) = hop(1.6); Pose { yaw: 0.2 * wave(3.2, 0.0), lift: -4.0 * air, sy: 1.0 + 0.05 * air - 0.07 * land, sx: 1.0 + 0.04 * air + 0.05 * land, ..rest } }
        // in time, eyes closed now and then
        Music => { let (air, land) = hop(0.56); Pose { yaw: 0.25 * wave(4.48, 0.0), roll: 0.14 * wave(1.12, 0.0), lift: -2.5 * air, sy: 1.0 - 0.06 * land, sx: 1.0 + 0.05 * land, arc: if t % 9.0 > 5.0 { 1.0 } else { 0.0 }, look: (0.0, 0.0), ..rest } }
        Ringing => { let on = if age % 1.6 < 1.0 { 1.0 } else { 0.25 }; Pose { yaw: -0.1, roll: 0.24 * on * wave(0.25, 0.0), lift: -2.0 * on, look: (0.0, 0.0), open: 1.0, ..rest } }
        Phoning => { let on = if age % 2.0 < 1.1 { 1.0 } else { 0.0 }; Pose { yaw: 0.15 * wave(3.0, 0.0), roll: 0.07 * on * wave(0.17, 0.0), lift: -2.5 * on, ..rest } }
        // down the days of the week
        Planning => Pose { yaw: 0.12 * wave(4.0, 0.0), pitch: 0.2 + 0.1 * wave(2.0, 0.0), roll: 0.04 * wave(4.0, 1.0), look: (((t * 0.8).fract() * 7.0).floor() / 3.0 - 1.0, 0.1), ..rest },
        // in the wind
        Weather => Pose { yaw: 0.3 * wave(3.7, 0.0), roll: 0.13 * wave(2.9, 0.0) + 0.06 * wave(1.1, 1.0), lift: -2.0 + 2.0 * wave(2.9, 1.0), look: (0.3 * wave(3.7, 0.0), -0.7), ..rest },
        // up with an effort, down
        Waking => { let up = smooth(age % 2.4 / 1.1) * (1.0 - smooth((age % 2.4 - 1.7) / 0.5)); Pose { yaw: -0.12, roll: 0.03 * up * wave(0.16, 0.0), lift: 3.0 - 8.0 * up, sy: 0.94 + 0.08 * up, sx: 1.05 - 0.06 * up, look: (0.0, -0.4 * up), open: 1.0 - 0.45 * up, ..rest } }
        Trouble => Pose { yaw: 0.4 * wave(1.3, 0.0) * if age % 3.0 < 1.3 { 1.0 } else { 0.0 }, pitch: 0.3, look: (0.0, 0.5), ..rest },
    }
}

// ------------------------------------------------------------------ what he looks like

/// Points along a side of the field, for the box of 100.
const GRID: usize = 128;
/// How far from its edge the body is still round, and how thick it is there.
const ROUND: f32 = 21.0;
const THICK: f32 = 16.0;

/// How far each point is from the edge of the outline, in its own points; outside: below 0.
type Field = Vec<f32>;

/// Distance to the nearest `true` along lines, then across them (Felzenszwalb and Huttenlocher), squared.
fn nearest(on: &[bool], n: usize) -> Vec<f32> {
    let mut d: Vec<f32> = on.iter().map(|o| if *o { 0.0 } else { 1e9 }).collect();
    let mut pass = |at: &dyn Fn(usize, usize) -> usize| {
        let (mut line, mut v, mut z) = (vec![0f32; n], vec![0usize; n], vec![0f32; n + 1]);
        for row in 0..n {
            for (i, l) in line.iter_mut().enumerate() { *l = d[at(row, i)] }
            let mut k = 0;
            (v[0], z[0], z[1]) = (0, -1e20, 1e20);
            for q in 1..n {
                loop {
                    let s = ((line[q] + (q * q) as f32) - (line[v[k]] + (v[k] * v[k]) as f32)) / (2.0 * (q - v[k]) as f32);
                    if s > z[k] || k == 0 {
                        if s > z[k] { k += 1; }
                        (v[k], z[k], z[k + 1]) = (q, if k == 0 { -1e20 } else { s }, 1e20);
                        break;
                    }
                    k -= 1;
                }
            }
            k = 0;
            for q in 0..n {
                while z[k + 1] < q as f32 { k += 1 }
                d[at(row, q)] = (q as f32 - v[k] as f32).powi(2) + line[v[k]];
            }
        }
    };
    pass(&|y, x| y * n + x);
    pass(&|x, y| y * n + x);
    d
}

/// The field of a filled picture of GRID by GRID points.
fn field(inside: &[bool]) -> Field {
    let out: Vec<bool> = inside.iter().map(|i| !i).collect();
    let (to_in, to_out) = (nearest(inside, GRID), nearest(&out, GRID));
    let unit = 100.0 / GRID as f32;
    let mut f: Field = (0..GRID * GRID).map(|i| if inside[i] { (to_out[i].sqrt() - 0.5) * unit } else { (0.5 - to_in[i].sqrt()) * unit }).collect();
    // no hard folds where two parts meet
    for _ in 0..5 {
        let old = f.clone();
        for y in 1..GRID - 1 {
            for x in 1..GRID - 1 {
                let at = |dx: usize, dy: usize| old[(y + dy - 1) * GRID + x + dx - 1];
                f[y * GRID + x] = (4.0 * at(1, 1) + 2.0 * (at(0, 1) + at(2, 1) + at(1, 0) + at(1, 2)) + at(0, 0) + at(2, 0) + at(0, 2) + at(2, 2)) / 16.0;
            }
        }
    }
    f
}

fn sample(f: &[f32], x: f32, y: f32) -> f32 {
    let g = GRID as f32 / 100.0;
    let (gx, gy) = (x * g - 0.5, y * g - 0.5);
    let (cx, cy) = (gx.clamp(0.0, GRID as f32 - 1.001), gy.clamp(0.0, GRID as f32 - 1.001));
    let (ix, iy) = (cx as usize, cy as usize);
    let (u, v) = (cx - ix as f32, cy - iy as f32);
    let i = iy * GRID + ix;
    let d = (f[i] * (1.0 - u) + f[i + 1] * u) * (1.0 - v) + (f[i + GRID] * (1.0 - u) + f[i + GRID + 1] * u) * v;
    d - ((gx - cx).abs() + (gy - cy).abs()) / g
}

/// Half the thickness of the body where the edge is `d` away.
fn thick(d: f32) -> f32 {
    let s = 1.0 - (d / ROUND).clamp(0.0, 1.0);
    THICK * (1.0 - s * s).sqrt()
}

/// Fur: 64 by 64 random numbers, -1 to 1, that repeat.
fn fur() -> Vec<f32> {
    (0..4096).map(|i| (noise(i + 7777) * 2.0 - 1.0) as f32).collect()
}
fn hair(fur: &[f32], x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (u, v) = (x - fx, y - fy);
    let at = |dx: i32, dy: i32| fur[(((fy as i32 + dy) & 63) * 64 + ((fx as i32 + dx) & 63)) as usize];
    (at(0, 0) * (1.0 - u) + at(1, 0) * u) * (1.0 - v) + (at(0, 1) * (1.0 - u) + at(1, 1) * u) * v
}

/// Where the point (x, y) of the front is: 0 body, up to 1 eye or mouth; and the light in the eye.
fn features(x: f32, y: f32, eyes: [f64; 4], p: &Pose) -> (f32, f32) {
    let [ex, ey, gap, size] = eyes.map(|v| v as f32);
    if size < 0.05 { return (0.0, 0.0) }
    let s = size * 1.25;
    let (gx, gy) = (p.look.0 as f32 * 3.4, p.look.1 as f32 * 3.0);
    let soft = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let arc = p.arc as f32;
    let (mut dark, mut shine) = (0f32, 0f32);
    for side in [-0.5, 0.5] {
        let (u, v) = (x - ex - gap * 1.05 * side - gx, y - ey - gy);
        if arc.abs() < 0.5 {
            // an upright pill, closed by a blink; on the way to an arch it closes first
            let open = p.open as f32 * (1.0 - 2.0 * arc.abs());
            let (w, h) = (2.7 * s, (4.7 * s * open).max(0.8));
            let r = w.min(h);
            let (a, b) = ((u.abs() - (w - r)).max(0.0), (v.abs() - (h - r)).max(0.0));
            dark = dark.max(soft(a.hypot(b) - r));
            if open > 0.6 { shine = shine.max(soft((u + 0.9 * s).hypot(v + 2.1 * s) - 1.0 * s)) }
        } else {
            let (w, up) = (4.3 * s, arc.signum() * (arc.abs() * 2.0 - 1.0) * 4.2 * s);
            let c = u.clamp(-w, w);
            let line = up * ((c / w).powi(2) - 0.55);
            let steep = (1.0 + (2.0 * up * c / (w * w)).powi(2)).sqrt();
            dark = dark.max(soft(((v - line) / steep).hypot(u - c) - 1.15 * s));
        }
    }
    if p.mouth > 0.03 {
        let (u, v) = (x - ex - gx * 0.7, y - ey - 10.5 * s - gy * 0.7);
        let (w, h) = (3.2 * s, 0.6 + 3.4 * s * p.mouth as f32);
        dark = dark.max(soft(((u / w).hypot(v / h) - 1.0) * w.min(h)));
    }
    (dark, shine)
}

/// The picture: `side` by `side` points, four bytes each.
fn paint(out: &mut [u8], side: usize, f: &[f32], fur: &[f32], eyes: [f64; 4], p: &Pose, colour: [u8; 3]) {
    let (cy, sy, cp, sp, cr, sr) = (p.yaw.cos() as f32, p.yaw.sin() as f32, p.pitch.cos() as f32, p.pitch.sin() as f32, p.roll.cos() as f32, p.roll.sin() as f32);
    // the light: from above, a little left, in front
    let light = [-0.38f32, -0.62, 0.69];
    let base = colour.map(|c| c as f32);
    // the line of sight, seen from the body
    let dir = [-sy * cp, sp, cy * cp];
    let flat = dir[0].hypot(dir[1]).max(0.02);
    let body = |x: f32, y: f32, z: f32| {
        let (y1, z1) = (y * cp + z * sp, z * cp - y * sp);
        [x * cy - z1 * sy, y1, x * sy + z1 * cy]
    };
    let height = |x: f32, y: f32, z: f32| {
        let d = sample(f, x, y);
        if d < -2.5 { d } else { d + 1.05 * hair(fur, x * 0.8 + z * 0.3, y * 0.8 - z * 0.4) }
    };
    for (i, px) in out.chunks_exact_mut(4).enumerate() {
        px[3] = 0;
        let (sx, syy) = (((i % side) as f32 + 0.5) / side as f32 * 100.0 - 50.0, ((i / side) as f32 + 0.5) / side as f32 * 100.0 - 50.0 - p.lift as f32);
        // the feet stay where they are when he stretches
        let (x, y) = ((sx * cr + syy * sr) / p.sx as f32, (syy * cr - sx * sr - 38.0) / p.sy as f32 + 38.0);
        let o = body(x, y, 0.0);
        let at = |t: f32| [o[0] + dir[0] * t + 50.0, o[1] + dir[1] * t + 50.0, o[2] + dir[2] * t];
        // only where the body can be: between its front and its back
        let (a, b) = if dir[2].abs() > 0.05 { ((THICK - o[2]) / dir[2], (-THICK - o[2]) / dir[2]) } else { (70.0, -70.0) };
        let (mut t, end) = (a.max(b).min(70.0), a.min(b).max(-70.0));
        let (mut before, mut hit) = (t, None);
        while t >= end - 2.0 {
            let q = at(t);
            let d = height(q[0], q[1], q[2]);
            if d > 0.0 && q[2].abs() <= thick(d) {
                // between this step and the one before
                let (mut inn, mut out) = (t, before);
                for _ in 0..5 {
                    let m = (inn + out) * 0.5;
                    let q = at(m);
                    let d = height(q[0], q[1], q[2]);
                    if d > 0.0 && q[2].abs() <= thick(d) { inn = m } else { out = m }
                }
                hit = Some(at(inn));
                break;
            }
            before = t;
            t -= if d < -2.0 { ((-d - 1.0) / flat).max(2.2) } else { 2.2 };
        }
        let Some([x, y, z]) = hit else { continue };
        // which way the surface looks: from the slope of the rounded body
        let e = 1.6;
        let d = sample(f, x, y);
        let g = [(sample(f, x + e, y) - sample(f, x - e, y)) / (2.0 * e), (sample(f, x, y + e) - sample(f, x, y - e)) / (2.0 * e)];
        let s = 1.0 - (d / ROUND).clamp(0.0, 1.0);
        let n = [-g[0] * s, -g[1] * s, z.signum() * (1.0 - s * s).max(0.0).sqrt() + 0.02];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-4);
        let n = n.map(|v| v / len);
        // ... turned the way he is turned
        let (vx, vz) = (n[0] * cy + n[2] * sy, n[2] * cy - n[0] * sy);
        let (vy, vz) = (n[1] * cp - vz * sp, vz * cp + n[1] * sp);
        let (vx, vy) = (vx * cr - vy * sr, vy * cr + vx * sr);
        let lit = (vx * light[0] + vy * light[1] + vz * light[2]).max(0.0);
        let strand = 0.15 * hair(fur, x * 1.3 + z * 0.5, y * 0.8 - z * 0.6) + 0.06 * hair(fur, x * 0.35 + 9.0, y * 0.35);
        let bright = 0.3 + 0.72 * lit + strand;
        let sheen = 0.15 * lit.powi(5) + 0.06 * (1.0 - vz.clamp(0.0, 1.0)).powi(2);
        let (dark, shine) = if z > 0.0 { features(x, y, eyes, p) } else { (0.0, 0.0) };
        for k in 0..3 {
            let c = base[k] * bright;
            let c = c + (255.0 - c) * sheen;
            let c = c * (1.0 - dark) + [16.0, 6.0, 8.0][k] * dark;
            px[k] = (c + (255.0 - c) * shine * 0.85).clamp(0.0, 255.0) as u8;
        }
        px[3] = 255;
    }
}

// ------------------------------------------------------------------ what he is doing

thread_local! {
    /// until when he is glad that a job is finished
    static DONE: Cell<f64> = const { Cell::new(0.0) };
    /// what he has just talked about, and until when it shows
    static ABOUT: Cell<Option<(Doing, f64)>> = const { Cell::new(None) };
    /// the long job he is on
    static JOB: Cell<Option<Doing>> = const { Cell::new(None) };
}

/// What an answer is about, from its action ("weather", "timer finished", "calendar read"...).
fn topic(action: &str) -> Option<Doing> {
    let has = |words: &[&str]| words.iter().any(|w| action.contains(w));
    Some(match action {
        "" | "locked" => return None,
        a if a.starts_with("code") => Coding,
        a if a.starts_with("home") => Home,
        _ if has(&["weather"]) => Weather,
        _ if has(&["briefing"]) => Briefing,
        _ if has(&["calendar"]) => Planning,
        _ if has(&["timer", "reminder"]) => Ringing,
        _ if has(&["phone"]) => Phoning,
        _ if has(&["playing", "playlist", "Spotify", "♥", "♫", "music", "song"]) => Music,
        _ => return None,
    })
}

/// He has just answered: the avatar of what it is about, while he says it and a few seconds more.
pub fn about(action: &str) {
    ABOUT.set(topic(action).map(|d| (d, perf_now() + 6000.0)));
}

/// A long job, and what the bar says about it.
fn told(w: &Value) -> Option<(Doing, String)> {
    let (job, what) = match w.str("what").as_str() {
        "video" => (Video, "Making your video"),
        "picture" => (Picture, "Painting your picture"),
        "model" => (Model, "Sculpting your model"),
        "library" => (Library, "Looking in my library"),
        "blender" => (Blender, "Working in Blender"),
        "design" => (Design, "Changing the dashboard"),
        "learning" => (Learning, "Learning"),
        "coding" => (Coding, "Writing your code"),
        "opening" => return Some((Pc, format!("Opening {}…", w.str("app")))),
        "download" => return Some((Download, match w.opt_num("percent") { Some(p) => format!("Downloading… {}%", p.round()), None => "Downloading…".into() })),
        _ => return None,
    };
    Some((job, match w.opt_num("seconds") { Some(s) => format!("{what} · {}", mmss(s)), None => format!("{what}…") }))
}

/// The refresh every second: is he on a long job?
pub fn work(s: &Value) {
    let job = told(s.at("working")).or_else(|| s.at("training").on("on").then(|| (Learning, "Learning…".into())));
    // code is written while you wait for the answer: nothing to celebrate afterwards
    let was = body_has("working") && JOB.get() != Some(Coding);
    body_toggle("working", job.is_some());
    set_text("#barWork", job.as_ref().map_or("", |j| &j.1));
    if was && job.is_none() && !s.on("locked") {
        DONE.set(perf_now() + 5000.0);
    }
    JOB.set(job.map(|j| j.0));
}

fn doing(now: f64) -> Doing {
    let state = app().state.borrow();
    if app().listening.get() || body_has("listening") { Listening }
    else if body_has("speaking") {
        // the avatar of what he talks about moves its mouth
        match ABOUT.get() { Some((d, _)) => { ABOUT.set(Some((d, now + 2500.0))); d } None => Talking }
    }
    else if state.on("locked") { Locked }
    else if body_has("hands-ask") { Asking }
    else if body_has("searching") { Searching }
    else if body_has("thinking") || body_has("understanding") { if JOB.get() == Some(Coding) { Coding } else { Thinking } }
    else if body_has("hands") { Pc }
    else if let Some(job) = JOB.get() { job }
    else if let Some((d, _)) = ABOUT.get().filter(|(_, until)| now < *until) { d }
    else if now < DONE.get() { Done }
    else if state.at("brain").str("status") == "error" { Trouble }
    else if state.at("brain").str("status") == "loading" { Waking }
    else if state.at("music").on("playing") { Music }
    else { Waiting }
}

/// The outline filled on a small canvas, as a field.
fn drawn(s: Shape) -> Option<Field> {
    let canvas = doc().create_element("canvas").ok()?.dyn_into::<HtmlCanvasElement>().ok()?;
    canvas.set_width(GRID as u32);
    canvas.set_height(GRID as u32);
    let c = canvas.get_context("2d").ok()??.dyn_into::<Ctx>().ok()?;
    let _ = c.scale(GRID as f64 / 100.0, GRID as f64 / 100.0);
    let path = Path2d::new_with_path_string(outline(s).0).ok()?;
    if s == Shape::Question {
        c.set_line_width(15.0);
        c.set_line_cap("round");
        c.set_line_join("round");
        c.stroke_with_path(&path);
    } else {
        c.fill_with_path_2d(&path);
    }
    let data = c.get_image_data(0.0, 0.0, GRID as f64, GRID as f64).ok()?.data();
    Some(field(&data.chunks_exact(4).map(|p| p[3] > 127).collect::<Vec<_>>()))
}

struct Face {
    canvas: HtmlCanvasElement, ctx: Ctx, fur: Vec<f32>,
    ready: HashMap<Shape, Rc<Field>>,
    /// the shape on the screen, what it was before a change, and when the change began
    shown: Field, from: Field, shape: Shape, changed: f64, eyes: [f64; 4],
    pose: Pose, doing: Doing, since: f64, last: f64, points: Vec<u8>,
}

/// How long one shape takes to melt into the next, in milliseconds.
const MELT: f64 = 420.0;
/// How long nothing happens before he dozes off.
const DOZE: f64 = 120_000.0;

impl Face {
    fn frame(&mut self, now: f64) {
        if mode() != "bar" { return }
        let mut what = doing(now);
        if what == Waiting && (self.doing == Dozing || (self.doing == Waiting && now - self.since > DOZE)) { what = Dozing }
        let melting = now - self.changed < MELT + 60.0;
        // music can play for hours: he dances at half the speed too
        let quiet = matches!(what, Waiting | Dozing | Locked | Music) && !melting;
        // "reduce motion": he only changes with what he does
        let still = still();
        if still && what == self.doing && self.last > 0.0 { return }
        // the screen draws 60 times a second: counting from when a picture was due, not drawn, really gives 24
        let step = 1000.0 / if quiet { fps() / 2.0 } else { fps() };
        let late = now - self.last - step;
        if late < 0.0 && what == self.doing { return }
        // 2 points for each of the screen's: soft edges. Never more than 3 times the bar's size
        let side = ((self.canvas.client_width() as f64 * win().device_pixel_ratio().max(1.0) * 2.0).round() as usize).min(168);
        if side < 8 { return }
        let dt = ((now - self.last) / 1000.0).min(0.2);
        self.last = if late > step || late < 0.0 { now } else { self.last + step };
        if what != self.doing { (self.doing, self.since) = (what, now) }
        let next = shape(what);
        if next != self.shape || self.shown.is_empty() {
            let Some(f) = self.ready.get(&next).cloned().or_else(|| drawn(next).map(Rc::new)) else { return };
            self.ready.insert(next, f);
            self.from = if self.shown.is_empty() || still { self.ready[&next].to_vec() } else { self.shown.clone() };
            (self.shape, self.changed) = (next, now);
        }
        let k = if still { 1.0 } else { smooth((now - self.changed) / MELT) };
        let to = &self.ready[&self.shape];
        if k < 1.0 { self.shown = self.from.iter().zip(to.iter()).map(|(a, b)| a + (b - a) * k as f32).collect() }
        else if melting || self.shown.is_empty() || still { self.shown.clone_from(to) }
        let (t, age) = (now / 1000.0, (now - self.since) / 1000.0);
        // Windows' own voice has no loudness to read: he moves his lips anyway
        let level = crate::talk::level().unwrap_or(0.35 + 0.3 * (t * 11.0).sin()).clamp(0.0, 1.0);
        let ease = 1.0 - (-dt * 14.0).exp();
        let eyes = outline(self.shape).1;
        if still {
            self.pose = Pose { open: 1.0, yaw: -0.28, ..pose(what, 0.0, 9.0, 0.4) };
            self.eyes = eyes;
        } else {
            let to = pose(if body_has("speaking") && what != Listening { Talking } else { what }, t, age, level);
            // a blink and a whole turn are too quick to follow
            self.pose = Pose { open: to.open, yaw: if what == Done { to.yaw } else { self.pose.towards(to, ease).yaw }, ..self.pose.towards(to, ease) };
            for (a, b) in self.eyes.iter_mut().zip(eyes) { *a += (b - *a) * ease }
        }
        if self.canvas.width() != side as u32 {
            self.canvas.set_width(side as u32);
            self.canvas.set_height(side as u32);
        }
        self.points.resize(side * side * 4, 0);
        paint(&mut self.points, side, &self.shown, &self.fur, self.eyes, &self.pose, colour());
        if let Ok(data) = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&self.points), side as u32, side as u32) {
            let _ = self.ctx.put_image_data(&data, 0.0, 0.0);
        }
        crate::hud::count_frame("__faceFrames");
    }
}

pub fn start() {
    let Some(canvas) = q("#face").and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok()) else { return };
    let Some(ctx) = canvas.get_context("2d").ok().flatten().and_then(|c| c.dyn_into::<Ctx>().ok()) else { return };
    let face = RefCell::new(Face { canvas, ctx, fur: fur(), ready: HashMap::new(), shown: vec![], from: vec![], shape: Shape::Ghost, changed: -1e6, eyes: outline(Shape::Ghost).1,
        pose: pose(Waiting, 0.0, 0.0, 0.0), doing: Waiting, since: perf_now(), last: 0.0, points: vec![] });
    every_frame(move |now| face.borrow_mut().frame(now));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ALL: [Doing; 28] = [Coding, Briefing, Home, Music, Ringing, Phoning, Planning, Weather, Waking, Trouble, Waiting, Dozing, Locked, Listening, Talking, Thinking, Searching, Asking, Pc, Video, Picture, Model, Library, Blender, Design, Download, Learning, Done];

    #[test]
    fn what_the_bar_says() {
        assert_eq!(told(&json!({"what": "video", "seconds": 135.0})).unwrap(), (Video, "Making your video · 02:15".to_string()));
        assert_eq!(told(&json!({"what": "download", "percent": 37.4})).unwrap().1, "Downloading… 37%");
        assert_eq!(told(&json!({"what": "download", "percent": null})).unwrap().1, "Downloading…");
        assert_eq!(told(&json!({"what": "design"})).unwrap().1, "Changing the dashboard…");
        assert_eq!(told(&json!({"what": "opening", "app": "Steam"})).unwrap(), (Pc, "Opening Steam…".to_string()));
        assert!(told(&Value::Null).is_none());
        assert_eq!(told(&json!({"what": "coding", "seconds": 4.0})).unwrap().0, Coding);
    }

    #[test]
    fn what_he_talks_about() {
        for (action, d) in [("weather", Weather), ("briefing", Briefing), ("calendar read", Planning), ("timer finished", Ringing), ("reminder", Ringing), ("sent to phone", Phoning),
                            ("now playing", Music), ("playlist", Music), ("♥ saved", Music), ("home", Home), ("code · from your files", Coding)] {
            assert_eq!(topic(action), Some(d), "{action}");
        }
        for action in ["", "locked", "dashboard", "memory saved", "from my studies"] { assert_eq!(topic(action), None, "{action}") }
    }

    #[test]
    fn another_shape_for_each_thing_he_does() {
        let shapes: std::collections::HashSet<_> = ALL.iter().map(|d| shape(*d)).collect();
        assert_eq!(shapes.len(), ALL.len());
        for d in ALL {
            let (path, [x, y, gap, _]) = outline(shape(d));
            assert!(path.starts_with('M') && x - gap > 10.0 && x + gap < 90.0 && y > 20.0 && y < 80.0, "{d:?}");
            for i in 0..3000 {
                let p = pose(d, i as f64 * 0.04, i as f64 * 0.04, 1.0);
                assert!((0.0..=1.0).contains(&p.open) && (0.0..=1.0).contains(&p.mouth) && p.arc.abs() <= 1.0 && p.look.0.abs() <= 1.3 && p.look.1.abs() <= 1.0
                    && (0.8..1.2).contains(&p.sx) && (0.8..1.2).contains(&p.sy) && p.lift.abs() < 8.0 && p.roll.abs() < 0.3, "{d:?} {i} {p:?}");
            }
        }
    }

    /// A ball of 30 in the middle.
    fn ball() -> Field {
        field(&(0..GRID * GRID).map(|i| ((i % GRID) as f32 - 63.5).hypot((i / GRID) as f32 - 63.5) < 38.4).collect::<Vec<_>>())
    }

    #[test]
    fn distances_to_the_edge() {
        let f = ball();
        for (x, y, d) in [(70.0, 50.0, 10.0), (50.0, 90.0, -10.0), (28.8, 28.8, 0.0)] {
            assert!((sample(&f, x, y) - d).abs() < 1.2, "{x} {y}: {} not {d}", sample(&f, x, y));
        }
    }

    #[test]
    fn a_red_ball_with_eyes_lit_from_above() {
        let (f, h, side) = (ball(), fur(), 100);
        let p = Pose { yaw: 0.0, pitch: 0.0, roll: 0.0, lift: 0.0, sx: 1.0, sy: 1.0, look: (0.0, 0.0), open: 1.0, arc: 0.0, mouth: 0.0 };
        let mut out = vec![0; side * side * 4];
        let mut at = |p: &Pose, x: usize, y: usize| { paint(&mut out, side, &f, &h, [50.0, 50.0, 17.0, 1.1], p, [255, 40, 40]); let i = (y * side + x) * 4; [out[i], out[i + 1], out[i + 2], out[i + 3]] };
        assert_eq!(at(&p, 5, 5)[3], 0);
        let (top, low) = (at(&p, 50, 28), at(&p, 50, 74));
        assert!(top[3] == 255 && top[0] > low[0] && low[0] > 80 && top[0] > top[1] + 60, "{top:?} {low:?}");
        // an eye; behind closed lids and on his back there is none
        assert!(at(&p, 41, 53)[0] < 40);
        assert!(at(&Pose { open: 0.0, ..p }, 41, 53)[0] > 90);
        assert!(at(&Pose { yaw: TAU / 2.0, ..p }, 41, 53)[0] > 90);
        // on his side he is thin
        assert_eq!(at(&Pose { yaw: TAU / 4.0, ..p }, 72, 50)[3], 0);
        assert_eq!(at(&Pose { yaw: TAU / 4.0, ..p }, 52, 50)[3], 255);
    }
}
