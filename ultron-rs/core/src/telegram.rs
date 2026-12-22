//! Your phone, through your own Telegram bot (step 8). Port of app/telegram.py.
//!
//! One-time set-up: create a bot with @BotFather in Telegram (it gives a token), paste the token in
//! the dashboard, then press Start in the bot (or send it the 6-digit code Ultron shows). From then
//! on the bot belongs to you: Ultron only ever talks to that one chat and ignores everyone else.
//!
//! - Ultron sends you reminders, calendar alerts and anything you ask ("send that to my phone").
//! - You can write to the bot from anywhere: Ultron handles the message like a typed command and
//!   answers in the chat (the laptop must be on).
//!
//! The token stays in secrets\telegram.json (the same file as the Python version).
use crate::net::{Http, Req};
use crate::storage::now;
use parking_lot::{Condvar, Mutex, RwLock};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const API: &str = "https://api.telegram.org/bot";
/// the pairing code works this long
const PAIR_MINUTES: f64 = 15.0;
/// ignore phone messages older than this (sent while the laptop was off)
const MAX_AGE: f64 = 600.0;
/// long polling: Telegram holds the request until a message arrives
const POLL_SECONDS: u64 = 25;
/// Telegram's limit is 4096 characters
const MAX_TEXT: usize = 4000;

static TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{5,12}:[A-Za-z0-9_-]{30,50}$").unwrap());

/// code: bad_token | offline | refused | not_connected | conflict
#[derive(Debug, Clone, PartialEq)]
pub struct TelegramError {
    pub code: String,
    pub detail: String,
}

fn terr(code: &str, detail: impl Into<String>) -> TelegramError {
    TelegramError { code: code.into(), detail: detail.into() }
}

#[derive(Default)]
struct State {
    token: String,
    bot: String,
    chat_id: Option<i64>,
    owner: String,
    offset: i64,
    /// last polling problem: offline | bad_token | conflict
    problem: Option<String>,
    /// idle | waiting | done | error (+ code, bot, link, owner, error)
    pair: Value,
    pair_expires: f64,
    strangers: HashSet<i64>,
    /// wrong pairing codes per chat (after MAX_TRIES that chat can't pair until the next Connect)
    tries: std::collections::HashMap<i64, u32>,
}

/// wrong codes a chat may send while pairing
const MAX_TRIES: u32 = 5;

/// "/start 123456", "123 456", "123-456" -> "123456"
fn code_in(text: &str) -> String {
    let t = text.strip_prefix("/start").unwrap_or(text);
    t.chars().filter(|c| !c.is_whitespace() && *c != '-').collect()
}

type OnMessage = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
type OnStranger = Box<dyn Fn(&str) + Send + Sync>;

pub struct Telegram {
    file: PathBuf,
    enabled: bool,
    http: Arc<dyn Http>,
    st: Mutex<State>,
    stop: Arc<AtomicBool>,
    running: AtomicBool,
    /// what you wrote -> Ultron's answer (set by Ultron)
    on_message: RwLock<OnMessage>,
    /// someone else wrote to your bot (set by Ultron)
    on_stranger: RwLock<OnStranger>,
    /// false in tests: pairing doesn't start the background polling
    pub autostart: AtomicBool,
    /// true in tests: notify() sends right away instead of in the background
    pub sync_notify: AtomicBool,
    /// how many messages have been handled, their reply sent
    turns: Mutex<u64>,
    turn_done: Condvar,
}

impl Telegram {
    pub fn new(secrets_dir: &Path, cfg: &Value, http: Arc<dyn Http>) -> Arc<Self> {
        let file = secrets_dir.join("telegram.json");
        let saved: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
        let s = |k: &str| saved[k].as_str().unwrap_or("").to_string();
        let st = State { token: s("token"), bot: s("bot"), chat_id: saved["chat_id"].as_i64(), owner: s("owner"),
                         pair: json!({"stage": "idle"}), ..Default::default() };
        Arc::new(Self {
            file, enabled: cfg["enabled"].as_bool().unwrap_or(true), http, st: Mutex::new(st),
            stop: Arc::new(AtomicBool::new(false)), running: AtomicBool::new(false),
            on_message: RwLock::new(Box::new(|_| None)), on_stranger: RwLock::new(Box::new(|_| {})),
            autostart: AtomicBool::new(true), sync_notify: AtomicBool::new(false),
            turns: Mutex::new(0), turn_done: Condvar::new(),
        })
    }

    pub fn set_handlers(&self, on_message: OnMessage, on_stranger: OnStranger) {
        *self.on_message.write() = on_message;
        *self.on_stranger.write() = on_stranger;
    }

    fn save(&self, st: &State) {
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&self.file, json!({"token": st.token, "bot": st.bot, "chat_id": st.chat_id, "owner": st.owner}).to_string());
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn connected(&self) -> bool {
        let st = self.st.lock();
        self.enabled && !st.token.is_empty() && st.chat_id.is_some()
    }

    pub fn bot(&self) -> String {
        self.st.lock().bot.clone()
    }

    pub fn chat_id(&self) -> Option<i64> {
        self.st.lock().chat_id
    }

    pub fn problem(&self) -> Option<String> {
        if self.connected() { self.st.lock().problem.clone() } else { None }
    }

    /// Tests: as if paired already.
    pub fn set_paired(&self, token: &str, chat_id: i64, bot: &str) {
        let mut st = self.st.lock();
        (st.token, st.chat_id, st.bot) = (token.into(), Some(chat_id), bot.into());
    }

    pub fn status(&self) -> Value {
        let connected = self.connected();
        let st = self.st.lock();
        json!({"enabled": self.enabled, "connected": connected, "bot": st.bot, "owner": st.owner,
               "problem": if connected { json!(st.problem) } else { Value::Null }, "pair": st.pair})
    }

    // ------------------------------------------------------------------ Bot API
    fn call(&self, method: &str, http_timeout: f64, payload: Value) -> Result<Value, TelegramError> {
        let token = self.st.lock().token.clone();
        self.call_with(&token, method, http_timeout, payload)
    }

    fn call_with(&self, token: &str, method: &str, http_timeout: f64, payload: Value) -> Result<Value, TelegramError> {
        if token.is_empty() {
            return Err(terr("not_connected", ""));
        }
        let req = Req::new("POST", format!("{API}{token}/{method}")).json(payload).timeout(http_timeout);
        let (status, body) = self.http.request(&req).map_err(|e| terr("offline", e.0))?;
        let desc = body["description"].as_str().unwrap_or("").to_string();
        match status {
            401 | 404 => return Err(terr("bad_token", desc)),
            409 => return Err(terr("conflict", desc)),
            _ => {}
        }
        if body["ok"] != json!(true) {
            return Err(terr("refused", if desc.is_empty() { format!("HTTP {status}") } else { desc }));
        }
        Ok(if body["result"].is_object() || body["result"].is_array() { body["result"].clone() } else { body })
    }

    // ------------------------------------------------------------------ pairing
    pub fn begin_pair(self: &Arc<Self>, token: &str) -> Value {
        let token = if token.trim().is_empty() { self.st.lock().token.clone() } else { token.trim().to_string() };
        if !TOKEN_RE.is_match(&token) {
            return json!({"ok": false, "error": "bad_token"});
        }
        let me = match self.call_with(&token, "getMe", 10.0, json!({})) {
            Ok(m) => m,
            Err(e) => return json!({"ok": false, "error": e.code}),
        };
        let mut b = [0u8; 8];
        let _ = getrandom::fill(&mut b);
        let code = format!("{:06}", u64::from_le_bytes(b) % 1_000_000);
        let pair = {
            let mut st = self.st.lock();
            let bot = me["username"].as_str().unwrap_or("").to_string();
            if token != st.token {
                (st.chat_id, st.owner, st.offset) = (None, String::new(), 0);
            }
            st.tries.clear();
            (st.token, st.bot) = (token, bot.clone());
            self.save(&st);
            st.pair = json!({"stage": "waiting", "code": code, "bot": bot, "link": format!("https://t.me/{bot}?start={code}")});
            st.pair_expires = now() + PAIR_MINUTES * 60.0;
            st.problem = None;
            st.pair.clone()
        };
        if self.autostart.load(Ordering::SeqCst) {
            self.start();
        }
        let mut out = json!({"ok": true});
        for (k, v) in pair.as_object().unwrap() {
            out[k] = v.clone();
        }
        out
    }

    pub fn pair_status(&self) -> Value {
        let connected = self.connected();
        let mut st = self.st.lock();
        if st.pair["stage"] == "waiting" && now() > st.pair_expires {
            st.pair = json!({"stage": "error", "error": "timeout"});
        }
        let mut out = st.pair.clone();
        out["connected"] = json!(connected);
        out
    }

    pub fn cancel_pair(&self) {
        let mut st = self.st.lock();
        if st.pair["stage"] == "waiting" {
            st.pair = json!({"stage": "idle"});
        }
    }

    pub fn disconnect(&self) {
        if self.connected() {
            self.send("Ultron is disconnected from this chat, sir. · Ultron est déconnecté de ce chat, monsieur.");
        }
        let mut st = self.st.lock();
        *st = State { pair: json!({"stage": "idle"}), ..Default::default() };
        let _ = std::fs::remove_file(&self.file);
    }

    // ------------------------------------------------------------------ sending
    /// Send a message to your phone now. False if not connected or offline.
    pub fn send(&self, text: &str) -> bool {
        if !self.connected() || text.is_empty() {
            return false;
        }
        let chat = self.chat_id();
        let chars: Vec<char> = text.chars().collect();
        for part in chars.chunks(MAX_TEXT).take(3) {
            let part: String = part.iter().collect();
            if let Err(e) = self.call("sendMessage", 10.0, json!({"chat_id": chat, "text": part})) {
                eprintln!("[telegram] send failed: {} {}", e.code, e.detail);
                return false;
            }
        }
        true
    }

    /// Send in the background (never blocks the dashboard).
    pub fn notify(self: &Arc<Self>, text: &str) {
        if !self.connected() || text.is_empty() {
            return;
        }
        if self.sync_notify.load(Ordering::SeqCst) {
            self.send(text);
            return;
        }
        let (me, text) = (self.clone(), text.to_string());
        let _ = std::thread::Builder::new().name("telegram-send".into()).spawn(move || { me.send(&text); });
    }

    /// A message to a chat that isn't paired yet (only while pairing).
    fn send_to(&self, chat: i64, text: &str) {
        if let Err(e) = self.call("sendMessage", 10.0, json!({"chat_id": chat, "text": text})) {
            eprintln!("[telegram] send failed: {} {}", e.code, e.detail);
        }
    }

    fn typing(&self) {
        let _ = self.call("sendChatAction", 10.0, json!({"chat_id": self.chat_id(), "action": "typing"}));
    }

    // ------------------------------------------------------------------ receiving
    pub fn start(self: &Arc<Self>) {
        if !self.enabled || self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop.store(false, Ordering::SeqCst);
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("telegram".into()).spawn(move || {
            me.run();
            me.running.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn sleep(&self, seconds: f64) {
        let end = now() + seconds;
        while now() < end && !self.stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn run(&self) {
        let mut wait = 5.0;
        while !self.stop.load(Ordering::SeqCst) {
            if self.st.lock().token.is_empty() {
                self.sleep(2.0);
                continue;
            }
            match self.poll_once(POLL_SECONDS) {
                Ok(_) => {
                    self.st.lock().problem = None;
                    wait = 5.0;
                }
                Err(e) => {
                    // a webhook set on the bot (by another tool) blocks getUpdates: remove it and go on
                    if e.code == "conflict" && e.detail.to_lowercase().contains("webhook")
                        && self.call("deleteWebhook", 10.0, json!({"drop_pending_updates": false})).is_ok() {
                        continue;
                    }
                    let bad = e.code == "bad_token";
                    self.st.lock().problem = Some(e.code);
                    self.sleep(if bad { 60.0 } else { wait });
                    wait = (wait * 2.0).min(60.0);
                }
            }
        }
    }

    /// Fetch new messages and handle them. Returns how many were handled.
    pub fn poll_once(&self, timeout: u64) -> Result<usize, TelegramError> {
        let offset = self.st.lock().offset;
        let updates = self.call("getUpdates", timeout as f64 + 10.0,
                                json!({"offset": offset, "timeout": timeout, "allowed_updates": ["message"]}))?;
        let mut n = 0;
        for u in updates.as_array().into_iter().flatten() {
            {
                let mut st = self.st.lock();
                st.offset = st.offset.max(u["update_id"].as_i64().unwrap_or(0) + 1);
            }
            if self.handle(&u["message"]) {
                n += 1;
            }
            *self.turns.lock() += 1;
            self.turn_done.notify_all();
        }
        Ok(n)
    }

    /// The message being handled now (asked while answering it).
    pub fn this_turn(&self) -> u64 {
        *self.turns.lock() + 1
    }

    /// Waits until that message got its reply, so a quick result never arrives before "One moment, sir".
    pub fn wait_for_reply(&self, turn: u64) {
        let mut turns = self.turns.lock();
        self.turn_done.wait_while_for(&mut turns, |done| *done < turn, Duration::from_secs(20));
    }

    fn handle(&self, msg: &Value) -> bool {
        let chat = &msg["chat"];
        let text = msg["text"].as_str().unwrap_or("").trim();
        if chat["type"] != "private" || text.is_empty() {
            return false;
        }
        let sender = msg["from"]["first_name"].as_str().or_else(|| chat["first_name"].as_str())
            .filter(|s| !s.is_empty()).unwrap_or("someone").to_string();
        let chat_id = chat["id"].as_i64();
        {
            let mut st = self.st.lock();
            if st.pair["stage"] == "waiting" && now() < st.pair_expires {
                let code = st.pair["code"].as_str().unwrap_or("").to_string();
                let tries = chat_id.map(|c| *st.tries.get(&c).unwrap_or(&0)).unwrap_or(MAX_TRIES);
                if tries < MAX_TRIES && code_in(text) == code {
                    (st.chat_id, st.owner) = (chat_id, sender.clone());
                    self.save(&st);
                    st.pair = json!({"stage": "done", "owner": sender});
                    drop(st);
                    self.send(&format!("Hello, {sender}. I'm connected to your phone, sir. Write to me here anytime.\n\
                        Bonjour. Je suis connecté à votre téléphone, monsieur. Écrivez-moi ici quand vous voulez."));
                    return true;
                }
                // pressing Start in the bot (found by search, not through the link) sends no code: ask for it
                if st.chat_id.is_none() && tries < MAX_TRIES {
                    let c = chat_id.unwrap_or(0);
                    let wrong = text != "/start";
                    if wrong {
                        *st.tries.entry(c).or_insert(0) += 1;
                    }
                    let left = MAX_TRIES - st.tries.get(&c).copied().unwrap_or(0);
                    let first = wrong && st.strangers.insert(c);
                    drop(st);
                    if first {
                        (self.on_stranger.read())(&sender); // a wrong code: in the activity log, once
                    }
                    let ask = if !wrong {
                        "To connect, send me the 6-digit code shown on Ultron's screen (Settings > Phone).\n\
                         Pour me connecter, envoyez-moi le code à 6 chiffres affiché sur l'écran d'Ultron.".to_string()
                    } else if left > 0 {
                        format!("That isn't the code on Ultron's screen ({left} tries left).\n\
                                 Ce n'est pas le code affiché sur l'écran d'Ultron ({left} essais restants).")
                    } else {
                        "Too many wrong codes. Click Connect again on the laptop.\n\
                         Trop de codes faux. Cliquez à nouveau sur Connecter sur l'ordinateur.".to_string()
                    };
                    self.send_to(c, &ask);
                    return false;
                }
            }
            if st.chat_id.is_none() || chat_id != st.chat_id {
                let first = st.strangers.insert(chat_id.unwrap_or(0));
                drop(st);
                if first {
                    (self.on_stranger.read())(&sender);
                }
                return false;
            }
        }
        if now() - msg["date"].as_f64().unwrap_or_else(now) > MAX_AGE {
            return false; // sent while the laptop was off: too old to act on
        }
        if text == "/start" {
            self.send("At your service, sir. Ask me anything, as you would on the laptop.\n\
                À votre service, monsieur. Demandez-moi ce que vous voulez, comme sur l'ordinateur.");
            return true;
        }
        self.typing();
        let reply = (self.on_message.read())(text);
        if let Some(r) = reply.filter(|r| !r.is_empty()) {
            self.send(&r);
        }
        true
    }
}
