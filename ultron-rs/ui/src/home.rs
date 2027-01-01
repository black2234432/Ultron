//! The Home window (the button with the house): the owner's linked PCs, the power they lend each other, and the devices
//! Ultron may use. Everything it shows comes from `home_get` (ultron-rs/core/src/home.rs).
use crate::app::{app, call, state};
use crate::learn::{put, sure};
use crate::talk::toast;
use crate::util::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::JsCast;

thread_local! {
    /// the row that asks for something (a code, a token, a new name): its id
    static ASKING: RefCell<String> = const { RefCell::new(String::new()) };
    static LAST: RefCell<Value> = const { RefCell::new(Value::Null) };
}

/// The button at the top glows while the home is on.
pub fn update(s: &Value) {
    let h = s.at("home");
    let b = el("#btnHome");
    toggle(&b, "on", h.on("on"));
    let on = h.list("pcs").iter().filter(|p| p.on("on")).count();
    let title = if h.on("on") { format!("Home · {on} other PC{} on", if on == 1 { "" } else { "s" }) } else { "Home · Maison".into() };
    if b.get_attribute("title").as_deref() != Some(&title) {
        let _ = b.set_attribute("title", &title);
    }
}

fn row(id: &str, live: bool, name: &str, small: &str, right: &str) -> String {
    format!("<div class=\"lr-row{}\" data-id=\"{}\"><i></i><span><b>{}</b><small>{}</small></span>{right}</div>", if live { "" } else { " off" }, esc(id), esc(name), esc(small))
}
fn ask(id: &str, kind: &str, hint: &str, value: &str) -> String {
    format!("<div class=\"lr-row hm-ask\" data-id=\"{}\"><input class=\"sp-input\" data-ask=\"{kind}\" maxlength=\"{}\" placeholder=\"{hint}\" value=\"{}\" autocomplete=\"off\" spellcheck=\"false\"><button type=\"button\" class=\"lr-x\" data-act=\"never\" title=\"Cancel\">✕</button></div>",
        esc(id), if kind == "token" { 400 } else { 60 }, esc(value))
}

fn render(v: &Value) {
    if !v.is_object() {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = v.clone());
    let set = v.at("settings");
    let on = v.on("on");
    toggle(&el("#hmmCard"), "hm-off", !on);
    let main = el("#hmOn");
    toggle(&main, "on", on);
    let _ = main.set_attribute("aria-pressed", if on { "true" } else { "false" });
    set_text("#hmName", &if on { format!("This PC is \"{}\"", v.str("name")) } else { "Home is off".into() });
    set_text("#hmNote", if v.str("problem") == "look" { "I can't look around on this network. Type the address of a PC or a device instead." }
        else if v.on("problem") { "I couldn't open the door for your other PCs. Is a firewall blocking Ultron?" }
        else if v.on("play") { "" } else if on { "Only your home network is used. Nothing goes to the internet." }
        else if os() == Os::Linux { "Switch it on to link your PCs and to see your lights and plugs." }
        else { "Switch it on to link your PCs and to see your lights and plugs. If the computer asks, allow Ultron on private networks." });

    // a game runs here: who does how much
    let p = v.at("play");
    let cores = |n: f64| format!("{} core{}", js_num(n), if n == 1.0 { "" } else { "s" });
    toggle(&el("#hmPlay"), "on", p.is_object());
    if p.is_object() {
        let (theirs, mine) = (if p.on("with") { p.num("theirs") } else { 0.0 }, p.num("mine"));
        set_text("#hmPlayWhat", &format!("{} has this PC", p.str("game")));
        set_text("#hmPlayWho", &if p.on("with") { format!("{} thinks and listens with {}. I take {} here at most, less when the game needs it.", p.str("with"), cores(theirs), cores(mine)) }
            else { "Your other PC doesn't answer.".into() });
        let _ = el("#hmPlayBar").unchecked_ref::<web_sys::HtmlElement>().style().set_property("--there", &format!("{}%", js_num((theirs / (theirs + mine).max(1.0) * 100.0).round())));
    }

    let asking = ASKING.with(|a| a.borrow().clone());
    // somebody is typing in a list: leave it alone
    let typing = |sel: &str| doc().active_element().is_some_and(|e| e.tag_name() == "INPUT" && e.closest(sel).ok().flatten().is_some());

    if !typing("#hmPcs") {
        let mut pcs: String = v.list("pcs").iter().map(|p| {
            let small = if !p.on("on") { "off".into() } else if p.on("gaming") { "a game runs there: I leave it alone".into() } else {
                let lend = match p.str("lend").as_str() { "full" => "lends all its power", "little" => "lends a little power", _ => "lends no power" };
                format!("{}{}", if p.on("thinks") { "thinks for this PC now" } else { lend }, if set.on("home_sync") && !p.on("shares") { if p.on("cloud") { " · not shared: it uses an online AI" } else { " · doesn't share" } } else { "" })
            };
            row(&p.str("id"), p.on("on"), &p.str("name"), &small, "<button class=\"lr-x\" type=\"button\" data-act=\"unlink\" title=\"Unlink it\">✕</button>")
        }).collect();
        for p in v.list("near") {
            let id = p.str("id");
            pcs += &row(&id, false, &p.str("name"), "found, not linked", "<button class=\"lr-chip\" type=\"button\" data-act=\"link\">Link</button>");
            if asking == id { pcs += &ask(&id, "code", "The 6 digits shown on that PC", "") }
        }
        put("#hmPcs", if pcs.is_empty() { "<p class=\"lr-none\">No other PC yet. Start Ultron on it, switch its Home on, and it appears here.</p>".into() } else { pcs });
    }
    let code = v.at("code");
    let shown = code.str("code");
    set_text("#hmCode", &if shown.len() == 6 { format!("{} {}", &shown[..3], &shown[3..]) } else { String::new() });
    set_text("#hmCodeNote", &if shown.is_empty() { String::new() } else { format!("Type it on your other PC. Good for {}.", wait(code.num("left"))) });
    set_text("#hmShow", if shown.is_empty() { "Show a code" } else { "Hide the code" });

    // the watches, and the address one opens the first time
    let w = v.at("watch");
    let add = w.at("code");
    toggle(&el("#hmmCard"), "hm-w", add.is_object());
    put("#hmWatches", w.list("list").iter().map(|d| row(&d.str("id"), true, &d.str("name"), "may talk to him at home", "<button class=\"lr-x\" type=\"button\" data-act=\"forget\" title=\"Remove it\">✕</button>")).collect());
    set_text("#hmWatch", if add.is_object() { "Hide" } else { "Add a watch" });
    if add.is_object() {
        let q = add.at("qr");
        put("#hmQr", if q.is_object() { format!("<svg viewBox=\"-3 -3 {0} {0}\" role=\"img\" aria-label=\"Address for your phone's camera\"><path d=\"{1}\"/></svg>", js_num(q.num("n") + 6.0), esc(&q.str("d"))) } else { String::new() });
        let code = add.str("code");
        set_text("#hmAt", &if add.str("at").is_empty() { "This PC isn't on a network".into() } else { add.str("at") });
        set_text("#hmWCode", &if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { String::new() });
        set_text("#hmWLeft", &format!("Good for {}.", wait(add.num("left"))));
    }

    if !typing("#hmDevices") {
        let mut html: String = v.list("devices").iter().map(|d| {
            let (id, st) = (d.str("id"), d.at("state"));
            if asking == id { return ask(&id, "name", "Its name", &d.str("name")) }
            let on = st.on("on");
            let blind = d.str("kind") == "blind";
            let small = if st.is_null() { d.str("kind") } else if !st.on("online") { "doesn't answer".into() } else {
                let word = match (blind, on) { (true, true) => "open", (true, false) => "closed", (_, true) => "on", _ => "off" };
                match st.opt_num("level").filter(|_| on) { Some(l) => format!("{word} · {}%", js_num(l)), None => word.into() }
            };
            let dim = if d.on("dims") && on { format!("<input type=\"range\" min=\"1\" max=\"100\" value=\"{}\" data-act=\"level\" aria-label=\"Level\">", js_num(st.opt_num("level").unwrap_or(100.0))) } else { String::new() };
            row(&id, st.is_null() || st.on("online"), &d.str("name"), &small, &format!("{dim}<button type=\"button\" class=\"switch{}\" data-act=\"flip\" aria-pressed=\"{on}\" title=\"On or off\"></button><button class=\"lr-x\" type=\"button\" data-act=\"rename\" title=\"Rename\">✎</button><button class=\"lr-x\" type=\"button\" data-act=\"forget\" title=\"Forget it\">✕</button>", if on { " on" } else { "" }))
        }).collect();
        let seen: Vec<&Value> = v.list("seen").iter().filter(|d| !d.on("used")).collect();
        if !seen.is_empty() { html += "<h5>Seen on your network</h5>" }
        for d in seen {
            let id = d.str("id");
            let can = d.on("can");
            html += &row(&id, false, &d.str("name"), &if can { d.str("what") } else { format!("{} · I can't control it", d.str("what")) }, if can { "<button class=\"lr-chip\" type=\"button\" data-act=\"allow\">Allow</button>" } else { "" });
            if asking == id { html += &ask(&id, "token", "Long-lived access token (your profile in Home Assistant)", "") }
        }
        put("#hmDevices", if html.is_empty() { "<p class=\"lr-none\">Nothing seen yet. Philips Hue, Shelly, WLED, Tasmota and Home Assistant work with me.</p>".into() } else { html });
    }

    for i in all("#hmm [data-key]") {
        if doc().active_element().as_ref() == Some(&i) { continue }
        let val = set.at(&data(&i, "key").unwrap_or_default());
        if let Some(s) = i.dyn_ref::<web_sys::HtmlSelectElement>() { s.set_value(&js_string(val)) } else { i.unchecked_ref::<web_sys::HtmlInputElement>().set_checked(truthy(val)) }
    }
}

async fn refresh() {
    if !body_has("hom-open") {
        return;
    }
    render(call("home_get", vec![]).await.at("home"));
    clear_timeout(app().home_timer.get());
    app().home_timer.set(timeout(2000, || spawn(refresh())));
}

pub fn close() {
    body_remove(&["hom-open"]);
    clear_timeout(app().home_timer.get());
    ask_for("");
}
fn ask_for(id: &str) {
    ASKING.with(|a| *a.borrow_mut() = id.into());
}
/// Shows the row that asks, and puts the cursor in it.
fn show_ask(id: &str) {
    ask_for(id);
    let v = LAST.with(|l| l.borrow().clone());
    render(&v);
    if !id.is_empty() { focus("#hmm [data-ask]") }
}

async fn act(method: &'static str, args: Vec<Value>) -> Value {
    let r = call(method, args).await;
    set_text("#hmErr", match r.str("error").as_str() {
        "" => "",
        "wrong_code" => "THAT ISN'T THE CODE",
        "no_code" => "FIRST CLICK \"SHOW A CODE\" ON THE OTHER PC",
        "press_button" => "PRESS THE ROUND BUTTON ON THE HUE BRIDGE, THEN CLICK ALLOW AGAIN WITHIN 30 SECONDS",
        "token" => "HOME ASSISTANT NEEDS A TOKEN (IN ITS PROFILE PAGE, UNDER SECURITY)",
        "password" => "THIS DEVICE HAS A PASSWORD, OR NO LONGER KNOWS ME. ALLOW IT AGAIN",
        "no_answer" => "NO ANSWER. IS IT ON, AND ON THIS NETWORK?",
        "nothing" => "I FOUND NOTHING TO CONTROL IN IT",
        "bad_address" => "I NEED AN ADDRESS AT HOME, LIKE 192.168.1.20",
        "same_pc" => "THAT IS THIS PC",
        "off" => "SWITCH HOME ON FIRST",
        _ => "THAT DIDN'T WORK",
    });
    render(r.at("home"));
    r
}
async fn set(key: String, value: Value) {
    let r = call("settings_set", vec![json!(key), value]).await;
    set_text("#hmErr", if r.str("error").is_empty() { "" } else { "THAT DIDN'T WORK" });
    refresh().await;
}

fn id_of(e: &web_sys::Element) -> String {
    e.closest(".lr-row").ok().flatten().and_then(|r| data(&r, "id")).unwrap_or_default()
}

/// Enter in one of the small fields.
async fn answer(kind: String, id: String, text: String) {
    ask_for("");
    let _ = doc().active_element().map(|e| e.unchecked_into::<web_sys::HtmlElement>().blur());
    let r = match kind.as_str() {
        "code" => act("home_link", vec![json!(id), json!(text)]).await,
        "token" => act("home_allow", vec![json!(id), json!(text)]).await,
        _ => act("home_name", vec![json!(id), json!(text)]).await,
    };
    match kind.as_str() {
        "code" if r.on("ok") => toast("Your PCs are linked, sir."),
        "token" if r.on("ok") => added(&r),
        "code" | "token" => show_ask(&id),
        _ => {}
    }
}
fn added(r: &Value) {
    let n = r.num("added");
    toast(&format!("{n} device{} added, sir. Say \"turn on\" and its name.", if n == 1.0 { "" } else { "s" }));
}

pub fn bind() {
    on("#btnHome", "click", |_| {
        if !state().on("locked") {
            set_text("#hmErr", "");
            body_add(&["hom-open"]);
            spawn(refresh());
        }
    });
    on("#hmClose", "click", |_| close());
    on("#hmm", "click", |e| if target(&e).is_some_and(|t| t.id() == "hmm") { close() });
    on("#hmOn", "click", |_| {
        let to = !has(&el("#hmOn"), "on");
        spawn(set("home_on".into(), json!(to)));
    });
    on("#hmShow", "click", |_| {
        let shown = !text("#hmCode").is_empty();
        spawn(async move { act(if shown { "home_code_stop" } else { "home_code" }, vec![]).await; });
    });
    on("#hmWatch", "click", |_| {
        let shown = has(&el("#hmmCard"), "hm-w");
        spawn(async move { act(if shown { "home_watch_stop" } else { "home_watch_code" }, vec![]).await; });
    });
    on("#hmWatches", "click", |e| {
        let Some(b) = closest(&e, "[data-act]") else { return };
        let id = id_of(&b);
        if sure(&b, "Sure?") { spawn(async move { act("home_watch_forget", vec![json!(id)]).await; }) }
    });
    on("#hmPcs", "click", |e| {
        let Some(b) = closest(&e, "[data-act]") else { return };
        let id = id_of(&b);
        match data(&b, "act").as_deref() {
            Some("link") => show_ask(&id),
            Some("never") => show_ask(""),
            Some("unlink") => if sure(&b, "Sure?") { spawn(async move { act("home_unlink", vec![json!(id)]).await; }) },
            _ => {}
        }
    });
    on("#hmDevices", "click", |e| {
        let Some(b) = closest(&e, "[data-act]") else { return };
        let id = id_of(&b);
        match data(&b, "act").as_deref() {
            Some("flip") => {
                let to = !has(&b, "on");
                spawn(async move { act("home_do", vec![json!(id), json!(to)]).await; });
            }
            Some("rename") => show_ask(&id),
            Some("never") => show_ask(""),
            Some("forget") => if sure(&b, "Sure?") { spawn(async move { act("home_forget", vec![json!(id)]).await; }) },
            Some("allow") => spawn(async move {
                set_text("#hmErr", "ASKING IT…");
                let r = act("home_allow", vec![json!(id), json!("")]).await;
                if r.on("ok") { added(&r) } else if r.str("error") == "token" { show_ask(&id) }
            }),
            _ => {}
        }
    });
    on("#hmDevices", "change", |e| {
        let Some(b) = closest(&e, "[data-act=level]") else { return };
        let (id, to) = (id_of(&b), b.unchecked_ref::<web_sys::HtmlInputElement>().value().parse::<i64>().unwrap_or(100));
        let _ = b.unchecked_ref::<web_sys::HtmlElement>().blur();
        spawn(async move { act("home_do", vec![json!(id), json!(to)]).await; });
    });
    on("#hmm", "keydown", |e| {
        e.stop_propagation();
        let key = e.unchecked_ref::<web_sys::KeyboardEvent>().key();
        let Some(i) = target(&e).filter(|t| t.tag_name() == "INPUT") else {
            if key == "Escape" { close() }
            return;
        };
        let asked = data(&i, "ask");
        let value = i.unchecked_ref::<web_sys::HtmlInputElement>().value().trim().to_string();
        if key == "Escape" {
            if asked.is_some() {
                let _ = i.unchecked_ref::<web_sys::HtmlElement>().blur();
                show_ask("");
            } else { close() }
        } else if key == "Enter" && !value.is_empty() {
            if let Some(kind) = asked {
                e.prevent_default();
                spawn(answer(kind, id_of(&i), value));
            } else if i.id() == "hmAddr" {
                e.prevent_default();
                set_text("#hmErr", "LOOKING…");
                spawn(async move { if act("home_add", vec![json!(value)]).await.on("ok") { input("#hmAddr").set_value("") } });
            }
        }
    });
    on_each("#hmm [data-key]", "change", |i, _| {
        let value = match i.dyn_ref::<web_sys::HtmlSelectElement>() { Some(s) => json!(s.value()), None => json!(i.unchecked_ref::<web_sys::HtmlInputElement>().checked()) };
        spawn(set(data(&i, "key").unwrap_or_default(), value));
    });
}
