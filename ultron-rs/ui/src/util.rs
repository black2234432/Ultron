//! Small helpers: the page (find, change, listen), JSON values read the way JavaScript reads them, timers,
//! and the text formats the dashboard shows (times, durations, token counts).
use serde_json::Value;
use std::future::Future;
use wasm_bindgen::{prelude::*, JsCast};
use web_sys::{Document, Element, Event, EventTarget, HtmlElement, HtmlInputElement, Window};

// ------------------------------------------------------------------------------------------------- the page

pub fn win() -> Window {
    web_sys::window().expect("no window")
}

/// The system this dashboard runs on.
#[derive(Clone, Copy, PartialEq)]
pub enum Os { Windows, Mac, Linux }

pub fn os() -> Os {
    thread_local!(static OS: Os = {
        let agent = win().navigator().user_agent().unwrap_or_default();
        if agent.contains("Mac") { Os::Mac } else if agent.contains("Linux") || agent.contains("X11") { Os::Linux } else { Os::Windows }
    });
    OS.with(|o| *o)
}
/// What to type to download everything by hand.
pub fn setup_command() -> &'static str {
    match os() { Os::Windows => "ultron.exe --setup", Os::Mac => "/Applications/Ultron.app/Contents/MacOS/ultron --setup", Os::Linux => "ultron --setup" }
}
/// The page is written for Windows: its few words that are different elsewhere.
pub fn name_the_system() {
    if os() == Os::Windows { return }
    let title = |sel: &str, t: &str| { if let Some(e) = q(sel) { let _ = e.set_attribute("title", t); } };
    set_text(".set-row[data-key=autostart] b", &format!("Start with {}", if os() == Os::Mac { "the Mac" } else { "the PC" }));
    for a in ["title", "aria-label"] { if let Some(e) = q("#npVol") { let _ = e.set_attribute(a, "Volume"); } }
    if os() == Os::Mac {
        set_text("#kbdHint", "⌥ Space · talk: ⌥ ⇧ Space");
        title("#bar", "Click to open Ultron (⌥ Space)");
        title("#btnMic", "Talk to Ultron (⌥ ⇧ Space)");
    }
}

pub fn doc() -> Document {
    win().document().expect("no document")
}

pub fn body() -> HtmlElement {
    doc().body().expect("no body")
}

pub fn q(sel: &str) -> Option<Element> {
    doc().query_selector(sel).ok().flatten()
}

/// An element that is always in index.html.
pub fn el(sel: &str) -> Element {
    q(sel).unwrap_or_else(|| panic!("{sel} is missing from index.html"))
}

pub fn hel(sel: &str) -> HtmlElement {
    el(sel).unchecked_into()
}

pub fn input(sel: &str) -> HtmlInputElement {
    el(sel).unchecked_into()
}

pub fn area(sel: &str) -> web_sys::HtmlTextAreaElement {
    el(sel).unchecked_into()
}

pub fn all(sel: &str) -> Vec<Element> {
    let Ok(list) = doc().query_selector_all(sel) else { return vec![] };
    (0..list.length()).filter_map(|i| list.item(i)).filter_map(|n| n.dyn_into::<Element>().ok()).collect()
}

pub fn all_in(root: &Element, sel: &str) -> Vec<Element> {
    let Ok(list) = root.query_selector_all(sel) else { return vec![] };
    (0..list.length()).filter_map(|i| list.item(i)).filter_map(|n| n.dyn_into::<Element>().ok()).collect()
}

pub fn set_text(sel: &str, text: &str) {
    let e = el(sel);
    if e.text_content().as_deref() != Some(text) { e.set_text_content(Some(text)) }
}

pub fn text(sel: &str) -> String {
    el(sel).text_content().unwrap_or_default()
}

pub fn set_html(sel: &str, html: &str) {
    el(sel).set_inner_html(html);
}

pub fn style(e: &Element, prop: &str, value: &str) {
    let _ = e.unchecked_ref::<HtmlElement>().style().set_property(prop, value);
}

pub fn set_style(sel: &str, prop: &str, value: &str) {
    style(&el(sel), prop, value);
}

pub fn toggle(e: &Element, class: &str, on: bool) {
    let _ = e.class_list().toggle_with_force(class, on);
}

pub fn has(e: &Element, class: &str) -> bool {
    e.class_list().contains(class)
}

pub fn body_has(class: &str) -> bool {
    body().class_list().contains(class)
}

pub fn body_toggle(class: &str, on: bool) {
    let _ = body().class_list().toggle_with_force(class, on);
}

pub fn body_add(classes: &[&str]) {
    for c in classes {
        let _ = body().class_list().add_1(c);
    }
}

pub fn body_remove(classes: &[&str]) {
    for c in classes {
        let _ = body().class_list().remove_1(c);
    }
}

pub fn data(e: &Element, name: &str) -> Option<String> {
    e.get_attribute(&format!("data-{name}"))
}

pub fn dataset_set(e: &Element, name: &str, value: &str) {
    let _ = e.set_attribute(&format!("data-{name}"), value);
}

/// Restart a CSS animation (as `void el.offsetWidth` in JavaScript).
pub fn replay(e: &Element, class: &str) {
    let _ = e.class_list().remove_1(class);
    let _ = e.unchecked_ref::<HtmlElement>().offset_width();
    let _ = e.class_list().add_1(class);
}

pub fn focus(sel: &str) {
    let _ = hel(sel).focus();
}

pub fn is_focused(sel: &str) -> bool {
    match (doc().active_element(), q(sel)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The element an event happened on, or its closest parent matching `sel`.
pub fn closest(ev: &Event, sel: &str) -> Option<Element> {
    ev.target()?.dyn_into::<Element>().ok()?.closest(sel).ok().flatten()
}

pub fn target(ev: &Event) -> Option<Element> {
    ev.target()?.dyn_into::<Element>().ok()
}

// ------------------------------------------------------------------------------------------------- events, timers

pub fn listen_on(t: &EventTarget, kind: &str, f: impl FnMut(Event) + 'static) {
    let cb = Closure::<dyn FnMut(Event)>::new(f);
    let _ = t.add_event_listener_with_callback(kind, cb.as_ref().unchecked_ref());
    cb.forget(); // the dashboard's listeners live as long as the page
}

pub fn on(sel: &str, kind: &str, f: impl FnMut(Event) + 'static) {
    listen_on(&el(sel), kind, f);
}

/// The same handler on every element matching `sel` (it gets the element too).
pub fn on_each(sel: &str, kind: &str, f: impl Fn(Element, Event) + Clone + 'static) {
    for e in all(sel) {
        let (f, me) = (f.clone(), e.clone());
        listen_on(&e, kind, move |ev| f(me.clone(), ev));
    }
}

pub fn timeout(ms: i32, f: impl FnOnce() + 'static) -> i32 {
    let cb = Closure::once_into_js(f);
    win().set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), ms).unwrap_or(0)
}

pub fn clear_timeout(id: i32) {
    if id != 0 {
        win().clear_timeout_with_handle(id);
    }
}

pub fn interval(ms: i32, f: impl FnMut() + 'static) {
    let cb = Closure::<dyn FnMut()>::new(f);
    let _ = win().set_interval_with_callback_and_timeout_and_arguments_0(cb.as_ref().unchecked_ref(), ms);
    cb.forget();
}

pub async fn sleep(ms: u32) {
    gloo_timers::future::TimeoutFuture::new(ms).await;
}

pub fn spawn(f: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(f);
}

/// Milliseconds since 1970 (JavaScript's Date.now()).
pub fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// The page's clock in milliseconds (performance.now()).
pub fn perf_now() -> f64 {
    win().performance().map(|p| p.now()).unwrap_or_else(now_ms)
}

pub fn random() -> f64 {
    js_sys::Math::random()
}

pub fn log_error(what: &str) {
    web_sys::console::error_1(&JsValue::from_str(what));
}

/// A value on `window` (set so tests and the Rust app can read it).
pub fn set_global(name: &str, v: &JsValue) {
    let _ = js_sys::Reflect::set(&win(), &JsValue::from_str(name), v);
}

pub fn get_global(name: &str) -> JsValue {
    js_sys::Reflect::get(&win(), &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// A query parameter of the page's address (demo mode: ?mode=lock, ?spotify=0…).
pub fn param(name: &str) -> Option<String> {
    let search = win().location().search().ok()?;
    web_sys::UrlSearchParams::new_with_str(&search).ok()?.get(name)
}

// ------------------------------------------------------------------------------------------------- JSON, read like JavaScript

/// Reading a JSON object the way the dashboard's JavaScript did: a missing key is just empty.
pub trait Js {
    fn at(&self, key: &str) -> &Value;
    /// truthy, as in JavaScript (false, null, 0, "" are not)
    fn on(&self, key: &str) -> bool;
    fn num(&self, key: &str) -> f64;
    fn opt_num(&self, key: &str) -> Option<f64>;
    /// a string, or a number written as JavaScript writes it; "" when missing
    fn str(&self, key: &str) -> String;
    fn list(&self, key: &str) -> &[Value];
}

static NULL: Value = Value::Null;

impl Js for Value {
    fn at(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&NULL)
    }
    fn on(&self, key: &str) -> bool {
        truthy(self.at(key))
    }
    fn num(&self, key: &str) -> f64 {
        self.opt_num(key).unwrap_or(0.0)
    }
    fn opt_num(&self, key: &str) -> Option<f64> {
        match self.at(key) {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }
    fn str(&self, key: &str) -> String {
        js_string(self.at(key))
    }
    fn list(&self, key: &str) -> &[Value] {
        self.at(key).as_array().map(Vec::as_slice).unwrap_or(&[])
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// `String(v)` for what the dashboard shows: missing -> "", numbers as JavaScript writes them.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(js_num).unwrap_or_default(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// A number as JavaScript prints it: 17, 5.6, 0.25 (no "17.0").
pub fn js_num(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e21 {
        format!("{}", f as i64)
    } else {
        format!("{f}")
    }
}

// ------------------------------------------------------------------------------------------------- formats

/// Safe inside HTML text and attributes.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn pad(n: i64) -> String {
    format!("{n:02}")
}

/// A countdown: 4:05:09 with hours, 25:00 without.
pub fn mmss(s: f64) -> String {
    let s = s.ceil().max(0.0) as i64;
    let (h, m, x) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{}:{}", pad(m), pad(x)) } else { format!("{}:{}", pad(m), pad(x)) }
}

/// 48200 -> "48k", 1500000 -> "1.5M".
pub fn tokens(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n >= 1e3 {
        format!("{}k", (n / 1e3).round() as i64)
    } else {
        js_num(n)
    }
}

/// How long until a retry: "45 s", "12 min", "2 h", "3 d".
pub fn wait(s: f64) -> String {
    if s >= 86400.0 {
        format!("{} d", (s / 86400.0).round() as i64)
    } else if s >= 3600.0 {
        format!("{} h", (s / 3600.0).round() as i64)
    } else if s >= 60.0 {
        format!("{} min", (s / 60.0).round() as i64)
    } else {
        format!("{} s", s.round() as i64)
    }
}

pub const DAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A local date from epoch seconds.
pub fn date(ts: f64) -> js_sys::Date {
    js_sys::Date::new(&JsValue::from_f64(ts * 1000.0))
}

/// "18:30", local time.
pub fn hhmm(ts: f64) -> String {
    let d = date(ts);
    format!("{}:{}", pad(d.get_hours() as i64), pad(d.get_minutes() as i64))
}

/// Midnight (local) of a date, in milliseconds.
pub fn day_start(d: &js_sys::Date) -> f64 {
    js_sys::Date::new_with_year_month_day(d.get_full_year(), d.get_month() as i32, d.get_date() as i32).get_time()
}

/// "Today 18:30", "Tomorrow 09:00", "Fri 14:00", or "3 Jan" further away.
pub fn day_label(ts: f64, now: f64) -> String {
    let d = date(ts);
    let diff = ((day_start(&d) - day_start(&date(now))) / 864e5).round() as i64;
    match diff {
        0 => format!("Today {}", hhmm(ts)),
        1 => format!("Tomorrow {}", hhmm(ts)),
        2..=6 => format!("{} {}", DAYS_EN[d.get_day() as usize], hhmm(ts)),
        _ if diff < 0 => format!("{} {}", DAYS_EN[d.get_day() as usize], hhmm(ts)),
        _ => format!("{} {}", d.get_date(), MONTHS[d.get_month() as usize]),
    }
}

/// The same day (local)?
pub fn date_key(d: &js_sys::Date) -> String {
    format!("{}-{}-{}", d.get_full_year(), d.get_month(), d.get_date())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn countdowns() {
        assert_eq!(mmss(1500.0), "25:00");
        assert_eq!(mmss(59.2), "01:00");
        assert_eq!(mmss(3600.0 * 4.0 + 309.0), "4:05:09");
        assert_eq!(mmss(-3.0), "00:00");
    }

    #[test]
    fn numbers_like_javascript() {
        assert_eq!(js_num(17.0), "17");
        assert_eq!(js_num(5.6), "5.6");
        assert_eq!(tokens(48200.0), "48k");
        assert_eq!(tokens(1_540_000.0), "1.5M");
        assert_eq!(tokens(0.0), "0");
        assert_eq!(wait(45.0), "45 s");
        assert_eq!(wait(720.0), "12 min");
        assert_eq!(wait(3600.0 * 2.0), "2 h");
        assert_eq!(wait(86400.0 * 3.0), "3 d");
    }

    #[test]
    fn escapes_html() {
        assert_eq!(esc("<b>\"Tom & Jerry\"</b>"), "&lt;b&gt;&quot;Tom &amp; Jerry&quot;&lt;/b&gt;");
    }

    #[test]
    fn reads_json_like_javascript() {
        let v = json!({"a": 0, "b": "x", "c": 2.5, "d": null, "e": [1, 2], "f": true});
        assert!(!v.on("a") && v.on("b") && !v.on("d") && !v.on("missing") && v.on("f"));
        assert_eq!(v.str("c"), "2.5");
        assert_eq!(v.str("missing"), "");
        assert_eq!(v.num("c"), 2.5);
        assert_eq!(v.list("e").len(), 2);
        assert!(v.list("b").is_empty());
        assert_eq!(v.at("x").at("y"), &Value::Null);
    }
}
