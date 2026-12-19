//! Tiny JSON-over-HTTPS helper for Spotify, Telegram and Google Calendar. Port of app/net.py.
//!
//! `Http::request` returns (status, body). Network failures are `Offline`. Tests use a fake `Http`.
use serde_json::{json, Value};
use std::time::Duration;

/// No answer from the server (no internet, DNS, timeout).
#[derive(Debug, Clone, PartialEq)]
pub struct Offline(pub String);

impl std::fmt::Display for Offline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "offline: {}", self.0)
    }
}

/// One request: method, url, query parameters, then a form or a JSON body.
#[derive(Debug, Clone, Default)]
pub struct Req {
    pub method: String,
    pub url: String,
    pub params: Vec<(String, String)>,
    pub form: Option<Vec<(String, String)>>,
    pub body: Option<Value>,
    pub headers: Vec<(String, String)>,
    pub timeout: f64,
}

impl Req {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self { method: method.into(), url: url.into(), timeout: 10.0, ..Default::default() }
    }
    pub fn param(mut self, k: &str, v: impl ToString) -> Self {
        self.params.push((k.into(), v.to_string()));
        self
    }
    pub fn form(mut self, f: &[(&str, &str)]) -> Self {
        self.form = Some(f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        self
    }
    pub fn json(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
    pub fn header(mut self, k: &str, v: impl Into<String>) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn timeout(mut self, seconds: f64) -> Self {
        self.timeout = seconds;
        self
    }
    /// The query parameters as a map, for fakes.
    pub fn p(&self, k: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    pub fn f(&self, k: &str) -> Option<&str> {
        self.form.as_ref()?.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
}

pub trait Http: Send + Sync {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline>;
}

/// The internet, through reqwest.
pub struct RealHttp;

impl Http for RealHttp {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs_f64(req.timeout.max(1.0)))
            .user_agent("Ultron/1.0")
            .build().map_err(|e| Offline(e.to_string()))?;
        let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| Offline(e.to_string()))?;
        let mut b = client.request(method, &req.url).header("Accept", "application/json");
        if !req.params.is_empty() {
            b = b.query(&req.params);
        }
        for (k, v) in &req.headers {
            b = b.header(k, v);
        }
        if let Some(f) = &req.form {
            b = b.form(f);
        } else if let Some(body) = &req.body {
            b = b.json(body);
        } else if req.method != "GET" {
            b = b.header("Content-Length", "0");
        }
        let r = b.send().map_err(|e| Offline(e.without_url().to_string()))?; // (the URL can hold the Telegram token)
        let status = r.status().as_u16();
        let raw = r.bytes().map_err(|e| Offline(e.without_url().to_string()))?;
        Ok((status, parse(&raw)))
    }
}

/// A JSON object; a list becomes {"data": [...]}; anything else {}.
pub fn parse(raw: &[u8]) -> Value {
    let text = String::from_utf8_lossy(raw);
    let text = if text.trim().is_empty() { "{}" } else { &text };
    match serde_json::from_str::<Value>(text) {
        Ok(v @ Value::Object(_)) => v,
        Ok(v) => json!({"data": v}),
        Err(_) => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_python() {
        assert_eq!(parse(b""), json!({}));
        assert_eq!(parse(b"{\"ok\": true}"), json!({"ok": true}));
        assert_eq!(parse(b"[1, 2]"), json!({"data": [1, 2]}));
        assert_eq!(parse(b"<html>"), json!({}));
        let r = Req::new("GET", "https://x").param("a", 1).form(&[("b", "2")]);
        assert_eq!((r.p("a"), r.f("b"), r.p("z")), (Some("1"), Some("2"), None));
    }
}
