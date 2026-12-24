//! Code in the conversation: shown as code, with a button to copy it, and never read aloud.
use crate::util::esc;

/// (is it code, its language, the text), in order.
fn parts(text: &str) -> Vec<(bool, String, String)> {
    let mut out: Vec<(bool, String, String)> = vec![(false, String::new(), String::new())];
    for l in text.lines() {
        if let Some(lang) = l.trim_start().strip_prefix("```") {
            let code = !out.last().unwrap().0;
            let lang = lang.chars().filter(|c| c.is_alphanumeric() || "+#-".contains(*c)).take(12).collect();
            out.push((code, if code { lang } else { String::new() }, String::new()));
        } else {
            let t = &mut out.last_mut().unwrap().2;
            *t += l;
            t.push('\n');
        }
    }
    out.retain(|p| !p.2.trim().is_empty());
    out
}

/// A message as HTML.
pub fn html(text: &str) -> String {
    if !text.contains("```") && !text.contains('`') {
        return if text.contains('\n') { format!("<div class=\"txt\">{}</div>", esc(text)) } else { esc(text) };
    }
    parts(text).iter().map(|(code, lang, t)| if *code {
        format!("<div class=\"code\"><div class=\"code-top\"><span>{}</span><button type=\"button\" data-copy>Copy</button></div><pre>{}</pre></div>",
            if lang.is_empty() { "code".into() } else { esc(lang) }, esc(t.trim_end()))
    } else {
        // `names` of the code in a sentence
        let words = t.trim().split('`').enumerate().map(|(i, w)| if i % 2 == 1 { format!("<code>{}</code>", esc(w)) } else { esc(w) }).collect::<String>();
        format!("<div class=\"txt\">{words}</div>")
    }).collect()
}

/// What is said aloud: the sentences, without the code.
pub fn spoken(text: &str, lang: &str) -> String {
    if !text.contains('`') {
        return text.into();
    }
    let p = parts(text);
    let said = p.iter().filter(|p| !p.0).map(|p| p.2.trim().replace('`', "")).collect::<Vec<_>>().join(" ");
    if !said.trim().is_empty() || !p.iter().any(|p| p.0) { return said }
    if lang == "fr" { "Voici le code, monsieur.".into() } else { "Here is the code, sir.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_and_says() {
        let a = "Here, sir:\n```rust\nlet v: Vec<u8> = vec![];\n    x\n```\nCall `run()`.";
        let h = html(a);
        assert!(h.contains("<span>rust</span>") && h.contains("<pre>let v: Vec&lt;u8&gt; = vec![];\n    x</pre>") && h.contains("Call <code>run()</code>."), "{h}");
        assert_eq!(spoken(a, "en"), "Here, sir: Call run().");
        assert_eq!(spoken("```\nx\n```", "fr"), "Voici le code, monsieur.");
        assert_eq!((html("a <b>"), spoken("Hello, sir.", "en")), ("a &lt;b&gt;".into(), "Hello, sir.".into()));
        // never lets HTML in, even from an unfinished block or its language
        assert!(!html("```<img onerror=x>\n<script>").contains("<script>") && !html("```<img>\nx").contains("<img"));
    }
}
