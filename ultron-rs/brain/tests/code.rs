//! The coding exam: Ultron's coding instructions, and the code that comes back is RUN against tests the brain never sees.
//! ULTRON_CODE=<model.gguf> cargo test --release -p ultron-brain --test code -- --nocapture
//! ULTRON_CODE_OUT=<file> keeps every answer; ULTRON_CODE_KIND=rust,js asks only these; ULTRON_CODE_CHAT=1: as Ultron did
//! before he had coding instructions; ULTRON_CODE_ONCE=1: without correcting himself; ULTRON_CODE_MARK=<kept file> marks its answers again;
//! ULTRON_CODE_PROMPT=<file> tries other instructions;
//! ULTRON_CODE_FRESH=1 asks the questions kept apart, for an honest last mark. It needs rustc, python3, node, gcc and g++. It runs what a model wrote: only in a
//! container or a virtual machine. Nothing in code.jsonl may ever be used to train a model.
use chrono::TimeZone;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use ultron_core::{brain::{Brain, CHAT}, coder};

/// The code of an answer (the answer itself if there is none).
fn code(answer: &str) -> String {
    coder::blocks(answer).map_or(answer.into(), |b| b.1)
}

/// Runs a program for at most 10 s. None: all right.
fn run(dir: &Path, name: &str, args: &[&str]) -> Option<String> {
    let err = std::fs::File::create(dir.join("err")).unwrap();
    let mut p = Command::new(name).args(args).current_dir(dir).stdin(Stdio::null()).stdout(err.try_clone().unwrap()).stderr(err).spawn().unwrap_or_else(|e| panic!("{name}: {e}"));
    let t = Instant::now();
    loop {
        if let Some(s) = p.try_wait().unwrap() {
            let said = String::from_utf8_lossy(&std::fs::read(dir.join("err")).unwrap()).into_owned();
            let line = said.lines().find(|l| l.starts_with("error") || l.contains("Error") || l.contains("panicked") || l.contains("error:")).or(said.lines().last()).unwrap_or("").to_string();
            return if s.success() { None } else { Some(format!("{name}: {line}")) };
        }
        if t.elapsed() > Duration::from_secs(10) { let _ = p.kill(); let _ = p.wait(); return Some(format!("{name}: too slow")) }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What is wrong with an answer, or None.
fn wrong(c: &Value, answer: &str) -> Option<String> {
    let kind = c["kind"].as_str().unwrap();
    let test = c["test"].as_str().unwrap_or("");
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let put = |name: &str, text: String| std::fs::write(d.join(name), text).unwrap();
    let all = code(answer);
    match kind {
        "rust" => {
            put("a.rs", format!("#![allow(warnings)]\n{all}\n#[test]\nfn ultron_exam() {{ {test} }}\n"));
            run(d, "rustc", &["--test", "--edition", "2021", "-o", "a", "a.rs"]).or_else(|| run(d, "./a", &["ultron_exam"]))
        }
        "python" => { put("a.py", format!("{all}\n{test}\n")); run(d, "python3", &["-I", "a.py"]) }
        "js" => { put("a.js", format!("{all}\n;{test}\n")); run(d, "node", &["a.js"]) }
        "c" | "cpp" => {
            let (file, cc, head) = if kind == "c" { ("a.c", "gcc", "#include <string.h>\n#include <stdio.h>\n") } else { ("a.cpp", "g++", "#include <vector>\n") };
            put(file, format!("{head}#define main its_main\n{all}\n#undef main\nint main(){{ {test} return 0; }}\n"));
            run(d, cc, &["-w", "-fpermissive", "-o", "a", file, "-lm"]).or_else(|| run(d, "./a", &[]))
        }
        "sql" => {
            put("q.json", json!({"setup": c["setup"], "query": code(answer), "want": c["test"]}).to_string());
            put("a.py", "import json,sqlite3\nq=json.load(open('q.json'));d=sqlite3.connect(':memory:');d.executescript(q['setup'])\ngot=[list(r) for r in d.execute(q['query'].strip().rstrip(';'))]\nassert got==q['want'],got\n".into());
            run(d, "python3", &["-I", "a.py"])
        }
        // a page or an explanation: what has to be in it
        _ => {
            let text = answer;
            c["test"].as_array().unwrap().iter().filter_map(Value::as_str)
                .find(|p| !regex::RegexBuilder::new(p).case_insensitive(true).build().map_or(text.contains(p), |r| r.is_match(text) || text.contains(p))).map(|p| format!("missing {p}"))
        }
    }
}

#[test]
fn code_exam() {
    let Some(path) = std::env::var_os("ULTRON_CODE").map(std::path::PathBuf::from) else { return };
    let only = std::env::var("ULTRON_CODE_KIND").ok();
    let chat = std::env::var_os("ULTRON_CODE_CHAT").is_some();
    let once = std::env::var_os("ULTRON_CODE_ONCE").is_some();
    let kept: Vec<Value> = std::env::var_os("ULTRON_CODE_MARK").map(|f| std::fs::read_to_string(f).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()).unwrap_or_default();
    let mut brain = kept.is_empty().then(|| ultron_brain::load(&path, 4, if chat { 2048 } else { coder::ROOM }).unwrap());
    let day = chrono::Local.with_ymd_and_hms(2026, 12, 24, 18, 5, 0).unwrap();
    let (mut out, mut scores) = (String::new(), BTreeMap::<String, (usize, usize)>::new());
    let mut secs = 0.0;
    let fresh = std::env::var_os("ULTRON_CODE_FRESH").is_some();
    for c in include_str!("code.jsonl").lines().map(|l| serde_json::from_str::<Value>(l).unwrap()) {
        let (kind, ask) = (c["kind"].as_str().unwrap(), c["ask"].as_str().unwrap());
        if only.as_ref().is_some_and(|o| !o.split(',').any(|k| k == kind)) { continue }
        // "fresh": only for the last mark, never to improve the instructions with
        if (c["fresh"] == true) != fresh { continue }
        let lang = if regex::Regex::new(r"[éèàçêû]|\b(une|avec|Crée|Écris)\b").unwrap().is_match(ask) { "fr" } else { "en" };
        let t = Instant::now();
        let mut m = coder::messages(ask, lang, &[]);
        if let Some(f) = std::env::var_os("ULTRON_CODE_PROMPT") { m[0].content = std::fs::read_to_string(f).unwrap(); }
        let (answer, s) = match brain.as_mut() {
            None => { let Some(k) = kept.iter().find(|k| k["ask"] == ask) else { continue }; (k["answer"].as_str().unwrap().to_string(), k["secs"].as_f64().unwrap() as f32) }
            Some(b) => (if chat { b.chat(&Brain::messages(ask, lang, &[], &[], &day), &CHAT) } else if once { b.chat(&m, &coder::CODE) } else { coder::careful(&m, |m| b.chat(m, &coder::CODE)) }
                .unwrap_or_else(|e| format!("ERROR {e:#}")), t.elapsed().as_secs_f32()),
        };
        secs += s;
        let bad = wrong(&c, &answer);
        let n = scores.entry(kind.into()).or_default();
        *n = (n.0 + bad.is_none() as usize, n.1 + 1);
        out += &format!("{}\n", json!({"kind": kind, "ask": ask, "answer": answer, "wrong": bad, "secs": s}));
        if let Some(f) = std::env::var_os("ULTRON_CODE_OUT") { std::fs::write(f, &out).unwrap(); }
    }
    let (r, n) = scores.values().fold((0, 0), |a, s| (a.0 + s.0, a.1 + s.1));
    println!("{}: right {r}/{n}, {:.1} s each; {}", path.file_name().unwrap().to_string_lossy(), secs / n as f32,
        scores.iter().map(|(k, s)| format!("{k} {}/{}", s.0, s.1)).collect::<Vec<_>>().join(", "));
}

/// The marks are right (runs everywhere: nothing is executed here).
#[test]
fn reads_the_code() {
    for l in include_str!("code.jsonl").lines() { assert!(serde_json::from_str::<Value>(l).unwrap()["ask"].is_string()); }
}
