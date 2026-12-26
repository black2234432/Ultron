//! The training window (the button with the graduation cap): the owner's files, what to study, when, and his habits.
//! Everything it shows comes from `learn_get` (ultron-rs/core/src/teacher.rs).
use crate::app::{app, call, state};
use crate::talk::toast;
use crate::util::*;
use serde_json::{json, Value};
use wasm_bindgen::JsCast;

const WHY: [(&str, &str); 4] = [("too_big", "too big (60 MB at most)"), ("no_text", "no text to read in it"), ("broken", "damaged or protected"), ("secret", "looks like a password file")];

/// The button at the top glows while Ultron studies.
pub fn update(s: &Value) {
    let now = s.at("training");
    let b = el("#btnLearn");
    toggle(&b, "on", now.on("on"));
    let title = if now.on("on") { format!("Training: {}", now.str("step")) } else { "Training · Entraînement".into() };
    if b.get_attribute("title").as_deref() != Some(&title) {
        let _ = b.set_attribute("title", &title);
    }
}

fn row(id: &Value, icon: &str, name: &str, small: &str, right: &str) -> String {
    format!("<div class=\"lr-row\" data-id=\"{}\"><i class=\"{icon}\"></i><span><b>{}</b><small>{}</small></span>{right}</div>", js_string(id), esc(name), esc(small))
}

/// Only what changed is written again, so a click or a scroll isn't lost.
pub fn put(sel: &str, html: String) {
    let e = el(sel);
    if data(&e, "was").as_deref() != Some(&html) {
        e.set_inner_html(&html);
        dataset_set(&e, "was", &html);
    }
}

fn render(r: &Value) {
    let (v, now, set) = (r.at("learn"), r.at("learn").at("now"), r.at("learn").at("settings"));
    if !v.on("subjects") {
        return;
    }
    let on = now.on("on");
    toggle(&el("#lrmCard"), "studying", on);
    set_text("#lrGo", if on { "Stop training" } else { "Start training now" });
    let (bits, notes) = (v.num("bits"), v.num("notes"));
    set_style("#lrBar i", "width", &format!("{}%", if bits > 0.0 { (100.0 * notes / bits).round() } else { 0.0 }));
    set_text("#lrNow", &if on {
        format!("{} · {} left", now.str("step"), wait(now.num("left")))
    } else if v.at("last").on("stop") {
        let l = v.at("last");
        format!("Last training: {}, {} pages read, {} notes written", day_label(l.num("stop"), now_ms() / 1000.0), l.num("pages"), l.num("notes"))
    } else { "Not trained yet".into() });
    set_text("#lrCount", &if bits > 0.0 { format!("{} of {} parts studied", notes, bits) } else { "Nothing to study yet".into() });

    let x = "<button class=\"lr-x\" type=\"button\" data-act=\"forget\" title=\"Forget it\">✕</button>";
    let docs = v.list("docs");
    let mine: String = docs.iter().filter(|d| d.on("own")).map(|d| {
        let small = if d.num("notes") >= d.num("bits") { "studied".into() } else { format!("{} of {} parts studied", d.num("notes"), d.num("bits")) };
        row(d.at("id"), "file", &d.str("title"), &small, x)
    }).collect();
    let web = docs.iter().filter(|d| !d.on("own")).count();
    put("#lrDocs", if mine.is_empty() { "<p class=\"lr-none\">No files yet. PDF, Word, PowerPoint, Excel, e-books, text and any code.</p>".into() } else { mine });
    set_text("#lrWeb", &if web > 0 { format!("+ {web} guide{} read on the internet", if web == 1 { "" } else { "s" }) } else { String::new() });

    put("#lrSubjects", v.list("subjects").iter().map(|s| format!("<button type=\"button\" class=\"lr-chip{}\" data-id=\"{}\" aria-pressed=\"{}\">{}{}</button>",
        if s.on("on") { " on" } else { "" }, esc(&s.str("id")), s.on("on"), esc(&s.str("name")), if s.on("own") { "<em data-act=\"drop\" title=\"Remove\">✕</em>" } else { "" })).collect());

    let habits: String = v.list("routines").iter().map(|h| {
        let st = h.str("state");
        let small = format!("{}{}{}", h.str("when"), if h.on("weekdays") { ", weekdays" } else { "" }, if st == "ask" { " · switch on to let me do it" } else { "" });
        row(h.at("id"), "habit", &h.str("what"), &small, &format!("<button type=\"button\" class=\"switch{}\" data-act=\"flip\" aria-pressed=\"{}\" title=\"Do it for me\"></button>{x}", if st == "on" { " on" } else { "" }, st == "on"))
    }).collect();
    put("#lrHabits", if habits.is_empty() { "<p class=\"lr-none\">None yet. When you do the same thing three days, I do it for you.</p>".into() } else { habits });

    for i in all("#lrm input[data-key], #lrm select[data-key]") {
        if doc().active_element().as_ref() == Some(&i) { continue }
        let val = set.at(&data(&i, "key").unwrap_or_default());
        if let Some(s) = i.dyn_ref::<web_sys::HtmlSelectElement>() {
            s.set_value(&js_string(val));
        } else {
            let i: &web_sys::HtmlInputElement = i.unchecked_ref();
            if i.type_() == "checkbox" { i.set_checked(truthy(val)) } else { i.set_value(&js_string(val)) }
        }
    }
}

const THUMB: &str = "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\"><path d=\"M7 11v9H4v-9zM7 11l4-8c2 0 3 1 2.6 3L13 9h5.5c1.3 0 2.2 1.2 1.9 2.4l-1.7 7c-.2 1-1.1 1.6-2.1 1.6H7\"/></svg>";

fn many(n: f64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1.0 { "" } else { "s" })
}

/// The models he made and the photos he was given. Only some answers bring them (their pictures are heavy).
fn render_made(m: &Value) {
    if !m.is_object() {
        return;
    }
    let works = m.list("works");
    el("#lrMade").unchecked_ref::<web_sys::HtmlElement>().set_hidden(works.is_empty());
    set_text("#lrMadeCount", &format!("{}, {}, {} liked{}", many(m.num("models"), "model"), many(m.num("photos"), "photo"), m.num("liked"), if m.num("drawn") > 0.0 { format!(", {} pictures drawn to practise", m.num("drawn")) } else { String::new() }));
    put("#lrWorks", works.iter().map(|w| {
        let (liked, photo) = (w.num("liked"), w.on("photo"));
        let vote = |to: f64, title: &str| format!("<button type=\"button\" class=\"lr-x{}\" data-act=\"like\" data-to=\"{to}\" aria-pressed=\"{}\" title=\"{title}\" aria-label=\"{title}\">{THUMB}</button>", if liked == to { " on" } else { "" }, liked == to);
        let (small, name) = (w.str("small"), esc(&w.str("name")));
        format!("<div class=\"lr-work\" data-id=\"{}\">{}<b title=\"{name}\">{name}</b><small>{}</small><div>{}<button type=\"button\" class=\"lr-x\" data-act=\"drop\" title=\"Forget it\" aria-label=\"Forget it\">✕</button></div></div>",
            js_string(w.at("id")), if small.is_empty() { "<i></i>".into() } else { format!("<img alt=\"\" src=\"data:image/png;base64,{}\">", esc(&small)) },
            if photo { "your photo".into() } else { esc(&w.str("look")) }, if photo { String::new() } else { vote(1.0, "I like it") + &vote(-1.0, "I don't like it") })
    }).collect());
}

async fn refresh() {
    if !body_has("lrn-open") {
        return;
    }
    render(&call("learn_get", vec![]).await);
    clear_timeout(app().learn_timer.get());
    app().learn_timer.set(timeout(2000, || spawn(refresh())));
}

pub fn close() {
    body_remove(&["lrn-open"]);
    clear_timeout(app().learn_timer.get());
}

fn error(r: &Value) {
    set_text("#lrErr", match r.str("error").as_str() {
        "" => "",
        "busy" => "STOP THE TRAINING FIRST",
        "windows_only" => "CHOOSING FILES ONLY WORKS IN ULTRON'S OWN WINDOW",
        "bad_value" => "THAT VALUE ISN'T ALLOWED",
        _ => "THAT DIDN'T WORK",
    });
}

async fn act(method: &'static str, args: Vec<Value>) -> Value {
    let r = call(method, args).await;
    error(&r);
    render(&r);
    render_made(r.at("learn").at("made"));
    r
}

async fn add(folder: bool) {
    let all = all("#lrAdd, #lrFolder");
    let off = |on: bool| for b in &all { b.unchecked_ref::<web_sys::HtmlButtonElement>().set_disabled(on) };
    off(true);
    set_text("#lrErr", "READING…");
    let r = act("learn_add", vec![json!(folder)]).await;
    off(false);
    let bad = r.list("bad");
    let n = r.num("added");
    let photos = r.num("photos");
    if photos > 0.0 {
        toast(&format!("{photos} photo{} kept, sir. Say \"make a 3D model of my...\" and what is on it.", if photos > 1.0 { "s" } else { "" }));
    } else if n > 0.0 {
        toast(&format!("{n} file{} added, sir. Ask me about {} now.", if n > 1.0 { "s" } else { "" }, if n > 1.0 { "them" } else { "it" }));
    }
    if let Some(b) = bad.first() {
        let why = WHY.iter().find(|w| w.0 == b.str("why")).map_or("can't be read", |w| w.1);
        set_text("#lrErr", &format!("{}: {why}{}", b.str("name"), if bad.len() > 1 { format!(" (+ {} more)", bad.len() - 1) } else { String::new() }));
    }
}

/// Things that can't be taken back need a second click.
pub fn sure(b: &web_sys::Element, ask: &str) -> bool {
    if has(b, "sure") {
        return true;
    }
    let was = b.text_content().unwrap_or_default();
    toggle(b, "sure", true);
    b.set_text_content(Some(ask));
    let b = b.clone();
    timeout(4000, move || {
        toggle(&b, "sure", false);
        b.set_text_content(Some(&was));
    });
    false
}

fn id_of(e: &web_sys::Element) -> Value {
    e.closest(".lr-row").ok().flatten().and_then(|r| data(&r, "id")).and_then(|i| i.parse::<i64>().ok()).map_or(Value::Null, |i| json!(i))
}

pub fn bind() {
    on("#btnLearn", "click", |_| {
        if !state().on("locked") {
            set_text("#lrErr", "");
            body_add(&["lrn-open"]);
            spawn(async {
                act("learn_made", vec![]).await;
                refresh().await;
            });
        }
    });
    on("#lrWorks", "click", |e| {
        let Some(b) = closest(&e, "[data-act]") else { return };
        let Some(id) = closest(&e, ".lr-work").and_then(|w| data(&w, "id")).and_then(|i| i.parse::<i64>().ok()) else { return };
        if data(&b, "act").as_deref() == Some("like") {
            // a second click takes it back
            let to = if has(&b, "on") { 0 } else { data(&b, "to").and_then(|t| t.parse::<i64>().ok()).unwrap_or(0) };
            spawn(async move { act("learn_like", vec![json!(id), json!(to)]).await; });
        } else if sure(&b, "Sure?") {
            spawn(async move { act("learn_drop", vec![json!(id)]).await; });
        }
    });
    on("#lrClose", "click", |_| close());
    on("#lrm", "click", |e| if target(&e).is_some_and(|t| t.id() == "lrm") { close() });
    on("#lrm", "keydown", |e| {
        e.stop_propagation();
        if e.unchecked_ref::<web_sys::KeyboardEvent>().key() == "Escape" { close() }
    });
    on("#lrGo", "click", |_| {
        let on = has(&el("#lrmCard"), "studying");
        spawn(async move { act(if on { "learn_stop" } else { "learn_start" }, vec![]).await; });
    });
    on("#lrAdd", "click", |_| spawn(add(false)));
    on("#lrFolder", "click", |_| spawn(add(true)));
    on("#lrDocs", "click", |e| if let Some(b) = closest(&e, "[data-act=forget]") {
        if sure(&b, "Sure?") { let id = id_of(&b); spawn(async move { act("learn_forget", vec![id]).await; }) }
    });
    on("#lrHabits", "click", |e| {
        let Some(b) = closest(&e, "[data-act]") else { return };
        let id = id_of(&b);
        let to = if data(&b, "act").as_deref() == Some("flip") { json!(!has(&b, "on")) } else if sure(&b, "Sure?") { Value::Null } else { return };
        spawn(async move { act("learn_routine", vec![id, to]).await; });
    });
    on("#lrSubjects", "click", |e| {
        let Some(b) = closest(&e, ".lr-chip") else { return };
        let to = if closest(&e, "[data-act=drop]").is_some() { Value::Null } else { json!(!has(&b, "on")) };
        let id = json!(data(&b, "id").unwrap_or_default());
        spawn(async move { act("learn_subject", vec![id, to]).await; });
    });
    on("#lrNew", "keydown", |e| {
        let i = input("#lrNew");
        let name = i.value().trim().to_string();
        if e.unchecked_ref::<web_sys::KeyboardEvent>().key() == "Enter" && !name.is_empty() {
            e.prevent_default();
            i.set_value("");
            spawn(async move { act("learn_subject", vec![json!(name), json!(true)]).await; });
        }
    });
    on_each("#lrm [data-key]", "change", |i, _| {
        let key = data(&i, "key").unwrap_or_default();
        let value = if let Some(s) = i.dyn_ref::<web_sys::HtmlSelectElement>() {
            json!(s.value().parse::<i64>().unwrap_or(60))
        } else {
            let i: &web_sys::HtmlInputElement = i.unchecked_ref();
            if i.type_() == "checkbox" { json!(i.checked()) } else { json!(i.value()) }
        };
        spawn(async move {
            error(&call("settings_set", vec![json!(key), value]).await);
        });
    });
    on("#lrUndo", "click", |_| spawn(async {
        let r = act("learn_undo", vec![]).await;
        if r.on("ok") { toast("My last training is forgotten, sir. Your files are still here.") }
        else if r.str("error").is_empty() { set_text("#lrErr", "THERE IS NO TRAINING TO TAKE BACK") }
    }));
    on("#lrWipe", "click", |_| if sure(&el("#lrWipe"), "Click again to forget it all") {
        spawn(async { if act("learn_wipe", vec![]).await.on("ok") { toast("Everything I learned is forgotten, sir.") } });
    });
}
