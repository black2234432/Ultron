//! The dashboard's own look, kept in data\skin.json and changed by asking (core/src/skin.rs): another main colour,
//! hidden cards, extra CSS and small widgets.
//!
//! A design can't run code: a widget's HTML is parsed without being shown, then rebuilt here from the few tags and
//! attributes below. The CSS only applies inside #dash (`@scope`), so never to the lock or the settings. If a new design
//! hides or covers the chat or the buttons at the top, the previous one comes back by itself.
use crate::app::{app, call, mode, state, tick};
use crate::talk::{send, toast};
use crate::util::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use web_sys::Element;

const STYLE: &str = include_str!("../../../app/ui/style.css");
/// The reds the orb and the HUD are drawn with.
const ORB: [u8; 3] = [0xe6, 0x1d, 0x1d];
const HUD: [u8; 3] = [255, 40, 40];
const CHECKED: [&str; 4] = ["#chatInput", "#btnSettings", "#btnLock", "#btnMin"];

thread_local! {
    static REV: Cell<f64> = const { Cell::new(0.0) };
    static LOADING: Cell<bool> = const { Cell::new(false) };
    static ACCENT: RefCell<String> = const { RefCell::new(String::new()) };
    /// when a new design was put on, until it was checked (0: nothing to check)
    static CHECK_AT: Cell<f64> = const { Cell::new(0.0) };
}

/// Every second, with the new state.
pub fn update(s: &Value) {
    let locked = s.on("locked");
    if let Some(css) = q("#skinCss") {
        let _ = css.set_attribute("media", if locked { "not all" } else { "all" });
    }
    if locked {
        return;
    }
    if s.num("skin") != REV.get() && !LOADING.replace(true) {
        spawn(load());
    }
    fill(s);
    let at = CHECK_AT.get();
    if at > 0.0 && now_ms() - at > 1500.0 && mode() == "full" && !busy_screen() {
        CHECK_AT.set(0.0);
        if !usable() {
            spawn(async {
                call("skin_undo", vec![]).await;
                show_bar(false);
                toast("That design hid the chat or the buttons, sir, so I put the previous one back.");
                tick().await;
            });
        }
    }
}

/// A window is open over the dashboard: not the moment to look what is visible.
fn busy_screen() -> bool {
    ["locked", "lrn-open", "cch-open", "hom-open", "shw-open", "tls-open", "setm-open", "aim-open", "spm-open", "tgm-open", "gcm-open", "vid-open"].iter().any(|c| body_has(c))
}

async fn load() {
    let s = call("skin_get", vec![]).await;
    LOADING.set(false);
    if !s.on("rev") {
        return;
    }
    let first = REV.replace(s.num("rev")) == 0.0;
    apply(&s);
    if !first {
        if let Some(w) = all("#dash .wdg").last() {
            w.scroll_into_view_with_bool(false); // a full column scrolls: show the new widget
        }
        CHECK_AT.set(now_ms());
        show_bar(s.on("can_undo"));
    }
}

fn show_bar(on: bool) {
    toggle(&el("#skinBar"), "show", on);
}

pub fn bind() {
    on("#skinKeep", "click", |_| show_bar(false));
    on("#skinUndo", "click", |_| spawn(async {
        call("skin_undo", vec![]).await;
        tick().await;
        timeout(300, || show_bar(false));
    }));
    on("#setmSkin", "click", |_| spawn(async {
        let r = call("skin_reset", vec![]).await;
        set_text("#setmErr", if r.on("ok") { "THE ORIGINAL DASHBOARD IS BACK" } else { "THE DASHBOARD IS ALREADY THE ORIGINAL ONE" });
        tick().await;
    }));
    // a widget's button: the sentence it shows when the mouse is on it
    on("#dash", "click", |e| {
        if let Some(b) = closest(&e, "[data-say]") {
            spawn(send(data(&b, "say").unwrap_or_default(), "typed"));
        }
    });
}

fn style_tag(id: &str) -> Element {
    q(&format!("#{id}")).unwrap_or_else(|| {
        let e = doc().create_element("style").expect("a style");
        e.set_id(id);
        let _ = doc().head().expect("a head").append_child(&e);
        e
    })
}

fn apply(s: &Value) {
    let accent = s.str("accent");
    if ACCENT.with(|a| *a.borrow() != accent) {
        let to = rgb_of(&accent).map(hsl);
        style_tag("skinColour").set_text_content(Some(&to.map(|t| recolour(STYLE, t)).unwrap_or_default()));
        let of = |c: [u8; 3]| to.map(|t| tint(c, t)).unwrap_or(c);
        crate::hud::set_colour(of(HUD));
        crate::crystal::set_colour(&hex(of(ORB)));
        ACCENT.with(|a| *a.borrow_mut() = accent);
    }
    let css = s.str("css");
    let mut sheet = String::new();
    if !css.is_empty() {
        // the last lines keep the chat and the buttons visible, and the lock above everything
        sheet = format!("@scope (#dash) {{\n{css}\n}}\n#dash#dash#dash {{ isolation: isolate !important; }}\n#dash#dash#dash :is(header.top, .win-btns, .win-btns button, .center, .chat, #chatForm, #chatInput, .pb-row, #pbSend) \
                         {{ opacity: 1 !important; visibility: visible !important; pointer-events: auto !important; }}\n");
    }
    for id in s.list("hide").iter().filter_map(Value::as_str).filter(|x| x.chars().all(|c| c.is_ascii_alphanumeric())) {
        sheet += &format!("#dash#dash #{id} {{ display: none !important; }}\n");
    }
    style_tag("skinCss").set_text_content(Some(&sheet));
    for old in all("#dash .wdg") {
        old.remove();
    }
    for w in s.list("widgets") {
        let place = match w.str("place").as_str() { "left" => "left", "center" => "center", _ => "right" };
        let Ok(card) = doc().create_element("article") else { continue };
        card.set_class_name("glass card wdg");
        dataset_set(&card, "wid", &w.str("id"));
        if w.on("title") {
            if let Ok(h) = doc().create_element("h3") {
                h.set_text_content(Some(&w.str("title")));
                let _ = card.append_child(&h);
            }
        }
        rebuild(&w.str("html"), &card);
        let _ = el(&format!("#dash .col.{place}")).append_child(&card);
    }
    fill(&state());
}

/// Can the owner still type, minimise, lock and open the settings?
fn usable() -> bool {
    let (w, h) = (num_js(win().inner_width()), num_js(win().inner_height()));
    CHECKED.iter().all(|sel| {
        let e = el(sel);
        let r = e.get_bounding_client_rect();
        let (x, y) = (r.left() + r.width() / 2.0, r.top() + r.height() / 2.0);
        if r.width() < 14.0 || r.height() < 10.0 || x < 0.0 || y < 0.0 || x > w || y > h {
            return false;
        }
        // what is really there, Ultron's own messages left out
        let top = doc().elements_from_point(x as f32, y as f32).iter().filter_map(|v| v.dyn_into::<Element>().ok())
            .find(|t| t.closest("#toast, #skinBar").ok().flatten().is_none());
        top.is_some_and(|t| e.contains(Some(&t)))
    })
}

fn num_js(v: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>) -> f64 {
    v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0)
}

// ------------------------------------------------------------------------------------------------- widgets

const TAGS: &[&str] = &["div", "span", "p", "b", "i", "em", "strong", "small", "ul", "ol", "li", "br", "hr", "h4", "table", "tbody", "thead", "tr", "td", "th",
                        "button", "progress", "meter"];
const SVG_TAGS: &[&str] = &["svg", "g", "path", "circle", "ellipse", "line", "polyline", "polygon", "rect", "text", "tspan"];
const ATTRS: &[&str] = &["class", "style", "title", "data-live", "data-meter", "data-say", "value", "min", "max", "colspan", "rowspan", "aria-hidden", "aria-label"];
const SVG_ATTRS: &[&str] = &["viewBox", "d", "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "dx", "dy", "width", "height", "points", "fill", "stroke",
                             "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-dasharray", "stroke-dashoffset", "transform", "opacity", "pathLength",
                             "text-anchor", "font-size", "font-weight", "dominant-baseline", "preserveAspectRatio", "fill-opacity", "stroke-opacity"];
const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// A value that can't load anything.
fn harmless(v: &str) -> bool {
    let low = v.to_lowercase();
    v.len() < 4000 && !low.contains('\\') && !low.contains("/*") && !["url(", "image-set(", "src(", "image(", "javascript:", "expression("].iter().any(|b| low.contains(b))
}

/// A button may not say "yes" for you, or start using the PC.
fn sayable(v: &str) -> bool {
    let low = v.trim().to_lowercase();
    let first = low.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_string();
    v.len() <= 200 && !first.is_empty() && !["yes", "yeah", "yep", "ok", "okay", "sure", "go", "do", "oui", "ouais", "vas", "fais", "allow", "confirm", "autorise", "confirme",
        "use", "control", "take", "utilise", "contrôle", "controle", "prends", "on", "sur"].contains(&first.as_str())
}

/// The harmless parts of `html`, made again inside `into`.
fn rebuild(html: &str, into: &Element) {
    // parsed in a page of its own: nothing in it is loaded or run
    let Some(body) = web_sys::DomParser::new().ok().and_then(|p| p.parse_from_string(html, web_sys::SupportedType::TextHtml).ok()).and_then(|d| d.body()) else { return };
    let mut left = 500;
    copy(&body, into, 0, &mut left);
}

fn copy(from: &web_sys::Node, into: &web_sys::Node, depth: u32, left: &mut u32) {
    let kids = from.child_nodes();
    for i in 0..kids.length() {
        let Some(n) = kids.item(i) else { continue };
        if *left == 0 || depth > 20 {
            return;
        }
        *left -= 1;
        if n.node_type() == web_sys::Node::TEXT_NODE {
            let _ = into.append_child(&doc().create_text_node(&n.text_content().unwrap_or_default()));
            continue;
        }
        let Some(e) = n.dyn_ref::<Element>() else { continue };
        let (tag, svg) = (e.local_name(), e.namespace_uri().as_deref() == Some(SVG_NS));
        if !(if svg { SVG_TAGS } else { TAGS }).contains(&tag.as_str()) {
            continue;
        }
        let made = if svg { doc().create_element_ns(Some(SVG_NS), &tag) } else { doc().create_element(&tag) };
        let Ok(made) = made else { continue };
        for name in e.get_attribute_names().iter().filter_map(|n| n.as_string()) {
            let v = e.get_attribute(&name).unwrap_or_default();
            let known = ATTRS.contains(&name.as_str()) || svg && SVG_ATTRS.contains(&name.as_str());
            if known && harmless(&v) && (name != "data-say" || sayable(&v)) {
                let _ = made.set_attribute(&name, &v);
            }
        }
        if tag == "button" {
            let _ = made.set_attribute("type", "button");
        }
        if let Some(say) = data(&made, "say") {
            let _ = made.set_attribute("title", &format!("“{say}”"));
        }
        let _ = into.append_child(&made);
        copy(e, &made, depth + 1, left);
    }
}

/// Fill the widgets' `data-live` texts and `data-meter` rings.
fn fill(s: &Value) {
    for e in all("#dash .wdg [data-live]") {
        let t = live(&data(&e, "live").unwrap_or_default(), s);
        if e.text_content().unwrap_or_default() != t {
            e.set_text_content(Some(&t));
        }
    }
    for e in all("#dash .wdg [data-meter]") {
        set_v(&e, meter(&data(&e, "meter").unwrap_or_default(), s));
    }
}

fn set_v(e: &Element, v: f64) {
    // svg elements have a style too
    if let Ok(st) = js_sys::Reflect::get(e, &"style".into()).map(|s| s.unchecked_into::<web_sys::CssStyleDeclaration>()) {
        let _ = st.set_property("--v", &js_num((v * 10.0).round() / 10.0));
    }
}

fn objectives(s: &Value) -> (usize, usize) {
    let o = s.list("objectives");
    (o.iter().filter(|x| x.on("done")).count(), o.len())
}

fn live(what: &str, s: &Value) -> String {
    let now = s.num("now");
    let d = date(now);
    let first = |list: &[Value], text: &str, at: &str| list.first().map(|x| format!("{} · {}", x.str(text), day_label(x.num(at), now))).unwrap_or_else(|| "—".into());
    match what {
        "time" => hhmm(now),
        "seconds" => pad(d.get_seconds() as i64),
        "date" => format!("{}/{}", pad(d.get_date() as i64), pad(d.get_month() as i64 + 1)),
        "day" => DAYS_EN[d.get_day() as usize].to_string(),
        "cpu" => s.at("system").opt_num("cpu").map(|c| format!("{}%", c.round())).unwrap_or_else(|| "—".into()),
        "ram" => { let y = s.at("system"); if y.on("ram_total") { format!("{}/{} GB", y.str("ram_used"), y.str("ram_total")) } else { "—".into() } }
        "volume" => s.at("volume").opt_num("level").map(|v| format!("{}%", v.round())).unwrap_or_else(|| "—".into()),
        "song" => { let m = s.at("music"); if m.on("track") { m.str("track") } else { "Nothing playing".into() } }
        "artist" => s.at("music").str("artist"),
        "weather" => s.at("weather").list("cities").first().map(|c| c.str("desc_en")).unwrap_or_else(|| "—".into()),
        "temp" => s.at("weather").list("cities").first().map(|c| format!("{}°", c.str("temp"))).unwrap_or_else(|| "—".into()),
        "timer" => s.list("timers").first().map(|x| mmss(x.num("remaining"))).unwrap_or_else(|| "00:00".into()),
        "objectives_done" => objectives(s).0.to_string(),
        "objectives_total" => objectives(s).1.to_string(),
        "objectives_percent" => format!("{}%", meter(what, s).round()),
        "next_reminder" => first(s.list("reminders"), "text", "due"),
        "next_event" => first(s.at("calendar").list("events"), "title", "start"),
        _ => String::new(),
    }
}

fn meter(what: &str, s: &Value) -> f64 {
    let part = |a: f64, b: f64| if b > 0.0 { (100.0 * a / b).clamp(0.0, 100.0) } else { 0.0 };
    match what {
        "cpu" => s.at("system").num("cpu").clamp(0.0, 100.0),
        "ram" => part(s.at("system").num("ram_used"), s.at("system").num("ram_total")),
        "volume" => s.at("volume").num("level").clamp(0.0, 100.0),
        "timer" => s.list("timers").first().map(|t| part(t.num("total") - t.num("remaining"), t.num("total"))).unwrap_or(0.0),
        "objectives_percent" => { let (a, b) = objectives(s); part(a as f64, b as f64) }
        "seconds" => part(s.num("now") % 60.0, 60.0),
        _ => 0.0,
    }
}

// ------------------------------------------------------------------------------------------------- another main colour

type Hsl = (f64, f64, f64);

fn rgb_of(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn hsl(c: [u8; 3]) -> Hsl {
    let [r, g, b] = c.map(|x| x as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0, d / (1.0 - (2.0 * l - 1.0).abs()), l)
}

fn rgb((h, s, l): Hsl) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u8 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    [r, g, b].map(|v| ((v + l - c / 2.0) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// A red of the design in the new colour, as light or dark as before; any other colour stays.
fn tint(c: [u8; 3], to: Hsl) -> [u8; 3] {
    let (h, s, l) = hsl(c);
    let from_red = if h > 180.0 { h - 360.0 } else { h };
    if s < 0.08 || from_red.abs() > 30.0 {
        return c;
    }
    rgb((to.0 + from_red * 0.5, s * to.1, l))
}

/// style.css with its reds in another colour.
fn recolour(css: &str, to: Hsl) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find(['#', 'r', '@']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("@font-face") {
            // the font is already loaded
            rest = rest.find('}').map(|e| &rest[e + 1..]).unwrap_or("");
        } else if let Some(h) = rest.strip_prefix('#') {
            let n = h.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(h.len());
            let word = &h[..n];
            let full = match (word.len(), word.bytes().all(|b| b.is_ascii_hexdigit())) {
                (3, true) => word.chars().flat_map(|c| [c, c]).collect(),
                (6 | 8, true) => word.to_string(),
                _ => String::new(),
            };
            match rgb_of(&format!("#{}", full.get(..6).unwrap_or(""))) {
                Some(c) => { out.push_str(&hex(tint(c, to))); out.push_str(&full[6..]); }
                None => { out.push('#'); out.push_str(word); }
            }
            rest = &h[n..];
        } else if let Some((head, args)) = ["rgba(", "rgb("].iter().find_map(|p| rest.strip_prefix(p).map(|a| (*p, a))) {
            let end = args.find(')').unwrap_or(args.len());
            let parts: Vec<&str> = args[..end].split(',').collect();
            let nums: Vec<u8> = parts.iter().take(3).filter_map(|p| p.trim().parse().ok()).collect();
            out.push_str(head);
            if let [r, g, b] = nums[..] {
                let c = tint([r, g, b], to);
                out.push_str(&format!("{},{},{}", c[0], c[1], c[2]));
                parts.iter().skip(3).for_each(|p| { out.push(','); out.push_str(p); });
            } else {
                out.push_str(&args[..end]);
            }
            rest = &args[end..];
        } else {
            let n = rest.chars().next().map(char::len_utf8).unwrap_or(1);
            out.push_str(&rest[..n]);
            rest = &rest[n..];
        }
    }
    out.push_str(rest);
    out
}

/// Ultron started using the PC: the dashboard shrinks to the bar, out of the way, and the bar tells what it does.
pub fn hands(s: &Value) {
    thread_local!(static ON: Cell<bool> = const { Cell::new(false) });
    let h = s.at("hands");
    let on = h.on("on");
    let was = ON.replace(on);
    body_toggle("hands", on);
    body_toggle("hands-ask", on && h.on("asking"));
    if on && !was && mode() == "full" && !s.on("locked") {
        spawn(crate::app::collapse());
    }
    if on && !app().listening.get() && !app().busy.get() {
        crate::render::set_bar_status(&h.str("step"));
        let _ = el("#barStatus").set_attribute("title", &h.str("step"));
    } else if was && !on {
        crate::render::set_bar_status("");
        let _ = el("#barStatus").remove_attribute("title");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reds_change_and_the_rest_stays() {
        let blue = hsl([0x2b, 0x7b, 0xff]);
        let css = "@font-face { src: url(x) }\n#dash { color: #ff2b2b; border: 1px solid rgba(255,30,30,.55); background: #fff; margin: 0 }\n.a { color: #500; box-shadow: 0 0 rgb(0, 200, 0) }";
        let out = recolour(css, blue);
        assert!(!out.contains("font-face") && out.contains("#dash {") && out.contains("#ffffff") && out.contains("rgb(0,200,0)") && out.contains("margin: 0"));
        assert!(!out.contains("ff2b2b") && !out.contains("255,30,30") && out.contains(",.55)"));
        let c = tint([0xff, 0x2b, 0x2b], blue);
        assert!(c[2] > 200 && c[2] > c[0], "{c:?}");
        // back to itself, and grey takes the colour out
        assert_eq!(rgb(hsl([18, 200, 77])), [18, 200, 77]);
        let g = tint([200, 0, 0], hsl([200, 200, 200]));
        assert!(g[0] == g[1] && g[1] == g[2]);
        // the real style.css keeps its shape
        let all = recolour(STYLE, blue);
        assert_eq!(all.matches('{').count(), STYLE.matches('{').count() - 1);
        assert!(!all.contains("#ff2b2b") && all.contains("#chatForm") == STYLE.contains("#chatForm"));
    }

    #[test]
    fn nothing_that_loads_or_answers_for_you() {
        assert!(harmless("color: red; width: calc(var(--v) * 1%)"));
        for bad in ["background: url(x)", "background: URL (x); a: url(", "b: u\\72l(x)", "background:u/**/rl(x)"] {
            assert!(!harmless(bad), "{bad}");
        }
        assert!(sayable("play jazz") && sayable("Set a timer for 5 minutes"));
        for bad in ["yes", " Oui, vas-y", "use my pc to pay", "OK", "", "sur mon pc, ouvre"] {
            assert!(!sayable(bad), "{bad}");
        }
    }

    #[test]
    fn widgets_show_live_values() {
        let s = json!({"now": 30.0, "system": {"cpu": 41.4, "ram_used": 4.0, "ram_total": 8.0}, "volume": {"level": 42}, "objectives": [{"done": 1}, {"done": 0}],
                       "timers": [{"total": 100, "remaining": 25}], "music": {}});
        assert_eq!((meter("cpu", &s), meter("ram", &s), meter("timer", &s), meter("objectives_percent", &s), meter("seconds", &s)), (41.4, 50.0, 75.0, 50.0, 50.0));
        assert_eq!(meter("nothing", &json!({})), 0.0);
    }
}
