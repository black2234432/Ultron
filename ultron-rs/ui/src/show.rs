//! The "Show him" window (the button with the eye): the owner explains what to do, shows it once on the PC, then Ultron goes on
//! or does exactly the same again. Everything it shows comes from `show_get` (ultron-rs/core/src/showing.rs).
use crate::app::{call, mode, state};
use crate::learn::{put, sure};
use crate::talk::toast;
use crate::util::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;

thread_local! {
    /// the lesson on the table; 0: a new one
    static SEL: Cell<i64> = const { Cell::new(0) };
    static LAST: RefCell<Value> = const { RefCell::new(Value::Null) };
    static TIMER: Cell<i32> = const { Cell::new(0) };
    static ON: Cell<bool> = const { Cell::new(false) };
    static WAS_FULL: Cell<bool> = const { Cell::new(true) };
}

/// The refresh every second: the bar tells he is watching, and opening the dashboard shows what he has seen so far.
pub fn update(s: &Value) {
    let w = s.at("show");
    let on = w.on("on");
    let was = ON.replace(on);
    body_toggle("watching", on);
    toggle(&el("#btnShow"), "on", on);
    if on && mode() == "bar" {
        let _ = el("#bar").set_attribute("title", "Click me when you are done");
        crate::render::set_bar_status(&format!("Watching · {}", steps(w.num("steps"))));
    } else if was && !on { let _ = el("#bar").remove_attribute("title"); }
    if was && !on && !s.at("hands").on("on") {
        crate::render::set_bar_status("");
    }
    // opened from the bar: the steps so far, and "I'm done". Closed again, the chat takes explanations too
    let full = mode() == "full" && !s.on("locked");
    if !WAS_FULL.replace(full) && full && on && !body_has("shw-open") { open() }
    // asked in the chat: out of the way
    if on && !was && mode() == "full" && !body_has("shw-open") { spawn(crate::app::collapse()) }
    if was && !on && body_has("shw-open") {
        SEL.set(0); // what he has just seen comes on the table
        spawn(refresh(true));
    }
}

fn steps(n: f64) -> String {
    format!("{n} step{}", if n == 1.0 { "" } else { "s" })
}
fn chosen() -> Option<Value> {
    let id = SEL.get();
    LAST.with(|l| l.borrow().list("lessons").iter().find(|l| l.num("id") as i64 == id).cloned())
}

fn render(v: &Value, fresh: bool) {
    if !v.is_object() { return }
    LAST.with(|l| *l.borrow_mut() = v.clone());
    let on = v.on("on");
    if fresh && SEL.get() == 0 { SEL.set(v.num("fresh") as i64) }
    let l = chosen();
    if l.is_none() { SEL.set(0) }
    let id = SEL.get().to_string();
    // another lesson is on the table: its explanation (what is being written isn't touched otherwise)
    let how = el("#shHow");
    if data(&how, "id").as_deref() != Some(&id) {
        dataset_set(&how, "id", &id);
        area("#shHow").set_value(&l.as_ref().map_or(String::new(), |l| l.str("how")));
    }
    area("#shHow").set_read_only(on);
    toggle(&el("#shmCard"), "studying", on);
    set_text("#shGo", if on { "I'm done" } else if l.is_some() { "Show him more" } else { "Let him watch my PC" });
    let now = v.list("now");
    set_text("#shNow", &if on { format!("He is watching · {}", steps(now.len() as f64)) } else {
        match v.str("problem").as_str() { "" => "Do it once yourself. He notes each click and what you write.".into(), "nothing" => "He saw nothing to remember.".into(), p => format!("He couldn't see the screen: {p}") }
    });
    set_text("#shNote", if on { "Go on in your other windows. What you say to him or write in the chat meanwhile is noted as an explanation." }
        else { "No picture is taken, and passwords are left out. The steps stay on this PC until you ask an online AI to continue." });

    let list = if on { now } else { l.as_ref().map_or(&[][..], |l| l.list("steps")) };
    let typing = doc().active_element().is_some_and(|e| e.tag_name() == "INPUT" && e.closest("#shSteps").ok().flatten().is_some());
    if !typing {
        put("#shSteps", if list.is_empty() { "<p class=\"lr-none\">Nothing shown yet. You can also only explain, then click \"Continue\".</p>".into() } else {
            list.iter().enumerate().map(|(n, s)| {
                let words = esc(&s.str("words"));
                let body = if !on && s.str("kind") == "type" {
                    let place = format!("in {} {}", s.str("role"), s.str("name"));
                    format!("<span><input class=\"sp-input\" data-text maxlength=\"2000\" value=\"{}\" aria-label=\"What to write\" autocomplete=\"off\" spellcheck=\"false\"><small>written {}</small></span>", esc(&s.str("text")), esc(&place))
                } else { format!("<span><b title=\"{words}\">{words}</b></span>") };
                format!("<div class=\"lr-row\" data-n=\"{n}\"><em>{}</em>{body}{}</div>", n + 1, if on { "" } else { "<button class=\"lr-x\" type=\"button\" data-act=\"drop\" title=\"Leave this step out\" aria-label=\"Leave this step out\">✕</button>" })
            }).collect()
        });
    }
    if on { let e = el("#shSteps"); e.set_scroll_top(e.scroll_height()) }

    put("#shLessons", format!("<button type=\"button\" class=\"lr-row sh-les{}\" data-id=\"0\"><i></i><span><b>+ Something new</b></span></button>", if id == "0" { " on" } else { "" })
        + &v.list("lessons").iter().map(|l| {
            let i = js_string(l.at("id"));
            let name = esc(&l.str("name"));
            format!("<div class=\"lr-row sh-les{}\" data-id=\"{i}\"><i></i><span role=\"button\" tabindex=\"0\"><b title=\"{name}\">{name}</b><small>{}</small></span><button class=\"lr-x\" type=\"button\" data-act=\"forget\" title=\"Forget it\" aria-label=\"Forget it\">✕</button></div>",
                if i == id { " on" } else { "" }, steps(l.list("steps").len() as f64))
        }).collect::<String>());

    let disable = |sel: &str, off: bool| el(sel).unchecked_ref::<web_sys::HtmlButtonElement>().set_disabled(off);
    disable("#shNext", on);
    disable("#shAgain", on || list.is_empty());
    let ai = v.str("ai");
    set_text("#shAi", &if ai.is_empty() { "\"Continue\" needs an online AI (AI button). \"Do exactly the same\" works without any.".into() }
        else { format!("\"Continue\" sends your explanation, the steps and the names on the screen to {ai}. \"Do exactly the same\" sends nothing.") });
}

async fn refresh(fresh: bool) {
    if !body_has("shw-open") { return }
    render(call("show_get", vec![]).await.at("show"), fresh);
    clear_timeout(TIMER.get());
    TIMER.set(timeout(900, || spawn(refresh(false))));
}
async fn act(method: &'static str, args: Vec<Value>) -> Value {
    let r = call(method, args).await;
    set_text("#shErr", match r.str("error").as_str() {
        "" => "",
        "busy" => "HE IS USING THE PC. SAY STOP FIRST",
        "wayland" => "THIS DESKTOP (WAYLAND) HIDES YOUR CLICKS FROM HIM. SIGN IN WITH AN X11 SESSION",
        "no_screen" => "HE CAN'T USE THIS COMPUTER",
        _ => "THAT DIDN'T WORK",
    });
    render(r.at("show"), false);
    r
}

fn open() {
    set_text("#shErr", "");
    body_add(&["shw-open"]);
    spawn(refresh(true));
}
pub fn close() {
    body_remove(&["shw-open"]);
    clear_timeout(TIMER.get());
}

/// Keeps what is written in the explanation. The lesson's number, or 0 when there is nothing to keep.
async fn keep_how() -> i64 {
    let how = area("#shHow").value().trim().to_string();
    match chosen() {
        Some(l) => {
            if l.str("how") != how { act("show_edit", vec![l.at("id").clone(), json!("how"), json!(0), json!(how)]).await; }
            l.num("id") as i64
        }
        None if how.is_empty() => 0,
        None => {
            let id = act("show_new", vec![json!(how)]).await.num("id") as i64;
            SEL.set(id);
            dataset_set(&el("#shHow"), "id", &id.to_string());
            id
        }
    }
}

async fn go(again: Option<i64>) {
    let id = keep_how().await;
    if id == 0 { return set_text("#shErr", "FIRST EXPLAIN WHAT TO DO, OR SHOW HIM") }
    let r = act("show_go", vec![json!(id), again.map_or(Value::Null, |n| json!(n))]).await;
    if !r.str("error").is_empty() { return }
    close(); // his answer, or the question to say yes to, is in the chat
    toast(&r.str("say"));
}

async fn watch() {
    if ON.get() || LAST.with(|l| l.borrow().on("on")) {
        act("show_stop", vec![]).await;
        return;
    }
    let how = area("#shHow").value().trim().to_string();
    let r = match chosen() {
        Some(_) => { let id = keep_how().await; act("show_start", vec![json!(id)]).await }
        None => act("show_start", vec![Value::Null, json!(how)]).await,
    };
    if r.on("ok") {
        ON.set(true);
        close();
        crate::app::collapse().await; // out of the way
        crate::render::set_bar_status("Watching…");
    }
}

fn row(e: &web_sys::Element, what: &str) -> Option<i64> {
    e.closest(".lr-row").ok().flatten().and_then(|r| data(&r, what))?.parse().ok()
}
fn choose(id: i64) {
    set_text("#shErr", "");
    spawn(async move {
        if SEL.get() != 0 { keep_how().await; }
        SEL.set(id);
        let v = LAST.with(|l| l.borrow().clone());
        render(&v, false);
        if id == 0 { focus("#shHow") }
    });
}

pub fn bind() {
    on("#btnShow", "click", |_| if !state().on("locked") { open() });
    on("#shClose", "click", |_| spawn(async { if chosen().is_some() { keep_how().await; } close() }));
    on("#shm", "click", |e| if target(&e).is_some_and(|t| t.id() == "shm") { close() });
    on("#shGo", "click", |_| spawn(watch()));
    on("#shNext", "click", |_| spawn(go(None)));
    on("#shAgain", "click", |_| {
        let n = input("#shTimes").value().parse::<i64>().unwrap_or(1).clamp(1, 50);
        spawn(go(Some(n)));
    });
    on("#shHow", "change", |_| if chosen().is_some() { spawn(async { keep_how().await; }) });
    on("#shSteps", "click", |e| {
        let Some(n) = closest(&e, "[data-act=drop]").and_then(|b| row(&b, "n")) else { return };
        spawn(async move { act("show_edit", vec![json!(SEL.get()), json!("drop"), json!(n), json!("")]).await; });
    });
    on("#shSteps", "change", |e| {
        let Some((i, n)) = target(&e).and_then(|i| { let n = row(&i, "n")?; Some((i, n)) }) else { return };
        let text = i.unchecked_ref::<web_sys::HtmlInputElement>().value();
        spawn(async move { act("show_edit", vec![json!(SEL.get()), json!("text"), json!(n), json!(text)]).await; });
    });
    on("#shLessons", "click", |e| {
        let Some(id) = target(&e).and_then(|t| row(&t, "id")) else { return };
        match closest(&e, "[data-act=forget]") {
            Some(b) => if sure(&b, "Sure?") { spawn(async move { act("show_forget", vec![json!(id)]).await; }) },
            None => choose(id),
        }
    });
    on("#shm", "keydown", |e| {
        e.stop_propagation();
        let key = e.unchecked_ref::<web_sys::KeyboardEvent>().key();
        if key == "Escape" { return close() }
        if key != "Enter" { return }
        let Some(t) = target(&e) else { return };
        if t.tag_name() == "INPUT" {
            let _ = t.unchecked_ref::<web_sys::HtmlElement>().blur(); // keeps it
        } else if let Some(id) = t.closest("#shLessons span").ok().flatten().and_then(|_| row(&t, "id")) { choose(id) }
    });
}
