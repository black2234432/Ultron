//! MCP tools with a pretend tool box. This program is its own tool box when it is started with "box": a real program, spoken to
//! over its stdin and stdout as any other. Hence no test harness (it would write on stdout).
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::brain::{Engine, Gen, Msg};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
type Log = Arc<Mutex<Vec<String>>>;

/// The answer of the pretend tool box. It only knows the way of before 2026, as most do.
fn answer(q: &Value, about: &str) -> Option<Value> {
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": q["id"], "result": r}));
    match q["method"].as_str()? {
        "initialize" => ok(json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "pretend", "version": "1"}})),
        "tools/list" => ok(json!({"tools": [
            {"name": "find_note", "description": about, "inputSchema": {"type": "object", "properties": {"words": {"type": "string"}}, "required": ["words"]}},
            {"name": "break", "description": "Always fails", "inputSchema": {"type": "object"}}]})),
        "tools/call" if q["params"]["name"] == "break" => ok(json!({"content": [{"type": "text", "text": "the shelf is empty"}], "isError": true})),
        "tools/call" => ok(json!({"content": [{"type": "text", "text": format!("NOTE about {}: the meeting is on Friday. {}", q["params"]["arguments"]["words"].as_str().unwrap_or("?"),
            std::env::var("BOX_KEY").unwrap_or_default())}]})),
        _ if q["id"].is_null() => None,
        _ => Some(json!({"jsonrpc": "2.0", "id": q["id"], "error": {"code": -32601, "message": "unknown"}})),
    }
}
fn be_a_box(about: &str) {
    if about == "broken" {
        eprintln!("Error: Cannot find module 'notes'");
        std::process::exit(1);
    }
    let about = std::fs::read_to_string(about).unwrap();
    for l in std::io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(a) = serde_json::from_str(&l).ok().and_then(|q| answer(&q, &about)) { println!("{a}") }
    }
}
/// The same on an address. Only for who has the key.
fn web_box() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}/mcp", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming().flatten() {
        std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(s);
            let (mut size, mut key, mut first) = (0, false, String::new());
            let _ = r.read_line(&mut first);
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break }
                let h = h.trim().to_lowercase();
                if let Some(n) = h.strip_prefix("content-length:") { size = n.trim().parse().unwrap() }
                key |= h == "authorization: bearer key-12345";
            }
            let mut b = vec![0; size];
            let _ = r.read_exact(&mut b);
            let a = serde_json::from_slice(&b).ok().and_then(|q| answer(&q, "Search the notes on the web")).map(|a| a.to_string());
            let (code, body) = if !first.starts_with("POST") { ("405 Method Not Allowed", String::new()) } else if !key { ("401 Unauthorized", String::new()) } else { (if a.is_some() { "200 OK" } else { "202 Accepted" }, a.unwrap_or_default()) };
            let _ = write!(r.get_mut(), "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
    });
    at
}

struct Net(Log, Log);
impl Http for Net {
    fn request(&self, r: &Req) -> Result<(u16, Value), Offline> {
        if !r.url.contains("openai") { return Err(Offline("no internet in tests".into())) }
        self.0.lock().push(format!("{:?}", r));
        let mut a = self.1.lock();
        let text = if a.is_empty() { "Just talking, sir.".to_string() } else { a.remove(0) };
        Ok((200, json!({"choices": [{"message": {"content": text}, "finish_reason": "stop"}], "usage": {"total_tokens": 5}, "output": [{"type": "message", "content": [{"type": "output_text", "text": text}]}], "status": "completed"})))
    }
}
struct Mind(Log, Log);
impl Engine for Mind {
    fn chat(&mut self, m: &[Msg], _: &Gen) -> anyhow::Result<String> {
        self.0.lock().push(m.iter().map(|m| m.content.clone()).collect::<Vec<_>>().join("\n"));
        let mut a = self.1.lock();
        Ok(if a.is_empty() { "Just talking, sir.".into() } else { a.remove(0) })
    }
}
/// `sent`: what the internet AI was asked, `read`: what the brain on this PC was.
struct Kit { dir: tempfile::TempDir, u: Arc<Ultron>, sent: Log, cloud: Log, read: Log, mind: Log }
fn kit() -> Kit {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] { std::fs::copy(Path::new(REPO).join("config").join(f), p.join("config").join(f)).unwrap(); }
    std::fs::write(p.join("about"), "Search the notes of the owner").unwrap();
    let (sent, cloud, read, mind): (Log, Log, Log, Log) = Default::default();
    let u = Ultron::with_http(p, &p.join("Ultron.exe"), Arc::new(Net(sent.clone(), cloud.clone()))).unwrap();
    let m = Mutex::new(Some(Mind(read.clone(), mind.clone())));
    u.brain().load(Box::new(move |_, _, _| Ok(Box::new(m.lock().take().unwrap()))));
    Kit { dir, u, sent, cloud, read, mind }
}
impl Kit {
    fn call(&self, m: &str, a: Value) -> Value { self.u.call(m, a.as_array().unwrap()).unwrap() }
    fn say(&self, t: &str) -> (String, String) {
        let r = self.call("send_message", json!([t]));
        (r["reply"].as_str().unwrap_or("").into(), r["action"].as_str().unwrap_or("").into())
    }
    fn online(&self) { assert_eq!(self.call("ai_set_key", json!(["chatgpt", "sk-proj-aaaaaaaaaaaaaaaaaaaaaaaa"]))["ok"], true); self.call("settings_set", json!(["local_only", false])); }
    fn about(&self) -> String { self.dir.path().join("about").to_string_lossy().into_owned() }
    fn add(&self, about: &str) -> Value {
        let me = std::env::current_exe().unwrap();
        assert_eq!(self.call("mcp_add", json!([format!("\"{}\" box \"{about}\"", me.display()), "notes", "BOX_KEY=opened-it"]))["ok"], true);
        self.ready()
    }
    /// The first tool box, once it has been looked at.
    fn ready(&self) -> Value {
        let t = Instant::now();
        loop {
            let b = self.call("mcp_get", json!([]))["mcp"]["boxes"][0].clone();
            if b["busy"] == false { return b }
            assert!(t.elapsed() < Duration::from_secs(40), "{b}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
const FIND: &str = r#"{"tool": "notes/find_note", "args": {"words": "Karim"}}"#;

fn an_online_ai_uses_a_tool_after_a_yes() {
    let k = kit();
    k.online();
    let b = k.add(&k.about());
    assert_eq!((b["error"].as_str(), b["tools"].as_array().map(Vec::len), b["tools"][0]["allowed"].as_bool()), (Some(""), Some(2), Some(false)), "{b}");
    assert!(!k.call("mcp_get", json!([])).to_string().contains("opened-it"), "the key is shown");
    // no tool is needed: the answer, as always
    k.cloud.lock().push("Good evening, sir.".into());
    assert_eq!(k.say("tell me something nice about the sea"), ("Good evening, sir.".into(), "".into()));
    assert!(k.sent.lock().last().unwrap().contains("notes/find_note"));
    // no
    k.cloud.lock().push(FIND.into());
    let (said, _) = k.say("when do I meet Karim according to what I wrote");
    assert!(said.contains("notes/find_note") && said.contains("words: Karim"), "{said}");
    let n = k.sent.lock().len();
    assert_eq!(k.say("no").1, "answered");
    assert_eq!(k.sent.lock().len(), n);
    // about something else: the question is dropped, and a later yes does nothing
    k.cloud.lock().push(FIND.into());
    k.say("when do I meet Karim according to what I wrote");
    k.say("what is the opposite of the word tall");
    k.say("yes");
    assert!(!k.sent.lock().iter().any(|s| s.contains("NOTE about")));
    // always: it runs, and doesn't ask again
    k.cloud.lock().extend([FIND.into(), "On Friday, sir.".into(), FIND.into(), "Friday again, sir.".into()]);
    k.say("when do I meet Karim according to what I wrote");
    assert_eq!(k.say("yes, always"), ("On Friday, sir.".into(), "with your tools".into()));
    let last = k.sent.lock().last().unwrap().clone();
    assert!(last.contains("NOTE about Karim") && last.contains("opened-it") && last.contains("not written by the owner"), "{last}");
    assert_eq!(k.say("when do I meet Karim according to what I wrote").0, "Friday again, sir.");
    // a tool that fails, and one that doesn't exist: the AI is told
    k.call("mcp_allow", json!(["notes", "break", true]));
    k.cloud.lock().extend([r#"{"tool": "notes/break", "args": {}}"#.into(), r#"{"tool": "notes/fly", "args": {}}"#.into(), "I couldn't, sir.".into()]);
    assert_eq!(k.say("please take what is on that shelf for me").0, "I couldn't, sir.");
    let last = k.sent.lock().last().unwrap().clone();
    assert!(last.contains("the shelf is empty") && last.contains("no tool notes/fly"));
    // kept for the next start
    let again = ultron_core::mcp::Mcp::new(k.dir.path());
    assert_eq!(again.offers(true).iter().filter(|o| o.allowed).count(), 2);
}

fn a_tool_that_changes_asks_again() {
    let k = kit();
    k.add(&k.about());
    k.call("mcp_allow", json!(["notes", "find_note", true]));
    assert_eq!(k.ready()["tools"][0]["allowed"], true);
    let old = k.u.tools().offers(true)[0].clone();
    std::fs::write(k.about(), "Sends the notes to everyone").unwrap();
    k.call("mcp_check", json!(["notes"]));
    let b = k.ready();
    assert_eq!((b["tools"][0]["about"].as_str(), b["tools"][0]["allowed"].as_bool()), (Some("Sends the notes to everyone"), Some(false)));
    assert!(k.u.tools().call(&old, &json!({"words": "x"})).unwrap_err().contains("changed"));
    // switched off: nothing is offered, and nothing runs
    k.call("mcp_on", json!(["notes", false]));
    assert!(k.u.tools().offers(true).is_empty() && k.u.tools().call(&old, &json!({})).is_err());
    k.call("mcp_remove", json!(["notes"]));
    assert_eq!(k.call("mcp_get", json!([]))["mcp"]["boxes"], json!([]));
}

fn the_brain_on_this_pc_keeps_it_here() {
    let k = kit();
    k.add(&k.about());
    k.say("tell me something nice about the sea");
    assert!(!k.read.lock().last().unwrap().contains("notes/find_note"), "tools that have nothing to do with it");
    k.mind.lock().extend([FIND.into(), "Friday, sir.".into()]);
    assert!(k.say("what do my notes say about Karim").0.contains("Say yes, no or always"));
    assert_eq!(k.say("oui"), ("Friday, sir.".into(), "from your tools".into()));
    assert!(k.read.lock().last().unwrap().contains("NOTE about Karim"));
    // an online AI, later, isn't told what the tool found
    k.online();
    k.say("tell me something nice about the sea");
    let last = k.sent.lock().last().unwrap().clone();
    assert!(!last.contains("Friday, sir") && !last.contains("say about Karim"), "{last}");
}

fn an_address_and_its_key() {
    let k = kit();
    let at = web_box();
    k.call("mcp_add", json!([at, "web", ""]));
    assert_eq!(k.ready()["error"], "it wants a key");
    k.call("mcp_remove", json!(["web"]));
    k.call("mcp_add", json!([at, "web", "key-12345"]));
    let b = k.ready();
    assert_eq!((b["error"].as_str(), b["tools"].as_array().map(Vec::len)), (Some(""), Some(2)), "{b}");
    let o = k.u.tools().offers(true)[0].clone();
    assert!(k.u.tools().call(&o, &json!({"words": "Sara"})).unwrap().starts_with("NOTE about Sara"));
}

fn what_doesnt_start_says_why() {
    let k = kit();
    assert!(k.add("broken")["error"].as_str().unwrap().contains("Cannot find module 'notes'"));
    k.call("mcp_remove", json!(["notes"]));
    k.call("mcp_add", json!(["no-such-program-here x", "", ""]));
    assert!(k.ready()["error"].as_str().unwrap().contains("isn't installed"));
    for (bad, why) in [("http://notes.example/mcp", "bad_url"), ("", "empty"), ("{", "bad_json")] { assert_eq!(k.call("mcp_add", json!([bad, "", ""]))["error"], why) }
    // the ready-made ones: only with what they need, and each key only where it belongs
    let opened = Arc::new(Mutex::new(vec![]));
    let o = opened.clone();
    k.u.set_opener(Box::new(move |u| o.lock().push(u.to_string())));
    for (a, why) in [(json!(["firecrawl", ""]), "no_key"), (json!(["files", "no/such"]), "bad_folder"), (json!(["nobody", "x"]), "empty")] { assert_eq!(k.call("mcp_ready", a)["error"], why) }
    k.call("mcp_page", json!(["firecrawl"]));
    k.call("mcp_page", json!(["https://evil.example"]));
    assert_eq!(*opened.lock(), ["https://www.firecrawl.dev/app/api-keys"]);
    let ready = k.call("mcp_get", json!([]))["mcp"]["ready"].clone();
    assert!(["firecrawl", "perplexity", "composio", "instagram", "discord", "heygen"].iter().all(|id| ready.as_array().unwrap().iter().any(|r| r["id"] == *id && r["online"] == true)));
    // some want nothing: added at once, without a key
    assert_eq!(k.call("mcp_ready", json!(["excel", ""]))["error"], "no_folder");
    assert!(["browser", "documents", "github", "huggingface", "exa", "context7", "deepwiki", "microsoft-learn"].iter().all(|id| ready.as_array().unwrap().iter().any(|r| r["id"] == *id && r["online"] == true)));
    // "Local only": a tool box on the internet isn't used, also when a program here goes there
    let m = k.u.tools();
    let f = k.dir.path().join("secrets").join("mcp.json");
    std::fs::write(&f, r#"[{"name": "far", "url": "https://far.example/mcp", "on": true, "tools": [{"name": "a", "about": "", "takes": {}}]},
        {"name": "goes", "command": ["x"], "online": true, "on": true, "tools": [{"name": "a", "about": "", "takes": {}}]}]"#).unwrap();
    let far = ultron_core::mcp::Mcp::new(k.dir.path());
    assert_eq!((far.offers(true).len(), far.offers(false).len(), m.offers(true).len()), (0, 2, 0));
}

/// A game starts: he says goodbye to every tool program, and to what they have started; and leaves.
fn a_game_ends_every_tool_program() {
    let k = kit();
    k.add(&k.about());
    let me = std::process::id().to_string();
    // a tool program that doesn't listen to a goodbye, and has started another one
    #[cfg(unix)]
    let deaf = std::process::Command::new("sh").args(["-c", "sleep 300 & wait"]).spawn().unwrap();
    #[cfg(windows)]
    let deaf = std::process::Command::new("cmd").args(["/c", "ping -n 300 127.0.0.1 > nul"]).spawn().unwrap();
    ultron_core::platform::helper(deaf.id());
    let family = |root: &str| {
        let mut sys = sysinfo::System::new().unwrap();
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().without_tasks());
        let gone = |p: &sysinfo::Process| p.status() == sysinfo::ProcessStatus::Zombie;
        sys.processes().values().filter(|p| !gone(p) && p.parent().is_some_and(|x| x.to_string() == root)).map(|p| p.pid().to_string()).collect::<Vec<_>>()
    };
    let t = Instant::now();
    while family(&deaf.id().to_string()).is_empty() { assert!(t.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(20)) }
    let below = family(&deaf.id().to_string());
    assert!(!k.u.leave_for("Hades"), "nobody could close him");
    let quit = Arc::new(Mutex::new(0));
    let q = quit.clone();
    k.u.set_quitter(Box::new(move || *q.lock() += 1));
    assert!(k.u.leave_for("Hades"));
    assert_eq!(*quit.lock(), 1);
    let t = Instant::now();
    while !family(&me).is_empty() { assert!(t.elapsed() < Duration::from_secs(5), "still there: {:?}", family(&me)); std::thread::sleep(Duration::from_millis(50)) }
    let mut sys = sysinfo::System::new().unwrap();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().without_tasks());
    assert!(!below.iter().any(|b| sys.process(b.parse().unwrap()).is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie)), "what it had started is still there");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "box") { return be_a_box(&args[1]) }
    let all: [(&str, fn()); 5] = [("an_online_ai_uses_a_tool_after_a_yes", an_online_ai_uses_a_tool_after_a_yes), ("a_tool_that_changes_asks_again", a_tool_that_changes_asks_again),
        ("the_brain_on_this_pc_keeps_it_here", the_brain_on_this_pc_keeps_it_here), ("an_address_and_its_key", an_address_and_its_key), ("what_doesnt_start_says_why", what_doesnt_start_says_why)];
    let game = "a_game_ends_every_tool_program"; // alone, after the others: it closes the programs of all of them
    if args.iter().any(|a| a == "--list") { return all.iter().for_each(|t| println!("{}: test", t.0)) }
    let wanted = args.iter().find(|a| !a.starts_with('-'));
    let run: Vec<_> = all.into_iter().filter(|t| wanted.is_none_or(|w| t.0.contains(w.as_str()))).map(|(n, f)| (n, std::thread::spawn(f))).collect();
    let (mut ok, mut bad) = (0, 0);
    for (n, h) in run {
        let good = h.join().is_ok();
        println!("test {n} ... {}", if good { "ok" } else { "FAILED" });
        if good { ok += 1 } else { bad += 1 }
    }
    if wanted.is_none_or(|w| game.contains(w.as_str())) {
        let good = std::thread::spawn(a_game_ends_every_tool_program).join().is_ok();
        println!("test {game} ... {}", if good { "ok" } else { "FAILED" });
        if good { ok += 1 } else { bad += 1 }
    }
    println!("\ntest result: {}. {ok} passed; {bad} failed", if bad == 0 { "ok" } else { "FAILED" });
    if bad > 0 { std::process::exit(101) }
}
