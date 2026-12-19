//! Catches a browser sign-in on this PC (http://127.0.0.1:PORT/path?code=...) for Spotify and
//! Google Calendar. Port of app/oauth.py (and the callback handler in app/spotify.py).
use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Random text that is safe in a URL (like Python's secrets.token_urlsafe(n): n random bytes).
pub fn token_urlsafe(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("no random numbers on this system");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// (verifier, S256 challenge).
pub fn pkce_pair() -> (String, String) {
    let verifier = token_urlsafe(48);
    (verifier.clone(), challenge(&verifier))
}

pub fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A one-shot local web server. Port 0 = any free port (read it from `port()`).
pub struct CallbackServer {
    listener: TcpListener,
    service: String,
    path: String,
    /// Spotify's page answers any query on the path; Google's only one with a query.
    need_query: bool,
}

impl CallbackServer {
    pub fn bind(service: &str, host: &str, port: u16, path: &str, need_query: bool) -> std::io::Result<Self> {
        let listener = TcpListener::bind((host, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self { listener, service: service.into(), path: if path.is_empty() { "/".into() } else { path.into() }, need_query })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Wait for the browser to come back. Returns its query (code, state, error…), or None after
    /// `timeout` or when `cancel` is set.
    pub fn wait(&self, timeout: Duration, cancel: &Arc<AtomicBool>) -> Option<BTreeMap<String, String>> {
        let end = Instant::now() + timeout;
        while Instant::now() < end && !cancel.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(q) = self.handle(stream) {
                        return Some(q);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        None
    }

    fn handle(&self, mut stream: TcpStream) -> Option<BTreeMap<String, String>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).ok()?;
        let target = line.split_whitespace().nth(1).unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != self.path || (self.need_query && query.is_empty()) {
            let _ = stream.write_all(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            return None;
        }
        let q: BTreeMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned()
            .filter(|(_, v)| !v.is_empty())   // like parse_qs: blank values are left out
            .fold(BTreeMap::new(), |mut m, (k, v)| { m.entry(k).or_insert(v); m });
        let ok = q.contains_key("code");
        let name = self.service.to_uppercase();
        let body = page(&if ok { format!("ULTRON · {name} CONNECTED") } else { format!("ULTRON · {name} NOT CONNECTED") },
            if ok { "You can close this tab, sir. · Vous pouvez fermer cet onglet, monsieur." }
            else { "Access was not granted. · L'accès n'a pas été accordé." });
        let head = format!("HTTP/1.0 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", body.len());
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body.as_bytes());
        Some(q)
    }
}

/// The red "connected" page shown in the browser.
pub fn page(title: &str, text: &str) -> String {
    format!(r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Ultron</title></head>
<body style="margin:0;height:100vh;display:grid;place-items:center;background:#070304;color:#f3e6e6;
font-family:Segoe UI,system-ui,sans-serif"><div style="text-align:center;padding:40px 56px;border-radius:28px;
background:rgba(255,255,255,.05);border:1px solid rgba(255,60,60,.35);box-shadow:0 0 60px rgba(230,29,29,.25)">
<div style="width:64px;height:64px;margin:0 auto 18px;border-radius:50%;background:radial-gradient(circle at 40% 35%,
#ff8a8a,#e61d1d 45%,#3a0505);box-shadow:0 0 40px #e61d1d"></div>
<h1 style="letter-spacing:.2em;font-size:18px;margin:0 0 10px">{title}</h1>
<p style="opacity:.75;margin:0">{text}</p></div></body></html>"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636() {
        // the example from RFC 7636, appendix B
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, c) = pkce_pair();
        assert_eq!(v.len(), 64);
        assert_eq!(c, challenge(&v));
        assert_ne!(pkce_pair().0, v);
    }

    #[test]
    fn catches_the_browser() {
        let s = CallbackServer::bind("spotify", "127.0.0.1", 0, "/callback", false).unwrap();
        let port = s.port();
        let browser = std::thread::spawn(move || {
            let get = |path: &str| {
                let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = std::io::Read::read_to_string(&mut c, &mut out);
                out
            };
            assert!(get("/favicon.ico").starts_with("HTTP/1.0 404"));
            get("/callback?code=abc&state=x%20y")
        });
        let q = s.wait(Duration::from_secs(5), &Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!((q["code"].as_str(), q["state"].as_str()), ("abc", "x y"));
        assert!(browser.join().unwrap().contains("ULTRON · SPOTIFY CONNECTED"));
        let cancel = Arc::new(AtomicBool::new(true));
        assert!(s.wait(Duration::from_secs(5), &cancel).is_none());
    }
}
