//! ChatGPT first, Claude when ChatGPT can't answer, the brain on this PC last (no internet needed).
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use ultron_core::brain::{Brain, Msg};
use ultron_core::cloud::{openai_fail, Answer, ChatGpt, Claude, Cloud, Clouds, Fail, Grok, LOCAL};
use ultron_core::net::{Http, Offline, Req};

/// An AI that answers from a script, and remembers what it was asked.
struct Fake {
    id: &'static str,
    label: &'static str,
    script: Mutex<VecDeque<Result<Answer, Fail>>>,
    asked: Mutex<Vec<(String, Vec<Msg>)>>,
}

impl Fake {
    fn new(id: &'static str, label: &'static str) -> Arc<Self> {
        Arc::new(Self { id, label, script: Mutex::new(VecDeque::new()), asked: Mutex::new(vec![]) })
    }
    fn then(&self, r: Result<&str, Fail>) -> &Self {
        self.script.lock().push_back(r.map(|t| Answer { text: t.into(), tokens: 100 }));
        self
    }
    fn times(&self) -> usize {
        self.asked.lock().len()
    }
}

impl Cloud for Fake {
    fn id(&self) -> &'static str {
        self.id
    }
    fn label(&self) -> &'static str {
        self.label
    }
    fn model(&self) -> String {
        format!("{}-model", self.id)
    }
    fn chat(&self, key: &str, messages: &[Msg], _max: u32) -> Result<Answer, Fail> {
        self.asked.lock().push((key.into(), messages.to_vec()));
        self.script.lock().pop_front().unwrap_or_else(|| Ok(Answer { text: format!("{} answers", self.label), tokens: 100 }))
    }
}

struct Chain {
    _dir: tempfile::TempDir,
    gpt: Arc<Fake>,
    claude: Arc<Fake>,
    clouds: Arc<Clouds>,
    brain: Arc<Brain>,
    told: Arc<Mutex<Vec<String>>>,
}

fn chain_in(dir: tempfile::TempDir, cfg: Value, keys: &[(&str, &str)]) -> Chain {
    let (gpt, claude) = (Fake::new("chatgpt", "ChatGPT"), Fake::new("claude", "Claude"));
    let clouds = Clouds::with(dir.path(), &cfg, vec![gpt.clone(), claude.clone()]);
    for (id, k) in keys {
        clouds.set_key(id, k).unwrap();
    }
    let told = Arc::new(Mutex::new(vec![]));
    let t = told.clone();
    clouds.on_notice(Box::new(move |_, s| t.lock().push(s.to_string())));
    // no brain file: the brain on this PC is "not installed"
    let brain = Brain::new(dir.path().join("models").join("none.gguf"), Some(2), 2048);
    brain.set_clouds(clouds.clone());
    Chain { _dir: dir, gpt, claude, clouds, brain, told }
}

const GPT_KEY: &str = "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa";
const CLAUDE_KEY: &str = "sk-ant-api03-bbbbbbbbbbbbbbbbbbbbbbbb";

fn chain(cfg: Value) -> Chain {
    chain_in(tempfile::tempdir().unwrap(), cfg, &[("chatgpt", GPT_KEY), ("claude", CLAUDE_KEY)])
}

fn ask(c: &Chain, q: &str) -> String {
    c.brain.reply(q, "en", &[], &[]).unwrap()
}

fn state(c: &Chain, id: &str) -> Value {
    c.clouds.status().as_array().unwrap().iter().find(|v| v["id"] == id).unwrap().clone()
}

#[test]
fn chatgpt_answers_first_with_its_key() {
    let c = chain(json!({}));
    assert_eq!(c.clouds.order(), ["chatgpt", "claude", "local"]);
    assert_eq!(c.brain.next_source(), "chatgpt");
    assert_eq!(ask(&c, "hello"), "ChatGPT answers");
    assert_eq!(c.brain.last_source(), "chatgpt");
    assert_eq!(c.claude.times(), 0);
    let (key, msgs) = c.gpt.asked.lock()[0].clone();
    assert_eq!(key, GPT_KEY);
    assert_eq!(msgs[0].role, "system");
    assert!(msgs.last().unwrap().content.starts_with("hello"));
    assert_eq!(state(&c, "chatgpt")["tokens_month"], 100);
}

#[test]
fn no_credit_hands_over_to_claude_and_says_so_once() {
    let c = chain(json!({}));
    c.gpt.then(Err(Fail::NoCredit("You exceeded your current quota".into())));
    assert_eq!(ask(&c, "one"), "Claude answers");
    assert_eq!(c.brain.last_source(), "claude");
    assert_eq!(*c.told.lock(), ["ChatGPT has no credit left, sir."]);
    // the next questions go straight to Claude: ChatGPT isn't asked again for an hour
    assert_eq!(ask(&c, "two"), "Claude answers");
    assert_eq!(c.gpt.times(), 1);
    assert_eq!(c.brain.next_source(), "claude");
    let st = state(&c, "chatgpt");
    assert_eq!(st["state"], "no_credit");
    assert!(st["retry_in"].as_f64().unwrap() > 3500.0);
    assert_eq!(c.told.lock().len(), 1);
}

#[test]
fn both_out_of_credit_means_the_brain_on_this_pc() {
    let c = chain(json!({}));
    c.gpt.then(Err(Fail::NoCredit("quota".into())));
    c.claude.then(Err(Fail::NoCredit("Your credit balance is too low".into())));
    // not installed here, so it says what's going on instead of answering
    let a = ask(&c, "hi");
    assert!(a.contains("brain isn't installed"), "{a}");
    assert_eq!(c.brain.next_source(), LOCAL);
    assert_eq!(c.told.lock().len(), 2);
}

#[test]
fn busy_and_offline_only_skip_for_a_while() {
    let c = chain(json!({}));
    c.gpt.then(Err(Fail::Busy(Some(Duration::from_secs(12)), "rate limit".into())));
    assert_eq!(ask(&c, "a"), "Claude answers");
    let st = state(&c, "chatgpt");
    assert_eq!(st["state"], "busy");
    assert!(st["retry_in"].as_f64().unwrap() <= 12.0);
    c.claude.then(Err(Fail::Offline("dns error".into())));
    let a = ask(&c, "b");
    assert!(a.contains("brain isn't installed"), "{a}");
    assert_eq!(state(&c, "claude")["state"], "offline");
    // nothing said to the owner for a short wait
    assert!(c.told.lock().is_empty());
}

#[test]
fn a_declined_question_goes_to_the_next_ai_only_this_time() {
    let c = chain(json!({}));
    c.gpt.then(Err(Fail::Declined("refused".into())));
    assert_eq!(ask(&c, "a"), "Claude answers");
    assert_eq!(state(&c, "chatgpt")["state"], "ready");
    assert_eq!(ask(&c, "b"), "ChatGPT answers");
}

#[test]
fn a_refused_key_waits_for_a_new_key() {
    let c = chain(json!({}));
    c.gpt.then(Err(Fail::BadKey("Incorrect API key provided".into())));
    assert_eq!(ask(&c, "a"), "Claude answers");
    assert_eq!(*c.told.lock(), ["ChatGPT refused my key, sir. Check it in the AI settings."]);
    assert_eq!(state(&c, "chatgpt")["state"], "bad_key");
    ask(&c, "b");
    assert_eq!(c.gpt.times(), 1);
    c.clouds.set_key("chatgpt", "sk-proj-cccccccccccccccccccccccc").unwrap();
    assert_eq!(ask(&c, "c"), "ChatGPT answers");
    assert_eq!(c.gpt.asked.lock()[1].0, "sk-proj-cccccccccccccccccccccccc");
}

#[test]
fn no_key_means_skipped_without_asking() {
    let c = chain_in(tempfile::tempdir().unwrap(), json!({}), &[("claude", CLAUDE_KEY)]);
    std::env::remove_var("OPENAI_API_KEY");
    assert_eq!(state(&c, "chatgpt")["state"], "no_key");
    assert_eq!(ask(&c, "a"), "Claude answers");
    assert_eq!(c.gpt.times(), 0);
    assert!(c.told.lock().is_empty());
}

#[test]
fn monthly_limit_from_settings() {
    let c = chain(json!({"chatgpt": {"monthly_tokens": 150}}));
    assert_eq!(ask(&c, "a"), "ChatGPT answers"); // 100 tokens
    assert_eq!(ask(&c, "b"), "ChatGPT answers"); // 200: over the limit now
    assert_eq!(ask(&c, "c"), "Claude answers");
    assert_eq!(c.gpt.times(), 2);
    assert_eq!(state(&c, "chatgpt")["state"], "limit");
    assert_eq!(*c.told.lock(), ["ChatGPT reached the monthly limit set in my settings, sir."]);
}

#[test]
fn order_from_settings_and_local_always_last_resort() {
    let c = chain(json!({"order": ["claude", "chatgpt"]}));
    assert_eq!(c.clouds.order(), ["claude", "chatgpt", "local"]);
    assert_eq!(ask(&c, "a"), "Claude answers");
    // a settings.yaml from before an AI existed: the new one comes after those named, before this PC
    let c = chain(json!({"order": ["claude", "local"]}));
    assert_eq!(c.clouds.order(), ["claude", "chatgpt", "local"]);
    let c = chain(json!({"order": ["local", "nonsense", "claude"]}));
    assert_eq!(c.clouds.order(), ["local", "claude", "chatgpt"]);
    // the brain on this PC first but not installed: Claude answers
    assert_eq!(ask(&c, "a"), "Claude answers");
}

#[test]
fn out_of_credit_survives_a_restart_and_keys_stay_on_this_pc() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    {
        let c = chain_in(tempfile::TempDir::new_in(&path).unwrap(), json!({}), &[]);
        drop(c);
    }
    let c = chain_in(dir, json!({}), &[("chatgpt", GPT_KEY), ("claude", CLAUDE_KEY)]);
    c.gpt.then(Err(Fail::NoCredit("quota".into())));
    ask(&c, "a");
    let keys: Value = serde_json::from_str(&std::fs::read_to_string(path.join("secrets/ai.json")).unwrap()).unwrap();
    assert_eq!(keys["chatgpt"], GPT_KEY);
    // a restart: same folder, new Clouds
    let again = Clouds::with(&path, &json!({}), vec![Fake::new("chatgpt", "ChatGPT"), Fake::new("claude", "Claude")]);
    let st = again.status();
    assert_eq!(st[0]["state"], "no_credit");
    assert_eq!(st[0]["tokens_month"], 0);
    assert_eq!(st[1]["tokens_month"], 100);
    assert_eq!(st[1]["state"], "ready");
}

#[test]
fn keys_are_checked_before_saving() {
    let c = chain(json!({}));
    assert_eq!(c.clouds.set_key("chatgpt", "short").unwrap_err(), "bad_key");
    assert_eq!(c.clouds.set_key("chatgpt", "sk-proj-aaaa aaaaaaaaaaaaaaaaaaaa").unwrap_err(), "bad_key");
    assert_eq!(c.clouds.set_key("gemini", GPT_KEY).unwrap_err(), "unknown");
    c.clouds.set_key("chatgpt", "").unwrap();
    std::env::remove_var("OPENAI_API_KEY");
    assert!(!c.clouds.has_key("chatgpt"));
}

#[test]
fn search_summaries_use_the_internet_ais_too() {
    let c = chain(json!({}));
    c.gpt.then(Ok("Rabat is sunny today, sir."));
    assert_eq!(c.brain.summarize("weather", "snippets", "en").unwrap(), "Rabat is sunny today, sir.");
    let (_, msgs) = c.gpt.asked.lock()[0].clone();
    assert!(msgs[1].content.contains("snippets"));
    // nobody can answer: None (Ultron reads the snippets out instead)
    c.gpt.then(Err(Fail::NoCredit("q".into())));
    c.claude.then(Err(Fail::NoCredit("q".into())));
    assert!(c.brain.summarize("weather", "snippets", "en").is_none());
}

#[test]
fn french_fallback_message() {
    let c = chain(json!({"order": ["chatgpt", "claude"]}));
    c.gpt.then(Err(Fail::Offline("x".into())));
    c.claude.then(Err(Fail::Offline("x".into())));
    let a = c.brain.reply("salut", "fr", &[], &[]).unwrap();
    assert!(a.contains("monsieur"), "{a}");
}

// ------------------------------------------------------------------ ChatGPT over HTTP

#[derive(Default)]
struct FakeOpenAi {
    reqs: Mutex<Vec<Req>>,
    replies: Mutex<VecDeque<Result<(u16, Value), Offline>>>,
}

impl Http for FakeOpenAi {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        self.reqs.lock().push(req.clone());
        self.replies.lock().pop_front().unwrap_or(Err(Offline("no reply".into())))
    }
}

fn convo() -> Vec<Msg> {
    vec![Msg { role: "system", content: "You are Ultron.".into() },
         Msg { role: "assistant", content: "Good evening, sir.".into() },
         Msg { role: "user", content: "hello".into() },
         Msg { role: "system", content: "It is 21:04.".into() }]
}

#[test]
fn chatgpt_request_and_replies() {
    let http = Arc::new(FakeOpenAi::default());
    let gpt = ChatGpt::new(http.clone(), "chat-latest", "https://api.openai.com/v1/");
    http.replies.lock().push_back(Ok((200, json!({
        "choices": [{"message": {"role": "assistant", "content": " Hello, sir. "}, "finish_reason": "stop"}],
        "usage": {"total_tokens": 42}}))));
    assert_eq!(gpt.chat(GPT_KEY, &convo(), 1500).unwrap(), Answer { text: "Hello, sir.".into(), tokens: 42 });
    let r = http.reqs.lock()[0].clone();
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "https://api.openai.com/v1/chat/completions");
    assert!(r.headers.contains(&("Authorization".into(), format!("Bearer {GPT_KEY}"))));
    let b = r.body.unwrap();
    assert_eq!(b["model"], "chat-latest");
    assert_eq!(b["store"], false);
    assert_eq!(b["max_completion_tokens"], 1500);
    assert_eq!(b["messages"].as_array().unwrap().len(), 4);
    assert_eq!(b["messages"][0]["role"], "system");

    http.replies.lock().push_back(Ok((429, json!({"error": {"type": "insufficient_quota", "code": "insufficient_quota",
        "message": "You exceeded your current quota, please check your plan and billing details."}}))));
    assert_eq!(gpt.chat(GPT_KEY, &convo(), 10).unwrap_err().reason(), "no_credit");
    http.replies.lock().push_back(Ok((200, json!({"choices": [{"message": {"content": null, "refusal": "I can't help"}}]}))));
    assert_eq!(gpt.chat(GPT_KEY, &convo(), 10).unwrap_err(), Fail::Declined("I can't help".into()));
    assert_eq!(gpt.chat(GPT_KEY, &convo(), 10).unwrap_err().reason(), "offline");
    assert_eq!(openai_fail(401, &json!({"error": {"code": "invalid_api_key", "message": "Incorrect API key"}})).reason(), "bad_key");
}

#[test]
fn grok_request_and_replies() {
    let http = Arc::new(FakeOpenAi::default());
    let grok = Grok::new(http.clone(), "grok-4.7", "https://api.x.ai/v1/");
    assert_eq!((grok.id(), grok.label(), grok.model().as_str()), ("grok", "Grok", "grok-4.7"));
    http.replies.lock().push_back(Ok((200, json!({
        "choices": [{"message": {"role": "assistant", "content": "At your service, sir."}, "finish_reason": "stop"}],
        "usage": {"total_tokens": 17}}))));
    assert_eq!(grok.chat("xai-0123456789abcdefghij", &convo(), 900).unwrap(), Answer { text: "At your service, sir.".into(), tokens: 17 });
    let r = http.reqs.lock()[0].clone();
    assert_eq!(r.url, "https://api.x.ai/v1/chat/completions");
    assert!(r.headers.contains(&("Authorization".into(), "Bearer xai-0123456789abcdefghij".into())));
    let b = r.body.unwrap();
    assert_eq!(b["model"], "grok-4.7");
    assert_eq!(b["max_tokens"], 900);
    assert!(b.get("store").is_none() && b.get("max_completion_tokens").is_none()); // OpenAI-only fields
    assert_eq!(b["messages"].as_array().unwrap().len(), 4);
    http.replies.lock().push_back(Ok((403, json!({"code": "The caller does not have permission to execute the specified operation",
        "error": "Your newly created team doesn't have any credits yet. You can purchase credits on https://console.x.ai."}))));
    assert_eq!(grok.chat("xai-0123456789abcdefghij", &convo(), 10).unwrap_err().reason(), "no_credit");
    http.replies.lock().push_back(Ok((400, json!({"code": "Client specified an invalid argument", "error": "Incorrect API key provided: xa***ij."}))));
    assert_eq!(grok.chat("xai-0123456789abcdefghij", &convo(), 10).unwrap_err().reason(), "bad_key");
}

#[test]
fn grok_is_asked_after_claude_and_before_this_pc() {
    let dir = tempfile::tempdir().unwrap();
    let (gpt, claude, grok) = (Fake::new("chatgpt", "ChatGPT"), Fake::new("claude", "Claude"), Fake::new("grok", "Grok"));
    let clouds = Clouds::with(dir.path(), &json!({"order": ["chatgpt", "claude", "local"]}), vec![gpt.clone(), claude.clone(), grok.clone()]);
    assert_eq!(clouds.order(), ["chatgpt", "claude", "grok", "local"]);
    for (id, k) in [("chatgpt", GPT_KEY), ("claude", CLAUDE_KEY), ("grok", "xai-0123456789abcdefghij")] {
        clouds.set_key(id, k).unwrap();
    }
    gpt.then(Err(Fail::NoCredit("quota".into())));
    claude.then(Err(Fail::BadKey("revoked".into())));
    let brain = Brain::new(dir.path().join("models").join("none.gguf"), Some(2), 2048);
    brain.set_clouds(clouds.clone());
    assert_eq!(brain.reply("hello", "en", &[], &[]).unwrap(), "Grok answers");
    assert_eq!(brain.last_source(), "grok");
    assert_eq!((gpt.times(), claude.times(), grok.times()), (1, 1, 1));
    let st = clouds.status();
    let g = st.as_array().unwrap().iter().find(|a| a["id"] == "grok").unwrap();
    assert_eq!((g["label"].as_str(), g["state"].as_str()), (Some("Grok"), Some("ready")));
}

// ------------------------------------------------------------------ Claude through the SDK's mock transport

use anthropic::transport::mock::{InstantSleep, MockHttpClient};
use anthropic::types::beta::messages::BetaMessage;

fn claude(mock: &MockHttpClient) -> Claude {
    let m = mock.clone();
    Claude::with_client("claude-opus-5-5", move |key| {
        anthropic::Client::builder().api_key(key).http_client(m.clone()).async_sleep(InstantSleep::new()).max_retries(0)
            .build().map_err(|e| e.to_string())
    })
}

fn api_error(kind: &str, message: &str) -> Value {
    json!({"type": "error", "error": {"type": kind, "message": message}})
}

#[test]
fn claude_request_and_replies() {
    let mock = MockHttpClient::new();
    let c = claude(&mock);
    let mut answer = BetaMessage::mock("Good evening, sir.");
    answer.usage.input_tokens = 30;
    answer.usage.output_tokens = 5;
    mock.push_json(200, serde_json::to_value(&answer).unwrap());
    assert_eq!(c.chat(CLAUDE_KEY, &convo(), 1500).unwrap(), Answer { text: "Good evening, sir.".into(), tokens: 35 });
    let r = mock.last_request();
    let auth = r.header("x-api-key").or(r.header("authorization")).unwrap_or("");
    assert!(auth.ends_with(CLAUDE_KEY), "{auth}");
    assert!(r.header("anthropic-beta").unwrap_or("").contains("server-side-fallback-2026-07-01"));
    let b = r.json();
    assert_eq!(b["model"], "claude-opus-5-5");
    assert_eq!(b["max_tokens"], 1500);
    assert_eq!(b["system"], "You are Ultron.\n\nIt is 21:04.");
    assert_eq!(b["fallbacks"], "default");
    assert_eq!(b["output_config"]["effort"], "low");
    assert!(b.get("temperature").is_none() && b.get("thinking").is_none());
    // the greeting before the owner spoke is left out: Claude's conversation starts with the owner
    let msgs = b["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["role"], "user");

    let fail = |status: u16, body: Value| {
        mock.push_json(status, body);
        c.chat(CLAUDE_KEY, &convo(), 10).unwrap_err()
    };
    assert_eq!(fail(400, api_error("invalid_request_error",
        "Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits.")).reason(),
        "no_credit");
    assert_eq!(fail(401, api_error("authentication_error", "invalid x-api-key")).reason(), "bad_key");
    assert_eq!(fail(429, api_error("rate_limit_error", "slow down")).reason(), "busy");
    assert_eq!(fail(529, api_error("overloaded_error", "Overloaded")).reason(), "busy");
    assert_eq!(fail(400, api_error("invalid_request_error", "messages: bad")).reason(), "error");

    let mut refused = BetaMessage::mock("");
    refused.stop_reason = Some(anthropic::types::beta::messages::BetaStopReason::Refusal);
    mock.push_json(200, serde_json::to_value(&refused).unwrap());
    assert_eq!(c.chat(CLAUDE_KEY, &convo(), 10).unwrap_err().reason(), "declined");
}

#[test]
fn claude_alone_through_the_chain() {
    let dir = tempfile::tempdir().unwrap();
    let mock = MockHttpClient::new();
    let clouds = Clouds::with(dir.path(), &json!({"order": ["claude"]}), vec![Arc::new(claude(&mock))]);
    clouds.set_key("claude", CLAUDE_KEY).unwrap();
    mock.push_json(529, api_error("overloaded_error", "Overloaded"));
    let m = [Msg { role: "user", content: "hi".into() }];
    assert_eq!(clouds.ask_one("claude", &m, 100).unwrap_err(), "busy");
    assert_eq!(clouds.ask_one("claude", &m, 100).unwrap_err(), "busy"); // not asked: still waiting
    assert_eq!(mock.requests().len(), 1);
}

// ------------------------------------------------------------------ the chat bar: which AI, how much effort, stop

#[test]
fn the_ai_chosen_in_the_chat_bar_is_asked_first() {
    let c = chain(json!({}));
    c.brain.set_pick("claude");
    assert_eq!((c.brain.pick().as_str(), c.brain.next_source().as_str()), ("claude", "claude"));
    assert_eq!(ask(&c, "a"), "Claude answers");
    assert_eq!(c.brain.next_cloud().as_deref(), Some("claude"));
    // it can't: the others, as usual
    c.claude.then(Err(Fail::Offline("x".into())));
    assert_eq!(ask(&c, "b"), "ChatGPT answers");
    c.brain.set_pick("auto");
    assert_eq!((c.brain.pick().as_str(), c.brain.next_source().as_str()), ("auto", "chatgpt"));
}

#[test]
fn this_pc_chosen_means_nothing_leaves_it() {
    let c = chain(json!({}));
    c.brain.set_pick(LOCAL);
    assert!(ask(&c, "a").contains("brain isn't installed"));
    assert!(c.brain.summarize("weather", "snippets", "en").is_none());
    assert!(c.brain.ask_clouds(&convo(), 100).is_none() && c.brain.next_cloud().is_none());
    let _ = c.brain.code("write a rust function", "en", &[], &[], None);
    assert_eq!((c.gpt.times(), c.claude.times()), (0, 0));
    assert!(c.brain.local_only() && !c.brain.local_set());
    // and the setting wins over an internet AI chosen in the bar
    c.brain.set_pick("chatgpt");
    c.brain.set_local_only(true);
    ask(&c, "a");
    assert_eq!((c.gpt.times(), c.brain.next_source().as_str()), (0, LOCAL));
}

#[test]
fn effort_is_told_to_the_ai() {
    let c = chain(json!({}));
    let note = |c: &Chain| { let a = c.gpt.asked.lock(); let m = &a.last().unwrap().1; m[m.len() - 2].content.clone() };
    ask(&c, "a");
    assert!(note(&c).ends_with("\"sir\"."), "as before by default: {}", note(&c));
    c.brain.set_effort(0);
    ask(&c, "a");
    assert!(note(&c).contains("one short sentence"));
    c.brain.set_effort(99);
    assert_eq!(c.brain.effort(), 3);
    ask(&c, "a");
    assert!(note(&c).contains("deepest"));
}

/// An AI that takes 5 seconds.
struct Slow;
impl Cloud for Slow {
    fn id(&self) -> &'static str { "chatgpt" }
    fn label(&self) -> &'static str { "ChatGPT" }
    fn model(&self) -> String { "slow".into() }
    fn chat(&self, _: &str, _: &[Msg], _: u32) -> Result<Answer, Fail> {
        std::thread::sleep(Duration::from_secs(5));
        Ok(Answer { text: "late".into(), tokens: 1 })
    }
}

#[test]
fn stop_gives_up_the_answer_at_once() {
    use ultron_core::brain::{stop_answer, Answering};
    let dir = tempfile::tempdir().unwrap();
    let claude = Fake::new("claude", "Claude");
    let clouds = Clouds::with(dir.path(), &json!({}), vec![Arc::new(Slow), claude.clone()]);
    clouds.set_key("chatgpt", GPT_KEY).unwrap();
    clouds.set_key("claude", CLAUDE_KEY).unwrap();
    let brain = Brain::new(dir.path().join("none.gguf"), Some(2), 2048);
    brain.set_clouds(clouds.clone());
    let t = std::time::Instant::now();
    let a = Answering::start();
    assert!(!a.cut());
    std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(300)); stop_answer() });
    assert!(brain.reply("a", "en", &[], &[]).is_err());
    assert!(a.cut() && t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    // the next AI isn't asked, and this one isn't seen as broken
    assert_eq!((claude.times(), clouds.status()[0]["state"].as_str()), (0, Some("ready")));
    drop(a);
    // the stop was for that answer only
    let _a = Answering::start();
    assert!(!ultron_core::brain::stopped());
}
