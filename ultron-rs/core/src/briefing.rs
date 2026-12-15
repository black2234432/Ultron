//! The daily briefing: weather, today's agenda and open objectives. Port of app/briefing.py.
use crate::i18n::t;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use serde_json::Value;

const DAYS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const DAYS_FR: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const MONTHS_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August",
    "September", "October", "November", "December"];
const MONTHS_FR: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août",
    "septembre", "octobre", "novembre", "décembre"];

/// Good morning / afternoon / evening, sir.
pub fn salute(lang: &str, now: &DateTime<Local>) -> &'static str {
    match now.hour() {
        5..=11 => t(lang, "Good morning, sir.", "Bonjour, monsieur."),
        12..=17 => t(lang, "Good afternoon, sir.", "Bon après-midi, monsieur."),
        _ => t(lang, "Good evening, sir.", "Bonsoir, monsieur."),
    }
}

fn date_line(lang: &str, now: &DateTime<Local>) -> String {
    let wd = now.weekday().num_days_from_monday() as usize;
    let m = now.month0() as usize;
    if lang == "fr" {
        let day = if now.day() == 1 { "1er".to_string() } else { now.day().to_string() };
        format!("Nous sommes le {} {day} {}.", DAYS_FR[wd], MONTHS_FR[m])
    } else {
        format!("It's {}, {} {}.", DAYS_EN[wd], MONTHS_EN[m], now.day())
    }
}

pub fn join(items: &[String], lang: &str) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{}{}{}", items[..n - 1].join(", "), t(lang, " and ", " et "), items[n - 1]),
    }
}

fn weather_line(lang: &str, w: &Value) -> Option<String> {
    if w["ok"] != Value::Bool(true) {
        return None;
    }
    let c = w["cities"].get(0)?;
    let desc = c[if lang == "fr" { "desc_fr" } else { "desc_en" }].as_str().unwrap_or("").to_lowercase();
    let tail = if desc.is_empty() || desc == "—" { ".".to_string() } else { format!(", {desc}.") };
    let (name, temp) = (c["name"].as_str()?, &c["temp"]);
    Some(if lang == "fr" { format!("À {name}, il fait {temp} degrés{tail}") } else { format!("In {name} it's {temp} degrees{tail}") })
}

fn hhmm(ts: f64) -> String {
    Local.timestamp_opt(ts as i64, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

fn agenda_line(lang: &str, cal: &Value) -> Option<String> {
    if cal["ok"] != Value::Bool(true) {
        return None;
    }
    let evs = cal["events"].as_array().cloned().unwrap_or_default();
    let local = cal["source"] == "local";
    if evs.is_empty() {
        return Some(if local {
            t(lang, "No reminders for the rest of the day.", "Aucun rappel pour le reste de la journée.")
        } else {
            t(lang, "Your calendar is clear for the rest of the day.", "Votre agenda est libre pour le reste de la journée.")
        }.into());
    }
    let items: Vec<String> = evs.iter().take(4).map(|e| {
        let title = e["title"].as_str().unwrap_or("");
        if e["all_day"] == Value::Bool(true) {
            format!("{title} {}", t(lang, "(all day)", "(toute la journée)"))
        } else {
            format!("{title} {}{}", t(lang, "at ", "à "), hhmm(e["start"].as_f64().unwrap_or(0.0)))
        }
    }).collect();
    let n = evs.len();
    let s = if n > 1 { "s" } else { "" };
    let head = match (local, lang) {
        (true, "fr") => format!("{n} rappel{s} aujourd'hui : "),
        (true, _) => format!("{n} reminder{s} today: "),
        (false, "fr") => format!("Aujourd'hui, vous avez {n} rendez-vous : "),
        (false, _) => format!("Today you have {n} event{s}: "),
    };
    let more = if n > 4 { if lang == "fr" { format!(", et {} de plus", n - 4) } else { format!(", and {} more", n - 4) } } else { String::new() };
    Some(format!("{head}{}{more}.", join(&items, lang)))
}

fn objectives_line(lang: &str, objectives: &[Value]) -> Option<String> {
    let open: Vec<&str> = objectives.iter()
        .filter(|o| o["done"].as_i64().unwrap_or(0) == 0)
        .filter_map(|o| o["text"].as_str()).collect();
    let first = open.first()?;
    Some(match (open.len(), lang) {
        (1, "fr") => format!("Un objectif en cours : {first}."),
        (1, _) => format!("One objective is open: {first}."),
        (n, "fr") => format!("{n} objectifs en cours, à commencer par {first}."),
        (n, _) => format!("{n} objectives are open, starting with {first}."),
    })
}

/// Everything that is known; parts that are unavailable (offline, not connected) are left out.
pub fn compose(lang: &str, now: &DateTime<Local>, weather: &Value, cal: &Value, objectives: &[Value]) -> String {
    let mut parts = vec![salute(lang, now).to_string(), date_line(lang, now)];
    parts.extend([weather_line(lang, weather), agenda_line(lang, cal), objectives_line(lang, objectives)].into_iter().flatten());
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    #[test]
    fn same_text_as_python() {
        let tue = at(2026, 12, 15, 8, 5);
        let ev = at(2026, 12, 15, 15, 0).timestamp() as f64;
        let rabat = json!({"ok": true, "cities": [{"name": "Rabat", "temp": 17, "desc_en": "Partly cloudy", "desc_fr": "Partiellement nuageux"}]});
        let cal = json!({"ok": true, "source": "google", "events": [
            {"title": "Dentist", "start": ev, "all_day": false}, {"title": "Mom's birthday", "start": ev, "all_day": true}]});
        let objs = vec![json!({"text": "Workout", "done": 1}), json!({"text": "Finish chapter 4", "done": 0}), json!({"text": "Read", "done": 0})];
        assert_eq!(compose("en", &tue, &rabat, &cal, &objs),
            "Good morning, sir. It's Tuesday, December 15. In Rabat it's 17 degrees, partly cloudy. \
             Today you have 2 events: Dentist at 15:00 and Mom's birthday (all day). \
             2 objectives are open, starting with Finish chapter 4.");
        let jan1 = at(2027, 1, 1, 8, 5);
        assert_eq!(compose("fr", &jan1, &json!({"ok": false}), &json!({"ok": true, "source": "local", "events": []}), &[]),
            "Bonjour, monsieur. Nous sommes le vendredi 1er janvier. Aucun rappel pour le reste de la journée.");
        let text = compose("fr", &tue, &rabat, &json!({"ok": false}), &[json!({"text": "Courir", "done": 0})]);
        assert!(text.contains("À Rabat, il fait 17 degrés, partiellement nuageux."));
        assert!(text.ends_with("Un objectif en cours : Courir."));
    }

    #[test]
    fn salutes() {
        for (h, en, fr) in [(6, "Good morning, sir.", "Bonjour, monsieur."), (14, "Good afternoon, sir.", "Bon après-midi, monsieur."),
                            (21, "Good evening, sir.", "Bonsoir, monsieur."), (2, "Good evening, sir.", "Bonsoir, monsieur.")] {
            let now = at(2026, 12, 15, h, 0);
            assert_eq!(salute("en", &now), en);
            assert_eq!(salute("fr", &now), fr);
        }
    }

    #[test]
    fn many_events() {
        let tue = at(2026, 12, 15, 8, 5);
        let evs: Vec<Value> = (0..6).map(|i| json!({"title": format!("E{i}"), "start": tue.timestamp() as f64 + i as f64 * 3600.0, "all_day": false})).collect();
        let text = compose("en", &tue, &json!({}), &json!({"ok": true, "source": "google", "events": evs}), &[]);
        assert!(text.contains("Today you have 6 events:") && text.contains(", and 2 more.") && !text.contains("E4"));
    }
}
