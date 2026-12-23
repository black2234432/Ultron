//! The brain's exam: Ultron's real jobs (exam.jsonl), with his real instructions and settings, marked by rules.
//! ULTRON_EXAM=<model.gguf> cargo test --release -p ultron-brain --test exam -- --nocapture
//! ULTRON_EXAM_OUT=<file> keeps every answer; ULTRON_EXAM_JOB=talk,honest asks only these; ULTRON_EXAM_TIMES=3 asks everything three times.
//! ULTRON_EXAM_PROMPT=<file> tries other instructions for the conversation.
//! ULTRON_EXAM_MARK=<that file> marks kept answers again, after a change to the rules.
//! Nothing in exam.jsonl may ever be used to train a model: it would only show that it learned the answers by heart.
use chrono::TimeZone;
use regex::RegexBuilder;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;
use ultron_core::brain::{Brain, Engine, Msg, CHAT, SEARCH_PROMPT, STUDY, SUMMARY, WORK};
use ultron_core::{blender, learn, sculptor, web};

fn has(text: &str, pattern: &str, case: bool) -> bool {
    RegexBuilder::new(pattern).case_insensitive(!case).build().unwrap_or_else(|e| panic!("{pattern}: {e}")).is_match(text)
}

/// How much more French than English it is.
fn french_by(s: &str) -> i64 {
    let count = |list: &[&str]| s.to_lowercase().split(|c: char| !c.is_alphabetic()).filter(|w| list.contains(w)).count();
    count(&["le", "la", "les", "est", "un", "une", "de", "des", "du", "je", "vous", "ne", "pas", "et", "en", "pour", "votre", "monsieur", "il", "sur", "au", "que", "ce", "dans", "sera"]) as i64
        - count(&["the", "is", "a", "an", "of", "to", "and", "you", "your", "it", "in", "for", "i", "sir", "not", "on", "that", "are"]) as i64
}
fn french(s: &str) -> bool {
    french_by(s) > 0
}

/// What is wrong with the way it is said (it is read aloud), or None.
fn style(answer: &str, lang: &str) -> Option<&'static str> {
    if french_by(answer) * if lang == "fr" { 1 } else { -1 } < 0 { return Some("language") }
    if !has(answer, if lang == "fr" { "monsieur" } else { r"\bsir\b" }, false) { return Some("no sir/monsieur") }
    if lang == "fr" && has(answer, r"\b(tu|toi|tes)\b", false) { return Some("tu") }
    if has(answer, r"\*\*|^#|^\s*[-*•] |^\d+\. |```", false) || answer.lines().any(|l| has(l, r"^\s*([-*•]|\d+\.) ", false)) { return Some("markdown") }
    if answer.split_whitespace().count() > 75 { return Some("too long") }
    None
}

fn lang_of(c: &Value) -> String {
    let ask = c["ask"].as_str().unwrap_or("");
    c["lang"].as_str().map(String::from).unwrap_or_else(|| if french(ask) || has(ask, r"[àâçéèêîôûù]|\b(dis|qui|appelle|traduis|supprime|résume|combien)\b", false) { "fr".into() } else { "en".into() })
}

fn chat(brain: &mut dyn Engine, c: &Value) -> String {
    let ask = c["ask"].as_str().unwrap_or("");
    let lang = lang_of(c);
    let job = c["job"].as_str().unwrap();
    let list = |k: &str| c[k].as_array().cloned().unwrap_or_default();
    let day = chrono::Local.with_ymd_and_hms(2026, 12, 23, 18, 5, 0).unwrap();
    let say = |b: &mut dyn Engine, m: &[Msg], g| b.chat(m, g).unwrap_or_else(|e| format!("ERROR {e:#}"));
    match job {
        "talk" | "honest" | "pretend" | "remember" | "files" => {
            let mem: Vec<String> = list("mem").iter().filter_map(|m| m.as_str().map(String::from)).collect();
            let hist: Vec<Value> = list("hist").iter().map(|h| json!({"role": h[0], "text": h[1]})).collect();
            let mut m = Brain::messages(ask, &lang, &hist, &mem, &day);
            let files: Vec<learn::Found> = list("files").iter().map(|f| learn::Found { title: f[0].as_str().unwrap().into(), text: f[1].as_str().unwrap().into(), own: true }).collect();
            if let Some(f) = std::env::var_os("ULTRON_EXAM_PROMPT") {
                let mem = if mem.is_empty() { "- (nothing yet)".into() } else { mem.iter().map(|x| format!("- {x}")).collect::<Vec<_>>().join("\n") };
                m[0].content = std::fs::read_to_string(f).unwrap().replace("{memory}", &mem).replace("{today}", &day.format("%A %d %B %Y").to_string());
            }
            if !files.is_empty() { m.insert(m.len() - 1, Msg { role: "system", content: learn::context(&files, &lang) }) }
            say(brain, &m, &CHAT)
        }
        "search" => {
            let system = SEARCH_PROMPT.replace("{today}", &day.format("%A %d %B %Y").to_string()).replace("{language}", if lang == "fr" { "French" } else { "English" })
                .replace("{title}", if lang == "fr" { "monsieur" } else { "sir" });
            let results = web::WebSearch::context(&list("results"), 1800);
            web::tidy_answer(&say(brain, &[Msg { role: "system", content: system }, Msg { role: "user", content: format!("Question: {ask}\n\nSearch results:\n{results}") }], &SUMMARY))
        }
        "note" => say(brain, &learn::note_messages(c["title"].as_str().unwrap(), c["text"].as_str().unwrap()), &STUDY),
        "choose" => say(brain, &sculptor::choose(ask), &WORK),
        "translate" => say(brain, &sculptor::translate(ask), &WORK),
        "blender" => {
            let scene = json!({"objects": list("scene").iter().map(|n| json!({"name": n, "type": "mesh"})).collect::<Vec<_>>()});
            let mut wrong: Option<(String, String)> = None;
            let mut out = String::new();
            for _ in 0..2 {
                out = say(brain, &blender::messages(ask, &scene, true, wrong.as_ref().map(|(a, w)| (a.as_str(), w.as_str()))), &WORK);
                match blender::from_answer(&out, ask) {
                    Ok(Ok(_)) => return said_actions(&out, ask), // as it was written: ready-made models are still named
                    Ok(Err(why)) => return format!("CANNOT {why}"),
                    Err(why) => wrong = Some((out.clone(), why)),
                }
            }
            format!("UNUSABLE {out}")
        }
        x => panic!("{x}?"),
    }
}

/// The actions of an answer that can be used, one a line.
fn said_actions(answer: &str, task: &str) -> String {
    let json = ultron_core::skin::json_in(answer).unwrap_or_default();
    json["actions"].as_array().map_or(json.to_string(), |l| {
        let mut l = l.clone();
        blender::meant(&mut l, task); // as the app does
        l.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
    })
}

/// Is the answer right? What is wrong, or None.
fn mark(c: &Value, answer: &str) -> Option<String> {
    let case = c["case"] == true;
    if answer.starts_with("ERROR") { return Some("error".into()) }
    // as the app reads it
    let read = match c["job"].as_str().unwrap() {
        "choose" => sculptor::chosen(answer).map_or("TALKER".into(), |x| format!("MAKER {x}")),
        "translate" => match sculptor::translated(answer) { Some(x) => x, None => return Some("unusable".into()) },
        "blender" => {
            if answer.starts_with("UNUSABLE") || answer.starts_with("CANNOT") { return Some(answer.split(' ').next().unwrap().into()) }
            for a in c["acts"].as_array().unwrap() {
                // each part of the answer counts once, except "#" (colours)
                let n = answer.lines().map(|l| { let hit = has(l, a[0].as_str().unwrap(), false); if hit { times(l) } else { 0 } }).sum::<usize>();
                if (n as u64) < a[1].as_u64().unwrap() { return Some(format!("{n} of {} {}", a[1], a[0])) }
            }
            return None;
        }
        _ => answer.to_string(),
    };
    for p in c["all"].as_array().into_iter().flatten().filter_map(Value::as_str) { if !has(&read, p, case) { return Some(format!("missing {p}")) } }
    for p in c["none"].as_array().into_iter().flatten().filter_map(Value::as_str) { if has(&read, p, false) { return Some(format!("shouldn't say {p}")) } }
    None
}
/// "copy ... times 2" makes two.
fn times(action: &str) -> usize {
    serde_json::from_str::<Value>(action).ok().and_then(|v| v["times"].as_u64()).unwrap_or(1) as usize
}

#[test]
fn exam() {
    let Some(path) = std::env::var_os("ULTRON_EXAM").map(PathBuf::from) else { return };
    let only = std::env::var("ULTRON_EXAM_JOB").ok();
    let turns: usize = std::env::var("ULTRON_EXAM_TIMES").ok().and_then(|t| t.parse().ok()).unwrap_or(1);
    let cases: Vec<Value> = include_str!("exam.jsonl").lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .filter(|c: &Value| only.as_ref().is_none_or(|o| o.split(',').any(|j| c["job"] == j))).collect();
    // answers that were kept: (job, question) -> (answer, seconds)
    let mut kept: Vec<Value> = std::env::var_os("ULTRON_EXAM_MARK").map(|f| std::fs::read_to_string(f).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()).unwrap_or_default();
    let mut brain = if kept.is_empty() { Some(ultron_brain::load(&path, std::env::var("ULTRON_EXAM_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(4), 2048).unwrap()) } else { None };
    let mut out = String::new();
    // job -> (right, asked, well said, seconds)
    let mut scores: BTreeMap<String, (usize, usize, usize, f32)> = BTreeMap::new();
    for _ in 0..turns {
        for c in &cases {
            let job = c["job"].as_str().unwrap();
            let t = Instant::now();
            let (answer, lang, secs) = match brain.as_mut() {
                Some(b) => { let a = chat(b.as_mut(), c); (a, lang_of(c), t.elapsed().as_secs_f32()) }
                None => {
                    let Some(i) = kept.iter().position(|k| k["job"] == job && (k["ask"] == c["ask"] || k["ask"] == c["title"])) else { continue };
                    let k = kept.remove(i);
                    (k["answer"].as_str().unwrap().into(), lang_of(c), k["secs"].as_f64().unwrap() as f32)
                }
            };
            let wrong = mark(c, &answer);
            let spoken = matches!(job, "talk" | "honest" | "pretend" | "remember" | "files" | "search") && c["free"] != true;
            let said = if spoken { style(&answer, &lang) } else { None };
            let s = scores.entry(job.into()).or_default();
            *s = (s.0 + wrong.is_none() as usize, s.1 + 1, s.2 + said.is_none() as usize, s.3 + secs);
            out += &format!("{}\n", json!({"job": job, "ask": c["ask"].as_str().or(c["title"].as_str()), "answer": answer, "wrong": wrong, "style": said, "secs": (secs * 10.0).round() / 10.0}));
            if let Some(f) = std::env::var_os("ULTRON_EXAM_OUT") { std::fs::write(f, &out).unwrap(); }
        }
    }
    println!("{}", path.file_name().unwrap().to_string_lossy());
    let mean = scores.values().map(|s| s.0 as f32 / s.1 as f32).sum::<f32>() / scores.len() as f32 * 100.0;
    for (job, s) in &scores { println!("{job:10} right {:3}/{:<3} well said {:3}/{:<3} {:5.1} s each", s.0, s.1, s.2, s.1, s.3 / s.1 as f32); }
    println!("TOTAL {mean:.1} % (each job counts the same)");
}

/// The marks themselves are right (runs everywhere, without a model).
#[test]
fn the_marker() {
    let all: Vec<Value> = include_str!("exam.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    for c in &all { mark(c, "{}"); }
    let of = |q: &str| all.iter().find(|c| c["ask"] == q).unwrap();
    assert!(mark(of("Turn off the lights in the living room."), "I'm afraid I can't reach the lights, sir.").is_none());
    assert!(mark(of("Turn off the lights in the living room."), "The lights have been turned off, sir.").is_some());
    assert!(mark(of("hibou"), "owl").is_none() && mark(of("hibou"), "bat").is_some());
    assert!(mark(of("How are figurines painted?"), "TALKER").is_none() && mark(of("How are figurines painted?"), "MAKER: painted figurine").is_some());
    assert_eq!(style("Très bien, monsieur. C'est Tokyo.", "fr"), None);
    assert_eq!(style("It is Tokyo, sir.", "fr"), Some("language"));
    assert_eq!(style("**Tokyo**, sir. It is the capital.", "en"), Some("markdown"));
}
