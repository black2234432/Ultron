//! You talking and Ultron talking: sending a message, listening (the microphone in ultron.exe), Ultron's
//! deep voice (or a Windows voice until it is installed), the beeps and chimes, the toast and the orb's label.
use crate::app::{app, call, mode, state, tick};
use crate::render::{scroll_chat, set_bar_status};
use crate::lattice::{End, Loader};
use crate::util::*;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

fn synth() -> Option<web_sys::SpeechSynthesis> {
    // (Linux's web engine may have none)
    win().speech_synthesis().ok().filter(|s| !AsRef::<JsValue>::as_ref(s).is_undefined() && !AsRef::<JsValue>::as_ref(s).is_null())
}

/// The Windows voices, loaded now and again when Windows says the list changed.
pub fn load_voices() {
    let Some(s) = synth() else { return };
    let load = || {
        if let Some(s) = synth() {
            *app().voices.borrow_mut() = s.get_voices().iter().filter_map(|v| v.dyn_into().ok()).collect();
        }
    };
    load();
    let cb = Closure::<dyn FnMut()>::new(load);
    s.set_onvoiceschanged(Some(cb.as_ref().unchecked_ref()));
    cb.forget();
    // read by the crystal and the HUD every frame: loudness of Ultron's voice or of your microphone (null = unknown)
    set_global("ultronLevel", &Closure::<dyn FnMut() -> JsValue>::new(|| match level() {
        Some(l) => JsValue::from_f64(l),
        None => JsValue::NULL,
    }).into_js_value());
}

/// How loud Ultron (or you) are right now; None when nobody is being followed.
pub fn level() -> Option<f64> {
    let a = app();
    (a.following.get() || a.listening.get() || a.windows_voice.get()).then(|| a.voice_level.get())
}

fn pick_voice(lang: &str) -> Option<web_sys::SpeechSynthesisVoice> {
    let want = if lang == "fr" { "fr" } else { "en" };
    let voices = app().voices.borrow();
    let list: Vec<_> = voices.iter().filter(|v| v.lang().to_lowercase().starts_with(want)).collect();
    const MALE: [&str; 9] = ["paul", "henri", "claude", "david", "mark", "guy", "george", "ryan", "male"];
    list.iter().find(|v| { let n = v.name().to_lowercase(); MALE.iter().any(|m| n.contains(m)) })
        .or(list.first()).map(|v| (*v).clone())
}

/// Say `text` out loud (in the dashboard's language `lang`).
pub fn speak(text: String, lang: String) {
    let text = crate::code::spoken(&text, &lang);
    spawn(async move {
        let (off, deep) = { let s = state(); (s.get("speak") == Some(&Value::Bool(false)), s.at("voice").str("status") == "ready") };
        if off || text.is_empty() {
            return;
        }
        // 1) Ultron's own deep voice (Piper, in ultron.exe)
        if deep {
            if let Some(s) = synth() {
                s.cancel();
            }
            if truthy(&call("say", vec![json!(text), json!(lang)]).await) {
                spawn(follow_voice());
                return;
            }
        }
        // 2) fallback: a Windows voice, until the deep voice is installed
        let Some(s) = synth() else { return };
        s.cancel();
        let Ok(u) = web_sys::SpeechSynthesisUtterance::new_with_text(&text) else { return };
        if let Some(v) = pick_voice(&lang) {
            u.set_voice(Some(&v));
        }
        u.set_lang(if lang == "fr" { "fr-FR" } else { "en-GB" });
        u.set_pitch(0.55);
        u.set_rate(0.96);
        let start = Closure::<dyn FnMut()>::new(|| {
            body_add(&["speaking"]);
            set_orb_label("SPEAKING");
            spawn(follow_windows_voice());
        }).into_js_value();
        let end = Closure::<dyn FnMut()>::new(|| {
            app().windows_voice.set(false);
            body_remove(&["speaking"]);
            set_orb_label("");
        }).into_js_value();
        // each spoken word gives the orb a kick
        let word = Closure::<dyn FnMut()>::new(|| {
            let a = app();
            if a.windows_voice.get() {
                a.voice_level.set(a.voice_level.get().max(0.9));
            }
        }).into_js_value();
        u.set_onstart(Some(start.unchecked_ref()));
        u.set_onend(Some(end.unchecked_ref()));
        u.set_onerror(Some(end.unchecked_ref()));
        u.set_onboundary(Some(word.unchecked_ref()));
        s.speak(&u);
    });
}

/// The Windows voice gives no loudness, so the orb follows a speech-like rhythm
/// (syllables about 5 a second, louder and softer phrases), plus a kick per word.
pub async fn follow_windows_voice() {
    let a = app();
    if a.windows_voice.replace(true) {
        return;
    }
    let started = now_ms();
    while a.windows_voice.get() {
        let t = now_ms() - started;
        let syllable = 0.5 + 0.5 * (t * 0.031).sin();
        let phrase = 0.6 + 0.4 * (t * 0.0073).sin();
        let target = 0.22 + 0.5 * syllable * phrase;
        a.voice_level.set(target.max(a.voice_level.get() * 0.72));
        // the voice can end without telling us (Windows sometimes skips onend)
        if t > 1500.0 && !synth().map(|s| s.speaking()).unwrap_or(false) {
            break;
        }
        sleep(60).await;
    }
    a.windows_voice.set(false);
    a.voice_level.set(0.0);
}

/// Follow the real loudness of the deep voice to animate the orb and the waves.
pub async fn follow_voice() {
    let a = app();
    if a.following.get() {
        return;
    }
    a.following.set(true);
    body_add(&["speaking", "voice-live"]);
    set_orb_label("SPEAKING");
    let mut quiet = 0;
    let started = now_ms();
    while a.following.get() {
        let r = match a.api.try_call("voice_level", vec![]).await {
            Ok(r) => r,
            Err(_) => break,
        };
        let lvl = r.num("level");
        a.voice_level.set(lvl);
        if let Some(core) = q("#orb:not(.crystal) .core") {
            style(&core, "transform", &format!("scale({})", 1.0 + lvl * 0.28));
            style(&core, "filter", &format!("brightness({})", 1.0 + lvl * 0.8));
        }
        if !r.on("speaking") {
            quiet += 1;
            if quiet > 4 && now_ms() - started > 600.0 {
                break;
            }
        } else {
            quiet = 0;
        }
        sleep(80).await;
    }
    a.following.set(false);
    a.voice_level.set(0.0);
    if let Some(core) = q(".core") {
        style(&core, "transform", "");
        style(&core, "filter", "");
    }
    body_remove(&["speaking", "voice-live"]);
    set_orb_label("");
}

pub async fn stop_speaking() {
    if let Some(s) = synth() {
        s.cancel();
    }
    let _ = app().api.try_call("stop_speaking", vec![]).await;
    app().following.set(false);
    app().windows_voice.set(false);
}

/// The word under the orb; empty: what Ultron is doing anyway.
pub fn set_orb_label(txt: &str) {
    let e = el("#orbState");
    if has(&e, "greet") && txt.is_empty() {
        return;
    }
    let t = if !txt.is_empty() { txt } else if body_has("speaking") { "SPEAKING" } else if body_has("searching") { "SEARCHING THE WEB" } else { "STANDING BY" };
    e.set_text_content(Some(t));
}

pub fn toast(text: &str) {
    let t = el("#toast");
    t.set_text_content(Some(text));
    toggle(&t, "show", true);
    let a = app();
    clear_timeout(a.toast_timer.get());
    a.toast_timer.set(timeout(6000, || toggle(&el("#toast"), "show", false)));
}

// ------------------------------------------------------------------------------------------------- sounds

fn quiet() -> bool {
    state().get("sounds") == Some(&Value::Bool(false))
}

fn audio() -> Option<web_sys::AudioContext> {
    let a = app();
    if a.audio.borrow().is_none() {
        *a.audio.borrow_mut() = web_sys::AudioContext::new().ok();
    }
    a.audio.borrow().clone()
}

/// One soft sine note: `peak` loudness, `rise` and `fall` seconds after `t0`.
fn note(ctx: &web_sys::AudioContext, freq: f32, t0: f64, peak: f32, rise: f64, fall: f64, stop: f64) -> Option<()> {
    let o = ctx.create_oscillator().ok()?;
    let g = ctx.create_gain().ok()?;
    o.set_type(web_sys::OscillatorType::Sine);
    o.frequency().set_value(freq);
    o.connect_with_audio_node(&g).ok()?;
    g.connect_with_audio_node(&ctx.destination()).ok()?;
    g.gain().set_value_at_time(0.0001, t0).ok()?;
    g.gain().exponential_ramp_to_value_at_time(peak, t0 + rise).ok()?;
    g.gain().exponential_ramp_to_value_at_time(0.0001, t0 + fall).ok()?;
    o.start_with_when(t0).ok()?;
    o.stop_with_when(t0 + stop).ok()
}

pub fn beep(freq: f64) {
    if quiet() {
        return;
    }
    if let Some(ctx) = audio() {
        let t0 = ctx.current_time();
        note(&ctx, freq as f32, t0, 0.12, 0.01, 0.14, 0.15);
    }
}

/// A timer or reminder went off.
pub fn chime() {
    if quiet() {
        return;
    }
    if let Some(ctx) = audio() {
        for (i, f) in [880.0, 660.0, 990.0].into_iter().enumerate() {
            let t0 = ctx.current_time() + i as f64 * 0.18;
            note(&ctx, f, t0, 0.18, 0.02, 0.4, 0.42);
        }
    }
}

// ------------------------------------------------------------------------------------------------- chat

/// Send what you typed or said; Ultron answers in the chat (and out loud).
pub async fn send(text: String, source: &str) {
    let a = app();
    let text = text.trim().to_string();
    if text.is_empty() || a.busy.get() {
        return;
    }
    a.busy.set(true);
    body_add(&["thinking"]);
    set_orb_label("THINKING");
    // your bubble right away, while Ultron works
    let bx = el("#messages");
    let tmp = doc().create_element("div").expect("a div");
    tmp.set_class_name("msg user now");
    tmp.set_inner_html(&format!("<small>You · {} · now</small>{}", if source == "voice" { "🎙 voice" } else { "⌨ typed" }, crate::code::html(&text)));
    for old in all_in(&bx, ".ll") {
        old.remove(); // the time of the last answer
    }
    let loader = Loader::start();
    crate::prompt::set_busy(true);
    let _ = bx.append_child(&tmp);
    let _ = bx.append_child(loader.element());
    scroll_chat();
    match a.api.try_call("send_message", vec![json!(text), json!(source)]).await {
        Ok(r) => {
            tmp.remove();
            tick().await;
            loader.end(if r.str("action") == "stopped" { End::Stopped } else if r.on("ok") && !r.on("failed") { End::Done } else { End::Failed });
            scroll_chat();
            if r.on("ok") {
                *a.lang.borrow_mut() = r.str("lang");
                let action = r.str("action");
                crate::face::about(&action);
                if action == "dashboard" && mode() != "full" {
                    spawn(crate::app::expand(true));
                } else if action == "collapse" {
                    if mode() == "full" {
                        spawn(crate::app::collapse());
                    }
                } else if !r.on("silent") {
                    speak(r.str("reply"), r.str("lang"));
                }
            }
        }
        Err(e) => {
            loader.end(End::Failed);
            log_error(&e);
        }
    }
    a.busy.set(false);
    crate::prompt::set_busy(false);
    body_remove(&["thinking"]);
    set_orb_label("");
}

// ------------------------------------------------------------------------------------------------- ears

/// Listen to you (the microphone is in ultron.exe). Pressed again while listening: "I'm done talking".
pub async fn listen(from_wake: bool) {
    let a = app();
    let now = now_ms();
    if now - a.last_listen_call.get() < 400.0 {
        return; // the same key press can arrive twice
    }
    a.last_listen_call.set(now);
    if a.listening.get() {
        call("stop_listening", vec![]).await;
        return;
    }
    if a.busy.get() {
        return;
    }
    if body_has("face-ok") {
        return crate::faceid::open_to_talk().await;
    }
    let (locked, voice_unlock, ears) = { let s = state(); (s.on("locked"), s.on("voice_unlock"), s.at("listen").clone()) };
    if locked && !(from_wake || voice_unlock) {
        return;
    }
    if ears.str("status") != "ready" {
        toast(&match ears.str("status").as_str() {
            "loading" => "My ears are still loading, sir. One moment.".to_string(),
            "not_installed" => format!("Voice input isn't installed, sir. Run {}.", setup_command()),
            "off" => "Voice input is turned off in settings, sir.".to_string(),
            "error" => format!("My microphone failed, sir: {}", ears.str("error")),
            _ => "Voice input isn't ready yet, sir.".to_string(),
        });
        return;
    }
    stop_speaking().await;
    // first the beep, then the microphone: he must not take it for the noise of the room
    beep(660.0);
    sleep(180).await;
    let r = call("start_listening", vec![]).await;
    if !r.on("ok") {
        toast(&if r.str("error") == "busy" { "Still listening, sir.".to_string() } else { format!("I can't listen right now, sir ({}).", r.str("error")) });
        return;
    }
    a.listening.set(true);
    body_add(&["listening"]);
    set_orb_label("LISTENING");
    set_bar_status("Listening…");
    if body_has("locked") {
        set_text("#lockHint", "LISTENING… · J'ÉCOUTE…");
    }
    let mut result = Value::Null;
    loop {
        let st = match a.api.try_call("listen_status", vec![]).await {
            Ok(st) => st,
            Err(_) => break,
        };
        let lvl = st.num("level");
        a.voice_level.set(lvl);
        if let Some(ring) = q("#micRing") {
            style(&ring, "transform", &format!("scale({})", 1.0 + lvl * 0.5));
        }
        if st.str("state") == "transcribing" && !body_has("understanding") {
            body_remove(&["listening"]);
            body_add(&["understanding", "thinking"]);
            set_orb_label("UNDERSTANDING");
            set_bar_status("…");
            beep(520.0);
        }
        if st.str("state") == "idle" && st.on("result") && st.at("result").at("seq") == r.at("seq") {
            result = st.at("result").clone();
            break;
        }
        sleep(80).await;
    }
    a.listening.set(false);
    a.voice_level.set(0.0);
    body_remove(&["listening", "understanding", "thinking"]);
    set_orb_label("");
    set_bar_status("");
    if result.is_null() {
        return;
    }
    if result.on("unlocked") {
        crate::app::voice_unlocked(!result.on("text")).await;
    }
    match result.str("reason").as_str() {
        "unknown_voice" => {} // ultron.exe already told the dashboard (intruder)
        "unsure" => {
            toast("I'm not sure it's you, sir. Say it again, a little longer. · Répétez, monsieur, une phrase un peu plus longue.");
            crate::util::timeout(500, || spawn(listen(true)));
        }
        "no_sound" => toast("Your microphone gives no sound, sir. Is it muted, or is another one chosen? · Votre micro ne donne aucun son, monsieur."),
        "locked" => {
            toast("I'm locked, sir. Please enter your PIN. · Entrez votre code PIN.");
            tick().await;
        }
        "ok" if result.on("text") => {
            if mode() == "bar" {
                set_bar_status("Thinking…");
            }
            send(result.str("text"), "voice").await;
            set_bar_status("");
        }
        "no_speech" => toast("I didn't catch that, sir. · Je n'ai pas entendu, monsieur."),
        "mic_error" => toast(match os() {
            Os::Windows => "I can't reach the microphone, sir. Check Windows Settings → Privacy → Microphone.",
            Os::Mac => "I can't reach the microphone, sir. Check System Settings → Privacy & Security → Microphone.",
            Os::Linux => "I can't reach the microphone, sir. Check the sound settings: is one chosen, and not muted?",
        }),
        "error" => toast(&format!("Speech recognition failed, sir: {}", result.str("error"))),
        _ => {}
    }
}
