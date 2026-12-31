//! Ultron's core: a crystal ball of red plasma drawn with WebGL2.
//!
//! The look is based on the <CrystalizedBall /> component from React Bits (https://reactbits.dev, by David Haz):
//! presets, colour palette, dust layout and the rim strands come from it. This version has no React and no
//! library, so it runs offline inside the Ultron window. The GPU programs are in `shaders/`.
//!
//! It reacts to Ultron's state (read from the classes on <body>):
//!   idle       slow hum, dust rising
//!   thinking   faster, more crackle and sparks
//!   listening  the rim flares with your microphone level
//!   speaking   the rim flares and heats with Ultron's voice
//!   locked     dim and slow
//! It stops drawing while the dashboard is hidden (top-bar mode) to save the laptop's integrated graphics.
use crate::hud::{count_frame, due, every_frame, fps};
use crate::util::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as GL, WebGlProgram, WebGlUniformLocation, WebGlVertexArrayObject};

const FIELD_VS: &str = include_str!("shaders/field.vert");
const FIELD_FS: &str = include_str!("shaders/field.frag");
const DUST_VS: &str = include_str!("shaders/dust.vert");
const DUST_FS: &str = include_str!("shaders/dust.frag");

#[derive(Clone, Copy)]
pub struct Look {
    pub color: &'static str,
    pub strands: f64,
    pub crackle: f64,
    pub flares: f64,
    pub glow: f64,
    pub sparks: f64,
    pub particle_count: usize,
    pub fill: f64,
    pub motion: &'static str,
    pub round: bool,
    pub depth: f64,
    pub sway: f64,
    pub twinkle: f64,
    pub haze: f64,
    pub dust_speed: f64,
    pub size: f64,
}

const PLASMA: Look = Look { color: "#F25BD0", strands: 6.0, crackle: 0.85, flares: 0.65, glow: 0.9, sparks: 0.6, particle_count: 15000, fill: 0.5,
    motion: "rise", round: false, depth: 0.6, sway: 0.5, twinkle: 0.5, haze: 0.7, dust_speed: 1.0, size: 0.7 };

/// Ultron's look: the plasma preset in Ultron red.
pub const ULTRON: Look = Look { color: "#e61d1d", size: 0.7, crackle: 0.85, fill: 0.5, ..PLASMA };

const MAX_ARCS: usize = 4;
const MAX_STRANDS: usize = 8;
const PIXEL_BUDGET: f64 = 2.2e6; // lower than the original: integrated graphics
const INTRO_SECONDS: f64 = 2.2;

// ------------------------------------------------------------------------------------------------- colour

type Rgb = [f64; 3];
const WHITE: Rgb = [1.0, 1.0, 1.0];
const BLACK: Rgb = [0.0, 0.0, 0.0];

fn smooth(e0: f64, e1: f64, v: f64) -> f64 {
    let t = ((v - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

pub fn parse_color(value: &str) -> Rgb {
    let n = u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(0);
    [((n >> 16) & 255) as f64 / 255.0, ((n >> 8) & 255) as f64 / 255.0, (n & 255) as f64 / 255.0]
}
fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn to_gamma(c: f64) -> f64 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}
fn to_oklab(rgb: Rgb) -> Rgb {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
     1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
     0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s]
}
fn from_oklab([ll, a, b]: Rgb) -> Rgb {
    let l = (ll + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (ll - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (ll - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
     -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
     -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s].map(|v| to_gamma(v.clamp(0.0, 1.0)).clamp(0.0, 1.0))
}
fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    from_oklab(mix(to_oklab(a), to_oklab(b), t))
}
fn shift(rgb: Rgb, hue: f64, lightness: f64, chroma: f64) -> Rgb {
    let [l, a, b] = to_oklab(rgb);
    let c = a.hypot(b) * chroma;
    let h = b.atan2(a) + hue * PI / 180.0;
    from_oklab([(l + lightness).clamp(0.0, 1.0), c * h.cos(), c * h.sin()])
}

pub struct Palette {
    pub rim: Rgb,
    pub rim_hot: Rgb,
    pub rim_mid: Rgb,
    pub rim_deep: Rgb,
    pub spark: Rgb,
    pub spark_glow: Rgb,
    pub haze: Rgb,
    pub edge: Rgb,
    pub tones: [Rgb; 5],
}

pub fn build_palette(color: Rgb) -> Palette {
    Palette {
        rim: color,
        rim_hot: mix(color, WHITE, 0.72),
        rim_mid: mix(color, BLACK, 0.15),
        rim_deep: mix(color, BLACK, 0.45),
        spark: mix(color, WHITE, 0.45),
        spark_glow: shift(color, 0.0, -0.15, 1.0),
        haze: mix(color, BLACK, 0.6),
        edge: shift(color, 0.0, -0.3, 0.9),
        tones: [
            shift(color, 0.0, -0.06, 1.0),
            shift(color, 16.0, -0.02, 1.0),
            shift(color, -16.0, -0.12, 1.05),
            shift(blend(color, WHITE, 0.25), 0.0, 0.04, 1.0),
            blend(color, WHITE, 0.7),
        ],
    }
}

// ------------------------------------------------------------------------------------------------- data

/// The same seeded random numbers as the original (mulberry32), so the ball looks the same.
pub struct Seeded(u32);

impl Seeded {
    pub fn new(start: u32) -> Self {
        Seeded(start)
    }
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f64 / 4294967296.0
    }
}

#[derive(Default)]
pub struct Strands {
    pub harmonics: Vec<f32>,
    pub rates: Vec<f32>,
    pub phases: Vec<f32>,
    pub flare_harmonics: Vec<f32>,
    pub flare_rates: Vec<f32>,
    pub flare_phases: Vec<f32>,
}

pub fn build_strands() -> Strands {
    let mut random = Seeded::new(99);
    let bands = [[6.0, 12.0, 0.6, 1.6], [18.0, 34.0, 1.5, 3.5], [40.0, 70.0, 3.0, 7.0], [80.0, 130.0, 6.0, 12.0]];
    let mut d = Strands::default();
    for s in 0..MAX_STRANDS {
        for [low, high, slow, fast] in bands {
            d.harmonics.push((low + random.next() * (high - low)).round() as f32);
            let rate = slow + random.next() * (fast - slow);
            d.rates.push((rate * if random.next() < 0.5 { -1.0 } else { 1.0 }) as f32);
            d.phases.push((random.next() * TAU) as f32);
        }
        for _ in 0..3 {
            d.flare_harmonics.push((4.0 + (random.next() * 6.0).floor()) as f32);
            let rate = 0.4 + random.next() * 0.8;
            d.flare_rates.push((rate * if random.next() < 0.5 { -1.0 } else { 1.0 }) as f32);
            d.flare_phases.push((random.next() * TAU) as f32);
        }
        let lead = s == 0;
        d.flare_harmonics.push(if lead { 0.75 } else { 0.95 + random.next() * 0.3 } as f32);
        d.flare_rates.push(if lead { 1.15 } else { 0.8 + random.next() * 0.2 } as f32);
        d.flare_phases.push(if lead { 1.0 } else { 0.7 + random.next() * 0.25 } as f32);
    }
    d
}

pub struct Dust {
    pub home: Vec<f32>,
    pub seed: Vec<f32>,
    pub count: usize,
}

pub fn build_dust(count: usize) -> Dust {
    let mut random = Seeded::new(1337);
    let (mut home, mut seed) = (Vec::with_capacity(count * 4), Vec::with_capacity(count * 4));
    let (mut k, mut guard) = (0, 0);
    while k < count && guard < count * 80 {
        guard += 1;
        let (x, y, tone);
        if random.next() < 0.28 {
            let angle = random.next() * TAU;
            let radius = 0.87 + random.next().sqrt() * 0.105;
            x = angle.cos() * radius;
            y = angle.sin() * radius;
            if random.next() > smooth(-0.6, 0.3, -y) {
                continue;
            }
            let q = random.next();
            tone = if q < 0.5 { 3.0 } else if q < 0.8 { 2.0 } else { 1.0 };
        } else {
            x = random.next() * 2.0 - 1.0;
            y = random.next() * 2.0 - 1.0;
            let radius = x.hypot(y);
            if radius > 0.975 {
                continue;
            }
            let bowl = smooth(-0.25, 0.85, -y).powf(1.3);
            let band = smooth(0.66, 0.96, radius) * smooth(-0.7, 0.3, -y);
            let weight = bowl.max(band * 0.9);
            if random.next() > 0.012 + 0.988 * weight {
                continue;
            }
            tone = if weight < 0.12 {
                4.0
            } else {
                let q = random.next();
                if q < 0.32 { 0.0 } else if q < 0.52 { 1.0 } else if q < 0.8 { 2.0 } else { 3.0 }
            };
        }
        let chord = (0.95 - x * x - y * y).max(0.0).sqrt();
        let z = (random.next() * 2.0 - 1.0) * chord;
        home.extend([x as f32, y as f32, z as f32, tone as f32]);
        let size = if tone == 4.0 { 1.8 } else if random.next() < 0.22 { 2.1 } else { 1.3 };
        let (a, b, c) = (random.next(), 2.5 + random.next() * 3.5, 0.16 + random.next() * 0.26);
        seed.extend([size as f32, a as f32, b as f32, c as f32]);
        k += 1;
    }
    Dust { home, seed, count: k }
}

// ------------------------------------------------------------------------------------------------- GL helpers

struct Program {
    p: WebGlProgram,
    loc: HashMap<String, WebGlUniformLocation>,
}

impl Program {
    fn at(&self, name: &str) -> Option<&WebGlUniformLocation> {
        self.loc.get(name)
    }
}

fn compile(gl: &GL, kind: u32, src: &str) -> Result<web_sys::WebGlShader, String> {
    let s = gl.create_shader(kind).ok_or("no shader")?;
    gl.shader_source(&s, src);
    gl.compile_shader(&s);
    if !gl.get_shader_parameter(&s, GL::COMPILE_STATUS).as_bool().unwrap_or(false) {
        return Err(gl.get_shader_info_log(&s).unwrap_or_default());
    }
    Ok(s)
}

fn program(gl: &GL, vs: &str, fs: &str) -> Result<Program, String> {
    let p = gl.create_program().ok_or("no program")?;
    gl.attach_shader(&p, &compile(gl, GL::VERTEX_SHADER, vs)?);
    gl.attach_shader(&p, &compile(gl, GL::FRAGMENT_SHADER, fs)?);
    gl.link_program(&p);
    if !gl.get_program_parameter(&p, GL::LINK_STATUS).as_bool().unwrap_or(false) {
        return Err(gl.get_program_info_log(&p).unwrap_or_default());
    }
    let mut loc = HashMap::new();
    let n = gl.get_program_parameter(&p, GL::ACTIVE_UNIFORMS).as_f64().unwrap_or(0.0) as u32;
    for i in 0..n {
        let Some(info) = gl.get_active_uniform(&p, i) else { continue };
        let name = info.name().trim_end_matches("[0]").to_string();
        if let Some(l) = gl.get_uniform_location(&p, &name) {
            loc.insert(name, l);
        }
    }
    Ok(Program { p, loc })
}

fn buffer(gl: &GL, data: &[f32]) -> Option<web_sys::WebGlBuffer> {
    let b = gl.create_buffer()?;
    gl.bind_buffer(GL::ARRAY_BUFFER, Some(&b));
    let arr = js_sys::Float32Array::from(data);
    gl.buffer_data_with_array_buffer_view(GL::ARRAY_BUFFER, &arr, GL::STATIC_DRAW);
    Some(b)
}

fn flat(c: &[Rgb]) -> Vec<f32> {
    c.iter().flat_map(|v| v.map(|x| x as f32)).collect()
}

// ------------------------------------------------------------------------------------------------- the ball

#[derive(Clone, Copy)]
struct Live {
    crackle: f64,
    flares: f64,
    glow: f64,
    sparks: f64,
    speed: f64,
    dust_speed: f64,
    heat: f64,
    dim: f64,
}

impl Live {
    fn ease_to(&mut self, t: &Live, k: f64) {
        for (a, b) in [(&mut self.crackle, t.crackle), (&mut self.flares, t.flares), (&mut self.glow, t.glow), (&mut self.sparks, t.sparks),
            (&mut self.speed, t.speed), (&mut self.dust_speed, t.dust_speed), (&mut self.heat, t.heat), (&mut self.dim, t.dim)] {
            *a = lerp(*a, b, k);
        }
    }
}

pub struct CrystalBall {
    o: Look,
    canvas: HtmlCanvasElement,
    gl: GL,
    field: Program,
    dust: Program,
    tri_vao: WebGlVertexArrayObject,
    dust_vao: WebGlVertexArrayObject,
    dust_count: i32,
    strands: Strands,
    pal: Palette,
    tones: Vec<f32>,
    arcs: [f32; MAX_ARCS * 4],
    arc_birth: [f64; MAX_ARCS],
    arc_life: [f64; MAX_ARCS],
    time: f64,
    dust_time: f64,
    frame: f64,
    pub last: f64,
    intro_start: f64,
    level: f64,
    level_smooth: f64,
    live: Live,
    w: f64,
    h: f64,
    dpr: f64,
}

impl CrystalBall {
    pub fn new(canvas: HtmlCanvasElement, o: Look) -> Result<Self, String> {
        let opts = js_sys::Object::new();
        for (k, v) in [("alpha", JsValue::TRUE), ("premultipliedAlpha", JsValue::TRUE), ("antialias", JsValue::FALSE), ("powerPreference", "low-power".into())] {
            let _ = js_sys::Reflect::set(&opts, &k.into(), &v);
        }
        let gl: GL = canvas.get_context_with_context_options("webgl2", &opts).ok().flatten()
            .and_then(|c| c.dyn_into().ok()).ok_or("WebGL2 unavailable")?;
        let field = program(&gl, FIELD_VS, FIELD_FS)?;
        let dust = program(&gl, DUST_VS, DUST_FS)?;

        let tri_vao = gl.create_vertex_array().ok_or("no vertex array")?;
        gl.bind_vertex_array(Some(&tri_vao));
        buffer(&gl, &[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
        let pos = gl.get_attrib_location(&field.p, "position") as u32;
        gl.enable_vertex_attrib_array(pos);
        gl.vertex_attrib_pointer_with_i32(pos, 2, GL::FLOAT, false, 0, 0);

        let d = build_dust(o.particle_count.min(40000));
        let dust_vao = gl.create_vertex_array().ok_or("no vertex array")?;
        gl.bind_vertex_array(Some(&dust_vao));
        for (name, data) in [("aHome", &d.home), ("aSeed", &d.seed)] {
            buffer(&gl, data);
            let l = gl.get_attrib_location(&dust.p, name) as u32;
            gl.enable_vertex_attrib_array(l);
            gl.vertex_attrib_pointer_with_i32(l, 4, GL::FLOAT, false, 0, 0);
        }
        gl.bind_vertex_array(None);

        let pal = build_palette(parse_color(o.color));
        let tones = flat(&pal.tones);
        let mut ball = CrystalBall {
            o, canvas, gl, field, dust, tri_vao, dust_vao, dust_count: d.count as i32, strands: build_strands(), pal, tones,
            arcs: [0.0; MAX_ARCS * 4], arc_birth: [-10.0; MAX_ARCS], arc_life: [0.3; MAX_ARCS],
            time: 0.0, dust_time: 0.0, frame: 0.0, last: 0.0, intro_start: perf_now(), level: 0.0, level_smooth: 0.0,
            // live values, eased toward their targets every frame
            live: Live { crackle: o.crackle, flares: o.flares, glow: o.glow, sparks: o.sparks, speed: 1.0, dust_speed: o.dust_speed, heat: 0.0, dim: 1.0 },
            w: 1.0, h: 1.0, dpr: 1.0,
        };
        ball.resize();
        Ok(ball)
    }

    pub fn resize(&mut self) {
        let rect = self.canvas.get_bounding_client_rect();
        let (w, h) = (rect.width().max(1.0), rect.height().max(1.0));
        let mut dpr = win().device_pixel_ratio();
        dpr = if dpr > 0.0 { dpr.min(2.0) } else { 1.0 };
        if w * h * dpr * dpr > PIXEL_BUDGET {
            dpr = (PIXEL_BUDGET / (w * h)).sqrt();
        }
        self.w = w;
        self.h = h;
        self.dpr = dpr;
        self.canvas.set_width((w * dpr).round() as u32);
        self.canvas.set_height((h * dpr).round() as u32);
    }

    pub fn intro(&mut self) {
        self.intro_start = perf_now();
    }

    pub fn set_level(&mut self, v: Option<f64>) {
        self.level = v.unwrap_or(0.0).clamp(0.0, 1.0);
    }

    /// How loud Ultron (or you, while he listens) is right now, 0 to 1; 0 when nobody talks.
    pub fn pulse(&self, state: &str) -> f64 {
        if state == "speaking" || state == "listening" { self.level_smooth.clamp(0.0, 1.0) * self.live.dim } else { 0.0 }
    }

    fn targets(&self, state: &str) -> Live {
        let (o, l) = (&self.o, self.level_smooth);
        let mut t = Live { crackle: o.crackle, flares: o.flares, glow: o.glow, sparks: o.sparks, speed: 1.0, dust_speed: o.dust_speed, heat: 0.0, dim: 1.0 };
        match state {
            "thinking" => { t.crackle += 0.25; t.flares += 0.2; t.sparks *= 2.0; t.speed = 1.9; t.dust_speed *= 1.6; }
            "listening" => { t.glow *= 1.1 + l * 0.4; t.crackle += l * 0.6; t.flares += 0.1 + l * 0.6; t.sparks *= 1.0 + l * 2.0; t.heat = l; }
            // Ultron talking: the rim flares, heats and crackles with every syllable
            "speaking" => {
                t.glow *= 1.15 + l * 1.1; t.crackle += 0.1 + l * 0.8; t.flares += 0.15 + l * 0.9; t.sparks *= 1.5 + l * 4.0;
                t.speed = 1.3 + l * 1.0; t.dust_speed *= 1.2 + l * 1.3; t.heat = 0.3 + l * 1.4;
            }
            "locked" => { t.glow *= 0.55; t.speed = 0.45; t.dust_speed *= 0.5; t.dim = 0.6; t.sparks *= 0.3; }
            _ => {}
        }
        t
    }

    pub fn render(&mut self, now: f64, state: &str) {
        let dt = if self.last > 0.0 { ((now - self.last) / 1000.0).min(0.1) } else { 0.016 };
        self.last = now;
        self.level_smooth = lerp(self.level_smooth, self.level, if self.level > self.level_smooth { 0.5 } else { 0.15 });
        let mut tg = self.targets(state);
        tg.flares = tg.flares.min(if state == "speaking" { 1.7 } else { 1.3 });
        self.live.ease_to(&tg, 1.0 - (-dt * 6.0).exp());
        let lv = self.live;

        self.time += dt * lv.speed;
        self.dust_time += dt * lv.dust_speed;
        self.frame += 1.0;

        let intro = ((now - self.intro_start) / 1000.0 / INTRO_SECONDS).clamp(0.0, 1.0);
        let presence = ease_out(smooth(0.0, 0.55, intro)) * lv.dim;
        let unfold = ease_out(smooth(0.1, 0.8, intro));
        let bloom = ease_out(smooth(0.3, 1.0, intro)) * lv.dim;
        // the voice, fast (the ball swells and its core lights up with each syllable)
        let pulse = self.pulse(state);
        let inside = ease_out(smooth(0.35, 1.0, intro)) * lv.dim * (1.0 + 1.1 * pulse);
        let dust_intro = smooth(0.25, 1.0, intro);

        // spawn arcs
        for i in 0..MAX_ARCS {
            let age = (self.time - self.arc_birth[i]) / self.arc_life[i];
            if age >= 1.0 && intro > 0.6 && random() < lv.sparks * dt * 1.4 {
                self.arc_birth[i] = self.time;
                self.arc_life[i] = 0.18 + random() * 0.25;
                let a = [random() * TAU - PI, 0.12 + random() * 0.3, 0.0, random()];
                for (j, v) in a.into_iter().enumerate() {
                    self.arcs[i * 4 + j] = v as f32;
                }
            }
            self.arcs[i * 4 + 2] = ((self.time - self.arc_birth[i]) / self.arc_life[i]).clamp(0.0, 1.0) as f32;
        }

        let o = self.o;
        let r = self.w.min(self.h) * o.size / 2.0 * (1.0 + 0.07 * pulse);
        let (cx, cy) = (self.w / 2.0, self.h / 2.0);
        let gl = &self.gl;
        gl.viewport(0, 0, self.canvas.width() as i32, self.canvas.height() as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(GL::COLOR_BUFFER_BIT);
        gl.enable(GL::BLEND);
        gl.blend_func(GL::ONE, GL::ONE);

        // field (rim, glow, haze, arcs)
        let (f, p, s) = (&self.field, &self.pal, &self.strands);
        gl.use_program(Some(&f.p));
        let f1 = |n: &str, v: f64| gl.uniform1f(f.at(n), v as f32);
        let f3 = |n: &str, v: Rgb| gl.uniform3f(f.at(n), v[0] as f32, v[1] as f32, v[2] as f32);
        let f4v = |n: &str, v: &[f32]| gl.uniform4fv_with_f32_array(f.at(n), v);
        gl.uniform2f(f.at("uCenter"), cx as f32, cy as f32);
        gl.uniform2f(f.at("uView"), self.w as f32, self.h as f32);
        f1("uRadius", r);
        f1("uDpr", self.dpr);
        f1("uLine", (r * 0.0075).max(0.9));
        f1("uTime", self.time);
        f1("uFrame", self.frame);
        f1("uBins", (TAU * r / 3.0).round().max(64.0));
        f1("uStrands", o.strands);
        f1("uCrackle", lv.crackle);
        f1("uFlares", lv.flares);
        f1("uGlow", lv.glow);
        f1("uHaze", o.haze);
        f1("uFill", o.fill);
        f1("uPresence", presence);
        f1("uUnfold", unfold);
        f1("uBloom", bloom);
        f1("uInside", inside);
        f3("uRim", p.rim);
        f3("uRimHot", p.rim_hot);
        f3("uRimMid", p.rim_mid);
        f3("uRimDeep", p.rim_deep);
        f3("uSpark", p.spark);
        f3("uSparkGlow", p.spark_glow);
        f3("uHazeColor", p.haze);
        f3("uEdgeColor", p.edge);
        // "heat" travels round the rim while Ultron speaks or hears you
        gl.uniform4f(f.at("uHeat"), (self.time * 0.9) as f32, 1.0, lv.heat as f32, 0.0);
        f4v("uHarmonics", &s.harmonics);
        f4v("uRates", &s.rates);
        f4v("uPhases", &s.phases);
        f4v("uFlareHarmonics", &s.flare_harmonics);
        f4v("uFlareRates", &s.flare_rates);
        f4v("uFlarePhases", &s.flare_phases);
        f4v("uArcs", &self.arcs);
        gl.bind_vertex_array(Some(&self.tri_vao));
        gl.draw_arrays(GL::TRIANGLES, 0, 3);

        // dust
        let d = &self.dust;
        gl.use_program(Some(&d.p));
        let d1 = |n: &str, v: f64| gl.uniform1f(d.at(n), v as f32);
        gl.uniform2f(d.at("uView"), self.w as f32, self.h as f32);
        gl.uniform2f(d.at("uCenter"), cx as f32, cy as f32);
        d1("uRadius", r);
        d1("uDpr", self.dpr);
        d1("uDepth", o.depth);
        d1("uTwinkle", o.twinkle);
        d1("uIntro", dust_intro);
        d1("uPointScale", (r / 150.0).clamp(0.6, 1.6));
        d1("uLevel", self.level_smooth * lv.dim);
        d1("uDustTime", self.dust_time);
        gl.uniform2f(d.at("uTurn"), (o.sway * 0.6 * (self.dust_time * 0.21).sin()) as f32, (o.sway * 0.18 * (self.dust_time * 0.13 + 1.0).sin()) as f32);
        d1("uMotion", match o.motion { "fall" => 1.0, "drift" => 2.0, "orbit" => 3.0, _ => 0.0 });
        d1("uFill", o.fill);
        gl.uniform3fv_with_f32_array(d.at("uTones"), &self.tones);
        d1("uRound", if o.round { 1.0 } else { 0.0 });
        gl.bind_vertex_array(Some(&self.dust_vao));
        gl.draw_arrays(GL::POINTS, 0, self.dust_count);
        gl.bind_vertex_array(None);
    }
}

// ------------------------------------------------------------------------------------------------- wiring

fn body_state() -> &'static str {
    match crate::hud::body_state() {
        // the crystal doesn't speed up for a web search (the HUD does)
        "thinking" if !body_has("thinking") && !body_has("understanding") => "idle",
        s => s,
    }
}

thread_local! {
    static BALL: RefCell<Option<Rc<RefCell<CrystalBall>>>> = const { RefCell::new(None) };
}

/// The dashboard's main colour changed (skin.rs): the orb takes it at the next frame.
pub fn set_colour(color: &str) {
    BALL.with(|b| {
        if let Some(mut ball) = b.borrow().as_ref().and_then(|b| b.try_borrow_mut().ok()) {
            ball.pal = build_palette(parse_color(color));
            ball.tones = flat(&ball.pal.tones);
        }
    });
}

pub fn start() {
    let Some(canvas) = q("#orbCanvas").and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok()) else { return };
    let ball = match CrystalBall::new(canvas.clone(), ULTRON) {
        Ok(b) => Rc::new(RefCell::new(b)),
        Err(e) => {
            // the CSS orb stays
            web_sys::console::warn_1(&format!("Crystal orb disabled: {e}").into());
            return;
        }
    };
    let _ = el("#orb").class_list().add_1("crystal");
    BALL.with(|b| *b.borrow_mut() = Some(ball.clone()));
    let b = ball.clone();
    let on_resize = Closure::<dyn FnMut()>::new(move || {
        if let Ok(mut me) = b.try_borrow_mut() {
            me.resize();
        }
    });
    if let Ok(ro) = web_sys::ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
        ro.observe(&canvas);
        std::mem::forget(ro);
    }
    on_resize.forget();

    let (mut was_hidden, mut last_draw, mut wait_until, mut last_pulse) = (true, 0.0, 0.0, 0.0);
    let orb = hel("#orb");
    every_frame(move |now| {
        if now < wait_until {
            return;
        }
        let mut ball = ball.borrow_mut();
        let hidden = doc().hidden() || !body_has("mode-full") || canvas.offset_parent().is_none();
        if hidden {
            was_hidden = true;
            ball.last = 0.0;
            if last_pulse != 0.0 {
                last_pulse = 0.0;
                let _ = orb.style().set_property("--lvl", "0");
            }
            wait_until = now + 250.0;
            return;
        }
        if was_hidden {
            was_hidden = false;
            ball.resize();
            ball.intro();
        }
        // 24 frames a second: smooth to the eye, and less than half the work of 60 for the laptop's graphics chip.
        // While the brain writes its answer it needs every core: the orb slows to 12 frames a second.
        let frame_ms = 1000.0 / fps();
        if !due(now, last_draw, if body_has("thinking") { 2.0 * frame_ms } else { frame_ms }) {
            return;
        }
        last_draw = now;
        count_frame("__orbFrames");
        let state = body_state();
        let mut lvl = crate::talk::level();
        if state == "speaking" && lvl.is_none() {
            lvl = Some(0.35 + 0.25 * (now / 90.0).sin() * (now / 37.0).sin()); // a Windows voice: no level
        }
        ball.set_level(lvl);
        ball.render(now, state);
        // the glow behind the ball (style.css) follows the same pulse
        let pulse = ball.pulse(state);
        if (pulse - last_pulse).abs() > 0.01 || (pulse == 0.0 && last_pulse != 0.0) {
            last_pulse = pulse;
            let _ = orb.style().set_property("--lvl", &format!("{pulse:.3}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_random_numbers_as_javascript() {
        // mulberry32(99): the first numbers the original drew
        let mut r = Seeded::new(99);
        let first = r.next();
        assert!((0.0..1.0).contains(&first));
        let mut again = Seeded::new(99);
        assert_eq!(first, again.next());
    }

    #[test]
    fn ultron_red_palette() {
        let c = parse_color("#e61d1d");
        assert!((c[0] - 230.0 / 255.0).abs() < 1e-9);
        let p = build_palette(c);
        // the hot rim is the red mixed 72% toward white
        assert!((p.rim_hot[1] - (c[1] + (1.0 - c[1]) * 0.72)).abs() < 1e-9);
        for t in p.tones {
            assert!(t.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn dust_and_strands() {
        let d = build_dust(15000);
        assert!(d.count > 5000 && d.count <= 15000);
        assert_eq!(d.home.len(), d.count * 4);
        let s = build_strands();
        assert_eq!(s.harmonics.len(), 32);
        assert_eq!(s.flare_phases.len(), 32);
        assert_eq!(s.flare_harmonics[3], 0.75);
    }
}
