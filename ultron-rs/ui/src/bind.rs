//! Buttons, keys and the windows that open over the dashboard: voice ID, Spotify, phone (Telegram),
//! Google Calendar, the AI list (ChatGPT, then Claude, then Grok, then this PC) and the settings.
use crate::app::{app, call, call_later, collapse, expand, mode, state, tick, Setup};
use crate::render::ai_label;
use crate::talk::{beep, listen, send, speak, stop_speaking, toast};
use crate::util::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use web_sys::{Event, KeyboardEvent};

fn locked() -> bool {
    state().on("locked")
}

fn upper(v: &Value, fallback: &str) -> String {
    let s = js_string(v);
    if s.is_empty() { fallback.to_string() } else { s.to_uppercase() }
}

fn lookup(table: &[(&str, &str)], key: &Value, fallback: &str) -> String {
    let k = js_string(key);
    table.iter().find(|(c, _)| *c == k).map(|(_, m)| m.to_string()).unwrap_or_else(|| upper(key, fallback))
}

fn button(sel: &str) -> web_sys::HtmlButtonElement {
    el(sel).unchecked_into()
}

fn show(sel: &str, on: bool) {
    set_style(sel, "display", if on { "" } else { "none" });
}

fn key_of(ev: &Event) -> String {
    ev.dyn_ref::<KeyboardEvent>().map(|k| k.key()).unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------- voice ID

fn open_voice_id() {
    let g = state().at("guard").clone();
    if locked() {
        return;
    }
    if g.str("status") == "not_installed" {
        return toast(&format!("Voice ID isn't installed yet, sir. Run {0} · Lancez {0}", setup_command()));
    }
    if g.str("status") != "ready" {
        return toast(&if g.on("error") { format!("Voice ID problem, sir: {}", g.str("error")) } else { "Voice ID is still loading, sir.".into() });
    }
    spawn(stop_speaking());
    body_add(&["vid-open"]);
    let has_pin = state().on("has_pin");
    vid_set(if has_pin { "pin" } else { "intro" }, "", "");
}

fn close_voice_id() {
    let mut v = app().vid.borrow_mut();
    clear_timeout(v.timer);
    if v.stage != "pin" && v.stage != "done" {
        call_later("voiceid_cancel", vec![]);
    }
    body_remove(&["vid-open"]);
    v.stage = "pin";
}

fn vid_steps() {
    let v = app().vid.borrow();
    let html: String = (0..v.prompts.len()).map(|i| format!("<i class=\"{}\"></i>",
        if v.done.get(i).copied().unwrap_or(false) { "done" } else if i == v.idx && v.stage == "record" { "cur" } else { "" })).collect();
    set_html("#vidSteps", &html);
}

fn vid_set(stage: &'static str, err: &str, hint: &str) {
    app().vid.borrow_mut().stage = stage;
    let (card, p, h, go, orb) = (el(".vid-card"), el("#vidPrompt"), el("#vidHint"), button("#vidGo"), el("#vidOrb"));
    let enrolled = state().at("guard").on("enrolled");
    toggle(&card, "need-pin", stage == "pin");
    toggle(&card, "can-forget", stage == "pin" && enrolled);
    let _ = orb.class_list().remove_2("rec", "ok");
    set_text("#vidErr", err);
    go.set_disabled(false);
    if stage != "recording" {
        toggle(&p, "word", false);
    }
    match stage {
        "pin" | "intro" => {
            app().vid.borrow_mut().prompts.clear();
            set_html("#vidSteps", "");
            p.set_text_content(Some(if enrolled { "Record your voice again?" } else { "Teach Ultron your voice" }));
            h.set_text_content(Some("7 SHORT RECORDINGS · ABOUT 1 MINUTE · QUIET ROOM"));
            go.set_text_content(Some("Start"));
            if stage == "pin" {
                crate::slots::clear("#vidPin");
                timeout(50, || focus("#vidPin"));
            }
        }
        "record" => {
            let (pr, idx, n) = { let v = app().vid.borrow(); (v.prompts.get(v.idx).cloned().unwrap_or(Value::Null), v.idx, v.prompts.len()) };
            let wake = pr.str("kind") == "wake";
            p.set_text_content(Some(&if wake { "Ultron".to_string() } else { format!("“{}”", pr.str("text")) }));
            toggle(&p, "word", wake);
            h.set_text_content(Some(&if wake { format!("SAY IT THE WAY YOU'LL CALL HIM · {}/{n}", idx + 1) }
                else { format!("READ IT ALOUD, NATURALLY · LISEZ À VOIX HAUTE · {}/{n}", idx + 1) }));
            go.set_text_content(Some(if err.is_empty() { "Record" } else { "Try again" }));
            vid_steps();
        }
        "recording" => {
            let _ = orb.class_list().add_1("rec");
            go.set_text_content(Some("Recording…"));
            go.set_disabled(true);
            h.set_text_content(Some("SPEAK NOW… · PARLEZ…"));
        }
        "saving" => {
            p.set_text_content(Some("Analysing your voice…"));
            h.set_text_content(Some("ONE MOMENT · UN INSTANT"));
            go.set_disabled(true);
            go.set_text_content(Some("…"));
        }
        _ => {
            let _ = orb.class_list().add_1("ok");
            vid_steps();
            p.set_text_content(Some("Done, sir. I'll answer only to you."));
            h.set_text_content(Some(hint));
            go.set_text_content(Some("Close"));
        }
    }
}

async fn vid_go() {
    let stage = app().vid.borrow().stage;
    if stage == "done" {
        return close_voice_id();
    }
    if stage == "pin" || stage == "intro" {
        let r = call("voiceid_begin", vec![json!(input("#vidPin").value())]).await;
        if !r.on("ok") {
            let err = if r.str("error") == "wrong_pin" { "WRONG PIN · CODE INCORRECT".to_string() } else { js_string(r.at("error")).to_uppercase() };
            crate::slots::fail("#vidPin");
            return vid_set(stage, &err, "");
        }
        {
            let mut v = app().vid.borrow_mut();
            v.prompts = r.list("prompts").to_vec();
            v.idx = 0;
            v.done = vec![false; v.prompts.len()];
        }
        return vid_set("record", "", "");
    }
    if stage != "record" {
        return;
    }
    let idx = app().vid.borrow().idx;
    vid_set("recording", "", "");
    // first the beep, then the microphone: he must not take it for the noise of the room
    beep(660.0);
    sleep(180).await;
    if app().vid.borrow().stage != "recording" {
        return; // closed meanwhile
    }
    let r = call("voiceid_record", vec![json!(idx)]).await;
    if !r.on("ok") {
        return vid_set("record", &js_string(r.at("error")).to_uppercase(), "");
    }
    app().vid.borrow_mut().seq = r.num("seq");
    spawn(vid_poll());
}

async fn vid_poll() {
    let st = call("voiceid_status", vec![]).await;
    let span = el("#vidOrb span");
    style(&span, "transform", &format!("scale({})", 1.0 + st.num("level") * 1.4));
    let seq = app().vid.borrow().seq;
    if st.str("state") == "recording" || !st.on("result") || st.at("result").num("seq") != seq {
        app().vid.borrow_mut().timer = timeout(70, || spawn(vid_poll()));
        return;
    }
    style(&span, "transform", "");
    app().vid.borrow_mut().done = st.list("done").iter().map(truthy).collect();
    let res = st.at("result");
    if !res.on("ok") {
        let why = lookup(&[("too_short", "I DIDN'T HEAR ENOUGH · TRY AGAIN"), ("too_long", "JUST THE WORD “ULTRON”, PLEASE"),
            ("no_sound", "YOUR MICROPHONE GIVES NO SOUND · MUTED? · MICRO COUPÉ ?"), ("mic_error", "MICROPHONE ERROR · CHECK WINDOWS PRIVACY SETTINGS")], res.at("reason"), "");
        beep(220.0);
        return vid_set("record", &why, "");
    }
    let next = app().vid.borrow().done.iter().position(|d| !d);
    let Some(next) = next else { return vid_finish().await };
    app().vid.borrow_mut().idx = next;
    vid_set("record", "", "");
    let _ = el("#vidOrb").class_list().add_1("ok");
    // flows on by itself
    app().vid.borrow_mut().timer = timeout(900, || {
        if app().vid.borrow().stage == "record" {
            spawn(vid_go());
        }
    });
}

async fn vid_finish() {
    vid_set("saving", "", "");
    let r = call("voiceid_finish", vec![]).await;
    if !r.on("ok") {
        app().vid.borrow_mut().idx = 0;
        return vid_set("record", &format!("COULD NOT SAVE: {}", js_string(r.at("error")).to_uppercase()), "");
    }
    tick().await;
    let kws = if r.num("kws_hits") >= 2.0 { "BOTH WAKE DETECTORS KNOW YOUR “ULTRON”" } else { "WAKE WORD MATCHED TO YOUR OWN PRONUNCIATION" };
    vid_set("done", "", &format!("{kws} · 7 OF 7 RECORDINGS KEPT"));
    speak("Voice ID complete. From now on, I answer only to you, sir.".into(), "en".into());
}

async fn vid_forget() {
    let r = call("voiceid_forget", vec![json!(input("#vidPin").value())]).await;
    if !r.on("ok") {
        return vid_set("pin", "TYPE YOUR PIN FIRST · TAPEZ VOTRE CODE", "");
    }
    tick().await;
    close_voice_id();
    toast("Voice ID deleted, sir. · Empreinte vocale supprimée.");
}

// ------------------------------------------------------------------------------------------------- music, volume

async fn media_button(cmd: String) {
    let r = call("media_button", vec![json!(cmd)]).await;
    if r.is_object() && !r.on("ok") && r.on("error") {
        toast(match r.str("error").as_str() {
            "no_keys" => "Media keys aren't available here, sir.",
            "not_connected" => "Connect Spotify first, sir.",
            "premium" => "Spotify needs Premium for that, sir.",
            "offline" => "I can't reach Spotify, sir.",
            "no_device" => "Spotify isn't open on any device, sir.",
            _ => "Spotify refused that, sir.",
        });
    }
    timeout(350, || spawn(tick()));
}

fn on_volume(val: f64) {
    set_text("#npPct", &format!("{}%", js_num(val)));
    let a = app();
    clear_timeout(a.vol_timer.get());
    a.vol_timer.set(timeout(90, move || spawn(async move {
        call("volume_set", vec![json!(val)]).await;
        app().vol_timer.set(0);
    })));
}

// ------------------------------------------------------------------------------------------------- Spotify

const SPM_ERR: [(&str, &str); 8] = [
    ("bad_client_id", "THAT ISN'T A CLIENT ID · 32 LETTERS AND DIGITS"),
    ("port_busy", "PORT 8765 IS BUSY · CLOSE THE OTHER APP, OR CHANGE redirect_uri IN settings.yaml"),
    ("timeout", "NO ANSWER FROM THE BROWSER · TRY AGAIN"),
    ("access_denied", "ACCESS NOT GRANTED"),
    ("denied", "ACCESS NOT GRANTED"),
    ("locked", "UNLOCK ULTRON FIRST"),
    ("token", "SPOTIFY REFUSED THE LOGIN · CHECK THE REDIRECT URI (STEP 2) AND THE CLIENT ID"),
    ("offline", "I CAN'T REACH SPOTIFY · CHECK THE INTERNET"),
];

async fn open_spotify() {
    if locked() {
        return;
    }
    body_add(&["spm-open"]);
    let st = call("spotify_status", vec![]).await;
    set_text("#spmUri", &if st.on("redirect_uri") { st.str("redirect_uri") } else { "http://127.0.0.1:8765/callback".into() });
    spm_set(if st.on("connected") { "connected" } else { "setup" }, "");
    if !st.on("connected") {
        timeout(60, || focus("#spmId"));
    }
}

fn close_spotify() {
    let s = app().spm.borrow();
    clear_timeout(s.timer);
    if s.stage == "waiting" {
        call_later("spotify_cancel", vec![]);
    }
    body_remove(&["spm-open"]);
}

fn spm_set(stage: &'static str, err: &str) {
    app().spm.borrow_mut().stage = stage;
    let (card, go, orb) = (el(".sp-card"), button("#spmGo"), el("#spmOrb"));
    let ok = stage == "connected" || stage == "done";
    toggle(&card, "busy", stage == "waiting");
    toggle(&card, "ok", ok);
    toggle(&orb, "wait", stage == "waiting");
    toggle(&orb, "ok", ok);
    set_text("#spmErr", err);
    go.set_disabled(false);
    show("#spmCancel", !ok);
    match stage {
        "setup" => {
            set_text("#spmHint", "ONE TIME ONLY · YOUR LOGIN STAYS ON THIS PC");
            go.set_text_content(Some("Connect"));
        }
        "waiting" => {
            set_text("#spmMsg", "Approve Ultron in your browser…");
            set_text("#spmHint", "A SPOTIFY PAGE OPENED · CLICK “AGREE” · « ACCEPTER »");
            go.set_text_content(Some("Waiting…"));
            go.set_disabled(true);
        }
        _ => {
            set_text("#spmMsg", if stage == "done" { "Connected, sir." } else { "Spotify is connected, sir." });
            set_text("#spmHint", "TRY: “ULTRON, PLAY MY FOCUS PLAYLIST”");
            go.set_text_content(Some("Close"));
        }
    }
}

async fn spm_go() {
    let stage = app().spm.borrow().stage;
    if stage == "connected" || stage == "done" {
        return close_spotify();
    }
    if stage != "setup" {
        return;
    }
    let r = call("spotify_connect", vec![json!(input("#spmId").value().trim())]).await;
    if !r.on("ok") {
        return spm_set("setup", &lookup(&SPM_ERR, r.at("error"), ""));
    }
    spm_set("waiting", "");
    spawn(spm_poll());
}

async fn spm_poll() {
    let st = call("spotify_connect_status", vec![]).await;
    match st.str("stage").as_str() {
        "waiting" => app().spm.borrow_mut().timer = timeout(800, || spawn(spm_poll())),
        "done" => {
            spm_set("done", "");
            tick().await;
            speak("Spotify is connected, sir. Just ask for your music.".into(), "en".into());
        }
        _ => {
            if app().spm.borrow().stage == "waiting" {
                spm_set("setup", &lookup(&SPM_ERR, st.at("error"), "ERROR"));
            }
        }
    }
}

async fn spm_forget() {
    call("spotify_disconnect", vec![]).await;
    tick().await;
    spm_set("setup", "");
    toast("Spotify disconnected, sir. · Spotify déconnecté.");
}

async fn copy_uri() {
    copy(&el("#spmUri")).await;
    set_text("#spmCopy", "Copied ✓");
    timeout(1600, || set_text("#spmCopy", "Copy"));
}

/// Puts the text of `what` in the clipboard.
async fn copy(what: &web_sys::Element) {
    let txt = what.text_content().unwrap_or_default();
    // navigator.clipboard is missing on pages that aren't https or the app's own
    let has_clipboard = !js_sys::Reflect::get(&win().navigator(), &"clipboard".into()).map(|c| c.is_undefined()).unwrap_or(true);
    let copied = has_clipboard && wasm_bindgen_futures::JsFuture::from(win().navigator().clipboard().write_text(&txt)).await.is_ok();
    if !copied {
        // no clipboard access: select the text so Ctrl+C copies it
        if let (Ok(r), Ok(Some(sel))) = (doc().create_range(), win().get_selection()) {
            let _ = r.select_node_contents(what);
            let _ = sel.remove_all_ranges();
            let _ = sel.add_range(&r);
            if let Some(d) = doc().dyn_ref::<web_sys::HtmlDocument>() {
                let _ = d.exec_command("copy");
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------- phone (Telegram), Google Calendar

/// A set-up window: phone (tgm) or Google (gcm). Both follow setup -> waiting -> done.
struct SetupDef {
    key: &'static str,
    info: &'static str,
    connect: fn() -> (&'static str, Vec<Value>),
    status: &'static str,
    cancel: &'static str,
    forget: &'static str,
    focus: Option<&'static str>,
    wait_msg: &'static str,
    done_msg: &'static str,
    spoken: &'static str,
    forgotten: &'static str,
    hint: fn(&str) -> &'static str,
    on_set: fn(&str, &Value),
    errors: &'static [(&'static str, &'static str)],
}

const PHONE: SetupDef = SetupDef {
    key: "tgm",
    info: "phone_status",
    connect: || ("phone_connect", vec![json!(input("#tgmToken").value().trim())]),
    status: "phone_pair_status",
    cancel: "phone_cancel",
    forget: "phone_disconnect",
    focus: Some("#tgmToken"),
    wait_msg: "",
    done_msg: "Your phone is connected, sir.",
    spoken: "Your phone is connected, sir. I've sent you a message.",
    forgotten: "Phone disconnected, sir. · Téléphone déconnecté.",
    hint: |stage| match stage {
        "setup" => "ONE TIME ONLY · ONLY YOUR CHAT CAN TALK TO ULTRON",
        "waiting" => "WAITING FOR YOUR MESSAGE · THE CODE WORKS 15 MINUTES",
        _ => "TRY: “ULTRON, SEND THAT TO MY PHONE”",
    },
    on_set: |stage, x| {
        if stage == "waiting" {
            set_text("#tgmCode", &if x.on("code") { x.str("code") } else { "------".into() });
            set_text("#tgmBot", &if x.on("bot") { format!("@{}", x.str("bot")) } else { "your bot".into() });
        }
    },
    errors: &[
        ("bad_token", "THAT TOKEN WAS REFUSED · COPY THE WHOLE LINE FROM BOTFATHER"),
        ("offline", "I CAN'T REACH TELEGRAM · CHECK THE INTERNET"),
        ("timeout", "THE CODE EXPIRED · CLICK CONNECT AGAIN"),
        ("locked", "UNLOCK ULTRON FIRST"),
        ("refused", "TELEGRAM REFUSED · TRY AGAIN"),
    ],
};

const GOOGLE: SetupDef = SetupDef {
    key: "gcm",
    info: "calendar_status",
    connect: || ("calendar_connect", vec![json!(input("#gcmId").value().trim()), json!(input("#gcmSecret").value().trim())]),
    status: "calendar_connect_status",
    cancel: "calendar_cancel",
    forget: "calendar_disconnect",
    focus: None,
    wait_msg: "Approve Ultron in your browser…",
    done_msg: "Google Calendar is connected, sir.",
    spoken: "Google Calendar is connected, sir. Your agenda is on the dashboard.",
    forgotten: "Google Calendar disconnected, sir. · Google Agenda déconnecté.",
    hint: |stage| match stage {
        "setup" => "ABOUT 10 MINUTES · ONE TIME · YOUR LOGIN STAYS ON THIS PC",
        "waiting" => "“GOOGLE HASN'T VERIFIED THIS APP”? IT'S YOURS: ADVANCED → GO TO ULTRON",
        _ => "TRY: “WHAT'S ON MY CALENDAR TOMORROW?”",
    },
    on_set: |stage, x| {
        if stage != "setup" {
            return;
        }
        let file = el("#gcmFile");
        if let Some(f) = file.parent_element() {
            toggle(&f, "found", x.on("download") || x.on("saved_client"));
        }
        file.set_text_content(Some(&if x.on("download") {
            format!("Found in Downloads: {}", x.str("download"))
        } else if x.on("saved_client") {
            "Your Google client is saved. Click Connect.".into()
        } else {
            "Ultron looks for the downloaded file in your Downloads folder.".into()
        }));
    },
    errors: &[
        ("no_client", "NO CLIENT FILE IN DOWNLOADS · DO STEP 4, OR PASTE THE ID AND SECRET"),
        ("bad_client", "THAT ISN'T A GOOGLE CLIENT ID AND SECRET"),
        ("web_client", "THAT FILE IS A “WEB” CLIENT · CREATE A “DESKTOP APP” CLIENT"),
        ("bad_file", "THE DOWNLOADED FILE IS DAMAGED · DOWNLOAD IT AGAIN"),
        ("port_busy", "NO FREE PORT ON THIS PC · RESTART ULTRON"),
        ("timeout", "NO ANSWER FROM THE BROWSER · TRY AGAIN"),
        ("access_denied", "ACCESS NOT GRANTED"),
        ("denied", "ACCESS NOT GRANTED"),
        ("offline", "I CAN'T REACH GOOGLE · CHECK THE INTERNET"),
        ("locked", "UNLOCK ULTRON FIRST"),
        ("token", "GOOGLE REFUSED THE LOGIN · CHECK THE CLIENT ID AND SECRET"),
    ],
};

impl SetupDef {
    fn state(&self) -> &'static RefCell<Setup> {
        if self.key == "tgm" { &app().tgm } else { &app().gcm }
    }
    fn el(&self, id: &str) -> web_sys::Element {
        el(&format!("#{}{id}", self.key))
    }
    fn is_open(&self) -> bool {
        body_has(&format!("{}-open", self.key))
    }
    fn set(&'static self, stage: &'static str, extra: &Value) {
        self.state().borrow_mut().stage = stage;
        let ok = stage == "connected" || stage == "done";
        let (card, go, orb) = (self.el("Card"), self.el("Go").unchecked_into::<web_sys::HtmlButtonElement>(), self.el("Orb"));
        toggle(&card, "busy", stage == "waiting");
        toggle(&card, "ok", ok);
        toggle(&orb, "wait", stage == "waiting");
        toggle(&orb, "ok", ok);
        self.el("Err").set_text_content(Some(&extra.str("err")));
        style(&self.el("Cancel"), "display", if ok { "none" } else { "" });
        go.set_disabled(stage == "waiting");
        go.set_text_content(Some(match stage { "setup" => "Connect", "waiting" => "Waiting…", _ => "Close" }));
        self.el("Hint").set_text_content(Some((self.hint)(stage)));
        if stage == "waiting" {
            self.el("Msg").set_text_content(Some(self.wait_msg));
        }
        if ok {
            self.el("Msg").set_text_content(Some(self.done_msg));
        }
        (self.on_set)(stage, extra);
    }
    fn close(&self) {
        let s = self.state().borrow();
        clear_timeout(s.timer);
        if s.stage == "waiting" {
            call_later(self.cancel, vec![]);
        }
        body_remove(&[&format!("{}-open", self.key)]);
    }
    fn err(&self, code: &Value, fallback: &str) -> Value {
        json!({ "err": lookup(self.errors, code, fallback) })
    }
    async fn poll(&'static self) {
        let st = call(self.status, vec![]).await;
        match st.str("stage").as_str() {
            "waiting" => self.state().borrow_mut().timer = timeout(800, move || spawn(self.poll())),
            "done" => {
                self.set("done", &st);
                tick().await;
                speak(self.spoken.into(), "en".into());
            }
            _ => {
                if self.state().borrow().stage == "waiting" {
                    self.set("setup", &self.err(st.at("error"), "ERROR"));
                }
            }
        }
    }
    async fn go(&'static self) {
        let stage = self.state().borrow().stage;
        if stage == "connected" || stage == "done" {
            return self.close();
        }
        if stage != "setup" {
            return;
        }
        let (method, args) = (self.connect)();
        let r = call(method, args).await;
        if !r.on("ok") {
            return self.set("setup", &self.err(r.at("error"), ""));
        }
        self.set("waiting", &r);
        spawn(self.poll());
    }
    async fn open(&'static self) {
        if locked() {
            return;
        }
        body_add(&[&format!("{}-open", self.key)]);
        let st = call(self.info, vec![]).await;
        self.set(if st.on("connected") { "connected" } else { "setup" }, &st);
        if let (false, Some(f)) = (st.on("connected"), self.focus) {
            timeout(60, move || focus(f));
        }
    }
    fn bind(&'static self) {
        listen_on(&self.el("Go"), "click", move |_| spawn(self.go()));
        listen_on(&self.el("Cancel"), "click", move |_| self.close());
        listen_on(&self.el("Forget"), "click", move |_| spawn(async move {
            call(self.forget, vec![]).await;
            tick().await;
            self.set("setup", &json!({}));
            toast(self.forgotten);
        }));
    }
}

static SETUPS: [&SetupDef; 2] = [&PHONE, &GOOGLE];

fn bind_setups() {
    for s in SETUPS {
        s.bind();
    }
    on("#chipPhone", "click", |_| spawn(PHONE.open()));
    on("#calTag", "click", |_| spawn(GOOGLE.open()));
    on("#tgmTest", "click", |_| spawn(async {
        let r = call("phone_test", vec![]).await;
        toast(if r.on("ok") { "Test message sent, sir. · Message de test envoyé." } else { "Telegram didn't answer, sir." });
    }));
    on_each("[data-link]", "click", |b, _| call_later("open_link", vec![json!(data(&b, "link"))]));
    for (id, s) in [("#tgmToken", &PHONE), ("#gcmId", &GOOGLE), ("#gcmSecret", &GOOGLE)] {
        on(id, "keydown", move |e| {
            e.stop_propagation();
            if key_of(&e) == "Enter" {
                e.prevent_default();
                spawn(s.go());
            }
        });
    }
}

// ------------------------------------------------------------------------------------------------- AI: ChatGPT, then Claude, then Grok, then this PC

fn ai_state(s: &str) -> (String, &'static str) {
    let (t, c) = match s {
        "ready" => ("Ready", "ok"),
        "no_key" => ("No key", ""),
        "no_credit" => ("No credit", "bad"),
        "bad_key" => ("Key refused", "bad"),
        "busy" => ("Busy", "bad"),
        "offline" => ("Offline", "bad"),
        "limit" => ("Monthly limit", "bad"),
        "error" => ("Error", "bad"),
        "loading" => ("Waking up", ""),
        "not_installed" => ("Not installed", "bad"),
        "" => ("—", ""),
        other => return (other.to_string(), ""),
    };
    (t.to_string(), c)
}

const AI_ERRORS: [(&str, &str); 8] = [
    ("bad_key", "THAT DOESN'T LOOK LIKE AN API KEY · COPY THE WHOLE KEY"),
    ("locked", "UNLOCK ULTRON FIRST"),
    ("no_key", "SAVE A KEY FIRST"),
    ("no_credit", "NO CREDIT LEFT ON THAT ACCOUNT"),
    ("offline", "I CAN'T REACH IT · CHECK THE INTERNET"),
    ("busy", "IT'S BUSY · TRY AGAIN IN A MINUTE"),
    ("declined", "IT DECLINED TO ANSWER"),
    ("error", "IT ANSWERED WITH AN ERROR"),
];

fn ai_key_help(id: &str) -> (&'static str, &'static str) {
    match id {
        "chatgpt" => ("platform.openai.com → API keys (starts with sk-)", "openai_keys"),
        "claude" => ("console.anthropic.com → API keys (starts with sk-ant-)", "anthropic_keys"),
        "grok" => ("console.x.ai → API keys (starts with xai-)", "xai_keys"),
        _ => ("", ""),
    }
}

fn ai_row(a: &Value, i: usize, next: &str) -> String {
    let (txt, cls) = ai_state(&a.str("state"));
    let st = a.str("state");
    let retry = a.num("retry_in");
    let extra = if matches!(st.as_str(), "busy" | "offline" | "no_credit" | "limit") && retry > 0.0 && retry < 1e8 { format!(" · retry in {}", wait(retry)) } else { String::new() };
    let id = a.str("id");
    if id == "local" {
        return format!("<div class=\"ai-row {}\"><div class=\"ai-head\"><b>{}</b>\n        <span><strong>This PC</strong><small>{} · no internet needed · free</small></span>\n        <em class=\"ai-state {cls}\">{}</em></div></div>",
            if next == "local" { "now" } else { "" }, i + 1, esc(&if a.on("model") { a.str("model") } else { "local brain".into() }), esc(&txt));
    }
    let (help, link) = ai_key_help(&id);
    let limit = if a.on("monthly_limit") { format!(" / {}", tokens(a.num("monthly_limit"))) } else { String::new() };
    let used = format!("{} tokens this month{limit}", tokens(a.num("tokens_month")));
    let buttons = if a.on("has_key") {
        "<button class=\"vbtn small\" data-act=\"test\" type=\"button\">Test</button>\n        <button class=\"vbtn small\" data-act=\"remove\" type=\"button\">Remove</button>".to_string()
    } else {
        format!("<button class=\"vbtn small\" data-link-ai=\"{}\" type=\"button\">Get a key</button>", esc(link))
    };
    let detail = if st != "ready" && st != "no_key" { esc(&a.str("detail")) } else { String::new() };
    format!("<div class=\"ai-row {now}\" data-id=\"{id}\"><div class=\"ai-head\"><b>{n}</b>\n        <span><strong>{label}</strong><small>{model} · {used}</small></span>\n        <em class=\"ai-state {cls}\">{state}</em></div>\n      <div class=\"ai-key\">\n        <input class=\"sp-input\" type=\"password\" data-id=\"{id}\" maxlength=\"300\" autocomplete=\"off\" spellcheck=\"false\"\n          placeholder=\"{ph}\">\n        <button class=\"vbtn small\" data-act=\"save\" type=\"button\">Save</button>\n        {buttons}\n      </div>\n      <div class=\"ai-detail\">{detail}</div></div>",
        now = if next == id { "now" } else { "" }, id = esc(&id), n = i + 1, label = esc(&a.str("label")), model = esc(&a.str("model")),
        used = esc(&used), state = esc(&(txt + &extra)), ph = if a.on("has_key") { "Key saved · paste to replace".to_string() } else { esc(help) })
}

fn render_ai(st: &Value) {
    let list = el("#aiList");
    // keep what you were typing (and where) across the refresh
    let typing: Vec<(String, String)> = all_in(&list, ".sp-input").iter()
        .map(|i| (data(i, "id").unwrap_or_default(), i.unchecked_ref::<web_sys::HtmlInputElement>().value())).collect();
    let focused = doc().active_element().and_then(|e| data(&e, "id"));
    let next = st.str("next");
    list.set_inner_html(&st.list("order").iter().enumerate().map(|(i, a)| ai_row(a, i, &next)).collect::<String>());
    set_text("#aimHint", if st.on("local_only") { "LOCAL ONLY IS ON · ONLY THE BRAIN ON THIS PC ANSWERS · TURN IT OFF IN SETTINGS TO USE YOUR KEYS" }
             else { "KEYS STAY ON THIS PC (SECRETS\\AI.JSON) · WITH A KEY, YOUR MESSAGES AND MEMORIES GO TO THAT AI" });
    for i in all_in(&list, ".sp-input") {
        let id = data(&i, "id").unwrap_or_default();
        if let Some((_, v)) = typing.iter().find(|(k, v)| *k == id && !v.is_empty()) {
            i.unchecked_ref::<web_sys::HtmlInputElement>().set_value(v);
        }
        if focused.as_deref() == Some(id.as_str()) {
            let _ = i.unchecked_ref::<web_sys::HtmlElement>().focus();
        }
    }
}

async fn refresh_ai() {
    if !body_has("aim-open") {
        return;
    }
    render_ai(&call("ai_status", vec![]).await);
    app().ai_timer.set(timeout(3000, || spawn(refresh_ai())));
}

pub fn open_ai() {
    if locked() {
        return;
    }
    set_text("#aimErr", "");
    set_html("#aiList", "");
    body_add(&["aim-open"]);
    clear_timeout(app().ai_timer.get());
    spawn(refresh_ai());
}

pub fn close_ai() {
    clear_timeout(app().ai_timer.get());
    body_remove(&["aim-open"]);
}

async fn ai_action(id: String, act: String, btn: Option<web_sys::HtmlButtonElement>) {
    let inp = q(&format!("#aiList .sp-input[data-id=\"{id}\"]")).map(|e| e.unchecked_into::<web_sys::HtmlInputElement>());
    set_text("#aimErr", "");
    let label = ai_label(&id);
    if act == "test" {
        if let Some(b) = &btn {
            b.set_disabled(true);
            b.set_text_content(Some("…"));
        }
        let r = call("ai_test", vec![json!(id)]).await;
        if let Some(b) = &btn {
            b.set_disabled(false);
            b.set_text_content(Some("Test"));
        }
        if r.on("ai") {
            render_ai(r.at("ai"));
        }
        if r.on("ok") {
            toast(&format!("{label} answered: “{}”", r.str("text").chars().take(80).collect::<String>()));
        } else {
            set_text("#aimErr", &format!("{}: {}", label.to_uppercase(), lookup(&AI_ERRORS, r.at("error"), "ERROR")));
        }
    } else {
        let key = if act == "remove" { String::new() } else { inp.as_ref().map(|i| i.value().trim().to_string()).unwrap_or_default() };
        if act == "save" && key.is_empty() {
            if let Some(i) = &inp {
                let _ = i.focus();
            }
            return;
        }
        let r = call("ai_set_key", vec![json!(id), json!(key)]).await;
        if !r.on("ok") {
            set_text("#aimErr", &lookup(&AI_ERRORS, r.at("error"), "ERROR"));
            return;
        }
        if let Some(i) = &inp {
            i.set_value("");
        }
        render_ai(r.at("ai"));
        toast(&if act == "remove" { format!("{label} key removed, sir.") } else { format!("{label} key saved, sir.") });
    }
    tick().await;
}

fn bind_ai() {
    on("#chipAi", "click", |_| open_ai());
    on("#aimClose", "click", |_| close_ai());
    on("#aim", "click", |e| {
        if target(&e).is_some_and(|t| t.id() == "aim") {
            close_ai();
        }
    });
    on("#aiList", "click", |e| {
        let Some(b) = closest(&e, "button") else { return };
        if let Some(link) = data(&b, "linkAi") {
            return call_later("open_link", vec![json!(link)]);
        }
        let row = b.closest(".ai-row").ok().flatten();
        if let (Some(row), Some(act)) = (row, data(&b, "act")) {
            spawn(ai_action(data(&row, "id").unwrap_or_default(), act, Some(b.unchecked_into())));
        }
    });
    on("#aiList", "keydown", |e| {
        e.stop_propagation();
        let k = key_of(&e);
        if let Some(t) = target(&e).filter(|t| k == "Enter" && has(t, "sp-input")) {
            e.prevent_default();
            spawn(ai_action(data(&t, "id").unwrap_or_default(), "save".into(), None));
        }
        if k == "Escape" {
            close_ai();
        }
    });
}

// ------------------------------------------------------------------------------------------------- settings (gear button)

const SET_ERRORS: [(&str, &str); 7] = [
    ("too_small", "THIS BRAIN NEEDS A PC WITH 8 GB OF MEMORY"),
    ("windows_only", "THIS COMPUTER CAN'T START ME BY ITSELF"),
    ("no_pin", "SET A PIN FIRST (LOCK BUTTON) · CRÉEZ D'ABORD UN CODE PIN"),
    ("no_phone", "CONNECT YOUR PHONE FIRST (PHONE, AT THE TOP)"),
    ("locked", "UNLOCK ULTRON FIRST"),
    ("bad_value", "THAT VALUE ISN'T ALLOWED"),
    ("failed", "THE SYSTEM REFUSED THE CHANGE"),
];

fn render_settings(st: &Value) {
    let off = |k: &str| -> Option<&'static str> {
        match k {
            "autostart" if !st.on("autostart_available") => Some("Not on this computer"),
            "phone_briefing" if !st.on("phone") => Some("Connect your phone first"),
            "lock_on_start" if !st.on("has_pin") => Some("Set a PIN first"),
            _ => None,
        }
    };
    for row in all("#setm .set-row") {
        let k = data(&row, "key").unwrap_or_default();
        let Some(bx) = row.query_selector("input[type=checkbox]").ok().flatten() else { continue };
        let bx: web_sys::HtmlInputElement = bx.unchecked_into();
        bx.set_checked(st.on(&k));
        bx.set_disabled(off(&k).is_some() && !st.on(&k));
        toggle(&row, "off", bx.disabled());
        let _ = row.set_attribute("title", if bx.disabled() { off(&k).unwrap_or("") } else { "" });
    }
    gemma_info(st.at("gemma_state"));
    coder_info(st.at("coder_state"));
    if !is_focused("#setTime") {
        input("#setTime").set_value(&if st.on("brief_time") { st.str("brief_time") } else { "07:30".into() });
    }
}

/// Under "Gemma brain": where it is.
pub fn gemma_info(g: &Value) {
    let on = g.on("on");
    let bx = input("#set_gemma");
    if g.is_object() && bx.checked() != on {
        bx.set_checked(on); // Ultron turned it off himself: it didn't start
    }
    set_text("#gemmaInfo", &match g.opt_num("percent") {
        Some(p) => format!("Downloading: {}% of 2.6 GB. The usual brain answers meanwhile.", js_num(p)),
        None if on && g.on("using") => "Awake, on this PC. Turn it off to go back to the usual brain.".into(),
        None if on => "Waking up…".into(),
        None if g.on("downloaded") => "Downloaded. Better answers, a little quicker, with 0.7 GB more memory than the usual brain.".into(),
        None => "Better answers, a little quicker. 2.6 GB to download once, and 0.7 GB more memory than the usual brain.".into(),
    });
}

/// Under "Coding brain": where it is.
pub fn coder_info(c: &Value) {
    let bx = input("#set_coder");
    if c.is_object() && bx.checked() != c.on("on") {
        bx.set_checked(c.on("on"));
    }
    set_text("#coderInfo", &match c.opt_num("percent") {
        Some(p) => format!("Downloading: {}% of 2.6 GB. The usual brain writes the code meanwhile.", js_num(p)),
        None if c.on("using") => "Awake now. The usual brain comes back for your other questions.".into(),
        None if c.on("on") && c.on("downloaded") => "Ready: it writes and fixes your code, on this PC.".into(),
        None if c.on("downloaded") => "Off: the usual brain writes the code.".into(),
        None => "Writes and fixes your code, on this PC. 2.6 GB, downloaded once at your first coding question.".into(),
    });
}

async fn open_settings() {
    if locked() {
        return;
    }
    set_text("#setmErr", "");
    let st = call("settings_get", vec![]).await;
    render_settings(&st);
    body_add(&["setm-open"]);
    crate::faceid::settings(&st).await;
}

fn close_settings() {
    body_remove(&["setm-open"]);
}

async fn change_setting(key: String, value: Value) {
    let r = call("settings_set", vec![json!(key), value.clone()]).await;
    set_text("#setmErr", &if r.on("ok") { String::new() } else { lookup(&SET_ERRORS, r.at("error"), "ERROR") });
    if r.on("settings") {
        render_settings(r.at("settings"));
    }
    tick().await;
    if r.on("ok") && key == "sounds" && truthy(&value) {
        beep(660.0);
    }
    if r.on("ok") && key == "speak" && truthy(&value) {
        speak("Very well, sir.".into(), "en".into());
    }
}

fn bind_settings() {
    on("#btnSettings", "click", |_| spawn(open_settings()));
    on("#setmClose", "click", |_| close_settings());
    on("#setm", "click", |e| {
        if target(&e).is_some_and(|t| t.id() == "setm") {
            close_settings();
        }
    });
    on_each("#setm .set-row input[type=checkbox]", "change", |bx, _| {
        let key = bx.closest(".set-row").ok().flatten().and_then(|r| data(&r, "key")).unwrap_or_default();
        spawn(change_setting(key, json!(bx.unchecked_ref::<web_sys::HtmlInputElement>().checked())));
    });
    on("#setTime", "change", |_| {
        let v = input("#setTime").value();
        if !v.is_empty() {
            spawn(change_setting("brief_time".into(), json!(v)));
        }
    });
    on("#setmBrief", "click", |_| {
        close_settings();
        spawn(send("brief me".into(), "typed"));
    });
    on("#setmData", "click", |_| call_later("open_data_folder", vec![]));
}

// ------------------------------------------------------------------------------------------------- everything else

fn num_of(e: &web_sys::Element, name: &str) -> Value {
    json!(data(e, name).and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN))
}

pub fn bind_ui() {
    on("#messages", "click", |e| {
        let Some(b) = closest(&e, "[data-copy]") else { return };
        let Some(pre) = b.closest(".code").ok().flatten().and_then(|c| c.query_selector("pre").ok().flatten()) else { return };
        spawn(async move {
            copy(&pre).await;
            b.set_text_content(Some("Copied ✓"));
            timeout(1600, move || b.set_text_content(Some("Copy")));
        });
    });
    bind_setups();
    bind_settings();
    bind_ai();
    crate::skin::bind();
    crate::learn::bind();
    crate::home::bind();
    crate::coach::bind();
    crate::show::bind();
    crate::tools::bind();
    crate::faceid::bind();
    on("#bar", "click", |_| spawn(expand(true)));
    on("#orb", "click", |_| {
        if body_has("speaking") {
            spawn(stop_speaking());
        }
    });
    on("#btnMin", "click", |_| spawn(collapse()));
    on("#btnLock", "click", |_| {
        if !state().on("has_pin") {
            return;
        }
        spawn(async {
            call("lock", vec![]).await;
            tick().await;
        });
    });
    crate::prompt::init();
    on("#lockMic", "click", |_| spawn(listen(false)));
    on("#chipVoice", "click", |_| open_voice_id());
    on("#chipSpotify", "click", |_| spawn(open_spotify()));
    on("#npText", "click", |_| {
        if has(&el("#np"), "off") {
            spawn(open_spotify());
        }
    });
    on_each("[data-media]", "click", |b, _| spawn(media_button(data(&b, "media").unwrap_or_default())));
    on("#npMute", "click", |_| spawn(async {
        let muted = state().at("volume").on("muted");
        call("volume_mute", vec![json!(!muted)]).await;
        tick().await;
    }));
    crate::wake::init("#npVol", on_volume);
    on("#spmGo", "click", |_| spawn(spm_go()));
    on("#spmCancel", "click", |_| close_spotify());
    on("#spmForget", "click", |_| spawn(spm_forget()));
    on("#spmOpen", "click", |_| call_later("open_spotify_dashboard", vec![]));
    on("#spmCopy", "click", |_| spawn(copy_uri()));
    on("#spmId", "keydown", |e| {
        if key_of(&e) == "Enter" {
            e.prevent_default();
            spawn(spm_go());
        }
        e.stop_propagation();
    });
    on("#vidGo", "click", |_| spawn(vid_go()));
    on("#vidCancel", "click", |_| close_voice_id());
    on("#vidForget", "click", |_| spawn(vid_forget()));
    on("#vidPin", "keydown", |e| {
        if key_of(&e) == "Enter" {
            e.prevent_default();
            spawn(vid_go());
        }
        e.stop_propagation();
    });
    on("#objForm", "submit", |e| {
        e.prevent_default();
        let i = input("#objInput");
        if !i.value().trim().is_empty() {
            spawn(async move {
                call("add_objective", vec![json!(i.value())]).await;
                i.set_value("");
                tick().await;
            });
        }
    });
    on("#searches", "click", |e| {
        if let Some(src) = closest(&e, "[data-src]") {
            e.stop_propagation();
            return call_later("open_source", vec![json!(data(&src, "src"))]);
        }
        let Some(item) = closest(&e, "[data-sid]") else { return };
        let id = data(&item, "sid").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let mut open = app().open_searches.borrow_mut();
        if !open.remove(&id) {
            open.insert(id);
        }
        let _ = item.class_list().toggle("open");
    });
    on("#searchForm", "submit", |e| {
        e.prevent_default();
        let i = input("#searchInput");
        if !i.value().trim().is_empty() {
            spawn(send(format!("search {}", i.value()), "typed"));
            i.set_value("");
        }
    });
    on_each(".quick button", "click", |b, _| {
        let min = num_of(&b, "min");
        spawn(async move {
            call("quick_timer", vec![min]).await;
            tick().await;
        });
    });
    listen_on(&doc(), "click", |e| {
        let Some(t) = closest(&e, "[data-cancel],[data-obj],[data-del-obj],[data-del-rem],[data-key]") else { return };
        if let Some(k) = data(&t, "key") {
            return crate::lock::pin_key(&k);
        }
        let call_for = if data(&t, "cancel").is_some() {
            ("cancel_timer", num_of(&t, "cancel"))
        } else if data(&t, "delObj").is_some() {
            e.stop_propagation();
            ("delete_objective", num_of(&t, "delObj"))
        } else if data(&t, "obj").is_some() {
            ("toggle_objective", num_of(&t, "obj"))
        } else {
            ("delete_reminder", num_of(&t, "delRem"))
        };
        spawn(async move {
            call(call_for.0, vec![call_for.1]).await;
            tick().await;
        });
    });
    for sel in ["#pinInput", "#vidPin", "#fidPin"] {
        crate::slots::init(sel);
    }
    on("#pinInput", "input", |_| set_text("#pinErr", ""));
    listen_on(&doc(), "keydown", |e| {
        let Some(k) = e.dyn_ref::<KeyboardEvent>() else { return };
        let key = k.key();
        let esc_key = key == "Escape";
        if body_has("vid-open") {
            if esc_key { close_voice_id(); }
            return;
        }
        if body_has("spm-open") {
            if esc_key { close_spotify(); }
            return;
        }
        for s in SETUPS {
            if s.is_open() {
                if esc_key { s.close(); }
                return;
            }
        }
        if body_has("setm-open") {
            if esc_key { close_settings(); }
            return;
        }
        if body_has("cch-open") {
            if esc_key { crate::coach::close(); }
            return;
        }
        if body_has("hom-open") {
            if esc_key { crate::home::close(); }
            return;
        }
        if body_has("tls-open") {
            if esc_key { crate::tools::close(); }
            return;
        }
        if body_has("shw-open") {
            if esc_key { crate::show::close(); }
            return;
        }
        if body_has("lrn-open") {
            if esc_key { crate::learn::close(); }
            return;
        }
        if body_has("aim-open") {
            if esc_key { close_ai(); }
            return;
        }
        if body_has("locked") && mode() == "full" {
            if key == "Enter" {
                e.prevent_default();
                crate::lock::pin_key("ok");
            } else if !is_focused("#pinInput") && (key == "Backspace" || key.chars().all(|c| c.is_ascii_digit())) {
                e.prevent_default();
                focus("#pinInput");
                crate::lock::pin_key(if key == "Backspace" { "del" } else { &key });
            }
            return;
        }
        if esc_key && app().listening.get() {
            return call_later("cancel_listening", vec![]);
        }
        if esc_key && mode() == "face" {
            return spawn(crate::faceid::close());
        }
        if esc_key && mode() == "full" {
            if body_has("speaking") { spawn(stop_speaking()); } else { spawn(collapse()); }
        }
        if k.ctrl_key() && k.code() == "Space" {
            e.prevent_default();
            if k.shift_key() {
                spawn(listen(false));
            } else {
                spawn(async {
                    expand(true).await;
                    focus("#chatInput");
                });
            }
        }
    });
}
