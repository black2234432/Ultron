//! The chat bar, after React Bits' PromptBar: the text grows with what is written, "+" or "@" says where to look, "/" what to
//! do, then the AI that answers, how much effort it puts in, the microphone, and the arrow that turns into a stop square.
use crate::app::{app, call, state, tick};
use crate::phrases::{self, Said, Short};
use crate::render::ai_label;
use crate::talk::{listen, send, toast};
use crate::util::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, HtmlElement, KeyboardEvent, PointerEvent};

const TEXT: &str = "#chatInput";
const ROWS: i32 = 5;
const LINE: i32 = 22;
const EFFORTS: [(&str, &str); 4] = [("Low", "One short sentence, the fastest"), ("Medium", "The usual answer"),
    ("High", "More detail, slower"), ("Max", "As deep as he can, the slowest")];

/// The arrow and the square, with the same number of corners so that one can turn into the other.
const ARROW: [f64; 14] = [12.0, 4.0, 19.0, 11.0, 12.35, 4.35, 12.35, 20.0, 11.65, 20.0, 11.65, 4.35, 5.0, 11.0];
const SQUARE: [f64; 14] = [12.0, 6.0, 18.0, 6.0, 18.0, 12.0, 18.0, 18.0, 6.0, 18.0, 6.0, 12.0, 6.0, 6.0];
const MORPH: f64 = 240.0;
const SQUASH: f64 = 0.12;
const TILT: f64 = 8.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Menu {
    None,
    /// '@' or '/', opened by writing it
    Written(char),
    /// "@" opened by the plus button
    Plus,
    Model,
    Effort,
}

thread_local! {
    static MENU: Cell<Menu> = const { Cell::new(Menu::None) };
    static ACTIVE: Cell<usize> = const { Cell::new(0) };
    /// the menu being written was closed with Escape: it stays closed until the text changes
    static DISMISSED: Cell<bool> = const { Cell::new(false) };
    static AIS: RefCell<Value> = const { RefCell::new(Value::Null) };
    static GLYPH: Cell<(u32, f64)> = const { Cell::new((0, 0.0)) }; // the last change, and where it is between arrow and square
    static EFFORT: Cell<usize> = const { Cell::new(1) };
    static CHOSEN: Cell<f64> = const { Cell::new(0.0) }; // when the effort was last moved here
}

// ------------------------------------------------------------------------------------------------- the send button

fn glyph(t: f64) -> String {
    let mut d: String = ARROW.chunks(2).zip(SQUARE.chunks(2)).enumerate().map(|(i, (a, b))| {
        format!("{}{:.2} {:.2}", if i == 0 { 'M' } else { 'L' }, a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
    }).collect();
    d.push('Z');
    d
}

/// cubic-bezier(.77, 0, .175, 1)
fn ease(x: f64) -> f64 {
    let at = |a: f64, b: f64, s: f64| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(0.77, 0.175, mid) < x { lo = mid } else { hi = mid }
    }
    at(0.0, 1.0, (lo + hi) / 2.0)
}

fn paint_glyph(t: f64, dir: f64) {
    let svg = el("#pbSend svg");
    if let Ok(Some(p)) = svg.query_selector("path") {
        let _ = p.set_attribute("d", &glyph(t));
    }
    let goo = if crate::hud::still() { 0.0 } else { (t * std::f64::consts::PI).sin() };
    let sx = 1.0 - SQUASH * goo;
    let _ = svg.set_attribute("style", &if goo < 0.001 { String::new() } else { format!("transform:rotate({:.2}deg) scale({sx:.3},{:.3})", dir * TILT * goo, 1.0 / sx) });
}

/// Ultron is answering (or not any more): the arrow becomes a square that stops him, and back.
pub fn set_busy(on: bool) {
    let b = el("#pbSend");
    toggle(&b, "busy", on);
    for a in ["title", "aria-label"] {
        let _ = b.set_attribute(a, if on { "Stop · Arrêter" } else { "Send (Enter) · Envoyer" });
    }
    arm();
    let (turn, from) = GLYPH.get();
    let (turn, to) = (turn + 1, if on { 1.0 } else { 0.0 });
    GLYPH.set((turn, from));
    let since = perf_now();
    spawn(async move {
        loop {
            let x = if crate::hud::still() { 1.0 } else { ((perf_now() - since) / MORPH).min(1.0) };
            if GLYPH.get().0 != turn {
                return;
            }
            let t = from + (to - from) * ease(x);
            GLYPH.set((turn, t));
            paint_glyph(if x >= 1.0 { to } else { t }, if on { 1.0 } else { -1.0 });
            if x >= 1.0 {
                return GLYPH.set((turn, to));
            }
            sleep(16).await;
        }
    });
}

fn arm() {
    let ready = app().busy.get() || !area(TEXT).value().trim().is_empty();
    toggle(&el("#pbSend"), "armed", ready);
}

fn press_send() {
    if app().busy.get() {
        crate::app::call_later("stop_answer", vec![]);
        return focus(TEXT); // go on writing at once
    }
    submit();
}

fn submit() {
    if app().busy.get() {
        return; // what is written stays there
    }
    let t = area(TEXT);
    let french = *app().lang.borrow() == "fr";
    match phrases::expand(&t.value(), french) {
        Said::Send(text) => {
            t.set_value("");
            close();
            changed();
            spawn(send(text, "typed"));
        }
        Said::Empty => {
            if !t.value().trim().is_empty() {
                toast("And then, sir? Write it after the shortcut. · Écrivez la suite après le raccourci.");
            }
        }
    }
    focus(TEXT);
}

// ------------------------------------------------------------------------------------------------- the text

fn grow() {
    let t = area(TEXT);
    let e: &HtmlElement = t.unchecked_ref();
    let before = e.offset_height();
    let _ = e.style().set_property("height", "0px");
    let need = t.scroll_height();
    let _ = e.style().set_property("height", &format!("{}px", need.clamp(LINE, LINE * ROWS)));
    let _ = e.style().set_property("overflow-y", if need > LINE * ROWS { "auto" } else { "hidden" });
    if e.offset_height() != before {
        crate::render::scroll_chat(); // the last message stays in view
    }
}

/// The text is another one: its height, the button, and the menu it opens.
fn changed() {
    grow();
    arm();
    let now = MENU.get();
    if DISMISSED.get() || matches!(now, Menu::Model | Menu::Effort) {
        return;
    }
    match phrases::token(&area(TEXT).value()) {
        Some((sign, query, _)) if !phrases::matching(sign, &query).is_empty() => {
            if now != Menu::Written(sign) { ACTIVE.set(0) }
            open(Menu::Written(sign));
        }
        _ => if now != Menu::None { close() },
    }
}

// ------------------------------------------------------------------------------------------------- the menus

enum Row {
    Short(&'static Short),
    /// an AI: its id, its name, what is said of it, and whether it can be chosen
    Ai(String, String, String, bool),
}

fn rows() -> Vec<Row> {
    match MENU.get() {
        Menu::Plus => phrases::PLACES.iter().map(Row::Short).collect(),
        Menu::Written(sign) => {
            let query = phrases::token(&area(TEXT).value()).map(|t| t.1).unwrap_or_default();
            phrases::matching(sign, &query).into_iter().map(Row::Short).collect()
        }
        Menu::Model => AIS.with(|a| models(&a.borrow())),
        _ => vec![],
    }
}

/// The AIs to choose from. One without a key, or while "Local only" is on, is shown but can't be chosen.
fn models(st: &Value) -> Vec<Row> {
    let local = st.on("local_only");
    let mut out = vec![Row::Ai("auto".into(), "Automatic".into(), if local { "Local only is on".into() } else { format!("Now {}", ai_label(&st.str("next"))) }, true)];
    for a in st.list("order") {
        let (id, key) = (a.str("id"), a.on("has_key"));
        let here = id == "local";
        let about = if here { "Nothing leaves this PC".into() } else if local { "Off · Local only is on".into() } else if key { a.str("model") } else { "Add a key".into() };
        out.push(Row::Ai(id.clone(), ai_label(&id), about, here || (key && !local)));
    }
    out
}

fn picked() -> String {
    let s = state();
    Some(s.at("brain").str("pick")).filter(|p| !p.is_empty()).unwrap_or_else(|| "auto".into())
}

fn icon(key: &str) -> &'static str {
    match key {
        "web" => "<circle cx=\"12\" cy=\"12\" r=\"8.5\"/><path d=\"M3.5 12h17M12 3.5c5 5 5 12 0 17M12 3.5c-5 5-5 12 0 17\"/>",
        "youtube" => "<rect x=\"3\" y=\"6\" width=\"18\" height=\"12\" rx=\"3.5\"/><path d=\"M10.5 9.5v5l4-2.5z\"/>",
        "spotify" => "<path d=\"M9 18V6l10-2v12\"/><circle cx=\"6.5\" cy=\"18\" r=\"2.5\"/><circle cx=\"16.5\" cy=\"16\" r=\"2.5\"/>",
        "picture" => "<rect x=\"3.5\" y=\"4.5\" width=\"17\" height=\"15\" rx=\"3\"/><circle cx=\"9\" cy=\"10\" r=\"1.6\"/><path d=\"M4 17l5-4 3 2.5 4-4.5 4 4\"/>",
        "video" => "<rect x=\"3\" y=\"6\" width=\"12\" height=\"12\" rx=\"3\"/><path d=\"M15 11l6-3.5v9L15 13\"/>",
        "3d" => "<path d=\"M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9\"/>",
        "code" => "<path d=\"M8 7l-5 5 5 5M16 7l5 5-5 5\"/>",
        "timer" => "<circle cx=\"12\" cy=\"13\" r=\"7.5\"/><path d=\"M12 9v4l2.5 1.5M9.5 2.5h5\"/>",
        "remind" => "<path d=\"M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15zM10 20.5h4\"/>",
        "pc" => "<rect x=\"3\" y=\"4.5\" width=\"18\" height=\"12\" rx=\"2.5\"/><path d=\"M9 20.5h6M12 16.5v4\"/>",
        "design" => "<path d=\"M12 3.5a8.5 8.5 0 1 0 0 17c2 0 1-2.5 2-3.5s6.500 1 6.500-5-4-8.500-8.500-8.500z\"/><circle cx=\"8\" cy=\"10\" r=\".8\"/><circle cx=\"13\" cy=\"7.500\" r=\".8\"/>",
        "local" => "<rect x=\"3\" y=\"4.5\" width=\"18\" height=\"12\" rx=\"2.5\"/><path d=\"M9 20.5h6M12 16.5v4\"/>",
        _ => "<path d=\"M12 3.5l2.2 6.3 6.3 2.2-6.3 2.2L12 20.500l-2.2-6.300L3.500 12l6.300-2.200z\"/>",
    }
}

fn open(m: Menu) {
    let fresh = MENU.replace(m) != m;
    if m == Menu::Effort {
        set_html("#pbMenu", &effort_html());
        draw_effort(EFFORT.get());
    } else {
        let rows = rows();
        ACTIVE.set(ACTIVE.get().min(rows.len().saturating_sub(1)));
        let now = if AIS.with(|a| a.borrow().on("local_only")) { "local".into() } else { picked() };
        set_html("#pbMenu", &format!("<i class=\"pb-hl\"></i>{}", rows.iter().enumerate().map(|(i, r)| {
            let (key, name, about, on, chosen) = match r {
                Row::Short(s) => (s.key, s.name, s.about, true, false),
                Row::Ai(id, name, about, ok) => (id.as_str(), name.as_str(), about.as_str(), *ok, *id == now),
            };
            format!("<div class=\"pb-item{}\" role=\"option\" id=\"pbItem{i}\" data-i=\"{i}\" aria-disabled=\"{}\" aria-selected=\"{chosen}\"><svg viewBox=\"0 0 24 24\">{}</svg><b>{}</b><span>{}</span>{}</div>",
                if on { "" } else { " no" }, !on, icon(key), esc(name), esc(about), if chosen { "<em>✓</em>" } else { "" })
        }).collect::<String>()));
        highlight(fresh);
    }
    let menu = el("#pbMenu");
    toggle(&menu, "open", true);
    let _ = menu.set_attribute("role", if m == Menu::Effort { "group" } else { "listbox" });
    toggle(&menu, "right", matches!(m, Menu::Model | Menu::Effort));
    if m == Menu::Effort {
        focus("#pbSlide"); // only now: what is hidden can't take the keyboard
    }
    mark_buttons();
}

fn mark_buttons() {
    let m = MENU.get();
    for (sel, on) in [("#pbPlus", m == Menu::Plus), ("#pbModel", m == Menu::Model), ("#pbEffort", m == Menu::Effort)] {
        let _ = el(sel).set_attribute("aria-expanded", if on { "true" } else { "false" });
    }
    let _ = el(TEXT).set_attribute("aria-expanded", if matches!(m, Menu::Written(_) | Menu::Plus | Menu::Model) { "true" } else { "false" });
}

/// The light behind the active row slides to it (or is there at once when the menu opens).
fn highlight(fresh: bool) {
    let menu = el("#pbMenu");
    let (Ok(Some(hl)), Some(row)) = (menu.query_selector(".pb-hl"), q(&format!("#pbItem{}", ACTIVE.get()))) else { return };
    let row: HtmlElement = row.unchecked_into();
    let (top, tall) = (row.offset_top(), row.offset_height());
    if top < menu.scroll_top() { menu.set_scroll_top(top) }
    if top + tall > menu.scroll_top() + menu.client_height() { menu.set_scroll_top(top + tall - menu.client_height()) }
    if fresh { style(&hl, "transition", "none") }
    style(&hl, "transform", &format!("translateY({top}px)"));
    style(&hl, "height", &format!("{tall}px"));
    if fresh {
        let _ = hl.unchecked_ref::<HtmlElement>().offset_width();
        style(&hl, "transition", "");
    }
    let _ = el(TEXT).set_attribute("aria-activedescendant", &format!("pbItem{}", ACTIVE.get()));
}

fn close() {
    MENU.set(Menu::None);
    ACTIVE.set(0);
    toggle(&el("#pbMenu"), "open", false);
    let _ = el(TEXT).remove_attribute("aria-activedescendant");
    mark_buttons();
}

fn move_to(i: usize) {
    if ACTIVE.replace(i) != i { highlight(false) }
}

/// The next row, round and round.
fn step(active: usize, count: usize, down: bool) -> usize {
    if count == 0 { 0 } else if down { (active + 1) % count } else { (active + count - 1) % count }
}

fn pick(i: usize) {
    let Some(row) = rows().into_iter().nth(i) else { return };
    match row {
        Row::Short(s) => {
            let t = area(TEXT);
            let draft = t.value();
            let sign = if phrases::PLACES.iter().any(|p| p.key == s.key) { '@' } else { '/' };
            let head = match (MENU.get(), phrases::token(&draft)) {
                (Menu::Written(_), Some((_, _, start))) => draft[..start].to_string(),
                _ => draft.clone(),
            };
            let space = if head.is_empty() || head.ends_with(char::is_whitespace) { "" } else { " " };
            t.set_value(&format!("{head}{space}{sign}{} ", s.key));
            close();
            changed();
        }
        Row::Ai(id, _, _, true) => {
            close();
            set_text("#pbModel b", &label(&id));
            spawn(async move {
                call("settings_set", vec![json!("chat_ai"), json!(id)]).await;
                tick().await;
            });
        }
        Row::Ai(_, name, ..) => {
            close();
            if AIS.with(|a| a.borrow().on("local_only")) {
                return toast(&format!("\"Local only\" is on, sir: nothing leaves this PC. Turn it off in the settings to ask {name}."));
            }
            return crate::bind::open_ai();
        }
    }
    focus(TEXT);
}

fn label(id: &str) -> String {
    if id == "auto" { "Automatic".into() } else { ai_label(id) }
}

fn toggle_menu(m: Menu) {
    if MENU.get() == m {
        close();
        return focus(TEXT);
    }
    DISMISSED.set(false);
    ACTIVE.set(0);
    if m == Menu::Model {
        return spawn(async {
            let st = call("ai_status", vec![]).await;
            AIS.with(|a| *a.borrow_mut() = st);
            let now = if AIS.with(|a| a.borrow().on("local_only")) { "local".into() } else { picked() };
            ACTIVE.set(AIS.with(|a| models(&a.borrow())).iter().position(|r| matches!(r, Row::Ai(id, ..) if *id == now)).unwrap_or(0));
            open(Menu::Model);
            focus(TEXT);
        });
    }
    open(m);
    if m != Menu::Effort { focus(TEXT) }
}

// ------------------------------------------------------------------------------------------------- the effort

fn effort_html() -> String {
    let last = EFFORTS.len() - 1;
    format!("<div class=\"pb-eff\"><p><b id=\"pbEffName\"></b><span id=\"pbEffAbout\"></span></p><div id=\"pbSlide\" class=\"pb-slide\" role=\"slider\" tabindex=\"0\" aria-label=\"Effort\" aria-valuemin=\"0\" aria-valuemax=\"{last}\">\
             {}<i class=\"pb-fill\"></i><i class=\"pb-thumb\"></i></div><small><span>Faster</span><span>Deeper</span></small></div>",
        (0..=last).map(|i| format!("<u style=\"--k:{}\"></u>", i as f64 / last as f64)).collect::<String>())
}

fn draw_effort(n: usize) {
    let (name, about) = EFFORTS[n.min(3)];
    set_text("#pbEffort b", name);
    toggle(&el("#chatForm"), "max", n == EFFORTS.len() - 1);
    if let Some(s) = q("#pbSlide") {
        style(&s, "--v", &(n as f64 / (EFFORTS.len() - 1) as f64).to_string());
        let _ = s.set_attribute("aria-valuenow", &n.to_string());
        let _ = s.set_attribute("aria-valuetext", name);
        set_text("#pbEffName", name);
        set_text("#pbEffAbout", about);
    }
}

fn set_effort(n: usize) {
    if EFFORT.replace(n) == n {
        return;
    }
    CHOSEN.set(perf_now());
    draw_effort(n);
    spawn(async move {
        sleep(250).await; // only where the thumb stays
        if EFFORT.get() == n {
            call("settings_set", vec![json!("effort"), json!(n)]).await;
        }
    });
}

/// The effort under the pointer, `x` px from the left of a slider `width` px wide (14 px are kept free at each end).
fn effort_at(x: f64, width: f64) -> usize {
    (((x - 14.0) / (width - 28.0).max(1.0)).clamp(0.0, 1.0) * (EFFORTS.len() - 1) as f64).round() as usize
}

fn effort_key(key: &str, n: usize) -> Option<usize> {
    Some(match key {
        "ArrowRight" | "ArrowUp" => (n + 1).min(EFFORTS.len() - 1),
        "ArrowLeft" | "ArrowDown" => n.saturating_sub(1),
        "Home" => 0,
        "End" => EFFORTS.len() - 1,
        _ => return None,
    })
}

fn slide(e: &Event, held: bool) {
    let (Some(s), Some(p)) = (closest(e, "#pbSlide"), e.dyn_ref::<PointerEvent>()) else { return };
    if held || p.buttons() & 1 == 1 {
        let r = s.get_bounding_client_rect();
        set_effort(effort_at(p.client_x() as f64 - r.left(), r.width()));
    }
}

// ------------------------------------------------------------------------------------------------- keys, state

fn on_key(e: &Event) {
    let Some(k) = e.dyn_ref::<KeyboardEvent>() else { return };
    if k.is_composing() {
        return;
    }
    let key = k.key();
    let count = rows().len();
    match key.as_str() {
        "ArrowDown" | "ArrowUp" if count > 0 => move_to(step(ACTIVE.get(), count, key == "ArrowDown")),
        "Enter" | "Tab" if count > 0 && !k.shift_key() => pick(ACTIVE.get()),
        "Escape" if MENU.get() != Menu::None => {
            DISMISSED.set(true);
            close();
        }
        "Enter" if !k.shift_key() => submit(),
        _ => return,
    }
    e.prevent_default();
    e.stop_propagation(); // Escape would close the dashboard too
}

/// The choices as Ultron has them (they can be changed from another window, or a file).
pub fn render(s: &Value) {
    let b = s.at("brain");
    let id = if b.on("local_only") { "local".into() } else { Some(b.str("pick")).filter(|p| !p.is_empty()).unwrap_or_else(|| "auto".into()) };
    let name = label(&id);
    if text("#pbModel b") != name {
        set_text("#pbModel b", &name);
    }
    let n = b.opt_num("effort").map_or(1, |n| n as usize).min(EFFORTS.len() - 1);
    if perf_now() - CHOSEN.get() > 2500.0 && (EFFORT.replace(n) != n || text("#pbEffort b").is_empty()) {
        draw_effort(n);
    }
}

pub fn init() {
    on("#chatForm", "submit", |e| {
        e.prevent_default();
        submit();
    });
    on("#pbSend", "click", |_| press_send());
    on(TEXT, "input", |_| {
        DISMISSED.set(false);
        if matches!(MENU.get(), Menu::Plus | Menu::Model | Menu::Effort) { close() }
        changed();
        if EFFORT.get() == EFFORTS.len() - 1 { replay(&el("#pbGlow"), "hit") }
    });
    on(TEXT, "keydown", |e| on_key(&e));
    on("#pbPlus", "click", |_| toggle_menu(Menu::Plus));
    on("#pbModel", "click", |_| toggle_menu(Menu::Model));
    on("#pbEffort", "click", |_| toggle_menu(Menu::Effort));
    on("#btnMic", "click", |_| {
        close();
        spawn(listen(false));
    });
    let row_of = |e: &Event| closest(e, ".pb-item").and_then(|r: Element| data(&r, "i")).and_then(|i| i.parse::<usize>().ok());
    on("#pbMenu", "pointermove", move |e| {
        if let Some(i) = row_of(&e) { move_to(i) }
        slide(&e, false);
    });
    on("#pbMenu", "pointerdown", |e| {
        if closest(&e, "#pbSlide").is_none() {
            return e.prevent_default(); // the text keeps the keyboard
        }
        if let (Some(s), Some(p)) = (q("#pbSlide"), e.dyn_ref::<PointerEvent>()) {
            let _ = s.set_pointer_capture(p.pointer_id());
        }
        slide(&e, true);
    });
    on("#pbMenu", "click", move |e| if let Some(i) = row_of(&e) { pick(i) });
    on("#pbMenu", "keydown", |e| {
        let Some(k) = e.dyn_ref::<KeyboardEvent>() else { return };
        if let Some(n) = effort_key(&k.key(), EFFORT.get()) {
            set_effort(n);
        } else if ["Escape", "Enter", " "].contains(&k.key().as_str()) {
            close();
            focus(TEXT);
        } else {
            return;
        }
        e.prevent_default();
        e.stop_propagation();
    });
    listen_on(&doc(), "pointerdown", |e| {
        if MENU.get() != Menu::None && closest(&e, "#chatForm").is_none() {
            DISMISSED.set(true);
            close();
        }
    });
    paint_glyph(0.0, 1.0);
    draw_effort(EFFORT.get());
    arm();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_turns_into_a_square() {
        assert!(glyph(0.0).starts_with("M12.00 4.00L19.00 11.00") && glyph(0.0).ends_with('Z'));
        assert!(glyph(1.0).starts_with("M12.00 6.00L18.00 6.00"));
        assert!(ease(0.0) < 0.001 && (ease(0.5) - 0.5).abs() < 0.1 && ease(1.0) > 0.999 && ease(0.2) < 0.2 && ease(0.8) > 0.8);
    }

    #[test]
    fn shortcuts() {
        assert_eq!(phrases::token("hello /pic"), Some(('/', "pic".into(), 6)));
        assert_eq!(phrases::token("@"), Some(('@', "".into(), 0)));
        assert!(["me@mail.com", "https://a.b/c", "/home/me", "/picture a", "1/2", ""].iter().all(|t| phrases::token(t).is_none()));
        assert_eq!(phrases::token("é\u{a0}@we"), Some(('@', "we".into(), 4)));
        assert_eq!(phrases::matching('/', "").len(), 9);
        assert_eq!(phrases::matching('@', "sea")[0].key, "web");
        let said = |t: &str, fr| match phrases::expand(t, fr) { Said::Send(s) => s, Said::Empty => "-".into() };
        assert_eq!(said("/picture a red car", false), "make a picture of a red car");
        assert_eq!(said("/picture un chat rouge", false), "fais une image d'un chat rouge");
        assert_eq!(said("/timer 10 minutes", true), "mets un minuteur de 10 minutes");
        assert_eq!(said("who won the match @web", false), "search who won the match");
        assert_eq!((said("/picture ", false).as_str(), said("  ", false).as_str()), ("-", "-"));
        // everything else is sent as it is written
        for t in ["what is /etc on Linux?", "mail me@web", "/unknown thing", "a line\nand another"] {
            assert_eq!(said(t, false), t);
        }
    }

    #[test]
    fn rows_go_round_and_the_effort_follows_the_pointer() {
        assert_eq!((step(0, 3, false), step(2, 3, true), step(1, 3, true), step(0, 0, true)), (2, 0, 2, 0));
        assert_eq!([0.0, 14.0, 80.0, 150.0, 500.0].map(|x| effort_at(x, 228.0)), [0, 0, 1, 2, 3]);
        assert_eq!((effort_key("End", 0), effort_key("ArrowRight", 3), effort_key("ArrowLeft", 0), effort_key("x", 1)), (Some(3), Some(3), Some(0), None));
    }

    #[test]
    fn no_internet_ai_while_local_only_is_on() {
        let st = |local: bool| json!({"local_only": local, "next": "claude", "order": [{"id": "claude", "has_key": true, "model": "m"}, {"id": "grok", "has_key": false}, {"id": "local"}]});
        let can = |local| models(&st(local)).into_iter().map(|r| match r { Row::Ai(_, _, _, ok) => ok, _ => false }).collect::<Vec<_>>();
        assert_eq!(can(false), [true, true, false, true]);
        assert_eq!(can(true), [true, false, false, true]);
    }
}
