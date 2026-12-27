//! The lock screen and its PIN pad: create a PIN the first time, then unlock with it (or say "Ultron").
use crate::app::{app, call, mode, tick};
use crate::slots;
use crate::talk::speak;
use crate::util::*;
use serde_json::{json, Value};

pub fn render_lock(s: &Value) {
    if slots::opening() {
        return; // the check mark first
    }
    let a = app();
    let need_setup = !s.on("has_pin");
    let locked = need_setup || s.on("locked");
    body_toggle("locked", locked);
    body_toggle("voice-unlock", locked && !need_setup && s.on("voice_unlock"));
    if !locked {
        a.pin_stage.set("unlock");
        return;
    }
    if need_setup && a.pin_stage.get() == "unlock" {
        a.pin_stage.set("create");
        slots::clear(PIN);
    }
    let (t, sub, hint) = match a.pin_stage.get() {
        "create" => ("WELCOME, SIR".to_string(), "FIRST START · PREMIER DÉMARRAGE".to_string(), "CREATE YOUR PIN (4–8 DIGITS) · CRÉEZ VOTRE CODE".to_string()),
        "confirm" => ("CONFIRM PIN".into(), "ONE MORE TIME · ENCORE UNE FOIS".into(), "RETYPE YOUR PIN · RETAPEZ LE CODE".into()),
        _ => {
            let mx = s.opt_num("max_strikes").filter(|m| *m != 0.0).unwrap_or(3.0);
            let sub = match s.str("lock_reason").as_str() {
                "strikes" => format!("VOICE NOT RECOGNISED {} TIMES · VOIX NON RECONNUE", js_num(mx)),
                "voice" => "UNKNOWN VOICE · VOIX INCONNUE".into(),
                "face" => "WAITING FOR YOUR FACE · VOTRE VISAGE".into(),
                "start" => "SECURE START · DÉMARRAGE SÉCURISÉ".into(),
                _ => "LOCKED BY OWNER · VERROUILLÉ".into(),
            };
            let hint = if a.listening.get() { "LISTENING… · J'ÉCOUTE…" } else if body_has("face-ok") { "SHOW YOUR FACE OR ENTER PIN · VISAGE OU CODE PIN" } else if s.on("voice_unlock") { "SAY “ULTRON” OR ENTER PIN · DITES « ULTRON »" } else { "ENTER PIN TO UNLOCK · ENTREZ LE CODE PIN" };
            if s.num("pin_blocked_for") > 0.0 {
                set_text("#pinErr", &format!("TOO MANY TRIES · WAIT {}s", js_num(s.num("pin_blocked_for"))));
            }
            ("ULTRON · LOCKED".into(), sub, hint.to_string())
        }
    };
    set_text("#lockTitle", &t);
    set_text("#lockSub", &sub);
    set_text("#lockHint", &hint);
    if mode() == "full" && !is_focused("#pinInput") {
        focus("#pinInput");
    }
}

fn redraw() {
    let s = crate::app::state().clone();
    render_lock(&s);
}

const PIN: &str = "#pinInput";

pub fn pin_key(k: &str) {
    if k == "ok" {
        return spawn(submit_pin());
    }
    slots::key(PIN, k);
    set_text("#pinErr", "");
}

fn pin_fail(msg: &str) {
    set_text("#pinErr", msg);
    slots::fail(PIN);
}

pub async fn submit_pin() {
    let a = app();
    if slots::opening() {
        return;
    }
    let pin = slots::value(PIN);
    if pin.len() < 4 {
        return pin_fail("PIN TOO SHORT · CODE TROP COURT");
    }
    match a.pin_stage.get() {
        "create" => {
            *a.first_pin.borrow_mut() = pin;
            slots::clear(PIN);
            a.pin_stage.set("confirm");
            redraw();
        }
        "confirm" => {
            if pin != *a.first_pin.borrow() {
                a.pin_stage.set("create");
                a.first_pin.borrow_mut().clear();
                redraw();
                return pin_fail("PINS DIFFERENT · CODES DIFFÉRENTS");
            }
            let r = call("set_pin", vec![json!(pin)]).await;
            a.first_pin.borrow_mut().clear();
            if !r.on("ok") {
                a.pin_stage.set("create");
                return pin_fail(&js_string(r.at("error")).to_uppercase());
            }
            slots::accept(PIN).await;
            a.pin_stage.set("unlock");
            tick().await;
            speak("Your PIN is set, sir. Welcome.".into(), "en".into());
        }
        _ => {
            let r = call("unlock", vec![json!(pin)]).await;
            if r.on("ok") {
                slots::accept(PIN).await;
                tick().await;
                speak("Welcome back, sir.".into(), "en".into());
                focus("#chatInput");
                return;
            }
            if r.str("error") == "blocked" {
                return pin_fail(&format!("TOO MANY TRIES · WAIT {}s", r.str("wait")));
            }
            let left = r.num("left");
            pin_fail(&format!("WRONG PIN · {} {} LEFT", r.str("left"), if left == 1.0 { "TRY" } else { "TRIES" }));
        }
    }
}

pub fn build_keypad() {
    let keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "del", "0", "ok"];
    let html: String = keys.iter().map(|k| format!("<button data-key=\"{k}\" class=\"{}\">{}</button>",
        if *k == "ok" { "ok" } else { "" }, match *k { "del" => "⌫", "ok" => "OK", k => k })).collect();
    set_html("#keypad", &html);
}
