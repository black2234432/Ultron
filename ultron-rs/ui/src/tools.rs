//! The "Tools" window (in the AI window): the MCP tool boxes the owner gives to the AIs, and which tools run without asking.
//! Everything it shows comes from `mcp_get` (ultron-rs/core/src/tooling.rs).
use crate::app::{call, state};
use crate::learn::{put, sure};
use crate::util::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;

thread_local! {
    /// the name of the box whose tools are shown
    static SEL: RefCell<String> = const { RefCell::new(String::new()) };
    /// the ready-made one that was chosen; empty: the owner's own command or address
    static PICK: RefCell<String> = RefCell::new("firecrawl".into());
    static LAST: RefCell<Value> = const { RefCell::new(Value::Null) };
    static TIMER: Cell<i32> = const { Cell::new(0) };
}

fn render(v: &Value) {
    if !v.is_object() { return }
    LAST.with(|l| *l.borrow_mut() = v.clone());
    render_ready(v);
    let boxes = v.list("boxes");
    if !boxes.iter().any(|b| SEL.with(|s| *s.borrow() == b.str("name"))) { SEL.with(|s| *s.borrow_mut() = boxes.last().map_or(String::new(), |b| b.str("name"))) }
    let sel = SEL.with(|s| s.borrow().clone());
    let local = v.on("local_only");
    put("#tlBoxes", if boxes.is_empty() { "<p class=\"lr-none\">None yet. A tool box gives the AIs new hands: your files, your notes, a database, a calendar…</p>".into() } else {
        boxes.iter().map(|b| {
            let (name, error, tools) = (esc(&b.str("name")), b.str("error"), b.list("tools").len());
            let (on, busy) = (b.on("on"), b.on("busy"));
            let says = if !on { "off".into() } else if busy { "starting… the first time can take a minute".into() } else if !error.is_empty() { error.clone() }
                else if local && !b.on("here") { "not used: it goes on the internet and \"Local only\" is on".into() }
                else { format!("{tools} tool{} · {}", if tools == 1 { "" } else { "s" }, match (b.on("program"), b.on("here")) { (true, true) => "on this PC", (true, false) => "on this PC, goes online", (_, true) => "in your network", _ => "on the internet" }) };
            format!("<div class=\"lr-row sh-les{}{}{}\" data-name=\"{name}\"><i></i><span role=\"button\" tabindex=\"0\" title=\"{}\"><b>{name}</b><small>{}</small></span>{}<button type=\"button\" class=\"switch{}\" data-act=\"on\" aria-pressed=\"{on}\" aria-label=\"{name} on or off\"></button><button class=\"lr-x\" type=\"button\" data-act=\"remove\" title=\"Remove it\" aria-label=\"Remove it\">✕</button></div>",
                if b.str("name") == sel { " on" } else { "" }, if on && busy { " busy" } else { "" }, if on && !busy && !error.is_empty() { " bad" } else { "" },
                esc(&b.str("where")), esc(&says),
                if on && !busy && !error.is_empty() { "<button class=\"lr-x\" type=\"button\" data-act=\"check\" title=\"Try again\" aria-label=\"Try again\">↻</button>" } else { "" },
                if on { " on" } else { "" })
        }).collect()
    });
    let b = boxes.iter().find(|b| b.str("name") == sel);
    set_text("#tlTitle", &b.map_or("What is in it".into(), |b| format!("What is in {}", b.str("name"))));
    let tools = b.map_or(&[][..], |b| b.list("tools"));
    put("#tlTools", if tools.is_empty() { "<p class=\"lr-none\">The tools of the box you choose are listed here.</p>".into() } else {
        tools.iter().map(|t| {
            let (name, about, on) = (esc(&t.str("name")), esc(&t.str("about")), t.on("allowed"));
            format!("<div class=\"lr-row\" data-tool=\"{name}\"><span><b title=\"{name}\">{name}</b><small title=\"{about}\">{about}</small></span><button type=\"button\" class=\"tl-ask{}\" aria-pressed=\"{on}\">{}</button></div>",
                if on { " on" } else { "" }, if on { "Allowed" } else { "Asks first" })
        }).collect()
    });
    set_text("#tlNote", "A command starts a program with your rights: add only what you trust. With Composio, one \"Allowed\" can cover all your apps, posting too. Keys are kept on this PC.");
}

/// The ready-made ones, and what the chosen one asks for.
fn render_ready(v: &Value) {
    let ready = v.list("ready");
    let pick = PICK.with(|p| p.borrow().clone());
    put("#tlReady", ready.iter().map(|r| (r.str("id"), r.str("name"))).chain([(String::new(), "Something else".to_string())])
        .map(|(id, name)| format!("<button type=\"button\" class=\"lr-chip{}\" data-id=\"{}\" aria-pressed=\"{}\">{}</button>", if id == pick { " on" } else { "" }, esc(&id), id == pick, esc(&name))).collect());
    let r = ready.iter().find(|r| r.str("id") == pick);
    set_text("#tlAbout", &r.map_or("Paste what the page of the tool box tells you.".into(), |r| format!("{}{}", r.str("about"), if r.on("online") && v.on("local_only") { " Turn off \"Local only\" in Settings to use it." } else { "" })));
    let hide = |sel: &str, yes: bool| { let e = el(sel); if yes { let _ = e.set_attribute("hidden", ""); } else { let _ = e.remove_attribute("hidden"); } };
    hide("#tlWhat", r.is_some());
    hide("#tlName", r.is_some());
    hide("#tlKey", r.is_some_and(|r| r.str("hint").is_empty()));
    hide("#tlPage", !r.is_some_and(|r| r.on("page")));
    let key = input("#tlKey");
    key.set_placeholder(&r.map_or("Key, or NAME=value (optional)".into(), |r| r.str("hint")));
    key.set_type(if r.is_none_or(|r| r.on("secret")) { "password" } else { "text" });
}

async fn refresh() {
    if !body_has("tls-open") { return }
    render(call("mcp_get", vec![]).await.at("mcp"));
    clear_timeout(TIMER.get());
    TIMER.set(timeout(1200, || spawn(refresh())));
}
async fn act(method: &'static str, args: Vec<Value>) -> bool {
    let r = call(method, args).await;
    set_text("#tlErr", match r.str("error").as_str() {
        "" => "",
        "empty" => "PASTE THE COMMAND, THE ADDRESS OR THE SETTINGS OF THE TOOL BOX",
        "bad_json" => "THESE SETTINGS AREN'T COMPLETE. COPY THEM FROM THE FIRST { TO THE LAST }",
        "bad_url" => "THE ADDRESS MUST START WITH HTTPS://",
        "bad_env" => "FOR A COMMAND, WRITE THE KEY AS NAME=VALUE",
        "no_key" => "PASTE ITS KEY FIRST. \"GET A KEY\" OPENS THE PAGE WHERE IT IS",
        "bad_key" => "THAT ISN'T A KEY. COPY ONLY THE KEY",
        "no_folder" => "WRITE WHICH FOLDER, LIKE C:\\NOTES",
        "bad_folder" => "I DON'T FIND THAT FOLDER. WRITE ALL OF IT, LIKE C:\\NOTES",
        "too_many" => "THAT IS TOO MANY TOOL BOXES. REMOVE ONE FIRST",
        "disk" => "I COULDN'T SAVE IT. IS THE DISK FULL?",
        _ => "THAT DIDN'T WORK",
    });
    render(r.at("mcp"));
    r.on("ok")
}

fn open() {
    set_text("#tlErr", "");
    crate::bind::close_ai();
    body_add(&["tls-open"]);
    spawn(refresh());
}
pub fn close() {
    body_remove(&["tls-open"]);
    clear_timeout(TIMER.get());
}

async fn add() {
    let (what, name, key) = (area("#tlWhat").value(), input("#tlName").value(), input("#tlKey").value());
    SEL.with(|s| s.borrow_mut().clear()); // the new one, which is the last
    let pick = PICK.with(|p| p.borrow().clone());
    let done = if pick.is_empty() { act("mcp_add", vec![json!(what), json!(name), json!(key)]).await } else { act("mcp_ready", vec![json!(pick), json!(key)]).await };
    if done {
        area("#tlWhat").set_value("");
        input("#tlName").set_value("");
        input("#tlKey").set_value("");
    }
}

fn row(e: &web_sys::Element, what: &str) -> Option<String> {
    e.closest(".lr-row").ok().flatten().and_then(|r| data(&r, what))
}
fn choose(name: String) {
    SEL.with(|s| *s.borrow_mut() = name);
    let v = LAST.with(|l| l.borrow().clone());
    render(&v);
}

pub fn bind() {
    on("#aimTools", "click", |_| if !state().on("locked") { open() });
    on("#tlClose", "click", |_| close());
    on("#tlm", "click", |e| if target(&e).is_some_and(|t| t.id() == "tlm") { close() });
    on("#tlAdd", "click", |_| spawn(add()));
    on("#tlPage", "click", |_| { let id = PICK.with(|p| p.borrow().clone()); spawn(async move { call("mcp_page", vec![json!(id)]).await; }) });
    on("#tlReady", "click", |e| {
        let Some(id) = closest(&e, ".lr-chip").and_then(|b| data(&b, "id")) else { return };
        PICK.with(|p| *p.borrow_mut() = id);
        input("#tlKey").set_value(""); // a key is only for the one it was pasted for
        set_text("#tlErr", "");
        let v = LAST.with(|l| l.borrow().clone());
        render(&v);
    });
    on("#tlBoxes", "click", |e| {
        let Some(name) = target(&e).and_then(|t| row(&t, "name")) else { return };
        let Some(b) = closest(&e, "[data-act]") else { return choose(name) };
        match data(&b, "act").as_deref() {
            Some("on") => { let on = b.get_attribute("aria-pressed").as_deref() != Some("true"); spawn(async move { act("mcp_on", vec![json!(name), json!(on)]).await; }) }
            Some("check") => spawn(async move { act("mcp_check", vec![json!(name)]).await; }),
            _ => if sure(&b, "Sure?") { spawn(async move { act("mcp_remove", vec![json!(name)]).await; }) },
        }
    });
    on("#tlTools", "click", |e| {
        let Some(b) = closest(&e, ".tl-ask") else { return };
        let Some(tool) = row(&b, "tool") else { return };
        let (name, yes) = (SEL.with(|s| s.borrow().clone()), b.get_attribute("aria-pressed").as_deref() != Some("true"));
        spawn(async move { act("mcp_allow", vec![json!(name), json!(tool), json!(yes)]).await; });
    });
    on("#tlm", "keydown", |e| {
        e.stop_propagation();
        let key = e.unchecked_ref::<web_sys::KeyboardEvent>().key();
        if key == "Escape" { return close() }
        if key != "Enter" { return }
        let Some(t) = target(&e) else { return };
        if t.tag_name() == "INPUT" { spawn(add()) }
        else if let Some(n) = t.closest("#tlBoxes span").ok().flatten().and_then(|_| row(&t, "name")) { choose(n) }
    });
}
