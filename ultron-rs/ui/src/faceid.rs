//! Face ID on the screen: the small camera window at the top (a ring fills while Ultron looks at the face, then a circle
//! and a check mark, then the dashboard opens), and the window where he learns the face. The camera and the judging are in
//! ultron.exe (core/src/faceid.rs); here only what they say is shown.
use crate::app::{call, mode, set_mode, state, tick};
use crate::talk::{beep, listen, send, speak};
use crate::util::*;
use serde_json::{json, Value};
use std::cell::Cell;
use wasm_bindgen::JsCast;

thread_local! {
    /// a check is on the screen
    static ON: Cell<bool> = const { Cell::new(false) };
    /// the owner pressed "talk": listen once open
    static TALK: Cell<bool> = const { Cell::new(false) };
    /// "Hello, sir" once open
    static GREET: Cell<bool> = const { Cell::new(false) };
    /// what the set-up window shows: "pin", "look", "done"
    static STAGE: Cell<&'static str> = const { Cell::new("pin") };
}

/// What to do, in both languages.
fn words(v: &Value) -> (&'static str, &'static str) {
    match (v.str("say").as_str(), v.str("way").as_str()) {
        ("turn", "left") => ("Turn your head left", "Tournez la tête à gauche"),
        ("turn", "right") => ("Turn your head right", "Tournez la tête à droite"),
        ("turn", "up") => ("Look up", "Regardez en haut"),
        ("less", _) => ("A little less", "Un peu moins"),
        ("back", _) => ("Back to the middle", "Revenez au milieu"),
        ("closer", _) => ("Come closer", "Approchez-vous"),
        ("straight", _) => ("Face the camera", "Regardez droit devant"),
        ("eyes", _) => ("Open both eyes", "Ouvrez les deux yeux"),
        ("mouth", _) => ("Close your mouth", "Fermez la bouche"),
        ("one", _) => ("One face only", "Un seul visage"),
        ("dark", _) => ("I need more light", "Il me faut plus de lumière"),
        ("stranger", _) => ("I don't know this face", "Visage inconnu"),
        ("fake", _) => ("Not a real face", "Ce n'est pas un vrai visage"),
        ("wrong", _) => ("Not the move I asked for", "Pas le bon mouvement"),
        ("nobody", _) => ("I see nobody", "Je ne vois personne"),
        ("slow", _) => ("Too slow", "Trop lent"),
        _ => ("Look at the camera", "Regardez la caméra"),
    }
}

/// The ring, the picture and the arrow of `root` (the small window, or the set-up window).
fn draw(root: &str, v: &Value) {
    let ring = el(&format!("{root} .fc"));
    if v.on("picture") {
        let pic = el(&format!("{root} .fc img"));
        let _ = pic.set_attribute("src", &v.str("picture"));
        toggle(&ring, "seen", true);
    }
    style(&ring, "--done", &format!("{:.3}", v.num("done")));
    dataset_set(&ring, "way", if v.str("say") == "turn" { &["left", "right", "up"].into_iter().find(|w| v.str("way") == *w).unwrap_or("") } else { "" });
    let stage = v.str("stage");
    toggle(&ring, "yes", stage == "yes");
    toggle(&ring, "no", stage == "no" || stage == "error");
}

fn clear(root: &str) {
    draw(root, &json!({"done": 0.0}));
    let ring = el(&format!("{root} .fc"));
    toggle(&ring, "seen", false);
    let _ = el(&format!("{root} .fc img")).remove_attribute("src");
}

/// Open Ultron: through the face if he wants it, else straight away.
pub async fn open(greet: bool) {
    if ON.get() { return }
    GREET.set(greet);
    if call("face_check", vec![]).await.on("ok") {
        set_mode("face");
        return watch().await;
    }
    if mode() != "full" { come_in(false).await }
}

/// The page or the window started in the camera's shape: begin.
pub fn started() {
    if !ON.get() { GREET.set(true); spawn(async { if call("face_check", vec![]).await.on("ok") { watch().await } else { come_in(false).await } }) }
}

/// "Talk" while closed: the face, then listen.
pub async fn open_to_talk() {
    TALK.set(true);
    open(false).await;
    if !ON.get() && state().on("locked") { TALK.set(false) } // the PIN then
}

/// The whole dashboard (`pop`: it opens out of the small window).
async fn come_in(pop: bool) {
    call("expand", vec![]).await;
    set_mode("full");
    clear("#faceWin");
    tick().await;
    if pop { replay(&el("#dash"), "pop") }
    if state().on("locked") { return }
    let greet = GREET.replace(false);
    if TALK.replace(false) { return spawn(listen(true)) }
    if greet { crate::app::welcome().await }
}

fn say(en: &str, fr: &str) {
    set_text("#fwSay", en);
    set_text("#fwSub", fr);
}

async fn watch() {
    ON.set(true);
    clear("#faceWin");
    say("Look at the camera", "Regardez la caméra");
    let mut lost = 0;
    while ON.get() {
        let v = call("face_frame", vec![]).await;
        if !ON.get() { return }
        if !v.on("ok") {
            lost += 1; // stopped from elsewhere
            if lost > 3 { ON.set(false); return come_in(false).await }
            sleep(150).await;
            continue;
        }
        draw("#faceWin", &v);
        let (en, fr) = words(&v);
        match v.str("stage").as_str() {
            "look" => { say(en, fr); sleep(66).await; }
            "yes" => {
                say("Welcome, sir", "Bienvenue, monsieur");
                beep(880.0);
                sleep(1150).await;
                ON.set(false);
                let then = v.at("then").clone();
                if then.is_object() { GREET.set(false); TALK.set(!then.on("text")); }
                come_in(true).await;
                if then.on("text") { spawn(send(then.str("text"), "voice")) }
                return;
            }
            "no" => {
                beep(220.0);
                let (left, nobody) = (v.num("left"), v.str("say") == "nobody");
                say(en, &if nobody { fr.to_string() } else if left > 0.0 { format!("{fr} · {left} {} left", if left == 1.0 { "try" } else { "tries" }) } else { "Your PIN, please · Votre code PIN".into() });
                sleep(2000).await;
                if !ON.get() { return }
                if nobody { return close().await }
                if left > 0.0 && call("face_check", vec![]).await.on("ok") { clear("#faceWin"); continue }
                ON.set(false);
                return come_in(false).await;
            }
            _ => {
                say("Camera problem", &v.str("error"));
                sleep(4000).await;
                if !ON.replace(false) { return }
                return come_in(false).await; // the PIN
            }
        }
    }
}

/// Not now: back to the bar.
pub async fn close() {
    ON.set(false);
    TALK.set(false);
    call("face_cancel", vec![]).await;
    call("collapse", vec![]).await;
    set_mode("bar");
    clear("#faceWin");
}

async fn pin_instead() {
    ON.set(false);
    call("face_cancel", vec![]).await;
    come_in(false).await;
}

pub fn render(s: &Value) {
    let f = s.at("face");
    let on = f.on("on");
    let chip = el("#chipFace");
    let txt = if !f.on("ready") { "Face ID · loading" } else if on && f.on("learned") { "Face ID · on" } else { "Face ID · set up" };
    crate::render::put_html(&chip, &format!("<i class=\"dot {}\"></i>{txt}", if on { "" } else { "dim" }));
    toggle(&chip, "setup", !on && f.on("ready"));
    body_toggle("face-ok", s.on("locked") && on && f.on("ready") && !f.on("pin_only"));
}

// ------------------------------------------------------------------------------------------------- learning the face

fn stage(st: &'static str, err: &str) {
    STAGE.set(st);
    let card = el("#fid .vid-card");
    let known = state().at("face").on("learned");
    toggle(&card, "need-pin", st == "pin");
    toggle(&card, "can-forget", st == "pin" && known);
    set_text("#fidErr", err);
    set_style("#fidGo", "display", if st == "look" { "none" } else { "" });
    set_text("#fidGo", if st == "done" { "Close" } else { "Start" });
    set_style("#fidCancel", "display", if st == "done" { "none" } else { "" });
    match st {
        "pin" => {
            clear("#fid");
            set_text("#fidPrompt", if known { "Learn your face again?" } else { "Teach Ultron your face" });
            set_text("#fidHint", "FRONT, LEFT, RIGHT, UP · 20 SECONDS · GOOD LIGHT, NO SUNGLASSES");
            crate::slots::clear("#fidPin");
            timeout(50, || focus("#fidPin"));
        }
        "look" => set_text("#fidHint", "NO PICTURE IS KEPT · AUCUNE IMAGE N'EST GARDÉE"),
        _ => {
            set_text("#fidPrompt", "Done, sir. I open only for you.");
            set_text("#fidHint", if state().at("guard").on("enrolled") { "YOUR PIN STILL WORKS · VOTRE CODE PIN MARCHE TOUJOURS" } else { "NOW SET UP VOICE ID, SO THAT I OBEY ONLY YOUR VOICE" });
        }
    }
}

pub fn open_setup() {
    let s = state().clone();
    if s.on("locked") { return }
    if !s.on("has_pin") { return crate::talk::toast("Create your PIN first, sir. · Créez d'abord votre code PIN.") }
    if !s.at("face").on("ready") { return crate::talk::toast("Face ID is still downloading, sir. · Face ID se télécharge encore.") }
    body_remove(&["setm-open"]);
    body_add(&["fid-open"]);
    stage("pin", "");
}

fn close_setup() {
    if STAGE.get() == "look" { call_cancel() }
    STAGE.set("pin");
    body_remove(&["fid-open"]);
    clear("#fid");
}

fn call_cancel() { crate::app::call_later("face_cancel", vec![]) }

async fn go() {
    match STAGE.get() {
        "done" => return close_setup(),
        "look" => return,
        _ => {}
    }
    let r = call("face_begin", vec![json!(input("#fidPin").value())]).await;
    if !r.on("ok") {
        crate::slots::fail("#fidPin");
        return stage("pin", match r.str("error").as_str() { "wrong_pin" => "WRONG PIN · CODE INCORRECT", "not_ready" => "STILL DOWNLOADING", _ => "NOT NOW" });
    }
    stage("look", "");
    while STAGE.get() == "look" {
        let v = call("face_frame", vec![]).await;
        if STAGE.get() != "look" { return }
        if !v.on("ok") { return stage("pin", "STOPPED") }
        draw("#fid", &v);
        let (en, fr) = words(&v);
        set_text("#fidPrompt", &format!("{en} · {fr}"));
        match v.str("stage").as_str() {
            "look" => sleep(66).await,
            "yes" => {
                beep(880.0);
                tick().await;
                stage("done", "");
                return speak("Face ID complete. From now on, I open only for you, sir.".into(), "en".into());
            }
            "no" => { beep(220.0); sleep(1800).await; return stage("pin", &format!("{} · TRY AGAIN", en.to_uppercase())) }
            _ => return stage("pin", &v.str("error").to_uppercase()),
        }
    }
}

async fn forget() {
    if !call("face_forget", vec![json!(input("#fidPin").value())]).await.on("ok") { return stage("pin", "TYPE YOUR PIN FIRST · TAPEZ VOTRE CODE") }
    tick().await;
    close_setup();
    crate::talk::toast("Face ID deleted, sir. · Face ID supprimé.");
}

/// The settings: which camera, and how often.
pub async fn settings(st: &Value) {
    let f = state().at("face").clone();
    set_text("#faceInfo", if f.on("on") { "On: your face opens Ultron, then your voice only says who is talking." } else { "Your face opens Ultron: seen from several sides, so a photo or a screen can't. Your PIN always works." });
    set_text("#setFace", if f.on("on") { "Change" } else { "Set up" });
    let again: web_sys::HtmlSelectElement = el("#setAgain").unchecked_into();
    again.set_value(&st.str("face_again"));
    let cam: web_sys::HtmlSelectElement = el("#setCam").unchecked_into();
    let names = call("face_cameras", vec![]).await;
    let mine = st.str("camera");
    let mut html = "<option value=\"\">Default camera</option>".to_string();
    let list: Vec<String> = names.as_array().map(|a| a.iter().map(js_string).collect()).unwrap_or_default();
    for n in list.iter().chain(Some(&mine).filter(|m| !m.is_empty() && !list.contains(m))) { html += &format!("<option value=\"{0}\">{0}</option>", esc(n)); }
    cam.set_inner_html(&html);
    cam.set_value(&mine);
}

pub fn bind() {
    on("#fwClose", "click", |_| spawn(close()));
    on("#fwPin", "click", |_| spawn(pin_instead()));
    on("#lockFace", "click", |_| spawn(open(true)));
    on("#chipFace", "click", |_| open_setup());
    on("#setFace", "click", |_| open_setup());
    on("#fidGo", "click", |_| spawn(go()));
    on("#fidCancel", "click", |_| close_setup());
    on("#fidForget", "click", |_| spawn(forget()));
    on("#fidPin", "keydown", |e| {
        if e.dyn_ref::<web_sys::KeyboardEvent>().is_some_and(|k| k.key() == "Enter") { e.prevent_default(); spawn(go()); }
        e.stop_propagation();
    });
    for (sel, key) in [("#setCam", "camera"), ("#setAgain", "face_again")] {
        on(sel, "change", move |_| {
            let v = el(sel).unchecked_ref::<web_sys::HtmlSelectElement>().value();
            spawn(async move { call("settings_set", vec![json!(key), json!(v)]).await; });
        });
    }
}
