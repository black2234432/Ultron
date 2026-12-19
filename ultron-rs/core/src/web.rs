//! Web search (step 7): free, no account, no API key. Port of app/websearch.py.
//!
//! Ultron searches DuckDuckGo (its plain HTML page; news through DuckDuckGo News), falls back to
//! Wikipedia, keeps the best few snippets, and the local brain turns them into a short spoken
//! answer. Only snippets are used, not whole pages: that keeps the answer quick on a laptop CPU.
//! Python used the `ddgs` library for the same job; the cleaning, ranking and wording here are its.
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;
use std::time::Duration;

macro_rules! rx {
    ($name:ident, $($p:expr),+ $(,)?) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!($($p),+)).unwrap());
    };
}

rx!(NEWS_RE, r"(?i)\b(news|latest|headlines?|breaking|today|tonight|yesterday|this (?:week|morning|evening)|score|who won|",
    r"result of the (?:match|game)|actualités?|actus?|nouvelles|dernières?|derniere|aujourd'hui|ce soir|hier|",
    r"cette semaine|ce matin|qui a gagné|résultat du match|resultat du match)\b");
rx!(SPACES, r"\s+");
rx!(MARKS, r"\s*\[\d+(?:\s*,\s*\d+)*\]");
rx!(LINKS, r"https?://\S+");
rx!(MARKDOWN, r"[*_#`>]+");
rx!(SENTENCE_END, r"[.!?]\s");

/// What went wrong: offline | no_results | missing | disabled
#[derive(Debug, Clone, PartialEq)]
pub struct SearchError {
    pub code: String,
    pub detail: String,
}

impl SearchError {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self { code: code.into(), detail: detail.into() }
    }
}

/// One search engine call: (kind "text"|"news", query, region, max_results, timelimit, timeout seconds)
/// -> raw results ({"title", "href"|"url", "body"|"excerpt", "source"?, "date"?}) or an error message.
pub trait Searcher: Send + Sync {
    fn search(&self, kind: &str, query: &str, region: &str, max_results: usize, timelimit: Option<&str>, timeout: u64)
        -> Result<Vec<Value>, String>;
}

impl<F> Searcher for F
where
    F: Fn(&str, &str, &str, usize, Option<&str>, u64) -> Result<Vec<Value>, String> + Send + Sync,
{
    fn search(&self, kind: &str, query: &str, region: &str, max_results: usize, timelimit: Option<&str>, timeout: u64)
        -> Result<Vec<Value>, String> {
        self(kind, query, region, max_results, timelimit, timeout)
    }
}

pub struct WebSearch {
    pub enabled: bool,
    pub max_results: usize,
    pub timeout: u64,
    searcher: Box<dyn Searcher>,
}

impl WebSearch {
    /// cfg: settings.yaml "search:" ({enabled, results, timeout}).
    pub fn new(cfg: &Value, searcher: Option<Box<dyn Searcher>>) -> Self {
        Self {
            enabled: cfg["enabled"].as_bool().unwrap_or(true),
            max_results: cfg["results"].as_u64().unwrap_or(5) as usize,
            timeout: cfg["timeout"].as_u64().unwrap_or(6),
            searcher: searcher.unwrap_or_else(|| Box::new(DuckDuckGo)),
        }
    }

    pub fn set_searcher(&mut self, s: Box<dyn Searcher>) {
        self.searcher = s;
    }

    pub fn region(lang: &str) -> &'static str {
        if lang == "fr" { "fr-fr" } else { "us-en" }
    }

    pub fn wants_news(query: &str) -> bool {
        NEWS_RE.is_match(query)
    }

    /// -> {"query", "news": bool, "results": [{"title", "url", "snippet", "source", "date"}]}
    pub fn search(&self, query: &str, lang: &str) -> Result<Value, SearchError> {
        if !self.enabled {
            return Err(SearchError::new("disabled", ""));
        }
        let query = query.trim();
        let news = Self::wants_news(query);
        let mut found: Vec<Value> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let kinds: &[&str] = if news { &["news", "text"] } else { &["text"] };
        for kind in kinds {
            let raw = match self.searcher.search(kind, query, Self::region(lang), self.max_results,
                                                 (*kind == "news").then_some("w"), self.timeout) {
                Ok(r) => r,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            for r in raw {
                let s = |k: &str| r.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
                let url = s("url").or_else(|| s("href")).unwrap_or("");
                let snippet = clean(s("body").or_else(|| s("excerpt")).unwrap_or(""), 320);
                if url.is_empty() || snippet.is_empty() {
                    continue;
                }
                found.push(json!({
                    "title": clean(s("title").unwrap_or(""), 120), "url": url, "snippet": snippet,
                    "source": s("source").map(str::to_string).unwrap_or_else(|| domain(url)),
                    "date": s("date").unwrap_or("").chars().take(10).collect::<String>(),
                }));
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut results: Vec<Value> = Vec::new();
        for r in found {
            let url = r["url"].as_str().unwrap_or("");
            let key = url.split('#').next().unwrap_or("").trim_end_matches('/').to_string();
            if seen.insert(key) {
                results.push(r);
            }
        }
        results.truncate(self.max_results + 1);
        if results.is_empty() {
            if !errors.is_empty() && !errors.iter().any(|e| e.to_lowercase().contains("no results")) {
                return Err(SearchError::new("offline", errors.last().cloned().unwrap_or_default()));
            }
            return Err(SearchError::new("no_results", ""));
        }
        Ok(json!({"query": query, "news": news, "results": results}))
    }

    /// The snippets as the brain will read them: numbered, short.
    pub fn context(results: &[Value], limit_chars: usize) -> String {
        let mut lines: Vec<String> = Vec::new();
        let mut total = 0;
        for (i, r) in results.iter().enumerate() {
            let g = |k: &str| r[k].as_str().unwrap_or("").to_string();
            let date = if g("date").is_empty() { String::new() } else { format!(" ({})", g("date")) };
            let line = format!("[{}] {} — {} [{}{}]", i + 1, g("title"), g("snippet"), g("source"), date);
            let n = line.chars().count();
            if total + n > limit_chars && !lines.is_empty() {
                break;
            }
            lines.push(line);
            total += n;
        }
        lines.join("\n")
    }
}

/// Host of a link, without "www.".
pub fn domain(url: &str) -> String {
    let rest = match url.find("://") {
        Some(i) if url[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) => &url[i + 3..],
        _ => match url.strip_prefix("//") {
            Some(r) => r,
            None => return String::new(),
        },
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    host.strip_prefix("www.").map(str::to_string).unwrap_or(host)
}

/// One line, at most `limit` characters, cut at a word.
pub fn clean(text: &str, limit: usize) -> String {
    let text = SPACES.replace_all(text, " ").trim().to_string();
    if text.chars().count() <= limit {
        return text;
    }
    let head: String = text.chars().take(limit).collect();
    let cut = match head.rfind(' ') {
        Some(i) => &head[..i],
        None => &head[..],
    };
    format!("{}…", cut.trim_end_matches([',', ';', ':']))
}

/// No brain: read the best snippet, politely.
pub fn fallback_answer(_query: &str, results: &[Value], lang: &str) -> String {
    let best = &results[0];
    let snippet = best["snippet"].as_str().unwrap_or("");
    let first = match SENTENCE_END.find(snippet) {
        Some(m) => &snippet[..m.start() + 1],
        None => snippet,
    };
    let first = first.trim_end_matches('…');
    let source = best["source"].as_str().unwrap_or("");
    if lang == "fr" {
        format!("Voici ce que j'ai trouvé, monsieur, selon {source} : {first}")
    } else {
        format!("Here's what I found, sir, according to {source}: {first}")
    }
}

/// Make the brain's answer good to hear: no [1] marks, links or markdown.
pub fn tidy_answer(text: &str) -> String {
    let t = MARKS.replace_all(text, "");
    let t = LINKS.replace_all(&t, "");
    let t = MARKDOWN.replace_all(&t, "");
    SPACES.replace_all(&t, " ").trim().to_string()
}

// ---------------------------------------------------------------------------------------------
// The real engines: DuckDuckGo (web and news), then Wikipedia.

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0";

rx!(RESULT_A, r#"<a\b[^>]*\bclass="result__a"[^>]*>"#);
rx!(SNIPPET, r#"(?s)class="result__snippet"[^>]*>(.*?)</(?:a|div|td)>"#);
rx!(TITLE_END, r"(?s)^(.*?)</a>");
rx!(HREF, r#"\bhref="([^"]*)""#);
rx!(TAGS, r"<[^>]+>");
rx!(VQD, r#"vqd=["']?([0-9-]+)"#);

const WIKI_UA: &str = concat!("Ultron/", env!("CARGO_PKG_VERSION"), " (personal desktop assistant; reqwest)");

/// DuckDuckGo without an API key, plus Wikipedia when DuckDuckGo has nothing or can't be reached.
pub struct DuckDuckGo;

impl DuckDuckGo {
    fn client(timeout: u64) -> Result<reqwest::blocking::Client, String> {
        reqwest::blocking::Client::builder().user_agent(UA).timeout(Duration::from_secs(timeout.max(1)))
            .build().map_err(|e| e.to_string())
    }

    fn text(&self, query: &str, region: &str, max: usize, timeout: u64) -> Result<Vec<Value>, String> {
        let page = Self::client(timeout)?.post("https://html.duckduckgo.com/html/")
            .form(&[("q", query), ("kl", region), ("b", "")])
            .send().and_then(|r| r.error_for_status()).and_then(|r| r.text()).map_err(|e| e.to_string())?;
        let out = parse_html_results(&page, max);
        if out.is_empty() {
            if page.contains("anomaly") || page.contains("captcha") {
                return Err("DuckDuckGo asked for a captcha (too many searches)".into());
            }
            return Err("No results found.".into());
        }
        Ok(out)
    }

    fn news(&self, query: &str, region: &str, max: usize, timelimit: Option<&str>, timeout: u64) -> Result<Vec<Value>, String> {
        let client = Self::client(timeout)?;
        let home = client.get("https://duckduckgo.com/").query(&[("q", query)])
            .send().and_then(|r| r.text()).map_err(|e| e.to_string())?;
        let vqd = VQD.captures(&home).map(|c| c[1].to_string()).ok_or("DuckDuckGo gave no search token")?;
        let mut params = vec![("l", region), ("o", "json"), ("noamp", "1"), ("q", query), ("vqd", &vqd), ("p", "-1")];
        if let Some(t) = timelimit {
            params.push(("df", t));
        }
        let body: Value = client.get("https://duckduckgo.com/news.js").query(&params)
            .send().and_then(|r| r.error_for_status()).and_then(|r| r.json()).map_err(|e| e.to_string())?;
        let out = parse_news(&body, max);
        if out.is_empty() {
            return Err("No results found.".into());
        }
        Ok(out)
    }

    fn wikipedia(&self, query: &str, region: &str, max: usize, timeout: u64) -> Result<Vec<Value>, String> {
        let lang = if region.starts_with("fr") { "fr" } else { "en" };
        let n = max.to_string();
        // Wikimedia asks programs to say who they are, and may refuse ones that pose as a browser
        let client = reqwest::blocking::Client::builder().user_agent(WIKI_UA).timeout(Duration::from_secs(timeout.max(1)))
            .build().map_err(|e| e.to_string())?;
        let body: Value = client.get(format!("https://{lang}.wikipedia.org/w/api.php"))
            .query(&[("action", "query"), ("list", "search"), ("srsearch", query), ("srlimit", &n), ("format", "json"), ("utf8", "1")])
            .send().and_then(|r| r.error_for_status()).and_then(|r| r.json()).map_err(|e| e.to_string())?;
        let out = parse_wikipedia(&body, lang);
        if out.is_empty() {
            return Err("No results found.".into());
        }
        Ok(out)
    }
}

impl Searcher for DuckDuckGo {
    fn search(&self, kind: &str, query: &str, region: &str, max: usize, timelimit: Option<&str>, timeout: u64)
        -> Result<Vec<Value>, String> {
        if kind == "news" {
            return self.news(query, region, max, timelimit, timeout);
        }
        match self.text(query, region, max, timeout) {
            Ok(r) => Ok(r),
            Err(e) => self.wikipedia(query, region, max, timeout).map_err(|w| format!("{e}; Wikipedia: {w}")),
        }
    }
}

/// HTML text -> plain text (tags out, entities decoded, spaces folded).
pub fn html_text(s: &str) -> String {
    let s = TAGS.replace_all(s, "");
    let mut out = String::with_capacity(s.len());
    let mut rest = &s[..];
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // bytes, not characters: ';' is ASCII, so where it is found is always a character boundary ("&é…" is fine)
        let end = rest.as_bytes()[..rest.len().min(12)].iter().position(|&b| b == b';');
        let decoded = end.and_then(|e| {
            let ent = &rest[1..e];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    SPACES.replace_all(&out, " ").trim().to_string()
}

/// DuckDuckGo's links go through //duckduckgo.com/l/?uddg=<the real link>.
fn real_link(href: &str) -> String {
    let href = html_text(href);
    if let Some(q) = href.split_once("uddg=").map(|(_, q)| q) {
        let enc = q.split('&').next().unwrap_or("");
        return percent_decode(enc);
    }
    if href.starts_with("//") { format!("https:{href}") } else { href }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// html.duckduckgo.com results -> [{"title", "href", "body"}] (ads left out).
pub fn parse_html_results(page: &str, max: usize) -> Vec<Value> {
    let starts: Vec<(usize, usize)> = RESULT_A.find_iter(page).map(|m| (m.start(), m.end())).collect();
    let mut out = Vec::new();
    for (i, (start, tag_end)) in starts.iter().enumerate() {
        let next = starts.get(i + 1).map(|s| s.0).unwrap_or(page.len());
        let tag = &page[*start..*tag_end];
        let Some(href) = HREF.captures(tag).map(|c| real_link(&c[1])) else { continue };
        if href.contains("duckduckgo.com/y.js") || !href.starts_with("http") {
            continue; // an ad
        }
        let chunk = &page[*tag_end..next];
        let title = TITLE_END.captures(chunk).map(|c| html_text(&c[1])).unwrap_or_default();
        let body = SNIPPET.captures(chunk).map(|c| html_text(&c[1])).unwrap_or_default();
        out.push(json!({"title": title, "href": href, "body": body}));
        if out.len() >= max {
            break;
        }
    }
    out
}

/// duckduckgo.com/news.js -> [{"title", "url", "body", "source", "date"}] (date as ISO, like ddgs).
pub fn parse_news(body: &Value, max: usize) -> Vec<Value> {
    let Some(items) = body["results"].as_array() else { return vec![] };
    items.iter().take(max).map(|r| {
        let date = r["date"].as_i64().and_then(|d| DateTime::<Utc>::from_timestamp(d, 0))
            .map(|d| d.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()).unwrap_or_default();
        json!({
            "title": html_text(r["title"].as_str().unwrap_or("")), "url": r["url"].as_str().unwrap_or(""),
            "body": html_text(r["excerpt"].as_str().unwrap_or("")), "source": r["source"].as_str().unwrap_or(""), "date": date,
        })
    }).collect()
}

/// Wikipedia's search API -> [{"title", "href", "body"}].
pub fn parse_wikipedia(body: &Value, lang: &str) -> Vec<Value> {
    let Some(items) = body["query"]["search"].as_array() else { return vec![] };
    items.iter().filter_map(|r| {
        let title = r["title"].as_str()?;
        let page: String = title.replace(' ', "_").bytes().map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'~' | b'(' | b')' | b',' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        }).collect();
        Some(json!({"title": title, "href": format!("https://{lang}.wikipedia.org/wiki/{page}"),
                    "body": html_text(r["snippet"].as_str().unwrap_or(""))}))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_duckduckgo_html() {
        let page = r#"<div class="result results_links result--ad"><h2 class="result__title">
            <a rel="nofollow" class="result__a" href="https://duckduckgo.com/y.js?ad_domain=x">Ad</a></h2>
            <a class="result__snippet" href="x">buy now</a></div>
            <div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a"
            href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fen.wikipedia.org%2Fwiki%2FRabat&amp;rut=abc">Rabat - <b>Wikipedia</b></a></h2>
            <a class="result__snippet" href="//x">Rabat is the <b>capital</b> of Morocco &amp; its 7th&#x27;s largest city.</a></div>
            <div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a" href="https://www.visitrabat.ma/">Visit Rabat</a></h2>
            <div class="result__snippet">Things&nbsp;to do.</div></div>"#;
        let r = parse_html_results(page, 5);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], json!({"title": "Rabat - Wikipedia", "href": "https://en.wikipedia.org/wiki/Rabat",
                                 "body": "Rabat is the capital of Morocco & its 7th's largest city."}));
        assert_eq!(r[1]["href"], "https://www.visitrabat.ma/");
        assert_eq!(r[1]["body"], "Things to do.");
        assert_eq!(parse_html_results(page, 1).len(), 1);
    }

    #[test]
    fn accents_after_an_ampersand() {
        assert_eq!(html_text("Météo &amp; climat à Rabat"), "Météo & climat à Rabat");
        assert_eq!(html_text("R&éé météo; été"), "R&éé météo; été");
        assert_eq!(html_text("prix &é&#233;t&eacute;"), "prix &éét&eacute;");
    }

    #[test]
    fn reads_news_and_wikipedia() {
        let news = json!({"results": [{"date": 1797197400, "excerpt": "Raja beat <b>Wydad</b> 2-1.", "source": "MAP Express",
                                        "title": "Raja &amp; Wydad", "url": "https://www.mapexpress.ma/raja"}]});
        let n = parse_news(&news, 5);
        assert_eq!(n[0]["date"], "2026-12-13T21:30:00+00:00");
        assert_eq!(n[0]["title"], "Raja & Wydad");
        assert_eq!(n[0]["body"], "Raja beat Wydad 2-1.");
        let wiki = json!({"query": {"search": [{"title": "Salé (ville)", "snippet": "<span class=\"searchmatch\">Salé</span> est une ville"}]}});
        let w = parse_wikipedia(&wiki, "fr");
        assert_eq!(w[0]["href"], "https://fr.wikipedia.org/wiki/Sal%C3%A9_(ville)");
        assert_eq!(w[0]["body"], "Salé est une ville");
    }

    #[test]
    fn domains_and_clean() {
        assert_eq!(domain("https://www.hespress.com/raja-wydad"), "hespress.com");
        assert_eq!(domain("http://LE360.ma:8080?x"), "le360.ma:8080");
        assert_eq!(domain("not a link"), "");
        assert_eq!(clean("  a\n b  ", 320), "a b");
        assert_eq!(clean("one two, three", 9), "one two…");
        assert_eq!(clean("éééééééééé", 5), "ééééé…");
    }
}
