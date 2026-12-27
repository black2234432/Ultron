//! Coding: a question about programs gets its own instructions, room for a whole program, and the coding brain.
use crate::brain::{Gen, Msg};
use crate::i18n::t;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Written under the answers that are code; a request that follows one of them may be about it.
pub const ACTION: &str = "code";
/// The same, when the owner's own files were read for it: neither it nor its question ever goes to an AI on the internet.
pub const FROM_MINE: &str = "code · from your files";

/// Room for about 120 lines of code; steady rather than inventive, and free to repeat itself, as code does.
pub const CODE: Gen = Gen { max_tokens: 1400, temperature: 0.1, top_p: 0.9, repeat_penalty: 1.0, background: false, threads: 0 };
/// The memory (context) a coding answer needs: the question, the code before it, and the answer.
pub const ROOM: u32 = 4096;

pub const PROMPT: &str = r#"You are ULTRON, an expert programmer who helps your owner. Speak {language} and call the owner "{title}".
Write complete, correct code that does exactly what is asked, with every import. Think of the special cases: empty, one element, zero, wrong input. When code has to be fixed, it really is wrong: find why.
Keep the words outside the code to one or two short sentences. Never say that you ran the code."#;

/// The languages a request may name: how it is named, and the name on a block of code.
static LANGS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| [
    (r"rust|cargo|tauri", "rust"), (r"python|py|django|flask|pandas", "python"), (r"typescript", "typescript"), (r"javascript|js|node(?:\.?js)?", "javascript"),
    (r"sql(?:ite)?|mysql|postgres(?:ql)?", "sql"), (r"c\+\+|cpp", "cpp"), (r"c#|csharp", "csharp"), (r"powershell", "powershell"), (r"bash", "bash"), (r"kotlin", "kotlin"),
    (r"java", "java"), (r"php", "php"), (r"golang", "go"), (r"swift", "swift"), (r"lua", "lua"), (r"arduino", "cpp"),
    (r"html5?|css3?|web ?(?:page|site)|website|page web|site web", "html"), (r"(?:in|en|a|du|une fonction|un programme) c", "c"),
].into_iter().map(|(re, name)| (Regex::new(&format!(r"(?i)(?:^|[^\w.])({re})(?:[^\w+#]|$)")).unwrap(), name)).collect());

/// The language the answer should be in, if the request says it: "from Python to Rust" is Rust.
pub fn language(ask: &str) -> Option<&'static str> {
    static INTO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:to|into|vers|en)\s+(\S+)").unwrap());
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"```(\w[\w+#]*)").unwrap());
    let words = ask.split("```").step_by(2).collect::<Vec<_>>().join(" ");
    let one = |s: &str| LANGS.iter().find(|(re, _)| re.is_match(s)).map(|(_, n)| *n);
    INTO.captures_iter(&words).find_map(|c| one(&c[1]))
        .or_else(|| LANGS.iter().filter_map(|(re, n)| Some((re.find(&words)?.start(), *n))).min().map(|(_, n)| n))
        .or_else(|| one(&BLOCK.captures(ask)?[1]))
}

pub fn messages(ask: &str, lang: &str, history: &[Value]) -> Vec<Msg> {
    let (tongue, title) = if lang == "fr" { ("French", "monsieur") } else { ("English", "sir") };
    let mut out = vec![Msg { role: "system", content: PROMPT.replace("{language}", tongue).replace("{title}", title) }];
    for h in history {
        out.push(Msg { role: if h["role"] == "ultron" { "assistant" } else { "user" }, content: h["text"].as_str().unwrap_or("").into() });
    }
    // small brains follow best what is said last: the language, and to be short
    let std = |l| if l == "rust" && !CRATE.is_match(ask) { t(lang, ", with the standard library only", ", avec la bibliothèque standard seulement") } else { "" };
    let block = language(ask).map(|l| if lang == "fr" { format!(" Le code dans un seul bloc ```{l}{}.", std(l)) } else { format!(" The code in one ```{l} block{}.", std(l)) }).unwrap_or_default();
    out.push(Msg { role: "user", content: if lang == "fr" { format!("{ask}\n\n(Réponds en français.{block} Explique en deux phrases au plus.)") }
                                          else { format!("{ask}\n\n({}Explain in at most two sentences.)", if block.is_empty() { String::new() } else { format!("{} ", block.trim()) }) } });
    out
}

/// The code in an answer and its language: the blocks in the language of the first one, one after the other.
pub fn blocks(answer: &str) -> Option<(String, String)> {
    let (mut kind, mut out, mut on): (Option<String>, String, Option<String>) = (None, String::new(), None);
    for l in answer.lines() {
        if let Some(lang) = l.trim_start().strip_prefix("```") {
            on = if on.is_some() { None } else { Some(lang.trim().to_lowercase()) };
            if kind.is_none() { kind = on.clone(); }
        } else if on.is_some() && on == kind {
            out += l;
            out.push('\n');
        }
    }
    kind.filter(|_| !out.trim().is_empty()).map(|k| (k, out))
}

/// Reads the code with the compiler of its language, if this PC has it, WITHOUT running it. What is wrong, or None.
pub fn check(kind: &str, code: &str) -> Option<String> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("ultron-check-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).ok()?;
    let said = check_in(&dir, kind, code);
    let _ = std::fs::remove_dir_all(&dir);
    said
}

fn check_in(dir: &std::path::Path, kind: &str, code: &str) -> Option<String> {
    let file = |name: &str| std::fs::write(dir.join(name), code).ok();
    match kind {
        "rust" | "rs" => {
            file("code.rs")?;
            let lib = if code.contains("fn main") { "bin" } else { "lib" };
            let said = tool(dir, "rustc", &["--edition", "2021", "--emit=metadata", "--crate-type", lib, "-A", "warnings", "code.rs"])?;
            // a library that isn't there is not a mistake of the code
            if ["E0432", "E0433", "E0463"].iter().any(|e| said.contains(e)) { return None }
            rust_says(&said)
        }
        "python" | "py" => {
            file("code.py")?;
            let read = "import ast\ntry: ast.parse(open('code.py',encoding='utf-8').read())\nexcept SyntaxError as e: print(f'SyntaxError line {e.lineno}: {e.msg}')";
            wrong_lines(&["python", "python3"].iter().find_map(|p| tool(dir, p, &["-I", "-c", read]))?, "SyntaxError", code)
        }
        "javascript" | "js" => {
            file("code.js")?;
            wrong_lines(&tool(dir, "node", &["--check", "code.js"])?, "SyntaxError", code)
        }
        _ => None,
    }
}

/// The first mistakes rustc found, each with its line and rustc's own advice: `error...`, then what goes with it.
fn rust_says(said: &str) -> Option<String> {
    let list: Vec<String> = said.split("\n\n").filter(|p| p.starts_with("error") && !p.contains("aborting due to") && !p.contains("could not compile")).take(3)
        .map(|p| p.lines().filter(|l| !l.trim_start().starts_with("-->") && !l.trim().trim_matches('|').is_empty()).take(14).map(|l| l.chars().take(160).collect::<String>()).collect::<Vec<_>>().join("\n")).collect();
    (!list.is_empty()).then(|| list.join("\n"))
}

/// The lines of the other compilers that name a mistake, with the line of the code they are about.
fn wrong_lines(said: &str, word: &str, code: &str) -> Option<String> {
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"line (\d+)").unwrap());
    let list: Vec<String> = said.lines().filter(|l| l.contains(word)).take(4).map(|l| {
        match AT.captures(l).and_then(|c| code.lines().nth(c[1].parse::<usize>().ok()?.checked_sub(1)?)) {
            Some(line) => format!("{l}\n    in: {}", line.trim()),
            None => l.to_string(),
        }
    }).collect();
    (!list.is_empty()).then(|| list.join("\n"))
}

/// How many mistakes a report names.
fn count(report: &str) -> usize {
    report.lines().filter(|l| l.starts_with("error") || l.contains("SyntaxError")).count()
}

/// What a program says, within 10 seconds. None: it isn't on this PC, or it is too slow.
fn tool(dir: &std::path::Path, name: &str, args: &[&str]) -> Option<String> {
    use std::process::Stdio;
    let out = std::fs::File::create(dir.join("said")).ok()?;
    let mut c = crate::platform::command(name);
    c.args(args).current_dir(dir).stdin(Stdio::null()).stdout(out.try_clone().ok()?).stderr(out);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no black window
    let mut p = c.spawn().ok()?;
    let t = std::time::Instant::now();
    while p.try_wait().ok()?.is_none() {
        if t.elapsed().as_secs() >= 10 {
            let _ = p.kill();
            let _ = p.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::fs::read(dir.join("said")).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Writes the code with `write`, has it read by the compiler, and corrects it once or twice.
pub fn careful(first: &[Msg], mut write: impl FnMut(&[Msg]) -> anyhow::Result<String>) -> anyhow::Result<String> {
    let mut first = first.to_vec();
    // the code the owner sent: what does the compiler say about it?
    if let Some(q) = first.last_mut() {
        if let Some(wrong) = blocks(&q.content).and_then(|(kind, code)| check(&kind, &code)) {
            q.content += &format!("\n\nWhat the compiler says about the code above:\n{wrong}");
        }
    }
    let mut best = write(&first)?;
    let mut mistakes = usize::MAX;
    let mut answer = best.clone();
    for _ in 0..2 {
        let Some(wrong) = blocks(&answer).and_then(|(kind, code)| check(&kind, &code)) else { return Ok(answer) };
        // keep the one with the fewest mistakes, if none is right
        let n = count(&wrong);
        if n < mistakes { (mistakes, best) = (n, answer.clone()); }
        let mut again = first.clone();
        again.push(Msg { role: "assistant", content: answer });
        again.push(Msg { role: "user", content: format!("The compiler refuses this code:\n{wrong}\n\nWrite the whole corrected code in one block. Don't mention the first version or the compiler.") });
        match write(&again) {
            Ok(a) if blocks(&a).is_some() => answer = a,
            _ => return Ok(best), // no room left for another try
        }
    }
    let wrong = blocks(&answer).and_then(|(kind, code)| check(&kind, &code));
    Ok(if wrong.is_some_and(|w| count(&w) >= mistakes) { best } else { answer })
}

macro_rules! rx {
    ($name:ident, $($re:expr),+) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!("(?i)", $($re),+)).unwrap()); };
}
// other parts of Ultron: "open VS Code", "remind me to fix the script", "search Python courses"
rx!(ORDER, r"^(?:please |can you |could you |peux[- ]tu |pouvez[- ]vous |s'il (?:te|vous) pla[iî]t,? )?(?:open|launch|start|close|search|google|look up|find|play|remind|remember|schedule|book|call|text|send|show me the (?:news|weather)|",
    r"set (?:a|the|my) (?:timer|alarm|reminder)|timer|ouvre|ouvrez|lance|lancez|ferme|cherche|recherche|trouve|joue|mets|rappelle|souviens|retiens|note|planifie|appelle|envoie)\b");
rx!(LANG, r"\b(?:rust|python|javascript|typescript|html5?|css3?|java|kotlin|swift|golang|php|sql(?:ite)?|mysql|postgres(?:ql)?|powershell|bash|node(?:\.?js)?|react|tauri|webassembly|wasm|cargo|django|flask|regex|expression r[ée]guli[èe]re|regular expression|arduino|lua|",
    r"(?:in|en|du|le|du code|un code) c)\b|\bc(?:\+\+|#)|\.(?:rs|py|js|ts|html|css|cpp|cs|sql|ps1|bat)\b");
rx!(THING, r"\b(?:code|script|function|fonction|algorithme?|struct(?:ure)?s?|class|decorator|d[ée]corateur|unit tests?|tests? unitaires?|web ?(?:page|site|app)|website|page web|site web|application web|sql query|requ[êe]te sql|command[- ]line tool|",
    r"compiler|compilateur|variable|loop|boucle|array|tableau de nombres|programm?e? (?:that|which|to|in|for|qui|pour|en)|programme informatique)\b");
rx!(VERB, r"\b(?:write|code|create|make|build|give me|generate|implement|fix|correct|debug|refactor|optimi[sz]e|convert|translate|explain|review|improve|complete|add|",
    r"[ée]cri[st]|[ée]crivez|cod(?:e|ez|er)|cr[ée]e[rz]?|fai[st](?:es)?|donne|g[ée]n[èe]re|impl[ée]mente|corrige[rz]?|d[ée]bogue|r[ée]pare|optimise|convertis|traduis|explique[rz]?|am[ée]liore|compl[èe]te|ajoute)\b");
rx!(ASK, r"\b(?:how|why|what|which|when|difference|comment|pourquoi|qu['’]est|quelle?|c['’]est quoi|diff[ée]rence|my|mon|ma|mes)\b");
rx!(ERROR, r"error\[E\d{4}\]|traceback \(most recent|\b(?:type|syntax|reference|name|value|index|key|attribute|import|indentation)error\b|null ?pointer|segmentation fault|undefined is not|cannot borrow|does(?:n't| not) compile|ne compile pas|stack overflow|npm err");
rx!(NOT, r"\b(?:qr|bar|zip|postal|pin|promo|dress|secret|morse|area|discount|country|penal|civil|building|da vinci) ?codes?\b|\bcodes? (?:qr|barres?|postal|pin|promo|secret|morse|p[ée]nal|civil|de la route|wifi|du b[âa]timent)\b|",
    r"\b(?:snakes?|serpents?|monty|workout|sport|musculation|diet|r[ée]gime|entra[iî]nement|rouille|rusty?\b.{0,20}\b(?:car|metal|iron|stain|pan|bike)|(?:remove|stop|clean) (?:the )?rust|island|coffee|caf[ée]|t[ée]l[ée]vision|tv)\b");
rx!(GAME, r"\b(?:snake|serpent) game\b|\b(?:jeu|game) (?:du |de |of )?(?:snake|serpent)\b");
rx!(CRATE, r"\b(?:crates?|cargo|tokio|serde|reqwest|tauri|clap|regex|rayon|axum|actix|anyhow|egui|bevy|use \w+::)\b");
rx!(ABOUT_IT, r"^(?:continue|go on|continuez|la suite|and |now |et |maintenant )|\b(?:it|that|this|them|the code|the function|line \d+|ligne \d+|[çc]a|cela|ce code|le code|la fonction|celle|celui|faster|shorter|simpler|plus (?:rapide|court|simple)|",
    r"comments?|commentaires?|error|erreur|bug|tests?|instead|plut[ôo]t|does(?:n't| not) work|marche pas|fonctionne pas|rename|renomme|add|ajoute|remove|enl[èe]ve|change|remplace|version)\b");

/// Is it about programs? `after_code`: the last answer was code.
pub fn asks(text: &str, after_code: bool) -> bool {
    if text.contains("```") || ERROR.is_match(text) {
        return true;
    }
    if ORDER.is_match(text) {
        return false;
    }
    if (!NOT.is_match(text) || GAME.is_match(text)) && ((LANG.is_match(text) && (VERB.is_match(text) || ASK.is_match(text) || THING.is_match(text))) || (THING.is_match(text) && VERB.is_match(text))) {
        return true;
    }
    after_code && ABOUT_IT.is_match(text)
}

/// Is it about the owner's own code? "in my project", or a name that only code has: `load_all`, `readFile`, `main.rs`.
pub fn mine(text: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:[a-z]+_\w+|[a-z]+[A-Z]\w*|[A-Z][a-z]+[A-Z]\w*|\w+\.(?:rs|py|js|ts|c|h|cpp|cs|java|html|css|sql))\b|\b(?i:my|our|mon|ma|mes|notre|nos)\b").unwrap());
    NAME.is_match(text)
}

/// The conversation about code only, newest last. `all`: also what came from the owner's files.
pub fn talk(history: &[Value], all: bool) -> Vec<Value> {
    let mut out = vec![];
    for w in history.windows(2) {
        if (w[1]["action"] == ACTION || all && w[1]["action"] == FROM_MINE) && w[0]["role"] == "user" {
            out.extend_from_slice(w);
        }
    }
    out
}

/// An answer that ended in the middle of the code: the block is closed, and the owner knows.
pub fn whole(answer: &str, lang: &str) -> String {
    let answer = answer.trim();
    if answer.lines().filter(|l| l.trim_start().starts_with("```")).count() % 2 == 0 {
        return answer.into();
    }
    format!("{answer}\n```\n{}", t(lang, "That is as much as I can write at once, sir. Say \"continue\" for the rest.",
                                                  "C'est tout ce que je peux écrire d'un coup, monsieur. Dites « continue » pour la suite."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_about_code() {
        for yes in ["Write a Python script that renames my photos", "Pourquoi ma boucle for ne s'arrête jamais en JavaScript ?", "Make me a web page with a red button",
                    "Écris une fonction qui trie une liste", "How do I center a div in CSS?", "Explain recursion with an example in C++", "Corrige ce code : prnt('salut')",
                    "I get error[E0502], help", "fais-moi un site web pour mon école", "What is the difference between String and &str in Rust?", "écris un programme en C qui compte les mots",
                    "Write a function that adds two numbers", "```\nlet x = 5;\n```", "my rust program panics", "Crée un script PowerShell pour vider la corbeille"] {
            assert!(asks(yes, false), "{yes}");
        }
        for no in ["open vs code", "Search Python courses", "remind me to fix the script at 5", "How do I remove rust from my car?", "What does a python snake eat?", "Écris-moi un programme de musculation",
                   "What is the postal code of Rabat?", "Write an email to my teacher", "How are you today?", "Quelle est la capitale du Canada ?", "Raconte-moi une blague", "ouvre mon script",
                   "set a timer for 5 minutes", "Tell me about black holes", "make a red dragon", "Give me 3 tips to sleep better", "lance Spotify", "quel est le code PIN par défaut ?"] {
            assert!(!asks(no, false), "{no}");
        }
        assert!(asks("now make it faster", true) && asks("ajoute des commentaires", true) && asks("continue", true) && !asks("now make it faster", false));
        assert!(asks("write a snake game in python", false) && asks("écris un jeu de serpent en python", false) && !asks("make the python snake eat", false));
        assert!(!asks("Who was Napoleon?", true) && !asks("open Spotify", true));
    }

    #[test]
    fn the_language_asked() {
        for (ask, l) in [("Write a Rust function", "rust"), ("Convert this Python function to Rust:\n```python\nx\n```", "rust"), ("With the SQLite tables a, b, write a query", "sql"),
                         ("Écris en C une fonction", "c"), ("a C++ class", "cpp"), ("Pourquoi ce code JavaScript affiche 3 ?", "javascript"), ("Fix this:\n```py\nx\n```", "python"),
                         ("Crée une page web avec un bouton", "html"), ("How do I center a div in CSS?", "html"), ("Convertis ce code Rust en Python", "python"), ("write a sort function", "")] {
            assert_eq!(language(ask).unwrap_or(""), l, "{ask}");
        }
    }

    #[test]
    fn corrects_itself() {
        assert_eq!(blocks("a\n```rust\nx\n```\n```\nout\n```\n```rust\ny\n```"), Some(("rust".into(), "x\ny\n".into())));
        assert_eq!((blocks("no code"), check("sql", "x"), tool(&std::env::temp_dir(), "no-such-program", &[])), (None, None, None));
        // (the tests always have rustc)
        assert_eq!(check("rust", "fn a() -> u8 { 1 }"), None);
        assert_eq!(check("rust", "use serde::Serialize;\nfn a() -> u8 { \"\" }"), None);
        let bad = check("rust", "fn a() -> u8 {\n    \"x\"\n}").unwrap();
        assert!(bad.contains("E0308") && bad.contains("expected `u8`, found `&str`") && count(&bad) == 1, "{bad}");
        assert!(check("rust", "fn l(a: &str, b: &str) -> &str { a }").unwrap().contains("consider introducing a named lifetime"));
        let mut turns = vec!["```rust\nfn a() -> u8 { 1 }\n```", "```rust\nfn a() -> u8 { \"x\" }\n```"];
        let ask = messages("a", "en", &[]);
        let mut seen = 0;
        let out = careful(&ask, |m| { seen = m.len(); Ok(turns.pop().unwrap().into()) }).unwrap();
        assert!(out.contains("{ 1 }") && seen == 4);
        // the owner's own code is read first
        let mine = messages("Fix this:\n```rust\nfn a() -> u8 { \"x\" }\n```", "en", &[]);
        careful(&mine, |m| { assert!(m[1].content.contains("What the compiler says") && m[1].content.contains("E0308")); Ok("```rust\nfn a() -> u8 { 1 }\n```".into()) }).unwrap();
        // never right: the first answer, after three tries
        let mut n = 0;
        assert!(careful(&ask, |_| { n += 1; Ok(format!("```rust\nfn a{n}( {{\n```")) }).unwrap().contains("a1") && n == 3);
    }

    #[test]
    fn the_talk_and_the_end() {
        let m = |role: &str, text: &str, action: Value| json!({"role": role, "text": text, "action": action});
        let h = [m("user", "hello", Value::Null), m("ultron", "Sir.", Value::Null), m("user", "a sort", Value::Null), m("ultron", "```\nx\n```", json!("code")), m("user", "faster", Value::Null)];
        assert_eq!(talk(&h, true).iter().map(|m| m["text"].as_str().unwrap()).collect::<Vec<_>>(), ["a sort", "```\nx\n```"]);
        let h = [m("user", "my main.rs", Value::Null), m("ultron", "```\nx\n```", json!(FROM_MINE))];
        assert!(talk(&h, true).len() == 2 && talk(&h, false).is_empty());
        assert!(mine("what does load_all do?") && mine("améliore mon code") && mine("explain main.rs") && !mine("Write a Rust function that sorts a list"));
        assert_eq!(whole("Here:\n```rust\nfn a() {}\n```\nDone, sir.\n", "en"), "Here:\n```rust\nfn a() {}\n```\nDone, sir.");
        assert!(whole("```rust\nfn a() {", "fr").contains("fn a() {\n```\nC'est tout"));
    }
}
