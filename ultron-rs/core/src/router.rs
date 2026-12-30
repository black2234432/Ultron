//! Fast command router: timers, reminders, objectives, memory, apps, music, PC, search, weather, phone, calendar.
//! Port of app/router.py, phrase for phrase (core/tests/router.rs replays 465 phrases against the Python answers).
//! Anything not recognised here goes to the brain (the local AI model).
use crate::i18n::{detect_lang, fmt_duration, t, ts};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::LazyLock;

macro_rules! rx {
    ($name:ident, $($p:expr),+ $(,)?) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(&[$($p),+].concat()).unwrap());
    };
}

// ------------------------------------------------------------------ what the router needs from Ultron

/// What the router may do. `Ultron` implements it; tests use a fake that records every call.
/// Methods that talk to a service return the same `{"ok": bool, ...}` objects as the Python version.
pub trait Context {
    /// Local wall-clock time (tests freeze it).
    fn now(&self) -> NaiveDateTime;
    fn add_timer(&self, seconds: f64, label: &str, lang: &str);
    fn add_reminder(&self, text: &str, due: NaiveDateTime, lang: &str);
    fn add_objective(&self, text: &str);
    fn remember(&self, fact: &str);
    fn open_target(&self, name: &str) -> Option<String>;
    fn open_url(&self, url: &str);
    fn lock(&self);
    fn stop_speaking(&self);
    fn log(&self, kind: &str, text: &str);
    fn play_music(&self, query: &str, kind: Option<&str>, by: Option<&str>, mine: bool) -> Value;
    fn music(&self, cmd: &str, value: Option<bool>) -> Value;
    fn set_volume(&self, v: Volume) -> Value;
    fn pc_command(&self, cmd: &str, target: Option<&str>) -> Value;
    fn web_search(&self, query: &str, lang: &str) -> Value;
    fn open_last_search(&self) -> Option<String>;
    fn weather(&self, place: Option<&str>, lang: &str) -> Value;
    fn phone_send(&self, text: &str) -> Value;
    fn phone_ring(&self) -> Value;
    fn last_reply(&self) -> Option<String>;
    /// Events: `{"ok", "source": "google"|"local", "events": [{"title", "start": epoch, "all_day"}]}`
    fn calendar_events(&self, start: NaiveDateTime, end: NaiveDateTime) -> Value;
    fn calendar_add(&self, title: &str, start: NaiveDateTime, end: Option<NaiveDateTime>, all_day: bool, lang: &str) -> Value;
    fn briefing(&self, lang: &str) -> String;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Volume {
    Level(i64),
    Delta(i64),
    Mute(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RouteResult {
    pub reply: String,
    pub lang: &'static str,
    pub actions: Vec<String>,
    /// show the reply but don't speak it
    pub silent: bool,
}

impl RouteResult {
    fn new(reply: impl Into<String>, lang: &'static str) -> Self {
        Self { reply: reply.into(), lang, actions: vec![], silent: false }
    }
    fn act(mut self, a: impl Into<String>) -> Self {
        self.actions.push(a.into());
        self
    }
    fn quiet(mut self) -> Self {
        self.silent = true;
        self
    }
    pub fn action(&self) -> Option<String> {
        (!self.actions.is_empty()).then(|| self.actions.join(" · "))
    }
}

type R = Option<RouteResult>;

// ------------------------------------------------------------------ small helpers

fn strip<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c| chars.contains(c))
}
fn words(s: &str) -> usize {
    s.split_whitespace().count()
}
fn first_group(c: &Captures) -> String {
    c.iter().skip(1).flatten().next().map(|m| m.as_str().to_string()).unwrap_or_default()
}
fn val(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}
fn ok(v: &Value) -> bool {
    v.get("ok").and_then(Value::as_bool).unwrap_or(false)
}
fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}
fn sub(re: &Regex, s: &str, with: &str) -> String {
    re.replace_all(s, with).into_owned()
}
fn re_i(p: &str) -> Regex {
    Regex::new(&format!("(?i){p}")).unwrap()
}

/// Python's urllib.parse.quote_plus.
pub fn quote_plus(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// lowercase, no accents, no punctuation: "Café Chill!" -> "cafe chill" (as app/spotify.py norm()).
pub fn norm(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        let base = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
            'ç' => "c",
            'è' | 'é' | 'ê' | 'ë' => "e",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'ñ' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => "o",
            'ù' | 'ú' | 'û' | 'ü' => "u",
            'ý' | 'ÿ' => "y",
            c if c.is_ascii() => {
                out.push(c);
                continue;
            }
            _ => "", // like NFKD + ascii "ignore": œ, emoji… disappear
        };
        out.push_str(base);
    }
    static NON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    NON.replace_all(&out, " ").trim().to_string()
}

fn mmss(seconds: f64) -> String {
    let s = seconds as i64;
    let (h, rem) = (s / 3600, s % 3600);
    let (m, s) = (rem / 60, rem % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}
fn hm(d: &NaiveDateTime) -> String {
    d.format("%H:%M").to_string()
}
fn midnight(d: &NaiveDateTime) -> NaiveDateTime {
    d.date().and_hms_opt(0, 0, 0).unwrap()
}
fn secs(s: f64) -> Duration {
    Duration::milliseconds((s * 1000.0).round() as i64)
}
/// epoch seconds -> local wall clock (as Python's datetime.fromtimestamp).
pub fn local_from_epoch(ts: f64) -> NaiveDateTime {
    Local.timestamp_millis_opt((ts * 1000.0) as i64).single().map(|d| d.naive_local()).unwrap_or_default()
}

// ------------------------------------------------------------------ wake word, durations, clock

// how Whisper may write "Ultron" (French and English pronunciations)
rx!(WAKE_RE, r"(?i)^\s*(?:hey\s+|ok\s+|dis\s+|eh\s+)?(?:ultr?ons?e?|altrons?|oultrons?|hultron)\b[\s,!.:;-]*");
rx!(DUR_RE, r"(?i)(\d+(?:[.,]\d+)?)\s*-?\s*(secondes?|seconds?|secs?|minutes?|mins?|mn|heures?|hours?|hrs?|h|m|s)\b");
// "at 18:30", "at 6pm", "à 18h30", "a 7h"
rx!(AT_RE, r"(?i)\b(?:at|à|a|vers)\s+(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\b");
rx!(IN_HEAD, r"(?i)\b(?:in|dans)\s+");
rx!(IN_STOP, r"(?i)\s+(?:to|de|d'|that|que|pour)\b");
rx!(HALF_RE, r"(?i)\b(?:half an hour|une demi[- ]heure|demi[- ]heure)\b");
rx!(AN_HOUR, r"(?i)\b(une|a|an|one)\s+(heure|hour)\b");

pub fn strip_wake(text: &str) -> String {
    WAKE_RE.replacen(text, 1, "").trim().to_string()
}

/// Whisper wrote his name at the beginning.
pub fn says_wake(text: &str) -> bool {
    WAKE_RE.is_match(text) || text.to_lowercase().split_whitespace().take(3).any(|w| w.contains("ultron"))
}

fn unit(u: &str) -> f64 {
    match u.to_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" | "seconde" | "secondes" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" | "mn" => 60.0,
        _ => 3600.0, // h, hr, hrs, hour(s), heure(s)
    }
}

pub fn parse_duration(text: &str) -> f64 {
    let mut total: f64 = DUR_RE.captures_iter(text)
        .map(|c| c[1].replace(',', ".").parse::<f64>().unwrap_or(0.0) * unit(&c[2]))
        .sum();
    let mut text = text.to_string();
    if HALF_RE.is_match(&text) {
        total += 1800.0;
        text = sub(&HALF_RE, &text, " "); // "half an hour" is not also "an hour"
    }
    if total == 0.0 && AN_HOUR.is_match(&text) {
        total = 3600.0;
    }
    total
}

/// "in 10 minutes to call mom" -> "10 minutes" (Python: IN_RE with a look-ahead).
fn in_duration(text: &str) -> Option<String> {
    for head in IN_HEAD.find_iter(text) {
        let rest = &text[head.end()..];
        let line = rest.split('\n').next().unwrap_or("");
        if line.is_empty() {
            continue;
        }
        let first = line.chars().next().unwrap().len_utf8();
        let cut = IN_STOP.find_at(line, first).map(|m| m.start()).unwrap_or(line.len());
        if cut == line.len() && line.len() != rest.len() {
            continue; // "$" not reached on a multi-line text
        }
        return Some(line[..cut].to_string());
    }
    None
}

pub fn parse_clock(text: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let m = AT_RE.captures(text)?;
    let mut hour: u32 = m[1].parse().ok()?;
    let minute: u32 = m.get(2).map_or(Some(0), |x| x.as_str().parse().ok())?;
    let suffix = m.get(3).map(|x| x.as_str().to_lowercase()).unwrap_or_default();
    if suffix == "pm" && hour < 12 {
        hour += 12;
    }
    if suffix == "am" && hour == 12 {
        hour = 0;
    }
    if hour > 23 || minute > 59 {
        return None;
    }
    let mut due = now.date().and_hms_opt(hour, minute, 0)?;
    if due <= now {
        due += Duration::days(1);
    }
    Some(due)
}

// (the word must end there: not the "to" of "tomorrow" or the "de" of "demain")
rx!(REM_BODY, r"(?i)\b(?:remind me|rappelle[- ]moi)\b.*?\b(?:(?:to|that|about|de|que|pour)\s+|d'|qu')(.+)$");
rx!(REM_IN, r"(?i)\b(?:in|dans)\s+\d+\s*\w+");
rx!(REM_PHONE, r"(?i)\s+(?:on my phone|sur mon (?:téléphone|telephone|portable))\b");

fn reminder_text(text: &str) -> String {
    let body = REM_BODY.captures(text).map(|c| c[1].to_string()).unwrap_or_else(|| text.to_string());
    let body = sub(&AT_RE, &body, "");
    let body = sub(&REM_IN, &body, "");
    let body = sub(&REM_PHONE, &body, "");
    let body = strip(&body, " .,!?");
    if body.is_empty() { text.trim().to_string() } else { body.to_string() }
}

// ------------------------------------------------------------------ the router

pub fn route(raw: &str, ctx: &dyn Context) -> R {
    let text = strip_wake(raw);
    if text.is_empty() {
        let lang = detect_lang(raw);
        return Some(RouteResult::new(t(lang, "Yes, sir?", "Oui, monsieur ?"), lang));
    }
    let lang = detect_lang(&text);
    let low = text.to_lowercase();
    type H = fn(&str, &str, &'static str, &dyn Context) -> R;
    const HANDLERS: [H; 22] = [stop, game, pc, lock, show, volume, media, timer, reminder, objective, remember, briefing,
                               calendar, phone, weather, youtube, music, results, search, live, close, open];
    HANDLERS.iter().find_map(|h| h(&text, &low, lang, ctx))
}

// --- handlers -----------------------------------------------------------------

rx!(STOP_RE, r"^(?:(stop|stop talking|be quiet|quiet|silence|shut up|enough|tais[- ]toi|chut|arrête|arrete|",
    r"arrête de parler|ça suffit|ca suffit)[ .!]*)$");
fn stop(_: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !STOP_RE.is_match(low) {
        return None;
    }
    ctx.stop_speaking();
    Some(RouteResult::new(t(lang, "Of course, sir.", "Bien, monsieur."), lang).act("voice stopped").quiet())
}

// games.rs: he closes when a game starts; the owner says what is one
rx!(GAME_RE, r"(?i)^(.{1,40}?)(?:\s+(is not|isn'?t|isn’t|is|n'est pas|n’est pas|est)|((?:'|’)est(?: pas)?))\s+(?:a|un)\s+(?:video ?game|game|jeu(?: vid[ée]o)?)[\s.!]*$");
rx!(GAME_C, r"(?i)[\s,]+c[ea]?$");
fn game(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = GAME_RE.captures(text)?;
    let whole = sub(&GAME_C, &m[1], ""); // "Paint, c'est un jeu"
    let how = m.get(2).or(m.get(3))?.as_str().to_lowercase();
    let (name, yes) = (strip(&whole, " \"“”«»"), !(how.contains("n't") || how.contains("n’t") || how.contains("not") || how.contains("pas") || how == "isnt"));
    // "what is a game", "chess and go is a game": not about a program
    if words(name) > 5 || name.to_lowercase().split(' ').next().is_some_and(|w| ["what", "which", "who", "why", "how", "life", "qu", "que", "quel", "quelle", "qui", "tell", "explain"].contains(&w)) { return None }
    let res = ctx.pc_command(if yes { "game" } else { "not_game" }, Some(name));
    if !ok(&res) { return None }
    let name = res.get("name").map(val).unwrap_or_default();
    Some(RouteResult::new(if yes { ts(lang, format!("Noted, sir. When {name} starts, I close and leave it the whole PC."), format!("C'est noté, monsieur. Quand {name} démarre, je me ferme et lui laisse tout le PC.")) }
        else { ts(lang, format!("Noted, sir. I stay when {name} starts."), format!("C'est noté, monsieur. Je reste quand {name} démarre.")) }, lang).act("games"))
}

rx!(LOCK_RE, r"^(lock|lock (?:yourself|the dashboard|up)|verrouille(?:-toi)?|verrouiller)\b");
fn lock(_: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !LOCK_RE.is_match(low) {
        return None;
    }
    ctx.lock();
    ctx.log("security", "Locked by owner");
    Some(RouteResult::new(t(lang, "Locking down, sir.", "Verrouillage, monsieur."), lang).act("locked"))
}

rx!(SHOW_RE, r"^(?:(show yourself|show (?:me )?(?:the |your )?dashboard|open (?:the |your )?dashboard|wake up|",
    r"montre[- ]toi|affiche[- ]toi|réveille[- ]toi|reveille[- ]toi|",
    r"(?:ouvre|affiche|montre)(?:[- ]moi)? (?:le |ton )?tableau de bord)[ .!]*)$");
rx!(HIDE_RE, r"^(?:(hide|hide yourself|minimi[sz]e(?: yourself)?|close (?:the |your )?dashboard|go away|",
    r"cache[- ]toi|réduis[- ]toi|reduis[- ]toi|ferme[- ]toi|",
    r"(?:ferme|cache|réduis|reduis) (?:le |ton )?tableau de bord)[ .!]*)$");
fn show(_: &str, low: &str, lang: &'static str, _: &dyn Context) -> R {
    if SHOW_RE.is_match(low) {
        return Some(RouteResult::new(t(lang, "At your service, sir.", "À votre service, monsieur."), lang).act("dashboard").quiet());
    }
    if HIDE_RE.is_match(low) {
        return Some(RouteResult::new(t(lang, "As you wish, sir.", "Comme vous voudrez, monsieur."), lang).act("collapse").quiet());
    }
    None
}

// --- volume, music, PC ------------------------------------------------------------

rx!(POLITE, r"(?i)[\s,]*(?:please|s'il te pla[iî]t|s'il vous pla[iî]t|stp|svp|merci)[\s.!]*$");
const NUM: &str = r"(\d{1,3})\s*(?:%|pour ?cents?|percent|per ?cent)?";
rx!(VOL_SET_RE,
    r"(?i)^(?:(?:set|put|turn|change)\s+(?:the\s+)?(?:volume|sound)\s+(?:to|at)\s+|volume\s+(?:to\s+|at\s+|à\s+|a\s+|sur\s+)?|",
    r"(?:mets?|mettre|règle|regle|régler|regler)\s+(?:le\s+)?(?:volume|son)\s+(?:à|a|sur)\s+|(?:son|volume)\s+(?:à|a)\s+)",
    NUM, r"[\s.!]*$");
rx!(VOL_MAX_RE, r"(?i)^(?:max(?:imum)? volume|volume (?:au |to )?max(?:imum)?|(?:mets? )?(?:le )?(?:son|volume) à fond|",
    r"(?:mets? )?(?:le )?(?:son|volume) au max(?:imum)?|full volume)[\s.!]*$");
rx!(VOL_UP_RE,
    r"(?i)\b(?:volume up|turn (?:it |the (?:volume|music|sound) )?up|turn up the (?:volume|music|sound)|louder|",
    r"(?:increase|raise) (?:the )?(?:volume|sound)|monte[rz]? (?:un peu |encore )?(?:le )?(?:son|volume)|plus fort|",
    r"augmente[rz]? (?:un peu |encore )?(?:le )?(?:son|volume))\b");
rx!(VOL_DOWN_RE,
    r"(?i)\b(?:volume down|turn (?:it |the (?:volume|music|sound) )?down|turn down the (?:volume|music|sound)|quieter|softer|",
    r"(?:decrease|lower|reduce) (?:the )?(?:volume|sound)|baisse[rz]? (?:un peu |encore )?(?:le )?(?:son|volume)|moins fort|",
    r"diminue[rz]? (?:un peu |encore )?(?:le )?(?:son|volume))\b");
rx!(MUTE_RE, r"(?i)^(?:mute(?: (?:the )?(?:sound|volume|pc|computer|audio))?|coupe[rz]? le son|",
    r"(?:mets?|mettre) (?:le son |le pc )?en sourdine|sourdine)[\s.!]*$");
rx!(UNMUTE_RE, r"(?i)^(?:unmute(?: (?:the )?(?:sound|volume|pc|computer|audio))?|sound on|",
    r"(?:remets?|réactive|reactive|rétablis|retablis|rallume) le son|",
    r"(?:enlève|enleve|retire|désactive|desactive) (?:la )?sourdine)[\s.!]*$");
rx!(BARE_LOUD, r"^(?:louder|quieter|softer|plus fort|moins fort)$");
rx!(VOL_BY, r"(?i)\b(?:by|de)\s+", NUM);
rx!(VOL_LOT, r"(?i)\b(?:a lot|much|way|beaucoup|bien plus|vraiment)\b");
rx!(VOL_BIT, r"(?i)\b(?:a bit|a little|slightly|un peu|légèrement|legerement)\b");

pub fn parse_volume(text: &str) -> Option<Volume> {
    let low = sub(&POLITE, &text.to_lowercase(), "");
    let low = strip(&low, " .!");
    if UNMUTE_RE.is_match(low) {
        return Some(Volume::Mute(false));
    }
    if MUTE_RE.is_match(low) {
        return Some(Volume::Mute(true));
    }
    if let Some(m) = VOL_SET_RE.captures(low) {
        return Some(Volume::Level(m[1].parse::<i64>().unwrap_or(0).clamp(0, 100)));
    }
    if VOL_MAX_RE.is_match(low) {
        return Some(Volume::Level(100));
    }
    let (up, down) = (VOL_UP_RE.find(low), VOL_DOWN_RE.find(low));
    let hit = up.or(down)?;
    if words(low) > 9 {
        return None;
    }
    // bare "plus fort" / "louder" only as a short command, not inside a question ("qui est plus fort, Messi ou…")
    if BARE_LOUD.is_match(hit.as_str()) && words(low) > 5 {
        return None;
    }
    let step = if let Some(m) = VOL_BY.captures(low) {
        m[1].parse().unwrap_or(10)
    } else if VOL_LOT.is_match(low) {
        25
    } else if VOL_BIT.is_match(low) {
        5
    } else {
        10
    };
    Some(Volume::Delta(if up.is_some() { step } else { -step }))
}

fn volume(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let v = parse_volume(text)?;
    let res = ctx.set_volume(v);
    if !ok(&res) {
        if res.get("error").and_then(Value::as_str) == Some("not_yet") {
            return Some(RouteResult::new(not_yet(lang), lang));
        }
        return Some(RouteResult::new(t(lang, "I can't reach the volume on this system, sir.",
                                       "Je n'ai pas accès au volume sur ce système, monsieur."), lang));
    }
    let level = res.get("level").cloned().unwrap_or(Value::Null);
    if let Volume::Mute(m) = v {
        let reply = if m { t(lang, "Muted, sir.", "Son coupé, monsieur.") } else { t(lang, "Sound is back, sir.", "Le son est rétabli, monsieur.") };
        let r = RouteResult::new(reply, lang).act(if m { "muted" } else { "unmuted" });
        return Some(if m { r.quiet() } else { r });
    }
    if level.is_null() {
        let louder = matches!(v, Volume::Delta(d) if d > 0);
        let reply = t(lang, if louder { "Louder, sir." } else { "Quieter, sir." }, if louder { "Plus fort, monsieur." } else { "Moins fort, monsieur." });
        return Some(RouteResult::new(reply, lang).act("volume"));
    }
    let l = val(&level);
    Some(RouteResult::new(ts(lang, format!("Volume at {l} %, sir."), format!("Volume à {l} %, monsieur.")), lang).act(format!("volume {l}%")))
}

/// R2: parts not rebuilt in Rust yet answer with this (code "not_yet").
pub fn not_yet(lang: &str) -> String {
    t(lang, "That part of me isn't rebuilt in Rust yet, sir. It comes back in a later stage.",
      "Cette partie de moi n'est pas encore reconstruite en Rust, monsieur. Elle revient dans une prochaine étape.").into()
}

static MEDIA: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    let r = |p: &[&str]| Regex::new(&p.concat()).unwrap();
    vec![
        ("pause", r(&[r"^(?:pause|pause (?:the |la |le )?(?:music|song|track|musique|chanson|morceau|titre|spotify)|",
            r"stop (?:the )?(?:music|song|track|spotify)|(?:mets?|mettre) (?:la musique |la chanson |spotify )?en pause|",
            r"(?:arrête|arrete|arrêter|coupe|couper|stoppe) (?:la |le )?(?:musique|chanson|spotify|morceau)|",
            r"pause (?:la )?musique)$"])),
        ("resume", r(&[r"^(?:resume|unpause|play|continue|resume (?:the )?(?:music|song|playback)|continue (?:the )?(?:music|song)|",
            r"play (?:some )?music|(?:reprends|reprend|reprendre)(?:[- ]la)?(?: la)?(?: musique| lecture| chanson)?|",
            r"(?:relance|remets|remet|rallume)[sz]? la musique|enlève la pause|enleve la pause|lecture|",
            r"(?:mets?|mettre|joue) (?:de la |la )?musique)$"])),
        ("next", r(&[r"^(?:next|skip|next (?:song|track|one)|skip (?:this |the )?(?:song|track|one)?|play the next (?:song|track|one)|",
            r"(?:la |le )?suivante?|(?:chanson|musique|titre|morceau|piste) suivante?|",
            r"passe(?:r)? (?:à la suivante|au suivant|à la chanson suivante|cette chanson|la chanson|ce morceau|ce titre)|",
            r"change (?:de|la) (?:chanson|musique|morceau)|",
            r"(?:mets?|joue) (?:la |le )?(?:chanson |musique |titre |morceau )?suivante?)$"])),
        ("prev", r(&[r"^(?:previous|back|go back|previous (?:song|track|one)|last song|play the previous (?:song|track|one)|",
            r"go back (?:a|one) (?:song|track)|(?:la |le )?précédente?|(?:la |le )?precedente?|",
            r"(?:chanson|musique|titre|morceau|piste) (?:précédente?|precedente?|d'avant)|",
            r"(?:reviens|revenir|retourne) (?:à la |a la )?(?:chanson |musique )?(?:précédente?|precedente?|d'avant)|",
            r"(?:remets?|joue) (?:la |le )?(?:chanson |morceau |titre )?(?:précédente?|precedente?|d'avant))$"])),
        ("now", r(&[r"^(?:what(?:'s| is) (?:this|playing|this song|that song|the song)|what song is (?:this|that|playing)|",
            r"which song is (?:this|that|playing)|who(?:'s| is) (?:singing|this)|who sings (?:this|that)(?: song)?|",
            r"(?:what's|what is) playing(?: right now| now)?|",
            r"c'est quoi (?:cette|la|ce) (?:chanson|musique|morceau|titre)|quelle est (?:cette|la) chanson|",
            r"qu'est-ce qui (?:joue|passe)|qui chante(?: ça| ca| cette chanson)?|c'est quoi (?:le|ce) titre)$"])),
        ("like", r(&[r"^(?:(?:like|save|love) (?:this|the|that) (?:song|track)|i (?:like|love) this (?:song|track)|",
            r"add (?:this|the) (?:song|track) to (?:my )?(?:liked songs|likes|favou?rites|library)|",
            r"j'aime (?:bien |beaucoup )?(?:cette|la) chanson|j'adore (?:cette|la) chanson|",
            r"(?:like|sauvegarde|enregistre|garde) (?:cette|la) chanson|(?:like|sauvegarde|enregistre) ce (?:titre|morceau)|",
            r"ajoute (?:cette|la) chanson (?:à|a|aux|dans) (?:mes )?(?:titres likés|titres likes|favoris|coups de c(?:oe|œ)ur))$"])),
        ("shuffle", r(&[r"^(?:shuffle(?: on| off)?|turn (?:on|off) shuffle|shuffle (?:mode )?(?:on|off)|(?:stop|no) shuffl(?:e|ing)|",
            r"(?:active|désactive|desactive|arrête|arrete|mets|enlève|enleve)?\s*(?:le |la )?(?:mode |lecture )?(?:aléatoire|aleatoire)",
            r"(?: activée?| désactivée?)?)$"])),
    ]
});
rx!(ON_SPOTIFY_END, r"\s+(?:on|sur) spotify$");
rx!(SHUFFLE_OFF, r"\b(?:off|stop|no|désactive|desactive|arrête|arrete|enlève|enleve|désactivée?)\b");

pub fn parse_media(text: &str) -> Option<(&'static str, Option<bool>)> {
    let low = sub(&POLITE, &text.to_lowercase(), "");
    let low = sub(&ON_SPOTIFY_END, strip(&low, " .!?"), "");
    for (cmd, re) in MEDIA.iter() {
        if re.is_match(&low) {
            let value = (*cmd == "shuffle").then(|| !SHUFFLE_OFF.is_match(&low));
            return Some((cmd, value));
        }
    }
    None
}

fn media(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let (cmd, value) = parse_media(text)?;
    let res = ctx.music(cmd, value);
    if !ok(&res) {
        return Some(RouteResult::new(music_error(get_str(&res, "error"), lang), lang));
    }
    match cmd {
        "now" => {
            let Some(track) = get_str(&res, "track") else {
                return Some(RouteResult::new(t(lang, "Nothing is playing on Spotify, sir.", "Rien ne joue sur Spotify, monsieur."), lang));
            };
            let by = get_str(&res, "artist").unwrap_or("");
            Some(RouteResult::new(ts(lang, format!("This is {track} by {by}, sir."), format!("C'est {track}, de {by}, monsieur.")), lang).act("now playing"))
        }
        "like" => Some(RouteResult::new(ts(lang,
            format!("Added {} to your Liked Songs, sir.", get_str(&res, "track").unwrap_or("it")),
            format!("{} est ajouté à vos titres likés, monsieur.", get_str(&res, "track").unwrap_or("Le titre"))), lang).act("♥ saved")),
        "shuffle" => {
            let on = value.unwrap_or(true);
            Some(RouteResult::new(t(lang, if on { "Shuffle on, sir." } else { "Shuffle off, sir." },
                                    if on { "Lecture aléatoire activée, monsieur." } else { "Lecture aléatoire désactivée, monsieur." }), lang)
                .act(if on { "shuffle on" } else { "shuffle off" }))
        }
        _ => {
            let (en, fr, icon) = match cmd {
                "pause" => ("Paused, sir.", "En pause, monsieur.", "⏸ pause"),
                "resume" => ("Resuming, sir.", "Je relance la musique, monsieur.", "▶ play"),
                "next" => ("Next track, sir.", "Titre suivant, monsieur.", "⏭ next"),
                _ => ("Previous track, sir.", "Titre précédent, monsieur.", "⏮ previous"),
            };
            // quiet replies for quick media actions: the music says it all
            Some(RouteResult::new(t(lang, en, fr), lang).act(icon).quiet())
        }
    }
}

rx!(PLAY_RE, r"(?i)^(?:play|put on|listen to|i want to (?:hear|listen to)|joue|jouer|mets|mettre|met|écoute|ecoute|",
    r"je veux écouter|je veux ecouter|lance|lancer|start)\s+(.+)$");
rx!(NOT_MUSIC, r"(?i)^(?:un |une |le |la |l'|a |an |the )?(?:minuteur|timer|rappel|reminder|alarme|alarm|réveil|reveil|volume|son\b|",
    r"pause|en pause|chrono|compte)");
rx!(MUSIC_CUE, r"(?i)\b(?:playlist|album|song|track|music|chanson|musique|titre|morceau|artist|artiste|spotify|",
    r"liked|favou?rites|favoris|likés|likes)\b");
rx!(WITH_SPOTIFY, r"(?i)\s+(?:on|sur|with|avec)\s+spotify$");
rx!(MINE_RE, r"^(?:my|ma|mon|mes)\b");
rx!(ARTICLE_RE, r"(?i)^(?:my|ma|mon|mes|the|la|le|les|l')\s*");
rx!(PLAYLIST_WORD, r"\bplaylist\b");
rx!(PL_ARTICLE, r"(?i)\b(?:my|ma|mon|the|la|le|a|une|un)\b\s*");
rx!(PL_PLAYLISTS, r"(?i)\bplaylists?\b");
rx!(PL_CALLED, r"(?i)^\s*(?:called|named|appelée|appelee|nommée|nommee|qui s'appelle)\s+");
rx!(PL_DE_TEST, r"(?i)^\s*(?:de|d')\s");
rx!(PL_DE, r"(?i)^\s*(?:de|d')\s*");
rx!(ALBUM_RE, r"(?i)^(?:the |l'|l’|un |an |a )?album\s+(.+)$");
rx!(ARTIST_RE, r"(?i)^(?:the |l'|l’)?(?:artist|artiste)\s+(.+)$");
rx!(TRACK_RE, r"(?i)^(?:the |la |le |this |cette |ce )?(?:song|track|chanson|titre|morceau)\s+(.+)$");
rx!(SOME_RE, r"(?i)^(?:some|du|de la|de l'|des)\s+(?:music by |songs by |musique de |chansons de )?(.+)$");
rx!(SONGS_BY, r"(?i)^(?:music|songs|something|musique|chansons|quelque chose) (?:by|de|d')\s*(.+)$");
rx!(BY_SPLIT, r"(?i)\s+(?:by|from|de|d'|par)\s+");

pub const LIKED: [&str; 17] = ["liked", "liked songs", "my liked songs", "favorites", "favourites", "my favorites", "my favourites",
    "titres likés", "titres likes", "mes titres likés", "mes titres likes", "mes favoris", "favoris",
    "coups de coeur", "mes coups de coeur", "coups de cœur", "mes coups de cœur"];

#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub query: String,
    pub kind: Option<&'static str>,
    pub by: Option<String>,
    pub mine: bool,
}

/// "play my Focus playlist" -> Play { query: "Focus", kind: playlist, by: None, mine: true }
pub fn parse_play(text: &str) -> Option<Play> {
    let text = sub(&POLITE, text.trim(), "");
    let text = strip(&text, " .!?");
    let m = PLAY_RE.captures(text)?;
    let verb = text.split_whitespace().next().unwrap_or("").to_lowercase();
    let rest = m[1].trim().to_string();
    let on_spotify = WITH_SPOTIFY.is_match(&rest);
    let mut rest = sub(&WITH_SPOTIFY, &rest, "").trim().to_string();
    if rest.is_empty() || NOT_MUSIC.is_match(&rest) {
        return None;
    }
    if ["lance", "lancer", "start"].contains(&verb.as_str()) && !(on_spotify || MUSIC_CUE.is_match(&rest)) {
        return None; // "lance Chrome" is for opening apps
    }
    let low = rest.to_lowercase();
    let mine = MINE_RE.is_match(&low);
    let bare = ARTICLE_RE.replacen(&rest, 1, "").into_owned();
    if LIKED.iter().any(|l| norm(l) == norm(&bare) || norm(l) == norm(&rest)) {
        return Some(Play { query: "liked songs".into(), kind: Some("liked"), by: None, mine: true });
    }
    let quotes = " '\"“”«»";
    let mut kind: Option<&'static str> = None;
    if PLAYLIST_WORD.is_match(&low) {
        let q = PL_ARTICLE.replacen(&rest, 1, "").into_owned();
        let q = sub(&PL_PLAYLISTS, &q, "");
        let mut q = PL_CALLED.replacen(&q, 1, "").into_owned();
        if PL_DE_TEST.is_match(&q) {
            let m = PL_DE.find(&q).unwrap();
            if !q[m.end()..].is_empty() {
                q = q[m.end()..].to_string(); // Python: (?=\S) after the spaces
            }
        }
        return Some(Play { query: strip(&q, quotes).into(), kind: Some("playlist"), by: None, mine });
    }
    if let Some(m) = ALBUM_RE.captures(&rest) {
        kind = Some("album");
        rest = m[1].to_string();
    } else if let Some(m) = ARTIST_RE.captures(&rest) {
        return Some(Play { query: strip(&m[1], " '\"").into(), kind: Some("artist"), by: None, mine: false });
    } else if let Some(m) = TRACK_RE.captures(&rest) {
        kind = Some("track");
        rest = m[1].to_string();
    } else if let Some(m) = SOME_RE.captures(&rest) {
        // "some jazz", "du rap", "de la musique classique", "songs by Daft Punk"
        return Some(Play { query: strip(&m[1], " '\"").into(), kind: Some("playlist"), by: None, mine: false });
    } else if let Some(m) = SONGS_BY.captures(&rest) {
        return Some(Play { query: strip(&m[1], " '\"").into(), kind: Some("artist"), by: None, mine: false });
    }
    let mut by = None;
    let parts: Vec<&str> = BY_SPLIT.splitn(&rest, 2).collect();
    if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() && words(parts[1]) <= 5 {
        by = Some(strip(parts[1], " '\"").to_string());
        rest = parts[0].to_string();
        kind = kind.or(Some("track"));
    }
    let q = strip(&rest, quotes);
    if q.is_empty() {
        return None;
    }
    Some(Play { query: q.into(), kind, by, mine })
}

fn music(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let p = parse_play(text)?;
    let res = ctx.play_music(&p.query, p.kind, p.by.as_deref(), p.mine);
    Some(music_result(&res, &p, lang))
}

fn music_result(res: &Value, p: &Play, lang: &'static str) -> RouteResult {
    let what = match p.by.as_deref().filter(|b| !b.is_empty()) {
        Some(by) => format!("{} {} {by}", p.query, t(lang, "by", "de")),
        None => p.query.clone(),
    };
    if !ok(res) {
        if get_str(res, "error") == Some("not_found") {
            return RouteResult::new(ts(lang, format!("I couldn't find {what} on Spotify, sir."),
                                       format!("Je n'ai pas trouvé « {what} » sur Spotify, monsieur.")), lang);
        }
        return RouteResult::new(music_error(get_str(res, "error"), lang), lang);
    }
    if get_str(res, "via") == Some("search") {
        return RouteResult::new(ts(lang,
            format!("Spotify isn't connected to me yet, sir, so I've opened the search for {what}. Connect it from the dashboard and I'll press play myself."),
            format!("Spotify n'est pas encore connecté, monsieur : j'ai ouvert la recherche « {what} ». Connectez-le depuis le tableau de bord et je lancerai la lecture moi-même.")),
            lang).act("Spotify search");
    }
    let name = get_str(res, "name").unwrap_or(&p.query).to_string();
    let by = get_str(res, "by").unwrap_or("");
    let mine = res.get("mine").and_then(Value::as_bool).unwrap_or(false);
    let reply = match get_str(res, "kind") {
        Some("liked") => t(lang, "Playing your Liked Songs, sir.", "Je lance vos titres likés, monsieur.").to_string(),
        Some("playlist") if mine => ts(lang, format!("Playing your {name} playlist, sir."), format!("Je lance votre playlist {name}, monsieur.")),
        Some("playlist") => ts(lang, format!("Playing the playlist {name}, sir."), format!("Je lance la playlist {name}, monsieur.")),
        Some("album") => ts(lang,
            format!("Playing the album {name}{}, sir.", if by.is_empty() { String::new() } else { format!(" by {by}") }),
            format!("Je lance l'album {name}{}, monsieur.", if by.is_empty() { String::new() } else { format!(" de {by}") })),
        Some("artist") => ts(lang, format!("Playing {name}, sir."), format!("Je lance {name}, monsieur.")),
        _ => ts(lang,
            format!("Playing {name}{}, sir.", if by.is_empty() { String::new() } else { format!(" by {by}") }),
            format!("Je lance {name}{}, monsieur.", if by.is_empty() { String::new() } else { format!(" de {by}") })),
    };
    RouteResult::new(reply, lang).act(format!("♫ {name}"))
}

fn music_error(code: Option<&str>, lang: &str) -> String {
    let (en, fr) = match code.unwrap_or("") {
        "no_device" => ("Spotify isn't open on any device, sir. I've tried to start it; ask me again in a moment.",
                        "Spotify n'est ouvert sur aucun appareil, monsieur. J'ai essayé de le lancer ; redemandez-moi dans un instant."),
        "premium" => ("Spotify says this needs a Premium account, sir.", "Spotify indique qu'il faut un compte Premium, monsieur."),
        "auth" => ("My access to Spotify has expired, sir. Please reconnect it from the dashboard.",
                   "Mon accès à Spotify a expiré, monsieur. Reconnectez-le depuis le tableau de bord."),
        "offline" => ("I can't reach Spotify, sir. Is the internet connected?", "Je n'arrive pas à joindre Spotify, monsieur. Internet est-il connecté ?"),
        "not_connected" => ("That needs Spotify to be connected, sir. Click “Spotify” at the top of the dashboard.",
                            "Il faut d'abord connecter Spotify, monsieur. Cliquez sur « Spotify » en haut du tableau de bord."),
        "no_keys" => ("I can't reach the media keys on this system, sir.", "Je n'ai pas accès aux touches multimédia sur ce système, monsieur."),
        "not_found" => ("Nothing is playing, sir.", "Rien ne joue, monsieur."),
        "not_yet" => return not_yet(lang),
        _ => ("Spotify refused that request, sir.", "Spotify a refusé cette demande, monsieur."),
    };
    t(lang, en, fr).into()
}

rx!(LOCK_PC_RE, r"(?i)^(?:lock|verrouille[rz]?|bloque[rz]?)\s+(?:the |my |this |l'|l’|le |la |mon |ma |cet |cette |ce )?",
    r"(?:computer|pc|laptop|screen|session|windows|mac|linux|ordinateur|ordi|écran|ecran|portable)\b");
rx!(SHOT_RE, r"(?i)\b(?:screenshot|screen ?shot|capture (?:d'|d’)?(?:é|e)cran|capture (?:de |l'|l’)(?:é|e)cran|",
    r"(?:take|grab) a (?:picture|capture) of (?:the|my) screen|(?:fais|prends|faire|prendre) une capture)\b");

fn pc(_: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if LOCK_PC_RE.is_match(low) {
        let res = ctx.pc_command("lock", None);
        if !ok(&res) {
            return Some(RouteResult::new(if get_str(&res, "error") == Some("not_yet") { not_yet(lang) } else {
                t(lang, "I can't lock this computer, sir.", "Je ne peux pas verrouiller cet ordinateur, monsieur.").into() }, lang));
        }
        return Some(RouteResult::new(t(lang, "Locking the computer, sir.", "Je verrouille l'ordinateur, monsieur."), lang).act("PC locked"));
    }
    if SHOT_RE.is_match(low) && words(low) <= 10 {
        let res = ctx.pc_command("screenshot", None);
        if !ok(&res) {
            return Some(RouteResult::new(if get_str(&res, "error") == Some("not_yet") { not_yet(lang) } else {
                t(lang, "I couldn't take the screenshot, sir.", "Je n'ai pas pu faire la capture, monsieur.").into() }, lang));
        }
        return Some(RouteResult::new(t(lang, "Screenshot saved in Pictures, Ultron folder, sir.",
                                       "Capture enregistrée dans Images, dossier Ultron, monsieur."), lang).act("screenshot"));
    }
    None
}

rx!(CLOSE_RE, r"(?i)^(?:close|quit|exit|kill|ferme|fermer|quitte|quitter)\s+(.+)$");
fn close(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = CLOSE_RE.captures(text)?;
    let target = sub(&POLITE, &m[1], "");
    let target = strip(&target, " .!?");
    let res = ctx.pc_command("close", Some(target));
    let name = res.get("name").map(val).unwrap_or_else(|| "None".into());
    if ok(&res) {
        return Some(RouteResult::new(ts(lang, format!("{name} is closed, sir."), format!("{name} est fermé, monsieur.")), lang)
            .act(format!("closed {name}")));
    }
    let reply = match get_str(&res, "error") {
        Some("not_running") => ts(lang, format!("{name} isn't open, sir."), format!("{name} n'est pas ouvert, monsieur.")),
        Some("website") => ts(lang, format!("{name} is a website, sir: I can only close apps, not browser tabs."),
                              format!("{name} est un site web, monsieur : je ne ferme que les applications, pas les onglets.")),
        Some("protected") => ts(lang, format!("I'd rather not close {name}, sir: {} needs it.", crate::platform::NAME),
                                format!("Je préfère ne pas fermer {name}, monsieur : {} en a besoin.", crate::platform::NAME)),
        Some("not_yet") => not_yet(lang),
        _ => ts(lang, format!("I don't know how to close “{target}” yet, sir. Add its process to config/apps.yaml."),
                format!("Je ne sais pas encore fermer « {target} », monsieur. Ajoutez son processus dans config/apps.yaml.")),
    };
    Some(RouteResult::new(reply, lang))
}

// --- timers, reminders, objectives, memory ----------------------------------------------

rx!(TIMER_WORD, r"\b(timer|minuteur|chrono|countdown|compte à rebours)\b");
rx!(REMIND_ME, r"\b(remind me|rappelle[- ]moi)\b");
fn timer(text: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !TIMER_WORD.is_match(low) {
        return None;
    }
    let seconds = parse_duration(text);
    if seconds <= 0.0 {
        return Some(RouteResult::new(t(lang, "For how long, sir?", "Pour combien de temps, monsieur ?"), lang));
    }
    let human = fmt_duration(seconds, lang);
    ctx.add_timer(seconds, &ts(lang, format!("{human} timer"), format!("minuteur de {human}")), lang);
    let mut res = RouteResult::new(ts(lang, format!("Done, sir. Timer set for {human}."), format!("C'est fait, monsieur. Minuteur réglé sur {human}.")), lang)
        .act(format!("timer {}", mmss(seconds)));
    // "set a 25 minute timer and remind me to drink water"
    if REMIND_ME.is_match(low) {
        let what = reminder_text(text);
        let due = ctx.now() + secs(seconds);
        ctx.add_reminder(&what, due, lang);
        let at = hm(&due);
        res.reply += &ts(lang, format!(" I'll remind you to {what} at {at}."), format!(" Je vous rappellerai « {what} » à {at}."));
        res.actions.push(format!("reminder {at}"));
    }
    Some(res)
}

rx!(REMINDER_WORD, r"\b(remind me|rappelle[- ]moi|reminder|rappel)\b");
fn reminder(text: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !REMINDER_WORD.is_match(low) {
        return None;
    }
    let now = ctx.now();
    let mut due = parse_clock(text, now);
    if due.is_none() {
        let s = in_duration(text).map(|d| parse_duration(&d)).unwrap_or(0.0);
        if s != 0.0 {
            due = Some(now + secs(s));
        }
    }
    let Some(due) = due else {
        return Some(RouteResult::new(t(lang,
            "When should I remind you, sir? For example: “remind me at 18:30 to call mom”.",
            "Quand dois-je vous le rappeler, monsieur ? Par exemple : « rappelle-moi à 18h30 d'appeler maman »."), lang));
    };
    let what = reminder_text(text);
    ctx.add_reminder(&what, due, lang);
    let at = hm(&due);
    let when = if due.date() != now.date() {
        ts(lang, format!("tomorrow at {at}"), format!("demain à {at}"))
    } else {
        ts(lang, format!("at {at}"), format!("à {at}"))
    };
    Some(RouteResult::new(ts(lang, format!("Very well, sir. I'll remind you {when}: {what}."),
                             format!("Très bien, monsieur. Je vous le rappellerai {when} : {what}.")), lang)
        .act(format!("reminder {at}")))
}

rx!(OBJECTIVE_RE, r"(?i)^(?:add|new|set)\s+(?:an?\s+|a new\s+)?(?:objective|goal|task)s?\s*:?\s*(.+)$",
    r"|^(?:ajoute|ajouter|nouvel?|nouvelle)\s+(?:un\s+|une\s+|l'|l’)?(?:objectif|tâche|tache)\s*:?\s*(.+)$",
    r"|^(?:objective|objectif)\s*:\s*(.+)$");
fn objective(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = OBJECTIVE_RE.captures(text)?;
    let what = first_group(&m);
    let what = strip(&what, " .");
    ctx.add_objective(what);
    Some(RouteResult::new(ts(lang, format!("Added to today's objectives, sir: {what}."),
                             format!("Ajouté aux objectifs du jour, monsieur : {what}.")), lang).act("objective added"))
}

rx!(REMEMBER_RE, r"(?i)^(?:remember(?:\s+that)?|note that|souviens[- ]toi(?:\s+que)?|retiens(?:\s+que)?|n'oublie pas que)\s+(.+)$");
fn remember(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = REMEMBER_RE.captures(text)?;
    ctx.remember(strip(&m[1], " ."));
    Some(RouteResult::new(t(lang, "Noted, sir. I'll remember that.", "C'est noté, monsieur. Je m'en souviendrai."), lang).act("memory saved"))
}

rx!(YOUTUBE_RE, r"(?i)^(?:search|play|find|cherche|mets|joue|trouve)\s+(?:on\s+|sur\s+)?youtube\s+(?:for\s+|pour\s+)?(.+)$",
    r"|^(?:play|mets|joue)\s+(.+?)\s+(?:on|sur)\s+youtube$");
fn youtube(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = YOUTUBE_RE.captures(text)?;
    let q = first_group(&m);
    let q = q.trim();
    ctx.open_url(&format!("https://www.youtube.com/results?search_query={}", quote_plus(q)));
    ctx.log("search", &format!("YouTube: {q}"));
    Some(RouteResult::new(ts(lang, format!("Searching YouTube for {q}, sir."), format!("Je cherche « {q} » sur YouTube, monsieur.")), lang)
        .act("opened YouTube search"))
}

// --- dates, calendar, phone ------------------------------------------------------------

const WEEKDAYS: [(&str, i64); 14] = [("monday", 0), ("tuesday", 1), ("wednesday", 2), ("thursday", 3), ("friday", 4),
    ("saturday", 5), ("sunday", 6), ("lundi", 0), ("mardi", 1), ("mercredi", 2), ("jeudi", 3), ("vendredi", 4),
    ("samedi", 5), ("dimanche", 6)];
const MONTHS: [(&str, u32); 34] = [("january", 1), ("february", 2), ("march", 3), ("april", 4), ("may", 5), ("june", 6),
    ("july", 7), ("august", 8), ("september", 9), ("october", 10), ("november", 11), ("december", 12), ("jan", 1),
    ("feb", 2), ("mar", 3), ("apr", 4), ("jun", 6), ("jul", 7), ("aug", 8), ("sep", 9), ("sept", 9), ("oct", 10),
    ("nov", 11), ("dec", 12), ("janvier", 1), ("février", 2), ("fevrier", 2), ("mars", 3), ("avril", 4), ("mai", 5),
    ("juin", 6), ("juillet", 7), ("août", 8), ("aout", 8)];
const MONTHS2: [(&str, u32); 6] = [("septembre", 9), ("octobre", 10), ("novembre", 11), ("décembre", 12), ("decembre", 12), ("", 0)];

fn months() -> impl Iterator<Item = (&'static str, u32)> {
    MONTHS.iter().chain(MONTHS2.iter()).copied().filter(|(k, _)| !k.is_empty())
}
fn month_of(name: &str) -> Option<u32> {
    let n = name.to_lowercase();
    months().find(|(k, _)| *k == n).map(|(_, v)| v)
}

static DAY_RE: LazyLock<Regex> = LazyLock::new(|| {
    let wd = WEEKDAYS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
    let mut mo: Vec<&str> = months().map(|(k, _)| k).collect();
    mo.sort_by_key(|k| std::cmp::Reverse(k.chars().count())); // stable, as Python's sorted(key=len, reverse=True)
    let mo = mo.join("|");
    Regex::new(&format!(concat!(
        r"(?i)\b(?:(?P<after>(?:the )?day after tomorrow|apr[eè]s[- ]demain)",
        r"|(?P<today>today|tonight|this (?:morning|afternoon|evening)|aujourd'hui|aujourd’hui|ce (?:matin|soir)|cet après-midi)",
        r"|(?P<tomorrow>tomorrow|demain)",
        r"|(?P<week>this week|next week|(?:the )?next (?:7|seven) days|cette semaine|la semaine prochaine|de la semaine)",
        r"|(?:(?:on |this |next |ce |le )?(?P<wd>{wd})(?: (?:prochain|next))?)",
        r"|(?:(?:on |le )?(?:the )?(?P<d1>\d{{1,2}})(?:st|nd|rd|th|er)?(?: of)? (?P<m1>{mo})\b)",
        r"|(?:(?:on )?(?P<m2>{mo}) (?P<d2>\d{{1,2}})(?:st|nd|rd|th)?)",
        r"|(?:(?:on |le )?(?P<dd>\d{{1,2}})/(?P<mm>\d{{1,2}})(?:/(?P<yy>\d{{2,4}}))?))\b"), wd = wd, mo = mo)).unwrap()
});
rx!(FOR_RE, r"(?i)\b(?:for|pendant|durant)\s+(?:an?\s+|une\s+)?(\d+(?:[.,]\d+)?\s*\w+|hour|heure|half an hour|",
    r"une demi[- ]heure)\b");
rx!(SPAN_RE, r"(?i)\b(?:from|de)\s+(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\s+(?:to|until|à|a|jusqu'à)\s+",
    r"(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\b");
rx!(NEXT_WEEK, r"(?i)next week|semaine prochaine");

/// -> (midnight of the day, true for a whole week)
pub fn parse_day(text: &str, now: NaiveDateTime) -> Option<(NaiveDateTime, bool)> {
    let today = midnight(&now);
    let g = DAY_RE.captures(text)?;
    if g.name("after").is_some() {
        return Some((today + Duration::days(2), false));
    }
    if g.name("today").is_some() {
        return Some((today, false));
    }
    if g.name("tomorrow").is_some() {
        return Some((today + Duration::days(1), false));
    }
    let wday = today.weekday().num_days_from_monday() as i64;
    if let Some(w) = g.name("week") {
        let start = if NEXT_WEEK.is_match(w.as_str()) { today + Duration::days(7 - wday) } else { today };
        return Some((start, true));
    }
    if let Some(w) = g.name("wd") {
        let n = w.as_str().to_lowercase();
        let target = WEEKDAYS.iter().find(|(k, _)| *k == n)?.1;
        let ahead = match (target - wday).rem_euclid(7) { 0 => 7, a => a };
        return Some((today + Duration::days(ahead), false));
    }
    let num = |name: &str| g.name(name).and_then(|m| m.as_str().parse::<i32>().ok());
    let yy = g.name("yy").map(|m| m.as_str());
    let (day, month, year) = if let Some(m) = g.name("m1").or(g.name("m2")) {
        (num("d1").or(num("d2"))?, month_of(m.as_str())?, today.year())
    } else {
        let year = match yy {
            Some(y) => y.parse::<i32>().ok()? + if y.len() == 2 { 2000 } else { 0 },
            None => today.year(),
        };
        (num("dd")?, num("mm")? as u32, year)
    };
    let mut d = NaiveDate::from_ymd_opt(year, month, u32::try_from(day).ok()?)?.and_hms_opt(0, 0, 0)?;
    if d < today && yy.is_none() {
        d = d.with_year(d.year() + 1).unwrap_or(d);
    }
    Some((d, false))
}

fn clock_on(day: NaiveDateTime, h: &str, mi: Option<&str>, suf: Option<&str>) -> Option<NaiveDateTime> {
    let mut hour: u32 = h.parse().ok()?;
    let minute: u32 = mi.map_or(Some(0), |m| m.parse().ok())?;
    let suf = suf.unwrap_or("").to_lowercase();
    if suf == "pm" && hour < 12 {
        hour += 12;
    }
    if suf == "am" && hour == 12 {
        hour = 0;
    }
    if hour > 23 || minute > 59 {
        return None;
    }
    day.date().and_hms_opt(hour, minute, 0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct When {
    pub start: NaiveDateTime,
    pub end: Option<NaiveDateTime>,
    pub all_day: bool,
}

rx!(HOUR_WORD, r"(?i)hour|heure");
rx!(HALF_WORD, r"(?i)half|demi");

/// "tomorrow at 15:00 for 2 hours" -> When; None if there is no date or time.
pub fn parse_when(text: &str, now: NaiveDateTime) -> Option<When> {
    let day = parse_day(text, now).map(|d| d.0);
    let span = SPAN_RE.captures(text);
    let at = AT_RE.captures(text);
    if day.is_none() && span.is_none() && at.is_none() {
        return None;
    }
    let base = day.unwrap_or_else(|| midnight(&now));
    fn s<'a>(c: &Captures<'a>, i: usize) -> Option<&'a str> {
        c.get(i).map(|m| m.as_str())
    }
    let (mut start, mut end) = (None, None);
    if let Some(sp) = &span {
        start = clock_on(base, &sp[1], s(sp, 2), s(sp, 3).or(s(sp, 6)));
        end = clock_on(base, &sp[4], s(sp, 5), s(sp, 6));
        if let (Some(st), Some(e)) = (start, end) {
            if e <= st {
                end = Some(if e + Duration::hours(12) > st && e.hour() < 12 { e + Duration::hours(12) } else { e + Duration::days(1) });
            }
        }
    } else if let Some(a) = &at {
        start = clock_on(base, &a[1], s(a, 2), s(a, 3));
    }
    let Some(mut start) = start else {
        return day.map(|_| When { start: base, end: None, all_day: true });
    };
    if day.is_none() && start <= now {
        start += Duration::days(1);
        end = end.map(|e| e + Duration::days(1));
    }
    if end.is_none() {
        let f = FOR_RE.captures(text);
        let mut n = f.as_ref().map(|f| parse_duration(&f[1])).unwrap_or(0.0);
        if let Some(f) = &f {
            if n == 0.0 && HOUR_WORD.is_match(&f[1]) {
                n = if HALF_WORD.is_match(&f[1]) { 1800.0 } else { 3600.0 };
            }
        }
        end = (n != 0.0).then(|| start + secs(n));
    }
    Some(When { start, end, all_day: false })
}

const CAL_WORDS: &str = r"(?:google\s+)?(?:calendar|agenda|schedule|calendrier|planning)";
static CAL_TARGET_RE: LazyLock<Regex> = LazyLock::new(|| re_i(&format!(
    r"\s*\b(?:(?:to|in|on|into)\s+(?:my|the)\s+{CAL_WORDS}|(?:au|dans\s+(?:mon|le|l')|à\s+mon|a\s+mon|sur\s+mon)\s*{CAL_WORDS})\b")));
rx!(CAL_ADD_RE, r"(?i)^(?:please\s+)?(?:add|put|schedule|book|create|plan|note|ajoute[rz]?|mets|mettre|note[rz]?|inscris|",
    r"planifie[rz]?|programme[rz]?|crée|cree|réserve|reserve)\b\s*(?P<rest>.*)$");
rx!(CAL_EVENT_WORDS, r"(?i)\b(?:an? (?:event|meeting|appointment)|un (?:événement|evenement|rendez-vous|rdv)|une réunion|une reunion)\b");
rx!(CAL_BOOK, r"(?i)^(?:please\s+)?(?:schedule|book|planifie|programme|réserve|reserve)\b");
rx!(CAL_READ_RE,
    r"(?i)\b(?:what(?:'s| is)? (?:on )?(?:my|the) (?:calendar|agenda|schedule)|what(?:'s| is) on (?:today|tomorrow|for)|",
    r"what do i have|do i have (?:anything|any (?:meetings?|events?|appointments?|plans))|am i (?:busy|free)|",
    r"(?:read|show|check|open)(?: me)? my (?:calendar|agenda|schedule)|^(?:my )?(?:calendar|agenda|schedule)\b|",
    r"my (?:day|meetings|appointments|events)\b|",
    r"qu'est[- ]ce que j'ai|qu’est[- ]ce que j’ai|j'ai quoi|j’ai quoi|qu'est[- ]ce qu'il y a (?:dans|sur) mon|",
    r"(?:quel est |c'est quoi |lis[- ]moi |montre[- ]moi )?mon (?:agenda|planning|programme|emploi du temps|calendrier)|",
    r"(?:ai[- ]je|j'ai) (?:des|un|une) (?:rendez-vous|rdv|réunions?|reunions?|événements?|evenements?)|",
    r"mes (?:rendez-vous|réunions|reunions|événements|evenements)|suis[- ]je (?:libre|occupé|occupe))\b");

fn calendar(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if let Some(m) = CAL_ADD_RE.captures(text.trim()) {
        if CAL_TARGET_RE.is_match(text) || CAL_EVENT_WORDS.is_match(text) || CAL_BOOK.is_match(text.trim()) {
            return Some(calendar_add(text, &m["rest"], lang, ctx));
        }
    }
    if CAL_READ_RE.is_match(text) {
        return Some(calendar_read(text, lang, ctx));
    }
    None
}

rx!(BRIEF_RE,
    r"(?i)^(?:(?:give me |read me )?(?:my |the |a )?(?:daily |morning )?brief(?:ing)?(?: me)?|brief me(?: on (?:my|the) day)?|",
    r"how(?:'s| is| does) my day(?: look(?:ing)?)?(?: today)?|what does my day look like(?: today)?|",
    r"good morning(?: sir)?|",
    r"(?:fais|fait)(?:[- ]moi)? (?:le|un) (?:point|briefing|résumé|resume)(?: de (?:la|ma) journée| du jour)?|",
    r"(?:le |mon |un )?(?:point|briefing|résumé|resume)(?: de (?:la|ma) journée| du jour)|(?:mon |le |un )?briefing|",
    r"comment se présente ma journée|comment se presente ma journee|bonjour)[\s,.!?]*(?:monsieur|sir|please|s'il te plaît|stp)?[\s.!?]*$");

pub fn is_briefing(text: &str) -> bool {
    BRIEF_RE.is_match(text.trim())
}
fn briefing(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !is_briefing(text) {
        return None;
    }
    Some(RouteResult::new(ctx.briefing(lang), lang).act("briefing"))
}

rx!(TITLE_ART, r"(?i)^\s*(?:an?|the|un|une|le|la|l'|que|that)\s+(?:(?:event|événement|evenement)\s*:?\s*)?");
rx!(TITLE_TAIL, r"(?i)\s+(?:on|at|le|à|a|for|pour)\s*$");
rx!(SPACES, r"\s{2,}");

fn event_title(rest: &str) -> String {
    let title = sub(&CAL_TARGET_RE, rest, " ");
    let title = sub(&SPAN_RE, &title, " ");
    let title = sub(&DAY_RE, &title, " ");
    let title = sub(&AT_RE, &title, " ");
    let title = sub(&FOR_RE, &title, " ");
    let title = sub(&TITLE_ART, title.trim(), "");
    let title = sub(&TITLE_TAIL, strip(&title, " ,.:;!?"), "");
    let title = sub(&SPACES, &title, " ");
    let title = strip(&title, " ,.:;!?-");
    let mut c = title.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn calendar_add(text: &str, rest: &str, lang: &'static str, ctx: &dyn Context) -> RouteResult {
    let now = ctx.now();
    let when = parse_when(text, now);
    let title = event_title(rest);
    if title.is_empty() {
        return RouteResult::new(t(lang, "What should I put in your calendar, sir?", "Que dois-je inscrire dans votre agenda, monsieur ?"), lang);
    }
    let Some(when) = when else {
        return RouteResult::new(ts(lang,
            format!("When is “{title}”, sir? For example: “add {title} tomorrow at 15:00 to my calendar”."),
            format!("Quand a lieu « {title} », monsieur ? Par exemple : « ajoute {title} demain à 15h à mon agenda ».")), lang);
    };
    let res = ctx.calendar_add(&title, when.start, when.end, when.all_day, lang);
    let day = day_words(&when.start, lang, now);
    let at = if when.all_day { String::new() } else { ts(lang, format!(" at {}", hm(&when.start)), format!(" à {}", hm(&when.start))) };
    if ok(&res) {
        let act = format!("calendar {}{}", when.start.format("%d/%m"), if when.all_day { String::new() } else { format!(" {}", hm(&when.start)) });
        return RouteResult::new(ts(lang, format!("Done, sir. “{title}” is in your calendar {day}{at}."),
                                   format!("C'est fait, monsieur. « {title} » est dans votre agenda {day}{at}.")), lang).act(act);
    }
    if get_str(&res, "error") == Some("not_connected") {
        if res.get("reminder").and_then(Value::as_bool).unwrap_or(false) {
            return RouteResult::new(ts(lang,
                format!("Google Calendar isn't connected yet, sir, so I've kept it as a reminder: {title}, {day}{at}. Click Calendar on the dashboard to connect it."),
                format!("Google Agenda n'est pas encore connecté, monsieur, je l'ai donc gardé en rappel : {title}, {day}{at}. Cliquez sur Agenda dans le tableau de bord pour le connecter.")),
                lang).act(format!("reminder {}", hm(&when.start)));
        }
        return RouteResult::new(calendar_error(Some("not_connected"), lang), lang);
    }
    RouteResult::new(calendar_error(get_str(&res, "error"), lang), lang)
}

const EN_DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const FR_DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const EN_MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const FR_MONTHS: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

fn day_words(d: &NaiveDateTime, lang: &str, now: NaiveDateTime) -> String {
    let diff = (d.date() - now.date()).num_days();
    match diff {
        0 => t(lang, "today", "aujourd'hui").into(),
        1 => t(lang, "tomorrow", "demain").into(),
        2..=6 => {
            let i = d.weekday().num_days_from_monday() as usize;
            ts(lang, format!("on {}", EN_DAYS[i]), FR_DAYS[i].into())
        }
        _ => {
            let m = d.month0() as usize;
            ts(lang, format!("on {} {}", d.day(), EN_MONTHS[m]), format!("le {} {}", d.day(), FR_MONTHS[m]))
        }
    }
}

fn calendar_error(code: Option<&str>, lang: &str) -> String {
    let (en, fr) = match code.unwrap_or("") {
        "not_connected" => ("Google Calendar isn't connected yet, sir. Click Calendar on the dashboard to connect it.",
                            "Google Agenda n'est pas encore connecté, monsieur. Cliquez sur Agenda dans le tableau de bord."),
        "auth" => ("Google asks me to sign in again, sir. Click Calendar on the dashboard.",
                   "Google me demande de me reconnecter, monsieur. Cliquez sur Agenda dans le tableau de bord."),
        "api_disabled" => ("The Google Calendar API is switched off in your Google Cloud project, sir.",
                           "L'API Google Agenda est désactivée dans votre projet Google Cloud, monsieur."),
        "offline" => ("I can't reach Google right now, sir.", "Je n'arrive pas à joindre Google, monsieur."),
        "not_yet" => return not_yet(lang),
        _ => ("Google Calendar refused that, sir.", "Google Agenda a refusé, monsieur."),
    };
    t(lang, en, fr).into()
}

fn calendar_read(text: &str, lang: &'static str, ctx: &dyn Context) -> RouteResult {
    let now = ctx.now();
    let parsed = parse_day(text, now);
    let week = parsed.map(|p| p.1).unwrap_or(false);
    let (mut start, end) = match parsed {
        Some((day, true)) => (day, day + Duration::days(7)),
        Some((day, false)) => (day, day + Duration::days(1)),
        None => (now, midnight(&now) + Duration::days(1)),
    };
    if !week && start.date() == now.date() {
        start = now; // today: what's left (Google also returns what is going on now)
    }
    let res = ctx.calendar_events(start, end);
    if !ok(&res) {
        return RouteResult::new(calendar_error(get_str(&res, "error"), lang), lang);
    }
    let evs: Vec<Value> = res.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
    let when = if week {
        t(lang, "this week", "cette semaine").to_string()
    } else if parsed.is_some() {
        day_words(&start, lang, now)
    } else {
        t(lang, "for the rest of today", "pour le reste de la journée").to_string()
    };
    let local = get_str(&res, "source") == Some("local");
    let what = if local { t(lang, "reminders", "rappels") } else { t(lang, "events", "rendez-vous") };
    let mut reply = if evs.is_empty() {
        ts(lang, format!("Nothing in your calendar {when}, sir. You're free."), format!("Rien dans votre agenda {when}, monsieur. Vous êtes libre."))
    } else {
        let items: Vec<String> = evs.iter().take(6).map(|e| event_words(e, lang, week, now)).collect();
        let joined = if items.len() == 1 {
            items[0].clone()
        } else {
            format!("{}{}{}", items[..items.len() - 1].join(", "), t(lang, " and ", " et "), items[items.len() - 1])
        };
        let n = evs.len();
        let noun = if n > 1 { what } else { &what[..what.len() - 1] };
        let head = ts(lang, format!("You have {n} {noun} {when}, sir: "), format!("Vous avez {n} {noun} {when}, monsieur : "));
        let mut r = head + &joined + ".";
        if n > 6 {
            r += &ts(lang, format!(" And {} more.", n - 6), format!(" Et {} de plus.", n - 6));
        }
        r
    };
    if local {
        reply += t(lang, " (Google Calendar isn't connected: these are my own reminders.)", " (Google Agenda n'est pas connecté : ce sont mes rappels.)");
    }
    RouteResult::new(reply, lang).act("calendar read")
}

fn event_words(e: &Value, lang: &str, show_day: bool, now: NaiveDateTime) -> String {
    let d = local_from_epoch(e.get("start").and_then(Value::as_f64).unwrap_or(0.0));
    let day = if show_day { format!("{} ", day_words(&d, lang, now)) } else { String::new() };
    let title = e.get("title").map(val).unwrap_or_default();
    if e.get("all_day").and_then(Value::as_bool).unwrap_or(false) {
        return format!("{title} ") + &ts(lang, format!("({day}all day)"), format!("({day}toute la journée)"));
    }
    format!("{title} ") + &ts(lang, format!("{day}at {}", hm(&d)), format!("{day}à {}", hm(&d)))
}

const PHONE: &str = r"(?:my |the )?(?:phone|mobile|cell(?:phone)?|telegram)";
const PHONE_FR: &str = r"(?:mon |le )?(?:téléphone|telephone|portable|mobile|tel|tél|telegram)";
static SEND_PHONE_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| vec![
    re_i(&format!(r"^(?:please\s+)?(?:send|text|message|forward)\s+(?:it\s+|that\s+|this\s+)?(?:to|on)\s+{PHONE}(?:\s*[:,]\s*|\s+(?:saying|that)\s+|\s+)?(?P<t>.*)$")),
    re_i(&format!(r"^(?:please\s+)?(?:send|text|forward)\s+(?:me\s+)?(?P<t>.+?)\s+(?:to|on)\s+{PHONE}[ .!]*$")),
    re_i(r"^(?:please\s+)?text me\s*[:,]?\s*(?P<t>.+)$"),
    re_i(&format!(r"^envoie(?:-moi|[- ]le|[- ]la| ça| ca| cela)?\s+(?:un message\s+|un texto\s+)?sur\s+{PHONE_FR}(?:\s*[:,]\s*|\s+(?:que|disant)\s+|\s+)?(?P<t>.*)$")),
    re_i(&format!(r"^envoie(?:-moi)?\s+(?P<t>.+?)\s+sur\s+{PHONE_FR}[ .!]*$")),
]);
const THAT: [&str; 19] = ["", "it", "that", "this", "me that", "me it", "the answer", "ça", "ca", "le", "la", "cela", "ceci",
    "la réponse", "la reponse", "-le", "-la", "moi ça", "moi ca"];
static RING_RE: LazyLock<Regex> = LazyLock::new(|| re_i(&format!(
    r"^(?:please\s+)?(?:find|ring|call|locate|where(?:'s| is))\s+{PHONE}\b|^call me\b|\b(?:fais|faire) sonner {PHONE_FR}\b|\b(?:trouve|retrouve|localise)(?:[- ]moi)? {PHONE_FR}\b|\boù est {PHONE_FR}\b|\bou est {PHONE_FR}\b|^appelle(?:[- ]moi)?(?: sur)? {PHONE_FR}\b|^appelle[- ]moi[ .!]*$")));
rx!(CALL_WORD, r"\b(?:call|appelle)");

fn phone(text: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let s = text.trim();
    if RING_RE.is_match(s) {
        let res = ctx.phone_ring();
        if !ok(&res) {
            return Some(RouteResult::new(phone_error(get_str(&res, "error"), lang), lang));
        }
        let call = CALL_WORD.is_match(low);
        let en = format!("{} sent three alerts to your phone. Telegram should make it ring.",
                         if call { "I can't place phone calls, sir, but I've" } else { "I've" });
        let fr = format!("{}{} envoyé trois alertes sur votre téléphone{}. Telegram devrait le faire sonner.",
                         if call { "Je ne peux pas passer d'appels, monsieur, mais " } else { "" },
                         if call { "j'ai" } else { "J'ai" }, if call { "" } else { ", monsieur" });
        return Some(RouteResult::new(ts(lang, en, fr), lang).act("phone alert"));
    }
    for re in SEND_PHONE_RES.iter() {
        let Some(m) = re.captures(s) else { continue };
        let mut body = strip(m.name("t").map_or("", |x| x.as_str()), " .!").to_string();
        if THAT.contains(&body.to_lowercase().as_str()) {
            body = ctx.last_reply().unwrap_or_default();
        }
        let res = ctx.phone_send(&body);
        if get_str(&res, "error") == Some("empty") {
            return Some(RouteResult::new(t(lang, "What should I send to your phone, sir?", "Que dois-je envoyer sur votre téléphone, monsieur ?"), lang));
        }
        if !ok(&res) {
            return Some(RouteResult::new(phone_error(get_str(&res, "error"), lang), lang));
        }
        return Some(RouteResult::new(t(lang, "Sent to your phone, sir.", "C'est envoyé sur votre téléphone, monsieur."), lang).act("sent to phone"));
    }
    None
}

fn phone_error(code: Option<&str>, lang: &str) -> String {
    match code {
        Some("not_connected") => t(lang,
            "Your phone isn't connected yet, sir. Click Phone at the top of the dashboard to link it with Telegram.",
            "Votre téléphone n'est pas encore connecté, monsieur. Cliquez sur Téléphone en haut du tableau de bord pour le relier à Telegram.").into(),
        Some("not_yet") => not_yet(lang),
        _ => t(lang, "I couldn't reach your phone, sir. Telegram didn't answer.", "Je n'ai pas pu joindre votre téléphone, monsieur. Telegram ne répond pas.").into(),
    }
}

// --- the web and the weather --------------------------------------------------------------

rx!(SEARCH_RE, r"(?i)^(?:search(?:\s+(?:the web|the internet|online|on the internet|on google))?(?:\s+for)?|google|look up|",
    r"find out(?:\s+about)?|check online|",
    r"cherche(?:\s+sur\s+(?:internet|le web|google))?|recherche(?:\s+sur\s+(?:internet|le web|google))?|",
    r"trouve(?:[- ]moi)?\s+sur\s+internet|renseigne[- ]toi\s+sur|regarde\s+sur\s+internet)\s+(.+)$");
rx!(NEWS_ABOUT_RE, r"(?i)^(?:what(?:'s| is| are) the (?:latest )?news (?:about|on|from|in)|any news (?:about|on|from)|",
    r"(?:the )?latest (?:news )?(?:about|on)|news (?:about|on|from)|",
    r"(?:quelles sont |donne[- ]moi )?les (?:dernières |dernieres )?(?:nouvelles|actualités|actualites|actus|infos) ",
    r"(?:de|du|des|d'|sur|concernant|à propos de)|quoi de neuf (?:sur|avec|chez|à|au))\s*(.+)$");
rx!(NEWS_BARE_RE, r"(?i)^(?:what(?:'s| is) the news|(?:the |today's )?news|(?:the )?headlines|what's new(?: in the world)?|",
    r"(?:quelles sont )?les (?:dernières |dernieres )?(?:nouvelles|actualités|actualites|actus|infos)(?: du jour)?|",
    r"quoi de neuf(?: dans le monde)?|les infos)[ ?.!]*$");
rx!(LIVE_RE, r"(?i)\b(?:score|who won|who is winning|qui a gagné|qui a gagne|qui gagne|résultat du match|resultat du match|",
    r"price of|prix (?:du|de la|de l'|des|d')|combien (?:coûte|coute|vaut)|how much (?:is|does|are|do)|exchange rate|",
    r"taux de change|cours (?:du|de l'|de la|des)|stock price|latest|news|actualités?|actualites?|",
    r"dernières nouvelles|dernieres nouvelles|release date|date de sortie)\b");
rx!(QUESTION_RE, r"(?i)(?:\?\s*$)|^(?:what|who|when|where|which|how|is|are|did|does|do|quel|quelle|quels|quelles|qui|quand|où|ou|",
    r"combien|est-ce|c'est quoi|comment)\b");
rx!(RESULTS_RE, r"(?i)^(?:(?:open|show)(?: me)? (?:the |those )?(?:search )?(?:results|sources?|links?)|more details|",
    r"(?:ouvre|montre)(?:[- ]moi)? (?:les |la )?(?:résultats|resultats|sources?|liens?)|plus de détails|plus de details)[ .!]*$");
rx!(NOT_LIVE, r"\b(?:calendar|agenda|reminder|rappel|timer|minuteur|objective|objectif)\b");
rx!(ARITH, r"\d\s*(?:[-+*/x×]|plus|minus|times|fois|moins|divided|divisé)\s*\d");

fn search(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let q = if let Some(m) = SEARCH_RE.captures(text) {
        strip(&m[1], " ?.!").to_string()
    } else {
        match NEWS_ABOUT_RE.captures(strip(text, " ?.!")) {
            Some(m) if !m[1].trim().is_empty() => {
                let what = m[1].trim();
                ts(lang, format!("latest news {what}"), format!("actualités {what}"))
            }
            _ if NEWS_BARE_RE.is_match(text.trim()) => t(lang, "today's top news", "actualités du jour").into(),
            _ => return None,
        }
    };
    if q.is_empty() {
        return None;
    }
    Some(start_search(&q, lang, ctx))
}

/// Questions only the internet can answer ("who won Raja's match?", "prix du bitcoin ?") -> search.
fn live(text: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !(LIVE_RE.is_match(text) && QUESTION_RE.is_match(text.trim())) || NOT_LIVE.is_match(low) || ARITH.is_match(low) {
        return None; // arithmetic: the brain does that instantly
    }
    Some(start_search(strip(text, " ?.!"), lang, ctx))
}

fn start_search(q: &str, lang: &'static str, ctx: &dyn Context) -> RouteResult {
    let res = ctx.web_search(q, lang);
    if !ok(&res) {
        // search switched off (or not rebuilt yet): the old way, in the browser
        ctx.open_url(&format!("https://duckduckgo.com/?q={}", quote_plus(q)));
        ctx.log("search", q);
        return RouteResult::new(ts(lang, format!("Here are the results for {q}, sir."), format!("Voici les résultats pour « {q} », monsieur.")), lang)
            .act("opened web search");
    }
    RouteResult::new(t(lang, "One moment, sir. I'm looking it up.", "Un instant, monsieur, je me renseigne."), lang).act("searching the web")
}

fn results(_: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !RESULTS_RE.is_match(low.trim()) {
        return None;
    }
    if ctx.open_last_search().is_none() {
        return Some(RouteResult::new(t(lang, "I haven't searched anything yet, sir.", "Je n'ai encore rien cherché, monsieur."), lang));
    }
    Some(RouteResult::new(t(lang, "Here are the results, sir.", "Voici les résultats, monsieur."), lang).act("opened results").quiet())
}

rx!(WEATHER_RE, r"(?i)\b(?:weather|météo|meteo|temperature|température|forecast|prévisions?|previsions?|quel temps|",
    r"il (?:va )?fai(?:t|re) (?:chaud|froid|beau|combien)|is it (?:hot|cold|raining)|will it rain|rain(?:ing)? (?:today|tomorrow)|",
    r"(?:va-t-il|est-ce qu'il va|il va) pleuvoir|il pleut|umbrella|parapluie)\b");
const NOT_PLACE: [&str; 20] = ["ce", "cette", "the", "this", "today", "tomorrow", "tonight", "demain", "aujourd'hui", "moment",
    "ce soir", "now", "maintenant", "la", "le", "my", "ma", "mon", "dehors", "outside"];
rx!(TIME_TAIL, r"(?i)\s+(?:today|tomorrow|tonight|now|right now|this (?:morning|evening|week)|demain|",
    r"aujourd'hui|ce soir|maintenant|en ce moment|cette semaine)$");
rx!(PLACE_RE, r"(?i)\b(?:in|at|for|à|a|au|en|sur|pour|de)\s+([^\s?.!,;]+(?:[ -][^\s?.!,;]+){0,2})");
rx!(SEARCH_VERB, r"^(?:search|cherche|recherche|google|look up)\b");
rx!(TOMORROW, r"\b(?:tomorrow|demain)\b");

pub fn parse_place(text: &str) -> Option<String> {
    let m = PLACE_RE.captures(text)?;
    let place = sub(&TIME_TAIL, m[1].trim(), "");
    let place = sub(&TIME_TAIL, place.trim(), "").trim().to_string();
    let first = place.split_whitespace().next().unwrap_or("").to_lowercase();
    if place.is_empty() || NOT_PLACE.contains(&first.as_str()) || NOT_PLACE.contains(&place.to_lowercase().as_str()) {
        return None;
    }
    Some(place)
}

fn weather(text: &str, low: &str, lang: &'static str, ctx: &dyn Context) -> R {
    if !WEATHER_RE.is_match(text) || words(text) > 16 || SEARCH_VERB.is_match(low) {
        return None;
    }
    let place = parse_place(text);
    let tomorrow = TOMORROW.is_match(low);
    let res = ctx.weather(place.as_deref(), lang);
    if !ok(&res) {
        if get_str(&res, "error") == Some("not_found") {
            let p = place.unwrap_or_else(|| "None".into());
            return Some(RouteResult::new(ts(lang, format!("I couldn't find a place called {p}, sir."),
                                             format!("Je ne trouve pas de lieu appelé {p}, monsieur.")), lang));
        }
        return Some(RouteResult::new(t(lang, "The weather isn't available right now, sir. I may be offline.",
                                       "La météo n'est pas disponible pour le moment, monsieur. Je suis peut-être hors ligne."), lang));
    }
    let cities = res.get("cities").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut reply = cities.iter().map(|c| weather_line(c, lang, tomorrow)).collect::<Vec<_>>().join(" ");
    if reply.ends_with('.') {
        reply.pop();
        reply += t(lang, ", sir.", ", monsieur.");
    }
    Some(RouteResult::new(reply, lang).act("weather"))
}

fn weather_line(c: &Value, lang: &str, tomorrow: bool) -> String {
    let name = c.get("name").map(val).unwrap_or_default();
    let f = |k: &str| c.get(k).map(val).unwrap_or_else(|| "None".into());
    let fr = lang == "fr";
    if tomorrow {
        let desc = get_str(c, if fr { "tomorrow_fr" } else { "tomorrow_en" }).unwrap_or("");
        let desc = if !desc.is_empty() && desc != "—" { format!("{}, ", desc.to_lowercase()) } else { String::new() };
        return ts(lang, format!("Tomorrow in {name}: {desc}{} to {} degrees.", f("tomorrow_min"), f("tomorrow_max")),
                  format!("Demain à {name} : {desc}de {} à {} degrés.", f("tomorrow_min"), f("tomorrow_max")));
    }
    let desc = get_str(c, if fr { "desc_fr" } else { "desc_en" }).unwrap_or("").to_lowercase();
    ts(lang, format!("In {name} it's {} degrees, {desc}.", f("temp")), format!("À {name}, il fait {} degrés, {desc}.", f("temp")))
}

// --- apps ---------------------------------------------------------------------------------

rx!(OPEN_RE, r"(?i)^(?:open|launch|start|run|ouvre|ouvrir|lance|lancer|démarre)\s+(.+)$");
rx!(AND_SPLIT, r"\s+(?:and|et)\s+");
rx!(MUSIC_EXTRA, r"(?i)playlist|album|song|chanson|titre|morceau");

fn open(text: &str, _: &str, lang: &'static str, ctx: &dyn Context) -> R {
    let m = OPEN_RE.captures(text)?;
    // "ouvre Spotify et mets ma playlist focus" -> only the app part here
    let mut parts = AND_SPLIT.splitn(&m[1], 2);
    let target = strip(parts.next().unwrap_or(""), " .!?").to_string();
    let extra = parts.next().unwrap_or("").to_string();
    let Some(opened) = ctx.open_target(&target) else {
        return Some(RouteResult::new(ts(lang,
            format!("I don't know how to open “{target}” yet, sir. You can add it in config/apps.yaml."),
            format!("Je ne sais pas encore ouvrir « {target} », monsieur. Vous pouvez l'ajouter dans config/apps.yaml.")), lang));
    };
    ctx.log("app", &format!("Opened {opened}"));
    let reply = ts(lang, format!("{opened} is open, sir."), format!("{opened} est ouvert, monsieur."));
    let actions = vec![format!("launched {opened}")];
    // "ouvre Spotify et mets ma playlist Focus", "open Spotify and play Daft Punk"
    let mut p = if extra.is_empty() { None } else { parse_play(&extra) };
    if p.is_none() && !extra.is_empty() && MUSIC_EXTRA.is_match(&extra) {
        p = parse_play(&format!("play {extra}"));
    }
    if let Some(p) = p {
        let music = music_result(&ctx.play_music(&p.query, p.kind, p.by.as_deref(), p.mine), &p, lang);
        return Some(RouteResult { reply: music.reply, lang, actions: actions.into_iter().chain(music.actions).collect(), silent: false });
    }
    Some(RouteResult { reply, lang, actions, silent: false })
}

#[cfg(test)]
mod tests {
    #[test]
    fn reminder_text_after_tomorrow() {
        assert_eq!(super::reminder_text("remind me tomorrow at 9 to call mom"), "call mom");
        assert_eq!(super::reminder_text("remind me tomorrow to buy bread"), "buy bread");
        assert_eq!(super::reminder_text("rappelle-moi demain à 9h d'appeler maman"), "appeler maman");
        assert_eq!(super::reminder_text("rappelle-moi demain de sortir le chien"), "sortir le chien");
    }

    use super::*;
    #[test]
    fn helpers() {
        assert_eq!(quote_plus("café & co"), "caf%C3%A9+%26+co");
        assert_eq!(norm("Coups de cœur!"), "coups de cur");
        assert_eq!(norm("Café Chill"), "cafe chill");
        assert_eq!(in_duration("remind me in 10 minutes to call mom").as_deref(), Some("10 minutes"));
        assert_eq!(in_duration("rappelle-moi dans 2 heures").as_deref(), Some("2 heures"));
        assert_eq!(parse_duration("1 hour and a half"), 3600.0);
        assert_eq!(parse_duration("une demi-heure"), 1800.0);
        assert_eq!(mmss(3725.0), "1:02:05");
        assert_eq!(strip_wake("Hey Ultron, open chrome"), "open chrome");
    }
}
