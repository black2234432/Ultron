//! Step 8 in Rust: your phone (your own Telegram bot) and Google Calendar. The same cases as
//! tests/test_phone_calendar.py: fake Telegram and Google servers answer like the real APIs
//! (no real internet, nothing sent).
use chrono::{Days, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::gcal::GoogleCalendar;
use ultron_core::net::{Http, Offline, Req};
use ultron_core::telegram::Telegram;
use ultron_core::web::Searcher;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const TOKEN: &str = "123456789:AAH-abcdefghijklmnopqrstuvwxyz012345";
const OWNER: i64 = 4242;
const CID: &str = "123-abc.apps.googleusercontent.com";

fn now() -> f64 {
    ultron_core::storage::now()
}

// --- fake servers ----------------------------------------------------------------------------

struct Tg {
    calls: Vec<(String, Value)>,
    updates: Vec<Value>,
    offline: bool,
    next_id: i64,
    valid: Vec<String>,
    /// a slow connection for the "one moment" reply
    slow_ack: bool,
}

/// Answers like api.telegram.org.
#[derive(Clone)]
struct FakeTelegram(Arc<Mutex<Tg>>);

impl Default for FakeTelegram {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Tg { calls: vec![], updates: vec![], offline: false, next_id: 100, valid: vec![TOKEN.into()], slow_ack: false })))
    }
}

impl FakeTelegram {
    fn push_full(&self, text: &str, chat: i64, name: &str, kind: &str, age: f64) {
        let mut t = self.0.lock().unwrap();
        t.next_id += 1;
        let id = t.next_id;
        t.updates.push(json!({"update_id": id, "message": {
            "message_id": id, "date": (now() - age) as i64, "text": text,
            "from": {"id": chat, "first_name": name}, "chat": {"id": chat, "type": kind, "first_name": name}}}));
    }
    fn push(&self, text: &str) {
        self.push_full(text, OWNER, "Yassine", "private", 0.0);
    }
    fn sent(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.iter().filter(|c| c.0 == "sendMessage").map(|c| c.1["text"].as_str().unwrap_or("").to_string()).collect()
    }
    fn offline(&self, on: bool) {
        self.0.lock().unwrap().offline = on;
    }
    fn answer(&self, req: &Req) -> Result<(u16, Value), Offline> {
        let ack = req.body.as_ref().and_then(|b| b["text"].as_str()).is_some_and(|t| t.starts_with("Un instant"));
        if ack && self.0.lock().unwrap().slow_ack {
            std::thread::sleep(Duration::from_millis(400));
        }
        let mut t = self.0.lock().unwrap();
        if t.offline {
            return Err(Offline("no internet".into()));
        }
        let rest = req.url.split_once("/bot").unwrap().1;
        let (token, method) = rest.split_once('/').unwrap();
        t.calls.push((method.to_string(), req.body.clone().unwrap_or(json!({}))));
        if !t.valid.iter().any(|v| v == token) {
            return Ok((404, json!({"ok": false, "description": "Not Found"})));
        }
        Ok((200, match method {
            "getMe" => json!({"ok": true, "result": {"id": 1, "is_bot": true, "username": "UltronHomeBot"}}),
            "getUpdates" => json!({"ok": true, "result": std::mem::take(&mut t.updates)}),
            "sendMessage" => json!({"ok": true, "result": {"message_id": 1}}),
            _ => json!({"ok": true, "result": true}),
        }))
    }
}

impl Http for FakeTelegram {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        self.answer(req)
    }
}

struct Gg {
    /// (method, url, params, form, body, Authorization)
    calls: Vec<(String, String, Vec<(String, String)>, Vec<(String, String)>, Value, String)>,
    items: Vec<Value>,
    offline: bool,
    refresh_ok: bool,
    api_disabled: bool,
    access: String,
}

/// Answers like oauth2.googleapis.com and the Calendar API.
#[derive(Clone)]
struct FakeGoogle(Arc<Mutex<Gg>>);

impl Default for FakeGoogle {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Gg { calls: vec![], items: vec![], offline: false, refresh_ok: true, api_disabled: false, access: "at-1".into() })))
    }
}

impl FakeGoogle {
    fn g(&self) -> std::sync::MutexGuard<'_, Gg> {
        self.0.lock().unwrap()
    }
    fn last_body(&self) -> Value {
        self.g().calls.last().unwrap().4.clone()
    }
    fn answer(&self, req: &Req) -> Result<(u16, Value), Offline> {
        let mut g = self.0.lock().unwrap();
        if g.offline {
            return Err(Offline("no internet".into()));
        }
        let auth = req.headers.iter().find(|h| h.0 == "Authorization").map(|h| h.1.clone()).unwrap_or_default();
        g.calls.push((req.method.clone(), req.url.clone(), req.params.clone(), req.form.clone().unwrap_or_default(),
                      req.body.clone().unwrap_or(Value::Null), auth.clone()));
        if req.url.ends_with("/token") {
            if req.f("grant_type") == Some("authorization_code") {
                return Ok((200, json!({"access_token": "at-0", "expires_in": 3599, "refresh_token": "rt-0"})));
            }
            if !g.refresh_ok {
                return Ok((400, json!({"error": "invalid_grant", "error_description": "Token has been expired or revoked."})));
            }
            return Ok((200, json!({"access_token": g.access, "expires_in": 3599})));
        }
        if req.url.ends_with("/revoke") {
            return Ok((200, json!({})));
        }
        if auth != format!("Bearer {}", g.access) {
            return Ok((401, json!({"error": {"message": "Invalid Credentials"}})));
        }
        if g.api_disabled {
            return Ok((403, json!({"error": {"message": "Google Calendar API has not been used in project 1 before or it is disabled."}})));
        }
        if req.method == "GET" {
            return Ok((200, json!({"items": g.items})));
        }
        let mut ev = req.body.clone().unwrap_or(json!({}));
        ev["id"] = json!("new1");
        g.items.push(ev.clone());
        Ok((200, ev))
    }
}

impl Http for FakeGoogle {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        self.answer(req)
    }
}

/// Both at once, for the whole of Ultron: each request goes to the server it names.
#[derive(Clone, Default)]
struct Both {
    tg: FakeTelegram,
    google: FakeGoogle,
}

impl Http for Both {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        if req.url.contains("api.telegram.org") { self.tg.answer(req) } else { self.google.answer(req) }
    }
}

/// A plain GET to the local callback page (no proxy).
fn local_get(url: &str) -> String {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_at(rest.find('/').unwrap());
    let mut s = std::net::TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn query(url: &str) -> std::collections::HashMap<String, String> {
    url::Url::parse(url).unwrap().query_pairs().into_owned().collect()
}

fn wait_until(mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn client_file(folder: &Path, kind: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let f = folder.join(format!("client_secret_{CID}.json"));
    std::fs::write(&f, json!({kind: {"client_id": CID, "client_secret": "GOCSPX-secret"}}).to_string()).unwrap();
    f
}

fn write_google_login(secrets: &Path) {
    std::fs::create_dir_all(secrets).unwrap();
    std::fs::write(secrets.join("google_client.json"), json!({"client_id": CID, "client_secret": "GOCSPX-secret"}).to_string()).unwrap();
    std::fs::write(secrets.join("google_token.json"),
                   json!({"access_token": "at-1", "refresh_token": "rt-0", "expires_at": now() + 3000.0}).to_string()).unwrap();
}

fn calendar(dir: &Path, google: &FakeGoogle, connected: bool) -> Arc<GoogleCalendar> {
    if connected {
        write_google_login(&dir.join("secrets"));
    }
    let cal = GoogleCalendar::new(&dir.join("secrets"), &json!({"alert_minutes": 10}), Arc::new(google.clone()));
    *cal.downloads.write() = dir.join("dl");
    cal
}

fn telegram(dir: &Path, fake: &FakeTelegram) -> Arc<Telegram> {
    let tg = Telegram::new(dir, &json!({}), Arc::new(fake.clone()));
    tg.autostart.store(false, Ordering::SeqCst);
    tg
}

fn local(y: i32, m: u32, d: u32, h: u32, mi: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, mi, 0).unwrap()
}

fn ts(dt: NaiveDateTime) -> f64 {
    Local.from_local_datetime(&dt).earliest().unwrap().timestamp() as f64
}

// --- Telegram --------------------------------------------------------------------------------

#[test]
fn bad_tokens_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let tg = telegram(dir.path(), &FakeTelegram::default());
    assert_eq!(tg.begin_pair("hello"), json!({"ok": false, "error": "bad_token"}));
    assert_eq!(tg.begin_pair("987654321:AAH-abcdefghijklmnopqrstuvwxyz012345"), json!({"ok": false, "error": "bad_token"}));
    assert!(!dir.path().join("telegram.json").exists() && !tg.connected());
}

#[test]
fn offline_while_pairing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    fake.offline(true);
    assert_eq!(telegram(dir.path(), &fake).begin_pair(TOKEN), json!({"ok": false, "error": "offline"}));
}

#[test]
fn pairing_with_the_code_then_only_the_owner_is_heard() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    let tg = telegram(dir.path(), &fake);
    let strangers = Arc::new(Mutex::new(Vec::<String>::new()));
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let (s2, h2) = (strangers.clone(), heard.clone());
    tg.set_handlers(Box::new(move |text| { h2.lock().unwrap().push(text.into()); Some(format!("echo {text}")) }),
                    Box::new(move |name| s2.lock().unwrap().push(name.into())));
    let res = tg.begin_pair(TOKEN);
    let code = res["code"].as_str().unwrap().to_string();
    assert!(res["ok"] == true && res["bot"] == "UltronHomeBot" && code.len() == 6);
    assert_eq!(res["link"], format!("https://t.me/UltronHomeBot?start={code}"));
    fake.push_full(if code != "000000" { "/start 000000" } else { "/start 111111" }, 7, "Nope", "private", 0.0);
    fake.push(&format!("/start {code}"));
    tg.poll_once(0).unwrap();
    assert!(tg.connected() && tg.chat_id() == Some(OWNER));
    assert_eq!(tg.pair_status()["stage"], "done");
    assert_eq!(*strangers.lock().unwrap(), vec!["Nope"]);
    assert!(fake.sent().last().unwrap().contains("connected to your phone"));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("telegram.json")).unwrap()).unwrap();
    assert_eq!(saved, json!({"token": TOKEN, "bot": "UltronHomeBot", "chat_id": OWNER, "owner": "Yassine"}));

    fake.push("what's the weather?");
    fake.push_full("hi Ultron", 99, "Stranger", "private", 0.0);
    fake.push_full("hi again", 99, "Stranger", "private", 0.0);
    fake.push_full("in a group", OWNER, "Yassine", "group", 0.0);
    fake.push_full("sent last night", OWNER, "Yassine", "private", 3600.0);
    assert_eq!(tg.poll_once(0).unwrap(), 1);
    assert_eq!(*heard.lock().unwrap(), vec!["what's the weather?"]);
    assert_eq!(fake.sent().last().unwrap(), "echo what's the weather?");
    assert_eq!(*strangers.lock().unwrap(), vec!["Nope", "Stranger"]); // told once per stranger
    assert!(fake.0.lock().unwrap().calls.contains(&("sendChatAction".into(), json!({"chat_id": OWNER, "action": "typing"}))));

    let again = telegram(dir.path(), &fake); // after a restart: still paired
    assert!(again.connected() && again.chat_id() == Some(OWNER));
}

#[test]
fn send_splits_long_messages_and_survives_offline() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    std::fs::write(dir.path().join("telegram.json"), json!({"token": TOKEN, "bot": "b", "chat_id": OWNER}).to_string()).unwrap();
    let tg = telegram(dir.path(), &fake);
    assert!(tg.send(&"x".repeat(9000)));
    assert_eq!(fake.sent().iter().map(|t| t.len()).collect::<Vec<_>>(), vec![4000, 4000, 1000]);
    fake.offline(true);
    assert!(!tg.send("hello"));
    assert!(!telegram(&dir.path().join("none"), &fake).send("hi")); // not connected
}

#[test]
fn polling_problems_and_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    std::fs::write(dir.path().join("telegram.json"), json!({"token": TOKEN, "bot": "b", "chat_id": OWNER}).to_string()).unwrap();
    let tg = telegram(dir.path(), &fake);
    fake.0.lock().unwrap().valid.clear(); // the token was revoked in BotFather
    assert_eq!(tg.poll_once(0).unwrap_err().code, "bad_token");
    fake.0.lock().unwrap().valid.push(TOKEN.into());
    tg.disconnect();
    assert!(!tg.connected() && !dir.path().join("telegram.json").exists());
    assert!(fake.sent().last().unwrap().contains("disconnected"));
}

// --- Google Calendar -------------------------------------------------------------------------

#[test]
fn finds_the_downloaded_client_file() {
    let dir = tempfile::tempdir().unwrap();
    let cal = calendar(dir.path(), &FakeGoogle::default(), false);
    assert_eq!(cal.find_download(), (None, None));
    assert_eq!(cal.begin_connect("", ""), json!({"ok": false, "error": "no_client"}));
    let f = client_file(&dir.path().join("dl"), "web");
    assert_eq!(cal.find_download(), (Some(f.clone()), Some("web_client")));
    assert_eq!(cal.begin_connect("", "")["error"], "web_client");
    std::fs::remove_file(&f).unwrap();
    let f = client_file(&dir.path().join("dl"), "installed");
    assert_eq!(cal.find_download(), (Some(f.clone()), None));
    assert_eq!(cal.status()["download"], f.file_name().unwrap().to_string_lossy().as_ref());
    assert_eq!(cal.begin_connect("not-an-id", "x"), json!({"ok": false, "error": "bad_client"}));
}

#[test]
fn connect_through_the_browser() {
    let dir = tempfile::tempdir().unwrap();
    let google = FakeGoogle::default();
    let cal = calendar(dir.path(), &google, false);
    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let rec = opened.clone();
    cal.set_open_url(Box::new(move |u| rec.lock().unwrap().push(u.into())));
    client_file(&dir.path().join("dl"), "installed");
    let res = cal.begin_connect("", "");
    let url = res["url"].as_str().unwrap().to_string();
    assert!(res["ok"] == true && *opened.lock().unwrap() == vec![url.clone()]);
    let q = query(&url);
    assert!(q["access_type"] == "offline" && q["code_challenge_method"] == "S256");
    assert_eq!(q["scope"], "https://www.googleapis.com/auth/calendar.events");
    assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert_eq!(cal.connect_status()["stage"], "waiting");
    let page = local_get(&format!("{}?state={}&code=4/abc&scope=x", q["redirect_uri"], q["state"]));
    assert!(page.contains("GOOGLE CALENDAR CONNECTED"), "{page}");
    wait_until(|| cal.connect_status()["stage"] != "waiting");
    assert!(cal.connect_status()["stage"] == "done" && cal.connected());
    let form = google.g().calls.iter().find(|c| c.1.ends_with("/token")).unwrap().3.clone();
    let f = |k: &str| form.iter().find(|p| p.0 == k).map(|p| p.1.clone()).unwrap_or_default();
    assert!(f("code") == "4/abc" && !f("code_verifier").is_empty() && f("client_secret") == "GOCSPX-secret");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("secrets/google_client.json")).unwrap()).unwrap();
    assert_eq!(saved["client_id"], CID);
}

#[test]
fn connect_denied_and_wrong_state() {
    let dir = tempfile::tempdir().unwrap();
    let cal = calendar(dir.path(), &FakeGoogle::default(), false);
    let res = cal.begin_connect(CID, "GOCSPX-x");
    let redirect = query(res["url"].as_str().unwrap())["redirect_uri"].clone();
    local_get(&format!("{redirect}?error=access_denied&state=x"));
    wait_until(|| cal.connect_status()["stage"] != "waiting");
    assert_eq!(cal.connect_status(), json!({"stage": "error", "error": "access_denied", "connected": false}));
}

#[test]
fn events_refresh_token_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let google = FakeGoogle::default();
    let cal = calendar(dir.path(), &google, true);
    google.g().items = vec![
        json!({"id": "a", "summary": "Dentist", "start": {"dateTime": "2026-12-16T15:00:00+01:00"},
               "end": {"dateTime": "2026-12-16T16:00:00+01:00"}, "location": "Agdal"}),
        json!({"id": "b", "summary": "Mom's birthday", "start": {"date": "2027-01-03"}, "end": {"date": "2027-01-04"}}),
        json!({"id": "c", "status": "cancelled", "start": {"date": "2027-01-03"}}),
    ];
    let day = local(2026, 12, 15, 0, 0);
    let evs = cal.events(day, day + Days::new(30)).unwrap();
    assert_eq!(evs.iter().map(|e| e["title"].as_str().unwrap()).collect::<Vec<_>>(), vec!["Dentist", "Mom's birthday"]);
    assert_eq!(evs[0]["start"], 1797429600.0);
    assert!(evs[0]["all_day"] == false && evs[1]["all_day"] == true && evs[0]["where"] == "Agdal");
    let params = google.g().calls.last().unwrap().2.clone();
    assert!(params.contains(&("singleEvents".into(), "true".into())) && params.contains(&("orderBy".into(), "startTime".into())));

    google.g().access = "at-2".into(); // Google expired the access token: refreshed and retried
    assert_eq!(cal.events(day, day).unwrap().len(), 2);
    let tok: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("secrets/google_token.json")).unwrap()).unwrap();
    assert_eq!(tok["access_token"], "at-2");

    {
        let mut g = google.g(); // the login itself expired (7 days in Testing)
        g.access = "at-3".into();
        g.refresh_ok = false;
    }
    assert_eq!(cal.events(day, day).unwrap_err().code, "auth");
    assert_eq!(cal.problem().as_deref(), Some("auth"));

    {
        let mut g = google.g();
        g.refresh_ok = true;
        g.api_disabled = true;
    }
    assert_eq!(cal.events(day, day).unwrap_err().code, "api_disabled");
}

#[test]
fn add_event_with_phone_reminder() {
    let dir = tempfile::tempdir().unwrap();
    let google = FakeGoogle::default();
    let cal = calendar(dir.path(), &google, true);
    let start = local(2026, 12, 16, 15, 0);
    let ev = cal.add_event("Dentist", start, None, false).unwrap();
    let body = google.last_body();
    assert_eq!(body["summary"], "Dentist");
    assert_eq!(body["reminders"], json!({"useDefault": false, "overrides": [{"method": "popup", "minutes": 10}]}));
    let t = |k: &str| chrono::DateTime::parse_from_rfc3339(body[k]["dateTime"].as_str().unwrap()).unwrap();
    assert_eq!(t("end") - t("start"), chrono::Duration::hours(1));
    assert!(ev["start"] == ts(start) && ev["title"] == "Dentist");
    cal.add_event("Birthday", local(2027, 1, 3, 0, 0), None, true).unwrap();
    let body = google.last_body();
    assert!(body["start"] == json!({"date": "2027-01-03"}) && body["end"] == json!({"date": "2027-01-04"}));
}

#[test]
fn disconnect_revokes() {
    let dir = tempfile::tempdir().unwrap();
    let google = FakeGoogle::default();
    let cal = calendar(dir.path(), &google, true);
    cal.disconnect();
    assert!(!cal.connected() && google.g().calls.last().unwrap().1.ends_with("/revoke"));
    assert!(cal.cached().is_empty());
}

// --- through the router and Ultron --------------------------------------------------------------

struct T {
    dir: tempfile::TempDir,
    u: Arc<Ultron>,
    tg: FakeTelegram,
    google: FakeGoogle,
}

fn setup_with(google_connected: bool) -> T {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    if google_connected {
        write_google_login(&dir.path().join("secrets"));
    }
    let both = Both::default();
    let u = Ultron::with_http(dir.path(), &dir.path().join("Ultron.exe"), Arc::new(both.clone())).unwrap();
    u.set_opener(Box::new(|_| {}));
    u.set_searcher(Box::new(|_: &str, _: &str, _: &str, _: usize, _: Option<&str>, _: u64| -> Result<Vec<Value>, String> { Ok(vec![]) }));
    u.phone().autostart.store(false, Ordering::SeqCst);
    u.phone().sync_notify.store(true, Ordering::SeqCst); // synchronous in tests
    *u.calendar().downloads.write() = dir.path().join("dl");
    T { dir, u, tg: both.tg, google: both.google }
}

fn setup() -> T {
    setup_with(false)
}

impl T {
    fn pair(&self) {
        self.u.phone().set_paired(TOKEN, OWNER, "UltronHomeBot");
    }
    fn call(&self, m: &str, args: Value) -> Value {
        self.u.call(m, args.as_array().unwrap()).unwrap()
    }
    fn say(&self, text: &str) -> Value {
        self.call("send_message", json!([text]))
    }
    fn reply(&self, text: &str) -> String {
        self.say(text)["reply"].as_str().unwrap().to_string()
    }
    /// What the phone writes to the bot, as the polling loop hands it over.
    fn from_phone(&self, text: &str) {
        self.tg.push(text);
        self.u.phone().poll_once(0).unwrap();
    }
}

#[test]
fn phone_not_connected() {
    let t = setup();
    assert!(t.reply("send that to my phone").contains("Click Phone"));
    assert!(t.reply("fais sonner mon téléphone").contains("Cliquez sur Téléphone"));
}

#[test]
fn send_to_phone() {
    let t = setup();
    t.pair();
    t.u.store().add_message("ultron", "The pharmacy closes at 21:00, sir.", "system", None, "en");
    let r = t.say("send that to my phone");
    assert_eq!((r["reply"].as_str().unwrap(), r["action"].as_str().unwrap()), ("Sent to your phone, sir.", "sent to phone"));
    assert_eq!(t.tg.sent().last().unwrap(), "The pharmacy closes at 21:00, sir.");
    assert_eq!(t.reply("envoie sur mon portable : acheter du pain"), "C'est envoyé sur votre téléphone, monsieur.");
    assert_eq!(t.tg.sent().last().unwrap(), "acheter du pain");
    t.tg.offline(true);
    assert!(t.reply("text me buy milk").contains("couldn't reach your phone"));
}

#[test]
fn find_my_phone() {
    let t = setup();
    t.pair();
    assert!(t.reply("call my phone").starts_with("I can't place phone calls, sir, but I've sent three alerts"));
    assert!(t.tg.sent()[0].contains('🔔'));
    assert!(t.reply("où est mon téléphone ?").starts_with("J'ai envoyé trois alertes"));
}

#[test]
fn messages_from_the_phone() {
    let t = setup();
    t.pair();
    t.from_phone("set a timer for 1 second");
    assert_eq!(t.tg.sent().last().unwrap(), "Done, sir. Timer set for 1 second.");
    let msgs = t.u.store().messages_after(0, 60);
    let n = msgs.len();
    assert!(msgs[n - 2]["source"] == "phone" && msgs[n - 2]["text"] == "set a timer for 1 second");
    std::thread::sleep(Duration::from_millis(1100));
    t.u.check_due(); // a timer set from the phone rings on the phone too
    assert!(t.tg.sent().last().unwrap().starts_with("⏱ Sir, your "), "{:?}", t.tg.sent());
    assert!(t.u.store().recent_activity(&["phone"], 5).iter().any(|a| a["text"].as_str().unwrap_or("").starts_with("From your phone: set a timer")));

    t.call("set_pin", json!(["2468"]));
    t.call("lock", json!([]));
    t.from_phone("what's on my calendar?");
    assert!(t.tg.sent().last().unwrap().contains("locked"));
}

#[test]
fn typed_timers_stay_on_the_laptop_but_reminders_reach_the_phone() {
    let t = setup();
    t.pair();
    t.say("set a timer for 1 second");
    t.u.store().add_reminder("call mom", now() - 1.0, "en");
    std::thread::sleep(Duration::from_millis(1100));
    t.u.check_due();
    assert_eq!(t.tg.sent(), vec!["⏰ Reminder, sir: call mom."]);
}

struct FixedBrain;
impl Engine for FixedBrain {
    fn chat(&mut self, _: &[Msg], _: &Gen) -> anyhow::Result<String> {
        Ok("Pharmacie Agdal is open tonight, sir.".into())
    }
}

#[test]
fn search_from_the_phone_answers_on_the_phone() {
    let t = setup();
    t.pair();
    struct Garde;
    impl Searcher for Garde {
        fn search(&self, kind: &str, _: &str, _: &str, _: usize, _: Option<&str>, _: u64) -> Result<Vec<Value>, String> {
            Ok(if kind == "news" { vec![] } else {
                vec![json!({"title": "Pharmacies de garde", "href": "https://example.ma/garde", "body": "Pharmacie Agdal is open tonight."})]
            })
        }
    }
    t.u.set_searcher(Box::new(Garde));
    t.u.brain().load(Box::new(|_, _, _| Ok(Box::new(FixedBrain))));
    wait_until(|| t.u.brain().status() == "ready");
    t.tg.0.lock().unwrap().slow_ack = true; // the search is done before "one moment" is sent
    t.from_phone("cherche la pharmacie de garde à Rabat");
    wait_until(|| !t.tg.sent().is_empty());
    assert_eq!(t.tg.sent()[0], "Un instant, monsieur, je me renseigne.");
    wait_until(|| t.tg.sent().len() >= 2);
    assert!(t.tg.sent()[1].contains("Pharmacie Agdal is open tonight"), "{:?}", t.tg.sent());
    let st = t.call("get_state", json!([0]));
    assert!(!st["events"].as_array().unwrap().iter().any(|e| e["type"] == "search_done")); // the laptop stays quiet
}

#[test]
fn calendar_without_google_uses_reminders() {
    let t = setup();
    let r = t.reply("add dentist tomorrow at 15:00 to my calendar");
    assert!(r.starts_with("Google Calendar isn't connected yet, sir, so I've kept it as a reminder: Dentist, tomorrow at 15:00."), "{r}");
    let rem = t.u.store().upcoming_reminders(8)[0].clone();
    assert_eq!(rem["text"], "Dentist");
    assert_eq!(Local.timestamp_opt(rem["due"].as_f64().unwrap() as i64, 0).unwrap().format("%H:%M").to_string(), "15:00");
    let r = t.reply("what do I have tomorrow?");
    assert!(r.starts_with("You have 1 reminder tomorrow, sir: Dentist at 15:00.") && r.contains("isn't connected"), "{r}");
}

#[test]
fn calendar_with_google() {
    let t = setup_with(true);
    let r = t.reply("ajoute rendez-vous dentiste demain à 15h à mon agenda");
    assert_eq!(r, "C'est fait, monsieur. « Rendez-vous dentiste » est dans votre agenda demain à 15:00.");
    assert_eq!(t.google.last_body()["summary"], "Rendez-vous dentiste");
    let tomorrow = Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap() + Days::new(1);
    let iso = |h: u32| Local.from_local_datetime(&(tomorrow + chrono::Duration::hours(h as i64))).earliest().unwrap().to_rfc3339();
    t.google.g().items = vec![
        json!({"id": "x", "summary": "Gym", "start": {"dateTime": iso(18)}, "end": {"dateTime": iso(19)}}),
        json!({"id": "y", "summary": "Dentist", "start": {"dateTime": iso(15)}, "end": {"dateTime": iso(16)}}),
    ];
    assert_eq!(t.reply("what's on my calendar tomorrow?"), "You have 2 events tomorrow, sir: Gym at 18:00 and Dentist at 15:00.");
    t.google.g().items.clear();
    assert_eq!(t.reply("qu'est-ce que j'ai demain ?"), "Rien dans votre agenda demain, monsieur. Vous êtes libre.");
    {
        let mut g = t.google.g();
        g.refresh_ok = false;
        g.access = "expired".into();
    }
    assert!(t.reply("what's on my calendar today?").contains("sign in again"));
}

#[test]
fn calendar_alert_before_an_event() {
    let t = setup_with(true);
    t.pair();
    let soon = now() + 5.0 * 60.0;
    t.u.calendar().set_cached(vec![json!({"id": "e1", "title": "Dentist", "start": soon, "end": soon + 3600.0, "all_day": false, "where": ""})]);
    t.u.check_due();
    t.u.check_due(); // only once
    let st = t.call("get_state", json!([0]));
    let ev: Vec<&Value> = st["events"].as_array().unwrap().iter().filter(|e| e["type"] == "calendar").collect();
    assert_eq!(ev.len(), 1);
    let text = ev[0]["text"].as_str().unwrap();
    assert!(text.starts_with("Sir, Dentist starts in 5 minutes, at "), "{text}");
    assert_eq!(t.tg.sent(), vec![format!("📅 {text}")]);
}

#[test]
fn phone_briefing_once_a_day() {
    let t = setup();
    // a phone is needed first
    assert_eq!(t.call("settings_set", json!(["phone_briefing", true]))["error"], "no_phone");
    t.pair();
    assert_eq!(t.call("settings_set", json!(["phone_briefing", true]))["ok"], true);
    assert_eq!(t.call("settings_get", json!([]))["phone"], true);
    let n = Local::now();
    let today = n.format("%Y-%m-%d").to_string();
    // set up after today's 07:30: starts tomorrow rather than right now
    if n.format("%H:%M").to_string().as_str() >= "07:30" {
        assert_eq!(t.u.prefs().get_str("last_phone_brief").as_deref(), Some(today.as_str()));
    }
    // brief_time a few minutes from now: nothing yet
    let soon = n + chrono::Duration::minutes(3);
    let earlier = n - chrono::Duration::minutes(1);
    if soon.date_naive() != n.date_naive() || earlier.date_naive() != n.date_naive() {
        return; // too close to midnight to test today
    }
    t.u.prefs().mark("last_phone_brief", json!(null));
    t.u.prefs().set("brief_time", json!(soon.format("%H:%M").to_string()));
    t.u.check_due();
    assert!(t.tg.sent().is_empty());
    // its time has come: sent once, not twice
    t.u.prefs().set("brief_time", json!(earlier.format("%H:%M").to_string()));
    t.u.check_due();
    t.u.check_due();
    let sent = t.tg.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("☀️ "));
    assert_eq!(t.u.prefs().get_str("last_phone_brief").as_deref(), Some(today.as_str()));
}

#[test]
fn state_and_dashboard_endpoints() {
    let t = setup();
    let st = t.call("get_state", json!([0]));
    assert_eq!(st["phone"], json!({"connected": false, "problem": null}));
    assert_eq!(st["calendar"], json!({"connected": false, "problem": null, "events": []}));
    assert_eq!(t.call("phone_connect", json!(["bad"])), json!({"ok": false, "error": "bad_token"}));
    assert_eq!(t.call("calendar_connect", json!([])), json!({"ok": false, "error": "no_client"}));

    // pairing through the dashboard, then the link to the bot and a test message
    let res = t.call("phone_connect", json!([TOKEN]));
    assert_eq!(res["ok"], true);
    t.from_phone(&format!("/start {}", res["code"].as_str().unwrap()));
    assert_eq!(t.call("phone_pair_status", json!([]))["stage"], "done");
    t.call("phone_pair_status", json!([]));
    let logged = t.u.store().recent_activity(&["phone"], 5);
    assert_eq!(logged.iter().filter(|a| a["text"] == "Phone connected (Telegram)").count(), 1);
    assert_eq!(t.call("phone_test", json!([]))["ok"], true);
    assert!(t.tg.sent().last().unwrap().contains("This is a test"));
    assert_eq!(t.call("get_state", json!([0]))["phone"]["connected"], true);
    t.call("phone_disconnect", json!([]));
    assert!(!t.u.phone().connected() && !t.dir.path().join("secrets/telegram.json").exists());

    t.call("set_pin", json!(["2468"]));
    t.call("lock", json!([]));
    assert_eq!(t.call("phone_connect", json!([TOKEN])), json!({"ok": false, "error": "locked"}));
}

#[test]
fn questions_that_are_not_calendar_or_phone() {
    let t = setup();
    assert_ne!(t.say("what's the weather tomorrow?")["action"], "calendar read");
    assert!(!t.say("send a message to mom")["action"].as_str().unwrap_or("").contains("phone"));
    assert_eq!(t.say("add objective read 30 pages")["action"], "objective added");
    assert_eq!(t.say("remind me at 18:30 on my phone to call mom")["action"], "reminder 18:30");
}

#[test]
fn pressing_start_without_the_code_asks_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    let tg = telegram(dir.path(), &fake);
    let code = tg.begin_pair(TOKEN)["code"].as_str().unwrap().to_string();
    // the bot found by search in Telegram: Start sends a bare /start
    fake.push("/start");
    tg.poll_once(0).unwrap();
    assert!(!tg.connected());
    assert!(fake.sent().last().unwrap().starts_with("To connect, send me the 6-digit code"));
    // typed with a space, as it reads on the screen
    fake.push(&format!("{} {}", &code[..3], &code[3..]));
    tg.poll_once(0).unwrap();
    assert!(tg.connected() && tg.chat_id() == Some(OWNER));
    assert!(fake.sent().last().unwrap().contains("connected to your phone"));
}

#[test]
fn guessing_the_code_stops_after_five_tries() {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeTelegram::default();
    let tg = telegram(dir.path(), &fake);
    let code = tg.begin_pair(TOKEN)["code"].as_str().unwrap().to_string();
    let wrong = if code == "123456" { "654321" } else { "123456" };
    for _ in 0..5 {
        fake.push_full(wrong, 66, "Guess", "private", 0.0);
    }
    tg.poll_once(0).unwrap();
    assert!(fake.sent().last().unwrap().starts_with("Too many wrong codes"));
    fake.push_full(&code, 66, "Guess", "private", 0.0); // even the right code: too late for that chat
    tg.poll_once(0).unwrap();
    assert!(!tg.connected());
    fake.push(&code); // the owner's own chat still can
    tg.poll_once(0).unwrap();
    assert!(tg.connected() && tg.chat_id() == Some(OWNER));
}

#[test]
fn a_webhook_on_the_bot_is_removed() {
    struct Hooked(FakeTelegram, Mutex<bool>);
    impl Http for Hooked {
        fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
            if req.url.ends_with("/deleteWebhook") {
                *self.1.lock().unwrap() = false;
            } else if req.url.ends_with("/getUpdates") && *self.1.lock().unwrap() {
                return Ok((409, json!({"ok": false, "description": "Conflict: can't use getUpdates method while webhook is active"})));
            }
            self.0.answer(req)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("telegram.json"), json!({"token": TOKEN, "bot": "b", "chat_id": OWNER}).to_string()).unwrap();
    let fake = FakeTelegram::default();
    let http = Arc::new(Hooked(fake.clone(), Mutex::new(true)));
    let tg = Telegram::new(dir.path(), &json!({}), http.clone());
    tg.start();
    fake.push("/start");
    wait_until(|| fake.sent().iter().any(|t| t.starts_with("At your service")));
    tg.stop();
    assert!(!*http.1.lock().unwrap());
}
