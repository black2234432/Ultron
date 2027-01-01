//! Drawing the dashboard from `get_state`: clock and week, timers, objectives, reminders, agenda, weather,
//! web searches and activity, the chat, the footer, the chips (voice ID, Spotify, phone, AI) and the music card.
//! Cards that rarely change keep a signature of what they show and are only redrawn when it changes.
use crate::app::{app, mode};
use crate::util::*;
use crate::wake;
use serde_json::Value;

pub fn render_all(s: &Value) {
    render_clock(s);
    crate::lock::render_lock(s);
    render_timers(s);
    render_objectives(s);
    render_reminders(s);
    render_agenda(s);
    render_weather(s);
    render_lists(s);
    render_messages(s.list("messages"));
    render_footer(s);
    crate::prompt::render(s);
    render_guard(s);
    render_music(s);
    render_links(s);
    crate::skin::update(s);
    crate::skin::hands(s);
    crate::face::work(s);
    crate::learn::update(s);
    crate::home::update(s);
    crate::show::update(s);
}

/// Nothing is touched when it already says this: what moves in it goes on, and nothing is drawn again.
pub fn put_html(e: &web_sys::Element, html: &str) {
    if e.inner_html() != html { e.set_inner_html(html) }
}

/// Redraw `sel` only when `sig` changed.
fn changed(sel: &str, sig: &str) -> bool {
    let e = el(sel);
    if data(&e, "sig").as_deref() == Some(sig) {
        return false;
    }
    dataset_set(&e, "sig", sig);
    true
}

// ------------------------------------------------------------------------------------------------- clock, agenda

struct Item {
    ts: f64,
    text: String,
    google: bool,
    all_day: bool,
}

/// Agenda: Google Calendar events (red dot) and Ultron's reminders, in order.
fn agenda_items(s: &Value) -> Vec<Item> {
    let mut items: Vec<Item> = s.at("calendar").list("events").iter()
        .map(|e| Item { ts: e.num("start"), text: e.str("title"), google: true, all_day: e.on("all_day") })
        .chain(s.list("reminders").iter().map(|r| Item { ts: r.num("due"), text: r.str("text"), google: false, all_day: false }))
        .collect();
    items.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    items
}

fn render_clock(s: &Value) {
    let now = s.num("now");
    let d = date(now);
    let (h, m) = (pad(d.get_hours() as i64), pad(d.get_minutes() as i64));
    set_text("#barTime", &format!("{h}:{m}"));
    set_text("#clock", &format!("{} {} {} {} · {h}:{m}", DAYS_EN[d.get_day() as usize], d.get_date(), MONTHS[d.get_month() as usize], d.get_full_year()));
    // the week strip, with a dot on days that have something
    let items = agenda_items(s);
    if !changed("#week", &format!("{}{}", date_key(&d), items.len())) {
        return;
    }
    let days: std::collections::HashSet<String> = items.iter().map(|r| date_key(&date(r.ts))).collect();
    let mut html = String::new();
    for i in 0..7 {
        let x = date(now);
        x.set_date(d.get_date() + i);
        html += &format!("<div class=\"day {} {}\">{}<b>{}</b></div>", if i == 0 { "today" } else { "" },
                         if days.contains(&date_key(&x)) { "has" } else { "" }, DAYS_EN[x.get_day() as usize], x.get_date());
    }
    set_html("#week", &html);
}

fn render_agenda(s: &Value) {
    let items = agenda_items(s);
    let now = s.num("now");
    let sig: String = items.iter().map(|x| format!("{}|{}|{}|{};", x.ts, x.text, x.google, x.all_day)).collect::<String>() + &date(now).get_date().to_string();
    if !changed("#agenda", &sig) {
        return;
    }
    let when = |x: &Item| {
        let l = day_label(x.ts, now);
        if !x.all_day {
            return l;
        }
        if l.starts_with("Today") || l.starts_with("Tomorrow") {
            format!("{} · all day", l.split(' ').next().unwrap_or(""))
        } else if l.len() > 6 && l.as_bytes()[l.len() - 3] == b':' && l.as_bytes()[l.len() - 6] == b' ' {
            l[..l.len() - 6].to_string() // "Fri 00:00" -> "Fri"
        } else {
            l
        }
    };
    let html = if items.is_empty() {
        "<div class=\"empty\">Nothing planned. Say “add dentist tomorrow at 15:00 to my calendar”.</div>".to_string()
    } else {
        items.iter().take(6).map(|x| format!("<div class=\"row\"><span>{}</span><b>{}{}</b></div>", when(x),
            if x.google { "<i class=\"agenda-g\" title=\"Google Calendar\"></i>" } else { "" }, esc(&x.text))).collect()
    };
    set_html("#agenda", &html);
}

// ------------------------------------------------------------------------------------------------- timers, objectives, reminders

fn render_timers(s: &Value) {
    let ts = s.list("timers");
    let (big, bar) = (el("#timerBig"), el("#timerBar"));
    if let Some(t) = ts.first() {
        big.set_text_content(Some(&mmss(t.num("remaining"))));
        toggle(&big, "idle", false);
        let total = t.num("total");
        let done = if total > 0.0 { 100.0 * (1.0 - t.num("remaining") / total) } else { 0.0 };
        style(&bar, "width", &format!("{done}%"));
        set_html("#timerInfo", &format!("<span>{}</span><span>ends {} <button class=\"x\" style=\"opacity:1\" data-cancel=\"{}\">✕</button></span>",
            esc(&t.str("label")), hhmm(s.num("now") + t.num("remaining")), t.str("id")));
        set_text("#barTimer", &mmss(t.num("remaining")));
    } else {
        big.set_text_content(Some("00:00"));
        toggle(&big, "idle", true);
        style(&bar, "width", "0%");
        set_html("#timerInfo", "<span>No timer running</span><span></span>");
        set_text("#barTimer", "");
    }
    let rest: String = ts.iter().skip(1).map(|t| format!(
        "<div class=\"row\"><span>{}</span><span><b>{}</b> <button class=\"x\" data-cancel=\"{}\">✕</button></span></div>",
        esc(&t.str("label")), mmss(t.num("remaining")), t.str("id"))).collect();
    set_html("#timerList", &rest);
}

fn render_objectives(s: &Value) {
    let os = s.list("objectives");
    if !changed("#objectives", &s.at("objectives").to_string()) {
        return;
    }
    let html = if os.is_empty() {
        "<div class=\"empty\">No objectives yet. Type one below, or say “Ultron, add objective…”.</div>".to_string()
    } else {
        os.iter().map(|o| format!("<div class=\"row obj {}\" data-obj=\"{id}\"><span class=\"check\"></span><span class=\"txt\">{}</span><button class=\"x\" data-del-obj=\"{id}\">✕</button></div>",
            if o.on("done") { "done" } else { "" }, esc(&o.str("text")), id = o.str("id"))).collect()
    };
    set_html("#objectives", &html);
    let done = os.iter().filter(|o| o.on("done")).count();
    set_style("#objBar", "width", &if os.is_empty() { "0%".into() } else { format!("{}%", 100.0 * done as f64 / os.len() as f64) });
    set_text("#objCount", &if os.is_empty() { String::new() } else { format!("{done} / {}", os.len()) });
}

fn render_reminders(s: &Value) {
    let rs = s.list("reminders");
    if !changed("#reminders", &format!("{}{}", s.at("reminders"), date(s.num("now")).get_date())) {
        return;
    }
    let html = if rs.is_empty() {
        "<div class=\"empty\">No reminders. Try “remind me at 18:30 to call mom”.</div>".to_string()
    } else {
        rs.iter().map(|r| format!("<div class=\"row\"><span>{}</span><span><b>{}</b> <button class=\"x\" data-del-rem=\"{}\">✕</button></span></div>",
            day_label(r.num("due"), s.num("now")), esc(&r.str("text")), r.str("id"))).collect()
    };
    set_html("#reminders", &html);
}

// ------------------------------------------------------------------------------------------------- weather, searches, activity

fn render_weather(s: &Value) {
    let w = s.at("weather");
    if !changed("#weather", &format!("{}{}", w.at("cities"), w.str("error"))) {
        return;
    }
    let cities = w.list("cities");
    if cities.is_empty() {
        set_html("#weather", &format!("<div class=\"empty\">{}</div>",
            if w.on("error") { "Weather unavailable (offline?). Retrying…" } else { "Loading weather…" }));
        return;
    }
    let html: String = cities.iter().map(|c| format!(
        "\n    <div class=\"city\"><div><div class=\"n\">{}</div><div class=\"t\">{}°</div></div>\n    <div class=\"d\">{}<br>Wind {} km/h · {}%<br>Tomorrow {}° / {}°</div></div>",
        esc(&c.str("name").to_uppercase()), c.str("temp"), esc(&c.str("desc_en")), c.str("wind"), c.str("humidity"),
        c.str("tomorrow_min"), c.str("tomorrow_max"))).collect();
    set_html("#weather", &html);
}

fn render_lists(s: &Value) {
    let (searches, activity) = (s.list("searches"), s.list("activity"));
    let busy_now = searches.iter().any(|x| matches!(x.str("status").as_str(), "searching" | "reading"));
    if busy_now != body_has("searching") {
        body_toggle("searching", busy_now);
        crate::talk::set_orb_label("");
        if mode() == "bar" && !app().listening.get() {
            set_bar_status(if busy_now { "Searching the web…" } else { "" });
        }
    }
    let open: Vec<i64> = { let mut v: Vec<i64> = app().open_searches.borrow().iter().copied().collect(); v.sort(); v };
    if !changed("#searches", &format!("{}{}{:?}", s.at("searches"), s.at("activity"), open)) {
        return;
    }
    set_html("#searches", &if searches.is_empty() {
        "<div class=\"empty\">Say “Ultron, search …” or type below: he reads you the answer.</div>".to_string()
    } else {
        searches.iter().map(search_item).collect()
    });
    set_html("#activity", &if activity.is_empty() {
        "<div class=\"empty\">Opened apps, phone messages and security events appear here.</div>".to_string()
    } else {
        activity.iter().map(|x| format!("<div class=\"row\"><span>{}</span><span>{}</span></div>", esc(&x.str("text")), hhmm(x.num("ts")))).collect()
    });
}

fn search_item(x: &Value) -> String {
    let n = x.list("sources").len();
    let status = x.str("status");
    let body = match status.as_str() {
        "searching" => "<span class=\"srch-wait\">Searching the web…</span>".to_string(),
        "reading" => format!("<span class=\"srch-wait\">Reading {n} source{}…</span>", if n == 1 { "" } else { "s" }),
        _ => esc(&x.str("answer")),
    };
    let src: String = x.list("sources").iter().take(4).map(|r| format!(
        "<button type=\"button\" class=\"srch-src\" data-src=\"{}\" title=\"{}\">{}</button>", esc(&r.str("url")), esc(&r.str("title")), esc(&r.str("source")))).collect();
    let open = app().open_searches.borrow().contains(&(x.num("id") as i64));
    format!("<div class=\"srch {} {}\" data-sid=\"{}\">\n    <div class=\"srch-q\"><b>{}</b><span>{}</span></div>\n    <div class=\"srch-a\">{body}</div>{}</div>",
        esc(&status), if open { "open" } else { "" }, x.str("id"), esc(&x.str("text")), hhmm(x.num("ts")),
        if !src.is_empty() && status == "done" { format!("<div class=\"srch-links\">{src}</div>") } else { String::new() })
}

// ------------------------------------------------------------------------------------------------- chat

pub fn render_messages(msgs: &[Value]) {
    let a = app();
    let chat = el("#messages");
    let mut added = false;
    for m in msgs {
        let id = m.num("id");
        let fresh = a.last_msg_id.get() > 0.0; // not the old ones, when the window opens
        a.last_msg_id.set(a.last_msg_id.get().max(id));
        if !a.shown.borrow_mut().insert(id as i64) {
            continue;
        }
        if fresh && ["phone", "watch"].contains(&m.str("source").as_str()) {
            crate::face::about("phone");
        }
        let who = if m.str("role") == "user" {
            format!("You · {}", match m.str("source").as_str() { "voice" => "🎙 voice", "phone" => "📱 phone", "watch" => "⌚ watch", _ => "⌨ typed" })
        } else {
            "Ultron".to_string()
        };
        let Ok(bubble) = doc().create_element("div") else { continue };
        bubble.set_class_name(&format!("msg {}", if m.str("role") == "user" { "user" } else { "ultron" }));
        bubble.set_inner_html(&format!("<small>{who} · {}</small>{}{}", hhmm(m.num("ts")), crate::code::html(&m.str("text")),
            if m.on("action") { format!("<div class=\"act\">action: {}</div>", esc(&m.str("action"))) } else { String::new() }));
        if m.str("role") == "user" && !["phone", "watch"].contains(&m.str("source").as_str()) {
            // the bubble shown the moment you pressed Enter: this is the same message, now saved
            if let Some(now) = chat.query_selector(".msg.now").ok().flatten() {
                now.remove();
                style(&bubble, "animation", "none");
            }
        }
        let typing = chat.query_selector(".typing").ok().flatten();
        let _ = chat.insert_before(&bubble, typing.as_ref().map(|t| t.unchecked_ref::<web_sys::Node>()));
        added = true;
    }
    while chat.children().length() > 120 {
        if let Some(first) = chat.first_child() {
            let _ = chat.remove_child(&first);
        }
    }
    if added {
        scroll_chat();
    }
}

use wasm_bindgen::JsCast;

pub fn scroll_chat() {
    let b = el("#messages");
    b.set_scroll_top(b.scroll_height());
}

// ------------------------------------------------------------------------------------------------- footer, chips

const AI_LABEL: [(&str, &str); 4] = [("chatgpt", "ChatGPT"), ("claude", "Claude"), ("grok", "Grok"), ("local", "This PC")];

pub fn ai_label(id: &str) -> String {
    AI_LABEL.iter().find(|(k, _)| *k == id).map(|(_, v)| v.to_string()).unwrap_or_else(|| id.to_string())
}

fn render_footer(s: &Value) {
    let sys = s.at("system");
    let round = sys.at("around");
    let battery = round.opt_num("battery");
    let mut now: Vec<String> = vec![];
    if round.on("offline") { now.push("no network".into()) }
    if let Some(p) = battery { now.push(format!("battery {}%", p as i64)) }
    if round.on("tight") { now.push("little memory".into()) }
    set_text("#ftAround", &now.join(" · "));
    let _ = el("#ftAround").toggle_attribute_with_force("hidden", now.is_empty());
    let _ = body().class_list().toggle_with_force("saving", battery.is_some());
    let _ = body().class_list().toggle_with_force("lowbat", round.on("low"));
    set_text("#ftSys", &match sys.opt_num("cpu") {
        Some(cpu) => format!("CPU {}% · RAM {}/{} GB", cpu.round() as i64, sys.str("ram_used"), sys.str("ram_total")),
        None => "CPU — · RAM —".into(),
    });
    let _ = body().class_list().toggle_with_force("calm", sys.on("calm"));
    let _ = body().class_list().toggle_with_force("game", sys.on("game"));
    let b = s.at("brain");
    let status = b.str("status");
    let label = match status.as_str() {
        "ready" => b.str("model"),
        "loading" if s.at("home").on("away") => format!("{} thinks for this PC", s.at("home").str("away")),
        "loading" => "brain loading…".into(),
        "asleep" => "brain resting · wakes when you ask".into(),
        "not_installed" => "brain not installed · run setup".into(),
        "error" => "brain error".into(),
        "idle" => "brain idle".into(),
        _ => status.clone(),
    };
    let label = match b.at("gemma").opt_num("percent") {
        Some(p) => format!("{label} · Gemma {}%", js_num(p)),
        None => match b.at("coder").opt_num("percent") {
            Some(p) => format!("{label} · Coding {}%", js_num(p)),
            None => label,
        },
    };
    if body_has("setm-open") {
        crate::bind::gemma_info(b.at("gemma"));
        crate::bind::coder_info(b.at("coder"));
    }
    let source = b.str("source");
    let said = if !source.is_empty() && source != "local" { format!(" · last answer {}", ai_label(&source)) } else if s.at("home").on("helped") { format!(" · last answer {}", s.at("home").str("helped")) } else { String::new() };
    let next = b.str("next");
    let on = status == "ready" || s.at("home").on("away") || (!next.is_empty() && next != "local");
    set_html("#ftBrain", &format!("<i class=\"dot {}\"></i>{}{} · {} memories", if on { "" } else { "dim" }, esc(&label), esc(&said),
        js_num(s.num("memory_count"))));
    render_ai_chip(s);
    let v = s.at("voice");
    let vl = match v.str("status").as_str() {
        "ready" => "Deep voice · FR + EN",
        "loading" => "Voice loading…",
        "not_installed" => "Deep voice not installed · run setup",
        "error" => "Voice error",
        "off" => "Voice off",
        "idle" => "Voice idle",
        _ => "Voice —",
    };
    set_html("#ftVoice", &format!("<i class=\"dot {}\"></i>{}", if v.str("status") == "ready" { "" } else { "dim" }, esc(vl)));
    let _ = el("#ftVoice").set_attribute("title", &v.str("error"));
    let ears = s.at("listen");
    let el_txt = match ears.str("status").as_str() {
        "ready" => format!("Ears · Whisper {} · FR + EN", ears.str("model")),
        "loading" => "Ears loading…".into(),
        "not_installed" => "Voice input not installed".into(),
        "error" => "Microphone / ears error".into(),
        "off" => "Voice input off".into(),
        "idle" => "Ears idle".into(),
        _ => "Ears —".into(),
    };
    let wake = if s.at("guard").str("status") == "ready" { " · say “Ultron”" } else { "" };
    set_html("#ftEars", &format!("<i class=\"dot {}\"></i>{}", if ears.str("status") == "ready" { "" } else { "dim" }, esc(&(el_txt + wake))));
    let _ = el("#ftEars").set_attribute("title", &ears.str("error"));
}

/// The AI chip: who answers next (ChatGPT, Claude or this PC).
fn render_ai_chip(s: &Value) {
    let b = s.at("brain");
    let next = if b.on("next") { b.str("next") } else { "local".into() };
    let away = s.at("home").str("thinker");
    let away = if next == "local" { away } else { String::new() };
    let ok = next != "local" || b.str("status") == "ready" || !away.is_empty();
    let html = format!("<i class=\"dot {}\"></i>AI · {}", if ok { "" } else { "dim" }, esc(&if away.is_empty() { ai_label(&next) } else { away.clone() }));
    let chip = el("#chipAi");
    put_html(&chip, &html);
    let _ = chip.set_attribute("title", &if !away.is_empty() {
        format!("{away}, your other PC, answers. If it goes off, this PC does.")
    } else if next == "local" {
        "The brain on this PC answers. Click to add ChatGPT or Claude.".to_string()
    } else {
        format!("{} answers. If it can't, the next AI in the list does.", ai_label(&next))
    });
}

fn render_guard(s: &Value) {
    crate::faceid::render(s);
    let g = s.at("guard");
    let (txt, on, setup) = match g.str("status").as_str() {
        "off" => ("Voice ID · off", false, false),
        "not_installed" => ("Voice ID · not installed", false, false),
        "loading" | "idle" => ("Voice ID · loading", false, false),
        "error" | "mic_error" => ("Voice ID · mic error", false, false),
        _ if !g.on("enrolled") => ("Voice ID · set up", false, true),
        _ => ("Voice ID · on", true, false),
    };
    let chip = el("#chipVoice");
    put_html(&chip, &format!("<i class=\"dot {}\"></i>{}", if on { "" } else { "dim" }, esc(txt)));
    toggle(&chip, "setup", setup);
    let _ = chip.set_attribute("title", &if g.on("error") { g.str("error") } else { "Set up or test your voice ID".into() });
    let a = app();
    let status = text("#barStatus");
    if mode() == "bar" && s.on("locked") && s.str("lock_reason") != "face" && !a.listening.get() && !a.busy.get() && status.is_empty() {
        set_bar_status(if s.str("lock_reason") == "strikes" { "Locked · PIN" } else { "Locked · say “Ultron”" });
    }
    if mode() == "bar" && (!s.on("locked") || s.str("lock_reason") == "face") && (status.starts_with("Locked") || status.starts_with("Unknown voice")) {
        set_bar_status("");
    }
}

fn render_music(s: &Value) {
    let (m, v, np) = (s.at("music"), s.at("volume"), el("#np"));
    let connected = m.on("connected");
    let chip = el("#chipSpotify");
    put_html(&chip, &format!("<i class=\"dot {}\"></i>Spotify · {}", if connected { "" } else { "dim" }, if connected { "on" } else { "connect" }));
    toggle(&chip, "setup", !connected);
    toggle(&np, "off", !connected);
    toggle(&np, "playing", m.on("playing"));
    let (title, sub) = if !connected {
        ("Spotify".to_string(), "Not connected · click to connect · media keys work".to_string())
    } else if !m.on("track") {
        ("Nothing playing".to_string(), "Say “Ultron, play my Focus playlist”".to_string())
    } else {
        (m.str("track"), [m.str("artist"), m.str("device")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "))
    };
    set_text("#npTitle", &title);
    set_text("#npSub", &sub);
    let art = el("#npArt");
    let url = if connected && m.str("art").starts_with("https://") { m.str("art") } else { String::new() };
    if data(&art, "url").unwrap_or_default() != url {
        dataset_set(&art, "url", &url);
        style(&art, "background-image", &if url.is_empty() { String::new() } else { format!("url(\"{}\")", url.replace(['"', '\\'], "")) });
        toggle(&art, "has-art", !url.is_empty());
    }
    let duration = m.num("duration");
    set_style("#npProg", "width", &if connected && duration > 0.0 { format!("{}%", (m.num("progress") / duration * 100.0).min(100.0)) } else { "0".into() });
    let level = v.opt_num("level");
    wake::set_disabled(level.is_none());
    toggle(&np, "muted", v.on("muted"));
    let a = app();
    if let Some(l) = level {
        if !wake::dragging() && a.vol_timer.get() == 0 {
            wake::set(l);
        }
    }
    set_text("#npPct", &match level {
        Some(_) if v.on("muted") => "mute".into(),
        Some(l) => format!("{}%", js_num(if wake::dragging() { wake::value() } else { l })),
        None => "--".into(),
    });
}

fn render_links(s: &Value) {
    let (ph, cal) = (s.at("phone"), s.at("calendar"));
    let connected = ph.on("connected");
    let problem = ph.str("problem");
    let ph_txt = if !connected { "connect" } else if problem == "offline" { "offline" } else if !problem.is_empty() { "check" } else { "on" };
    let ph_html = format!("<i class=\"dot {}\"></i>Phone · {ph_txt}", if connected && problem.is_empty() { "" } else { "dim" });
    let chip = el("#chipPhone");
    put_html(&chip, &ph_html);
    toggle(&chip, "setup", !connected);
    let tag = el("#calTag");
    let cp = cal.str("problem");
    let txt = if !cal.on("connected") { "Google · connect" } else if cp == "auth" { "Google · sign in again" }
        else if cp == "api_disabled" { "Google · API off" } else if cp == "offline" { "Google · offline" } else { "Google · synced" };
    if tag.text_content().unwrap_or_default() != txt {
        tag.set_text_content(Some(txt));
    }
    toggle(&tag, "setup", !cal.on("connected"));
    toggle(&tag, "warn", cal.on("connected") && !cp.is_empty());
}

// ------------------------------------------------------------------------------------------------- the bar, waves

pub fn set_bar_status(t: &str) {
    set_text("#barStatus", t);
}

pub fn build_waves() {
    for id in ["#waveL", "#waveR"] {
        set_html(id, &"<i></i>".repeat(14));
    }
}

/// The small wave bars beside the orb: calm when idle, following the sound while someone talks.
/// Their heights now, and where they are going; `new`: somewhere else from now on.
pub fn animate_waves(bars: &mut Vec<(f64, f64)>, new: bool) {
    let a = app();
    let listening = a.listening.get();
    let active = body_has("speaking") || body_has("thinking") || listening;
    let amp = if a.following.get() || listening { 3.0 + a.voice_level.get() * 26.0 } else { 20.0 };
    let now = now_ms();
    if mode() == "full" {
        let all = all(".wave i");
        bars.resize(all.len(), (4.0, 4.0));
        for (n, (i, (h, to))) in all.iter().zip(bars).enumerate() {
            if !active { *to = 4.0 + (now / 600.0 + n as f64 * 0.6).sin().abs() * 5.0 } else if new { *to = 4.0 + random() * amp }
            *h += (*to - *h) * 0.5;
            style(i, "height", &format!("{h:.1}px"));
        }
    }
    // the small ones in the top bar, each at its own moment
    if mode() == "bar" {
        for (i, late) in all("#barWave i").iter().zip([0.0, 0.2, 0.5, 0.8, 0.3, 0.65]) {
            let h = 10.5 - 5.5 * ((now / 1000.0 + late) / 1.4 * std::f64::consts::TAU).cos();
            style(i, "height", &format!("{h:.1}px"));
        }
    }
}
