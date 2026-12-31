//! The AIs on the internet: ChatGPT first, then Claude when ChatGPT's credit runs out, then the brain on this PC.
//!
//! `Clouds::ask` tries each AI in `ai.order` (settings.yaml). An AI is skipped, for a while, when:
//! - its credit is used up (OpenAI's `insufficient_quota`, Anthropic's billing errors), or the monthly token limit
//!   set in settings.yaml is reached: it is tried again once an hour (credit can be added any time), and the
//!   monthly limit at the start of the next month;
//! - its key is refused: until a new key is saved;
//! - it's busy (rate limit, overloaded): for as long as it asks, a minute if it doesn't say;
//! - the internet is down: 30 seconds, so a question isn't held up by every AI timing out in turn.
//!
//! The keys stay in secrets\ai.json on this PC. Token counts and "out of credit" survive a restart
//! (data\ai-usage.json), so a restart doesn't spend a request finding out again.
use crate::brain::Msg;
use crate::net::{Http, Req};
use chrono::{Datelike, Local};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Why an AI didn't answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// The account has no credit left (or its spend limit is reached).
    NoCredit(String),
    /// The key is wrong, revoked or not allowed to use the model.
    BadKey(String),
    /// Too many requests, or the service is overloaded: try again after this long.
    Busy(Option<Duration>, String),
    /// No answer from the server (no internet, DNS, timeout).
    Offline(String),
    /// It declined to answer this one (safety refusal), or the answer was empty.
    Declined(String),
    /// Anything else (a 5xx, an unexpected reply).
    Other(String),
}

impl Fail {
    pub fn reason(&self) -> &'static str {
        match self {
            Fail::NoCredit(_) => "no_credit",
            Fail::BadKey(_) => "bad_key",
            Fail::Busy(..) => "busy",
            Fail::Offline(_) => "offline",
            Fail::Declined(_) => "declined",
            Fail::Other(_) => "error",
        }
    }
    pub fn detail(&self) -> &str {
        match self {
            Fail::NoCredit(s) | Fail::BadKey(s) | Fail::Busy(_, s) | Fail::Offline(s) | Fail::Declined(s) | Fail::Other(s) => s,
        }
    }
}

/// An answer and what it cost.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub text: String,
    pub tokens: u64,
}

/// One AI on the internet.
pub trait Cloud: Send + Sync {
    /// "chatgpt", "claude" or "grok": the name in settings.yaml and secrets\ai.json.
    fn id(&self) -> &'static str;
    /// The name said to the owner.
    fn label(&self) -> &'static str;
    fn model(&self) -> String;
    /// `max_tokens`: the most it may write (its thinking included, for models that think).
    fn chat(&self, key: &str, messages: &[Msg], max_tokens: u32) -> Result<Answer, Fail>;
    /// The same with the effort chosen in the chat bar (`brain::EFFORTS`), for an AI that has such a setting of its own.
    fn chat_with(&self, key: &str, messages: &[Msg], max_tokens: u32, _effort: usize) -> Result<Answer, Fail> {
        self.chat(key, messages, max_tokens)
    }
}

// ------------------------------------------------------------------ ChatGPT (OpenAI Chat Completions)

pub struct ChatGpt {
    http: Arc<dyn Http>,
    model: String,
    base: String,
}

impl ChatGpt {
    pub fn new(http: Arc<dyn Http>, model: &str, base: &str) -> Self {
        Self { http, model: model.into(), base: base.trim_end_matches('/').into() }
    }
}

/// What an OpenAI error means for Ultron. `body` is the JSON error reply.
pub fn openai_fail(status: u16, body: &Value) -> Fail {
    let e = &body["error"];
    let code = e["code"].as_str().or(e["type"].as_str()).unwrap_or("");
    let msg = e["message"].as_str().unwrap_or("").chars().take(200).collect::<String>();
    let msg = if msg.is_empty() { format!("HTTP {status}") } else { msg };
    match (status, code) {
        (_, "insufficient_quota" | "billing_hard_limit_reached" | "billing_not_active") => Fail::NoCredit(msg),
        (402, _) => Fail::NoCredit(msg),
        (401 | 403, _) | (_, "invalid_api_key" | "model_not_found") | (404, _) => Fail::BadKey(msg),
        (429, _) => Fail::Busy(None, msg),
        (500..=599, _) => Fail::Busy(Some(Duration::from_secs(20)), msg),
        _ => Fail::Other(msg),
    }
}

impl Cloud for ChatGpt {
    fn id(&self) -> &'static str {
        "chatgpt"
    }
    fn label(&self) -> &'static str {
        "ChatGPT"
    }
    fn model(&self) -> String {
        self.model.clone()
    }
    fn chat(&self, key: &str, messages: &[Msg], max_tokens: u32) -> Result<Answer, Fail> {
        // `store: false`: OpenAI doesn't keep the conversation for its dashboard
        let extra = json!({"max_completion_tokens": max_tokens, "store": false});
        chat_completions(&*self.http, &self.base, &self.model, key, messages, extra, openai_fail)
    }
}

/// How long to wait for an answer: a chat answer is short, a dashboard design takes a minute or two to write.
fn patience(max_tokens: u32) -> Duration {
    Duration::from_secs(if max_tokens > 4000 { 240 } else { 30 })
}

/// One answer from an OpenAI-style `chat/completions` endpoint (OpenAI and xAI both speak it).
fn chat_completions(http: &dyn Http, base: &str, model: &str, key: &str, messages: &[Msg], extra: Value,
                    fail: fn(u16, &Value) -> Fail) -> Result<Answer, Fail> {
    let msgs: Vec<Value> = messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect();
    let mut body = json!({"model": model, "messages": msgs});
    let wait = patience(extra["max_completion_tokens"].as_u64().or(extra["max_tokens"].as_u64()).unwrap_or(0) as u32);
    if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    let req = Req::new("POST", format!("{base}/chat/completions")).header("Authorization", format!("Bearer {key}")).json(body).timeout(wait.as_secs_f64());
    let (status, reply) = http.request(&req).map_err(|e| Fail::Offline(e.0))?;
    if status != 200 {
        return Err(fail(status, &reply));
    }
    let choice = &reply["choices"][0];
    let text = choice["message"]["content"].as_str().unwrap_or("").trim().to_string();
    let tokens = reply["usage"]["total_tokens"].as_u64().unwrap_or(0);
    if text.is_empty() {
        let why = choice["message"]["refusal"].as_str().or(choice["finish_reason"].as_str()).unwrap_or("empty answer");
        return Err(Fail::Declined(why.chars().take(200).collect()));
    }
    Ok(Answer { text, tokens })
}

// ------------------------------------------------------------------ Grok (xAI, the same chat/completions)

pub struct Grok {
    http: Arc<dyn Http>,
    model: String,
    base: String,
}

impl Grok {
    pub fn new(http: Arc<dyn Http>, model: &str, base: &str) -> Self {
        Self { http, model: model.into(), base: base.trim_end_matches('/').into() }
    }
}

/// What an xAI error means for Ultron. xAI's errors are mostly plain text in `error` (or `code` + `error`);
/// an account without credits, or past its spending limit, answers 403 or 429 with a message that says so.
pub fn grok_fail(status: u16, body: &Value) -> Fail {
    let text = body["error"]["message"].as_str().or(body["error"].as_str()).or(body["message"].as_str()).unwrap_or("");
    let msg: String = text.chars().take(200).collect();
    let msg = if msg.is_empty() { format!("HTTP {status}") } else { msg };
    let low = msg.to_lowercase();
    if status == 402 || ["credit", "spending limit", "exhausted", "billing", "balance"].iter().any(|w| low.contains(w)) {
        return Fail::NoCredit(msg);
    }
    match status {
        400 if low.contains("api key") || low.contains("incorrect") => Fail::BadKey(msg),
        401 | 403 | 404 => Fail::BadKey(msg),
        429 => Fail::Busy(None, msg),
        500..=599 => Fail::Busy(Some(Duration::from_secs(20)), msg),
        _ => Fail::Other(msg),
    }
}

impl Cloud for Grok {
    fn id(&self) -> &'static str {
        "grok"
    }
    fn label(&self) -> &'static str {
        "Grok"
    }
    fn model(&self) -> String {
        self.model.clone()
    }
    fn chat(&self, key: &str, messages: &[Msg], max_tokens: u32) -> Result<Answer, Fail> {
        chat_completions(&*self.http, &self.base, &self.model, key, messages, json!({"max_tokens": max_tokens}), grok_fail)
    }
}

// ------------------------------------------------------------------ Claude (Anthropic's Rust SDK)

pub struct Claude {
    model: String,
    base: Option<String>,
    /// Tests hand the SDK's mock transport here.
    #[allow(clippy::type_complexity)]
    build: Box<dyn Fn(&str, Duration) -> Result<anthropic::Client, String> + Send + Sync>,
}

impl Claude {
    pub fn new(model: &str, base: Option<&str>) -> Self {
        let base_url = base.map(str::to_string);
        Self {
            model: model.into(),
            base: base_url.clone(),
            build: Box::new(move |key, wait| {
                let mut b = anthropic::Client::builder().api_key(key).timeout(wait).max_retries(1);
                if let Some(u) = &base_url {
                    b = b.base_url(u.clone());
                }
                b.build().map_err(|e| e.to_string())
            }),
        }
    }

    /// For tests: requests go to the SDK's mock instead of the internet.
    pub fn with_client(model: &str, make: impl Fn(&str) -> Result<anthropic::Client, String> + Send + Sync + 'static) -> Self {
        Self { model: model.into(), base: None, build: Box::new(move |key, _| make(key)) }
    }

    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }
}

/// What an Anthropic error means for Ultron.
pub fn claude_fail(e: &anthropic::CallError) -> Fail {
    use anthropic::error::ErrorCode;
    use anthropic::{ApiErrorKind, CallError};
    let text = |s: String| s.chars().take(200).collect::<String>();
    match e {
        CallError::Api(api) => {
            let msg = text(api.message().unwrap_or("").to_string());
            let msg = if msg.is_empty() { format!("HTTP {}", api.status().as_u16()) } else { msg };
            let spend = matches!(api.error_code(), Some(ErrorCode::EnforcedSpendLimitReached | ErrorCode::ContractSpendLimitReached
                | ErrorCode::LinkedOrganizationSpendLimitReached | ErrorCode::LinkedOrganizationBillingUnavailable));
            // An empty prepaid balance comes back as a plain 400 with no error code of its own, so the
            // message is the only sign of it.
            let low_balance = api.kind() == ApiErrorKind::BadRequest && msg.to_lowercase().contains("credit balance");
            match api.kind() {
                _ if spend || low_balance => Fail::NoCredit(msg),
                ApiErrorKind::PaymentRequired => Fail::NoCredit(msg),
                ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied | ApiErrorKind::NotFound => Fail::BadKey(msg),
                ApiErrorKind::RateLimit | ApiErrorKind::Overloaded | ApiErrorKind::ServiceUnavailable
                | ApiErrorKind::InternalServerError | ApiErrorKind::GatewayTimeout => Fail::Busy(api.retry_after(), msg),
                _ => Fail::Other(msg),
            }
        }
        CallError::Timeout(_) | CallError::Connection(_) => Fail::Offline(text(e.to_string())),
        _ => Fail::Other(text(e.to_string())),
    }
}

impl Cloud for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn label(&self) -> &'static str {
        "Claude"
    }
    fn model(&self) -> String {
        self.model.clone()
    }
    fn chat(&self, key: &str, messages: &[Msg], max_tokens: u32) -> Result<Answer, Fail> {
        self.chat_with(key, messages, max_tokens, crate::brain::USUAL)
    }
    fn chat_with(&self, key: &str, messages: &[Msg], max_tokens: u32, effort: usize) -> Result<Answer, Fail> {
        use anthropic::types::beta::messages::{
            BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig, BetaStopReason, MessageCreateParams,
        };
        let client = (self.build)(key, patience(max_tokens)).map_err(Fail::BadKey)?;
        // Claude takes the instructions apart from the conversation: every system message (the instructions and
        // the time/language note) goes there, and the conversation starts with the owner speaking.
        let system = messages.iter().filter(|m| m.role == "system").map(|m| m.content.as_str()).collect::<Vec<_>>().join("\n\n");
        let mut turns: Vec<BetaMessageParam> = Vec::new();
        for m in messages.iter().filter(|m| m.role != "system") {
            if turns.is_empty() && m.role != "user" {
                continue;
            }
            turns.push(if m.role == "user" { BetaMessageParam::user(m.content.clone()) } else { BetaMessageParam::assistant(m.content.clone()) });
        }
        if turns.is_empty() {
            return Err(Fail::Other("nothing to ask".into()));
        }
        // a spoken assistant: little thinking, so it answers quickly, unless the owner asks for more. If this model declines a question for safety
        // reasons, Anthropic's server tries the fallback model it picks for that kind of question.
        let params = MessageCreateParams::new(self.model.as_str(), turns, i64::from(max_tokens))
            .system(system)
            .output_config(BetaOutputConfig::new().effort(match effort { 0 | 1 => BetaEffortLevel::Low, 2 => BetaEffortLevel::High, _ => BetaEffortLevel::Max }))
            .add_beta("server-side-fallback-2026-07-01")
            .fallbacks(BetaFallbacksParam::Default);
        // the SDK is async: run it on a thread of its own, outside any runtime the caller may be in
        let out = std::thread::scope(|s| {
            s.spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| Fail::Other(e.to_string()))?;
                rt.block_on(async { client.beta().messages().create(params).await }).map_err(|e| claude_fail(&e))
            }).join().unwrap_or_else(|_| Err(Fail::Other("the Claude request crashed".into())))
        })?;
        let tokens = out.usage.input_tokens + out.usage.output_tokens;
        if out.stop_reason == Some(BetaStopReason::Refusal) {
            return Err(Fail::Declined("refused".into()));
        }
        let text = out.text().trim().to_string();
        if text.is_empty() {
            return Err(Fail::Declined("empty answer".into()));
        }
        Ok(Answer { text, tokens: tokens as u64 })
    }
}

// ------------------------------------------------------------------ the chain

/// What Ultron knows about one AI between questions.
#[derive(Debug, Clone, Default)]
struct Health {
    /// skipped until this time (unix seconds), and why
    until: f64,
    why: Option<&'static str>,
    detail: String,
    /// this month ("2026-12") and the tokens used in it
    month: String,
    tokens: u64,
    /// the owner was told it dropped out (no credit, key refused, monthly limit): not again until it answers
    told: bool,
}

pub struct Clouds {
    /// this PC has no network at all: nobody there is asked, so nobody waits (around.rs)
    away: std::sync::atomic::AtomicBool,
    order: Vec<String>,
    clouds: Vec<Arc<dyn Cloud>>,
    limits: HashMap<String, u64>,
    keys_file: PathBuf,
    usage_file: PathBuf,
    keys: Mutex<HashMap<String, String>>,
    health: Mutex<HashMap<String, Health>>,
    /// told once when an AI drops out ("ChatGPT is out of credit, sir: Claude answers now")
    notice: Mutex<Option<Arc<dyn Fn(&str, &str) + Send + Sync>>>,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
fn this_month() -> String {
    let d = Local::now();
    format!("{}-{:02}", d.year(), d.month())
}
/// The first second of next month, local time.
fn next_month() -> f64 {
    use chrono::TimeZone;
    let d = Local::now();
    let (y, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    Local.with_ymd_and_hms(y, m, 1, 0, 0, 0).earliest().map(|t| t.timestamp() as f64).unwrap_or(now() + 86400.0 * 30.0)
}

pub const LOCAL: &str = "local";
const CREDIT_RETRY: f64 = 3600.0;
const BUSY_WAIT: f64 = 60.0;
const OFFLINE_WAIT: f64 = 30.0;

impl Clouds {
    /// `cfg` is the `ai:` section of settings.yaml.
    pub fn new(root: &Path, cfg: &Value, http: Arc<dyn Http>) -> Arc<Self> {
        let s = |path: &str, default: &str| -> String {
            let mut v = cfg;
            for k in path.split('.') {
                v = &v[k];
            }
            v.as_str().map(str::to_string).unwrap_or_else(|| default.to_string())
        };
        let chatgpt = ChatGpt::new(http.clone(), &s("chatgpt.model", "chat-latest"), &s("chatgpt.base_url", "https://api.openai.com/v1"));
        let base = s("claude.base_url", "");
        let claude = Claude::new(&s("claude.model", "claude-opus-5-5"), (!base.is_empty()).then_some(base.as_str()));
        let grok = Grok::new(http, &s("grok.model", "grok-4.7"), &s("grok.base_url", "https://api.x.ai/v1"));
        Self::with(root, cfg, vec![Arc::new(chatgpt), Arc::new(claude), Arc::new(grok)])
    }

    /// The same, with the AIs given (tests give fakes).
    pub fn with(root: &Path, cfg: &Value, clouds: Vec<Arc<dyn Cloud>>) -> Arc<Self> {
        let known: Vec<&str> = clouds.iter().map(|c| c.id()).collect();
        let mut order: Vec<String> = cfg["order"].as_array().map(|a| a.iter().filter_map(|v| v.as_str())
            .map(|s| s.trim().to_lowercase()).filter(|s| s == LOCAL || known.contains(&s.as_str())).collect())
            .unwrap_or_else(|| known.iter().map(|k| k.to_string()).chain([LOCAL.to_string()]).collect());
        let mut seen = std::collections::HashSet::new();
        order.retain(|o| seen.insert(o.clone()));
        // An AI the list doesn't name (Grok, for a settings.yaml written before it) comes after the ones it names,
        // still before this PC when this PC is last. Without a key it is skipped anyway.
        for k in &known {
            if !order.iter().any(|o| o == k) {
                let at = if order.last().map(String::as_str) == Some(LOCAL) { order.len() - 1 } else { order.len() };
                order.insert(at, k.to_string());
            }
        }
        if !order.iter().any(|o| o == LOCAL) {
            order.push(LOCAL.into()); // the brain on this PC is always the last resort
        }
        let limits = clouds.iter().map(|c| (c.id().to_string(), cfg[c.id()]["monthly_tokens"].as_u64().unwrap_or(0))).collect();
        let keys_file = root.join("secrets").join("ai.json");
        let usage_file = root.join("data").join("ai-usage.json");
        let keys: HashMap<String, String> = std::fs::read_to_string(&keys_file).ok()
            .and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok()).unwrap_or_default();
        let mut health: HashMap<String, Health> = HashMap::new();
        if let Some(saved) = std::fs::read_to_string(&usage_file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            for c in &clouds {
                let v = &saved[c.id()];
                let mut h = Health { month: v["month"].as_str().unwrap_or("").into(), tokens: v["tokens"].as_u64().unwrap_or(0), ..Default::default() };
                if v["why"] == "no_credit" && v["until"].as_f64().unwrap_or(0.0) > now() {
                    h.why = Some("no_credit");
                    h.until = v["until"].as_f64().unwrap_or(0.0);
                    h.detail = v["detail"].as_str().unwrap_or("").into();
                    h.told = v["told"].as_bool().unwrap_or(true);
                }
                health.insert(c.id().into(), h);
            }
        }
        Arc::new(Self { away: Default::default(), order, clouds, limits, keys_file, usage_file, keys: Mutex::new(keys), health: Mutex::new(health),
                        notice: Mutex::new(None) })
    }

    /// Called with (cloud id, sentence) when an AI stops being used, so the owner hears why.
    pub fn on_notice(&self, f: Box<dyn Fn(&str, &str) + Send + Sync>) {
        *self.notice.lock() = Some(Arc::from(f));
    }

    pub fn order(&self) -> &[String] {
        &self.order
    }
    fn cloud(&self, id: &str) -> Option<&Arc<dyn Cloud>> {
        self.clouds.iter().find(|c| c.id() == id)
    }
    pub fn label(&self, id: &str) -> String {
        if id == LOCAL { "the brain on this PC".into() } else { self.cloud(id).map(|c| c.label().to_string()).unwrap_or_else(|| id.into()) }
    }
    fn key(&self, id: &str) -> Option<String> {
        let env = match id { "chatgpt" => "OPENAI_API_KEY", "claude" => "ANTHROPIC_API_KEY", "grok" => "XAI_API_KEY", _ => "" };
        self.keys.lock().get(id).cloned().filter(|k| !k.is_empty())
            .or_else(|| std::env::var(env).ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty()))
    }
    pub fn has_key(&self, id: &str) -> bool {
        self.key(id).is_some()
    }

    /// Saves (or with "" removes) a key. A new key gets a fresh start.
    pub fn set_key(&self, id: &str, key: &str) -> Result<(), String> {
        if self.cloud(id).is_none() {
            return Err("unknown".into());
        }
        let key = key.trim();
        if !key.is_empty() && (key.len() < 20 || key.len() > 300 || key.chars().any(|c| c.is_whitespace() || c.is_control())) {
            return Err("bad_key".into());
        }
        {
            let mut keys = self.keys.lock();
            if key.is_empty() { keys.remove(id); } else { keys.insert(id.into(), key.into()); }
            if let Some(dir) = self.keys_file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&self.keys_file, serde_json::to_string_pretty(&*keys).unwrap_or_default()).map_err(|e| e.to_string())?;
        }
        let mut h = self.health.lock();
        let e = h.entry(id.into()).or_default();
        e.until = 0.0;
        e.why = None;
        e.told = false;
        e.detail.clear();
        drop(h);
        self.save();
        Ok(())
    }

    fn save(&self) {
        let h = self.health.lock();
        let out: serde_json::Map<String, Value> = h.iter().map(|(id, s)| (id.clone(), json!({
            "month": s.month, "tokens": s.tokens,
            "why": if s.why == Some("no_credit") { json!("no_credit") } else { Value::Null },
            "until": s.until, "detail": s.detail, "told": s.told,
        }))).collect();
        drop(h);
        if let Some(dir) = self.usage_file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.usage_file, serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default());
    }

    /// Is there a network? When it is back, those that couldn't be reached are asked again at once.
    pub fn set_network(&self, yes: bool) {
        if self.away.swap(!yes, std::sync::atomic::Ordering::Relaxed) && yes {
            for s in self.health.lock().values_mut().filter(|s| s.why == Some("offline")) { (s.why, s.until) = (None, 0.0) }
        }
    }

    /// Can this AI be asked right now? Err = why not.
    fn usable(&self, id: &str) -> Result<String, &'static str> {
        let key = self.key(id).ok_or("no_key")?;
        if self.away.load(std::sync::atomic::Ordering::Relaxed) { return Err("offline") }
        let mut h = self.health.lock();
        let s = h.entry(id.into()).or_default();
        if s.month != this_month() {
            s.month = this_month();
            s.tokens = 0;
            if s.why == Some("limit") {
                s.why = None;
                s.until = 0.0;
            }
        }
        let limit = self.limits.get(id).copied().unwrap_or(0);
        if limit > 0 && s.tokens >= limit {
            s.why = Some("limit");
            s.until = next_month();
            let tell = !s.told;
            s.told = true;
            drop(h);
            if tell {
                self.tell(id, &format!("{} reached the monthly limit set in my settings, sir.", self.label(id)));
            }
            return Err("limit");
        }
        if let Some(why) = s.why {
            if why == "bad_key" || now() < s.until {
                return Err(why);
            }
            s.why = None;
        }
        Ok(key)
    }

    fn failed(&self, id: &str, f: &Fail) {
        let (wait, why): (f64, &'static str) = match f {
            Fail::NoCredit(_) => (CREDIT_RETRY, "no_credit"),
            Fail::BadKey(_) => (f64::INFINITY, "bad_key"),
            Fail::Busy(d, _) => (d.map(|d| d.as_secs_f64()).unwrap_or(BUSY_WAIT).clamp(5.0, 600.0), "busy"),
            Fail::Offline(_) => (OFFLINE_WAIT, "offline"),
            Fail::Declined(_) | Fail::Other(_) => (0.0, "error"), // only this question goes elsewhere
        };
        let serious = matches!(f, Fail::NoCredit(_) | Fail::BadKey(_));
        let tell = {
            let mut h = self.health.lock();
            let s = h.entry(id.into()).or_default();
            if wait > 0.0 {
                s.until = now() + wait;
                s.why = Some(why);
            }
            s.detail = f.detail().to_string();
            let tell = serious && !s.told;
            s.told |= serious;
            tell
        };
        println!("[ai] {} didn't answer ({}): {}", self.label(id), f.reason(), f.detail());
        if matches!(f, Fail::NoCredit(_)) {
            self.save();
        }
        if tell {
            self.tell(id, &match f {
                Fail::NoCredit(_) => format!("{} has no credit left, sir.", self.label(id)),
                _ => format!("{} refused my key, sir. Check it in the AI settings.", self.label(id)),
            });
        }
    }

    fn tell(&self, id: &str, sentence: &str) {
        let n = self.notice.lock().clone(); // not held while it runs: it may ask who answers next
        if let Some(n) = n {
            n(id, sentence);
        }
    }

    fn succeeded(&self, id: &str, tokens: u64) {
        {
            let mut h = self.health.lock();
            let s = h.entry(id.into()).or_default();
            if s.month != this_month() {
                s.month = this_month();
                s.tokens = 0;
            }
            s.tokens += tokens;
            s.told = false;
            s.why = None;
            s.until = 0.0;
            s.detail.clear();
        }
        self.save();
    }

    /// Asks one AI by id. Err(reason) when it's skipped or fails.
    pub fn ask_one(&self, id: &str, messages: &[Msg], max_tokens: u32) -> Result<String, String> {
        self.ask_with(id, messages, max_tokens, crate::brain::USUAL)
    }
    /// The same with an effort. Err("stopped"): the owner didn't want to wait; the AI isn't at fault.
    pub fn ask_with(&self, id: &str, messages: &[Msg], max_tokens: u32, effort: usize) -> Result<String, String> {
        let cloud = self.cloud(id).ok_or("unknown")?.clone();
        let key = self.usable(id).map_err(str::to_string)?;
        let m = messages.to_vec();
        match crate::brain::unless_stopped(move || cloud.chat_with(&key, &m, max_tokens, effort)).ok_or("stopped")? {
            Ok(a) => {
                self.succeeded(id, a.tokens);
                Ok(a.text)
            }
            Err(f) => {
                self.failed(id, &f);
                Err(f.reason().to_string())
            }
        }
    }

    /// Asks now, even if this AI is being skipped for a while (the "Test" button). Err = (reason, details).
    pub fn test(&self, id: &str, messages: &[Msg]) -> Result<String, (String, String)> {
        let cloud = self.cloud(id).ok_or(("unknown".to_string(), String::new()))?.clone();
        let key = self.key(id).ok_or(("no_key".to_string(), String::new()))?;
        match cloud.chat(&key, messages, 400) {
            Ok(a) => {
                self.succeeded(id, a.tokens);
                Ok(a.text)
            }
            Err(f) => {
                self.failed(id, &f);
                Err((f.reason().to_string(), f.detail().to_string()))
            }
        }
    }

    /// For the dashboard: each AI in order, with its state.
    pub fn status(&self) -> Value {
        let list: Vec<Value> = self.order.iter().map(|id| {
            if id == LOCAL {
                return json!({"id": LOCAL, "label": "This PC"});
            }
            let state = match self.usable(id) { Ok(_) => "ready", Err(why) => why };
            let h = self.health.lock().get(id).cloned().unwrap_or_default();
            let c = self.cloud(id).expect("in order");
            json!({
                "id": id, "label": c.label(), "model": c.model(), "has_key": self.has_key(id), "state": state,
                "detail": h.detail, "retry_in": (h.until - now()).max(0.0).min(1e9).round(),
                "tokens_month": h.tokens, "monthly_limit": self.limits.get(id).copied().unwrap_or(0),
            })
        }).collect();
        json!(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_errors_mean_the_right_thing() {
        let e = |code: &str| json!({"error": {"code": code, "message": "m"}});
        assert_eq!(openai_fail(429, &e("insufficient_quota")).reason(), "no_credit");
        assert_eq!(openai_fail(429, &e("rate_limit_exceeded")).reason(), "busy");
        assert_eq!(openai_fail(401, &e("invalid_api_key")).reason(), "bad_key");
        assert_eq!(openai_fail(404, &e("model_not_found")).reason(), "bad_key");
        assert_eq!(openai_fail(503, &json!({})).reason(), "busy");
        assert_eq!(openai_fail(400, &e("bad")).reason(), "error");
        assert_eq!(openai_fail(400, &json!({})).detail(), "HTTP 400");
    }

    #[test]
    fn grok_errors_mean_the_right_thing() {
        let no_credit = json!({"code": "The caller does not have permission", "error": "Your newly created team doesn't have any credits yet."});
        assert_eq!(grok_fail(403, &no_credit).reason(), "no_credit");
        assert_eq!(grok_fail(429, &json!({"error": "Your team has reached its monthly spending limit"})).reason(), "no_credit");
        assert_eq!(grok_fail(400, &json!({"error": "Incorrect API key provided: xai-***"})).reason(), "bad_key");
        assert_eq!(grok_fail(401, &json!({})).reason(), "bad_key");
        assert_eq!(grok_fail(429, &json!({"error": "Too many requests"})).reason(), "busy");
        assert_eq!(grok_fail(503, &json!({})).reason(), "busy");
        assert_eq!(grok_fail(400, &json!({"error": {"message": "bad request"}})).detail(), "bad request");
    }

    #[test]
    fn next_month_is_ahead() {
        assert!(next_month() > now());
        assert!(next_month() - now() <= 32.0 * 86400.0);
    }
}
