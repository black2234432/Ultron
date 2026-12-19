//! Google Calendar (step 8): your agenda on the dashboard, read aloud, and new events by voice.
//! Port of app/gcal.py.
//!
//! One-time set-up (about 10 minutes, see the README): a free Google Cloud project with the Calendar
//! API and a "Desktop app" OAuth client. Download its JSON file: Ultron finds it in your Downloads
//! folder, opens Google's consent page, and keeps the login token in secrets\google_token.json (the
//! same files as the Python version). Events you add get a Google pop-up reminder, so they reach
//! your phone even when the laptop is off.
use crate::net::{Http, Req};
use crate::oauth::{self, CallbackServer};
use crate::storage::now;
use chrono::{DateTime, Duration as Days, Local, NaiveDate, NaiveDateTime, TimeZone};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const API: &str = "https://www.googleapis.com/calendar/v3";
pub const SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
const CLIENT_SUFFIX: &str = ".apps.googleusercontent.com";
/// seconds to approve in the browser
const CONNECT_TIMEOUT: u64 = 300;

/// code: not_connected | auth | offline | api_disabled | refused
#[derive(Debug, Clone, PartialEq)]
pub struct CalendarError {
    pub code: String,
    pub detail: String,
}

fn cerr(code: &str, detail: impl Into<String>) -> CalendarError {
    CalendarError { code: code.into(), detail: detail.into() }
}

type R<T> = Result<T, CalendarError>;

/// A local date and time as Google wants it: 2026-12-16T15:00:00+01:00.
pub fn rfc3339(dt: NaiveDateTime) -> String {
    match Local.from_local_datetime(&dt).earliest() {
        Some(d) => d.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        None => dt.format("%Y-%m-%dT%H:%M:%S").to_string(),
    }
}

fn local_ts(dt: NaiveDateTime) -> f64 {
    Local.from_local_datetime(&dt).earliest().map(|d| d.timestamp() as f64).unwrap_or(0.0)
}

/// Google start/end -> (timestamp, all_day).
fn event_ts(part: &Value) -> Option<(f64, bool)> {
    if let Some(s) = part["dateTime"].as_str().filter(|s| !s.is_empty()) {
        let d = DateTime::parse_from_rfc3339(&s.replace('Z', "+00:00")).ok()?;
        return Some((d.timestamp_millis() as f64 / 1000.0, false));
    }
    let d = NaiveDate::parse_from_str(part["date"].as_str()?, "%Y-%m-%d").ok()?;
    Some((local_ts(d.and_hms_opt(0, 0, 0)?), true))
}

/// Percent-encode a calendar ID like urllib's quote(safe='@.').
fn quote(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'~' | b'@' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

fn read(f: &Path) -> Value {
    std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or(json!({}))
}

pub struct GoogleCalendar {
    dir: PathBuf,
    client_file: PathBuf,
    token_file: PathBuf,
    enabled: bool,
    pub calendar_id: String,
    pub days: i64,
    pub alert_minutes: i64,
    refresh_seconds: f64,
    http: Arc<dyn Http>,
    open_url: parking_lot::RwLock<Box<dyn Fn(&str) + Send + Sync>>,
    pub downloads: parking_lot::RwLock<PathBuf>,
    connect: Mutex<Value>,
    cancel: Mutex<Arc<AtomicBool>>,
    /// (events, fetched at)
    cache: Mutex<(Vec<Value>, f64)>,
    refreshing: AtomicBool,
    /// auth (sign in again) | offline | api_disabled
    problem: Mutex<Option<String>>,
}

impl GoogleCalendar {
    pub fn new(secrets_dir: &Path, cfg: &Value, http: Arc<dyn Http>) -> Arc<Self> {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
        Arc::new(Self {
            dir: secrets_dir.to_path_buf(),
            client_file: secrets_dir.join("google_client.json"),
            token_file: secrets_dir.join("google_token.json"),
            enabled: cfg["enabled"].as_bool().unwrap_or(true),
            calendar_id: cfg["calendar"].as_str().filter(|c| !c.is_empty()).unwrap_or("primary").to_string(),
            days: cfg["days"].as_i64().unwrap_or(7),
            alert_minutes: cfg["alert_minutes"].as_i64().unwrap_or(10),
            refresh_seconds: 60.0 * cfg["refresh_minutes"].as_f64().unwrap_or(5.0),
            http,
            open_url: parking_lot::RwLock::new(Box::new(|_| {})),
            downloads: parking_lot::RwLock::new(home.join("Downloads")),
            connect: Mutex::new(json!({"stage": "idle"})),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            cache: Mutex::new((vec![], 0.0)),
            refreshing: AtomicBool::new(false),
            problem: Mutex::new(None),
        })
    }

    pub fn set_open_url(&self, f: Box<dyn Fn(&str) + Send + Sync>) {
        *self.open_url.write() = f;
    }

    fn write(&self, f: &Path, data: &Value) {
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(f, data.to_string());
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn connected(&self) -> bool {
        self.enabled && read(&self.token_file)["refresh_token"].as_str().is_some_and(|t| !t.is_empty())
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.lock().clone()
    }

    /// The newest client_secret*.json in Downloads -> (path, problem). problem: web_client | bad_file
    pub fn find_download(&self) -> (Option<PathBuf>, Option<&'static str>) {
        let dir = self.downloads.read().clone();
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| { let n = e.file_name().to_string_lossy().into_owned(); n.starts_with("client_secret") && n.ends_with(".json") })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        files.sort_by(|a, b| b.0.cmp(&a.0));
        match files.into_iter().next() {
            None => (None, None),
            Some((_, f)) => {
                let data = read(&f);
                let problem = if data.get("installed").is_some() { None } else if data.get("web").is_some() { Some("web_client") } else { Some("bad_file") };
                (Some(f), problem)
            }
        }
    }

    fn client(&self, client_id: &str, client_secret: &str) -> Result<Value, &'static str> {
        let (cid, secret) = (client_id.trim(), client_secret.trim());
        let client = if !cid.is_empty() || !secret.is_empty() {
            if !cid.ends_with(CLIENT_SUFFIX) || secret.is_empty() {
                return Err("bad_client");
            }
            json!({"client_id": cid, "client_secret": secret})
        } else {
            match self.find_download() {
                (Some(f), None) => {
                    let inst = &read(&f)["installed"];
                    json!({"client_id": inst["client_id"].as_str().unwrap_or(""), "client_secret": inst["client_secret"].as_str().unwrap_or("")})
                }
                (_, Some(p)) => return Err(p),
                (None, None) => {
                    let c = read(&self.client_file);
                    if c["client_id"].as_str().is_none_or(str::is_empty) {
                        return Err("no_client");
                    }
                    c
                }
            }
        };
        if !client["client_id"].as_str().unwrap_or("").ends_with(CLIENT_SUFFIX) || client["client_secret"].as_str().is_none_or(str::is_empty) {
            return Err("bad_client");
        }
        Ok(client)
    }

    pub fn status(&self) -> Value {
        let (f, problem) = self.find_download();
        let download = match (f, problem) {
            (Some(f), None) => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => String::new(),
        };
        json!({"enabled": self.enabled, "connected": self.connected(), "problem": self.problem(),
               "saved_client": read(&self.client_file)["client_id"].as_str().is_some_and(|c| !c.is_empty()),
               "download": download, "connect": self.connect.lock().clone()})
    }

    // ------------------------------------------------------------------ connect
    pub fn begin_connect(self: &Arc<Self>, client_id: &str, client_secret: &str) -> Value {
        let client = match self.client(client_id, client_secret) {
            Ok(c) => c,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        let server = match CallbackServer::bind("google calendar", "127.0.0.1", 0, "/", true) {
            Ok(s) => s,
            Err(_) => return json!({"ok": false, "error": "port_busy"}),
        };
        self.write(&self.client_file, &client);
        let redirect = format!("http://127.0.0.1:{}/", server.port());
        let (verifier, challenge) = oauth::pkce_pair();
        let state = oauth::token_urlsafe(16);
        let url = format!("{AUTH_URL}?{}", url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", client["client_id"].as_str().unwrap_or("")).append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code").append_pair("scope", SCOPE).append_pair("access_type", "offline")
            .append_pair("prompt", "consent").append_pair("state", &state).append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256").finish());
        let cancel = Arc::new(AtomicBool::new(false));
        *self.cancel.lock() = cancel.clone();
        *self.connect.lock() = json!({"stage": "waiting", "url": url});
        let me = self.clone();
        std::thread::Builder::new().name("gcal-connect".into()).spawn(move || {
            let res = server.wait(Duration::from_secs(CONNECT_TIMEOUT), &cancel);
            drop(server);
            let stage = if cancel.load(Ordering::SeqCst) {
                json!({"stage": "idle"})
            } else {
                match res {
                    None => json!({"stage": "error", "error": "timeout"}),
                    Some(q) if q.contains_key("error") || q.get("state") != Some(&state) || !q.contains_key("code") =>
                        json!({"stage": "error", "error": q.get("error").cloned().unwrap_or_else(|| "denied".into())}),
                    Some(q) => me.exchange(&client, &q["code"], &redirect, &verifier),
                }
            };
            *me.connect.lock() = stage;
        }).ok();
        (self.open_url.read())(&url);
        json!({"ok": true, "url": url})
    }

    fn exchange(&self, client: &Value, code: &str, redirect: &str, verifier: &str) -> Value {
        let s = |k: &str| client[k].as_str().unwrap_or("").to_string();
        let req = Req::new("POST", TOKEN_URL).form(&[("code", code), ("client_id", &s("client_id")), ("client_secret", &s("client_secret")),
            ("redirect_uri", redirect), ("grant_type", "authorization_code"), ("code_verifier", verifier)]);
        let Ok((status, body)) = self.http.request(&req) else { return json!({"stage": "error", "error": "offline"}) };
        let Some(refresh) = body["refresh_token"].as_str().filter(|_| status == 200) else {
            let detail = body["error_description"].as_str().or_else(|| body["error"].as_str()).map(str::to_string).unwrap_or_else(|| status.to_string());
            return json!({"stage": "error", "error": "token", "detail": detail.chars().take(200).collect::<String>()});
        };
        self.save_token(&body, refresh);
        *self.problem.lock() = None;
        self.cache.lock().1 = 0.0;
        json!({"stage": "done"})
    }

    fn save_token(&self, body: &Value, refresh: &str) -> Value {
        let tok = json!({"access_token": body["access_token"], "refresh_token": refresh,
                         "expires_at": now() + body["expires_in"].as_f64().unwrap_or(3600.0).trunc()});
        self.write(&self.token_file, &tok);
        tok
    }

    pub fn connect_status(&self) -> Value {
        let mut st = self.connect.lock().clone();
        st["connected"] = json!(self.connected());
        st
    }

    pub fn cancel_connect(&self) {
        self.cancel.lock().store(true, Ordering::SeqCst);
    }

    pub fn disconnect(&self) {
        if let Some(rt) = read(&self.token_file)["refresh_token"].as_str().filter(|t| !t.is_empty()) {
            let _ = self.http.request(&Req::new("POST", REVOKE_URL).form(&[("token", rt)]).timeout(5.0));
        }
        let _ = std::fs::remove_file(&self.token_file);
        *self.cache.lock() = (vec![], 0.0);
        *self.problem.lock() = None;
        *self.connect.lock() = json!({"stage": "idle"});
    }

    // ------------------------------------------------------------------ API calls
    fn access_token(&self, force: bool) -> R<String> {
        let tok = read(&self.token_file);
        let Some(refresh) = tok["refresh_token"].as_str().filter(|t| !t.is_empty()) else { return Err(cerr("not_connected", "")) };
        if let Some(at) = tok["access_token"].as_str().filter(|a| !a.is_empty()) {
            if !force && tok["expires_at"].as_f64().unwrap_or(0.0) - 60.0 > now() {
                return Ok(at.to_string());
            }
        }
        let client = read(&self.client_file);
        let s = |k: &str| client[k].as_str().unwrap_or("").to_string();
        let req = Req::new("POST", TOKEN_URL).form(&[("client_id", &s("client_id")), ("client_secret", &s("client_secret")),
            ("refresh_token", refresh), ("grant_type", "refresh_token")]);
        let (status, body) = self.http.request(&req).map_err(|e| cerr("offline", e.0))?;
        if status != 200 || body["access_token"].as_str().is_none_or(str::is_empty) {
            // invalid_grant: the login expired (7 days while the Google app is in "Testing") or was revoked
            *self.problem.lock() = Some("auth".into());
            return Err(cerr("auth", body["error"].as_str().map(str::to_string).unwrap_or_else(|| status.to_string())));
        }
        let keep = body["refresh_token"].as_str().filter(|r| !r.is_empty()).unwrap_or(refresh).to_string();
        Ok(self.save_token(&body, &keep)["access_token"].as_str().unwrap_or("").to_string())
    }

    fn api(&self, method: &str, path: &str, params: &[(&str, String)], body: Option<Value>) -> R<Value> {
        let url = format!("{API}/calendars/{}{path}", quote(&self.calendar_id));
        for attempt in 0..2 {
            let mut req = Req::new(method, url.clone()).header("Authorization", format!("Bearer {}", self.access_token(attempt == 1)?));
            for (k, v) in params {
                req = req.param(k, v);
            }
            if let Some(b) = &body {
                req = req.json(b.clone());
            }
            let (status, out) = match self.http.request(&req) {
                Ok(r) => r,
                Err(e) => {
                    *self.problem.lock() = Some("offline".into());
                    return Err(cerr("offline", e.0));
                }
            };
            if status == 401 && attempt == 0 {
                continue;
            }
            if [200, 201, 204].contains(&status) {
                *self.problem.lock() = None;
                return Ok(out);
            }
            let msg = out["error"]["message"].as_str().unwrap_or("").to_string();
            if status == 403 && (msg.contains("has not been used") || msg.contains("disabled")) {
                *self.problem.lock() = Some("api_disabled".into());
                return Err(cerr("api_disabled", msg));
            }
            if status == 401 {
                *self.problem.lock() = Some("auth".into());
                return Err(cerr("auth", msg));
            }
            return Err(cerr("refused", if msg.is_empty() { format!("HTTP {status}") } else { msg }));
        }
        Err(cerr("auth", ""))
    }

    pub fn events(&self, start: NaiveDateTime, end: NaiveDateTime) -> R<Vec<Value>> {
        let out = self.api("GET", "/events", &[("timeMin", rfc3339(start)), ("timeMax", rfc3339(end)), ("singleEvents", "true".into()),
                                                 ("orderBy", "startTime".into()), ("maxResults", "60".into())], None)?;
        let mut events = vec![];
        for e in out["items"].as_array().into_iter().flatten() {
            if e["status"] == "cancelled" || !e["start"].is_object() {
                continue;
            }
            let Some((ts, all_day)) = event_ts(&e["start"]) else { continue };
            let end_part = if e["end"].is_object() { &e["end"] } else { &e["start"] };
            let Some((end_ts, _)) = event_ts(end_part) else { continue };
            let title = e["summary"].as_str().filter(|s| !s.is_empty()).unwrap_or("(no title)").trim().to_string();
            events.push(json!({"id": e["id"].as_str().unwrap_or(""), "title": title, "start": ts, "end": end_ts,
                               "all_day": all_day, "where": e["location"].as_str().unwrap_or("")}));
        }
        Ok(events)
    }

    pub fn add_event(&self, title: &str, start: NaiveDateTime, end: Option<NaiveDateTime>, all_day: bool) -> R<Value> {
        let body = if all_day {
            let day = start.date();
            json!({"summary": title, "start": {"date": day.format("%Y-%m-%d").to_string()},
                   "end": {"date": (day + Days::days(1)).format("%Y-%m-%d").to_string()}})
        } else {
            let end = end.unwrap_or(start + Days::hours(1));
            json!({"summary": title, "start": {"dateTime": rfc3339(start)}, "end": {"dateTime": rfc3339(end)},
                   "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": self.alert_minutes}]}})
        };
        let out = self.api("POST", "/events", &[], Some(body.clone()))?;
        let pick = |k: &str| if out[k].is_object() { out[k].clone() } else { body[k].clone() };
        let (ts, ad) = event_ts(&pick("start")).unwrap_or((local_ts(start), all_day));
        let (end_ts, _) = event_ts(&pick("end")).unwrap_or((ts + 3600.0, ad));
        let ev = json!({"id": out["id"].as_str().unwrap_or(""), "title": title, "start": ts, "end": end_ts, "all_day": ad, "where": ""});
        let mut c = self.cache.lock();
        c.0.push(ev.clone());
        c.0.sort_by(|a, b| a["start"].as_f64().unwrap_or(0.0).total_cmp(&b["start"].as_f64().unwrap_or(0.0)));
        Ok(ev)
    }

    // ------------------------------------------------------------------ dashboard cache
    pub fn refresh(&self) -> R<Vec<Value>> {
        let today = Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
        let events = self.events(today, today + Days::days(self.days))?;
        *self.cache.lock() = (events.clone(), now());
        Ok(events)
    }

    /// Tests: put events in the cache as if just fetched.
    pub fn set_cached(&self, events: Vec<Value>) {
        *self.cache.lock() = (events, now());
    }

    /// Events for the next days; refreshes in the background every few minutes.
    pub fn cached(self: &Arc<Self>) -> Vec<Value> {
        if !self.connected() {
            return vec![];
        }
        let every = if self.problem().is_none() { self.refresh_seconds } else { 120.0 };
        let fetched = self.cache.lock().1;
        if now() - fetched > every && !self.refreshing.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            let ok = std::thread::Builder::new().name("gcal-refresh".into()).spawn(move || {
                if me.refresh().is_err() {
                    me.cache.lock().1 = now();
                }
                me.refreshing.store(false, Ordering::SeqCst);
            });
            if ok.is_err() {
                self.refreshing.store(false, Ordering::SeqCst);
            }
        }
        let t = now();
        let f = |e: &Value, k: &str| e[k].as_f64().unwrap_or(0.0);
        self.cache.lock().0.iter()
            .filter(|e| f(e, "end") > t || (e["all_day"].as_bool().unwrap_or(false) && f(e, "end") > t - 1.0)).cloned().collect()
    }

    /// Events in a window, from Google directly (falls back to the cache when offline).
    pub fn between(&self, start: NaiveDateTime, end: NaiveDateTime) -> R<Vec<Value>> {
        match self.events(start, end) {
            Ok(e) => Ok(e),
            Err(e) if e.code != "offline" || self.cache.lock().1 == 0.0 => Err(e),
            Err(_) => {
                let (a, b) = (local_ts(start), local_ts(end));
                Ok(self.cache.lock().0.iter().filter(|e| e["start"].as_f64().unwrap_or(0.0) < b && e["end"].as_f64().unwrap_or(0.0) > a).cloned().collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_times() {
        assert_eq!(event_ts(&json!({"dateTime": "2026-12-16T15:00:00+01:00"})), Some((1797429600.0, false)));
        assert_eq!(event_ts(&json!({"dateTime": "2026-12-16T14:00:00Z"})), Some((1797429600.0, false)));
        assert!(event_ts(&json!({"date": "2027-01-03"})).unwrap().1);
        assert_eq!(quote("primary"), "primary");
        assert_eq!(quote("ab12@group.calendar.google.com"), "ab12@group.calendar.google.com");
        assert_eq!(quote("a b#c"), "a%20b%23c");
        let s = rfc3339(NaiveDate::from_ymd_opt(2026, 12, 16).unwrap().and_hms_opt(15, 0, 0).unwrap());
        assert!(s.starts_with("2026-12-16T15:00:00") && s.len() == 25, "{s}");
    }
}
