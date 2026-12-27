//! The AIs use the owner's MCP tools (mcp.rs) while they answer: the AI names a tool, the owner says yes (or ticked it before), the
//! tool runs, the AI reads the result, and so on until it answers.
use super::{err, Ultron};
use crate::brain::{Brain, Msg};
use crate::i18n::{t, ts};
use crate::mcp::{self, Mcp, Offer};
use crate::storage::now;
use serde_json::{json, Value};
use std::sync::Arc;

/// Answers made with a tool's result. The second is by the brain on this PC: the internet AIs are never sent it, as with the owner's files.
pub const WITH_TOOLS: &str = "with your tools";
pub const FROM_TOOLS: &str = "from your tools";
const STEPS: usize = 8;
/// How long a question waits for its yes.
const PATIENCE: f64 = 300.0;

static ALWAYS_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^(?:(?:yes|oui|ok)[ ,]+)?(?:always|toujours)(?:[ ,]+(?:sir|ultron|allow|yes|oui))*[ .!]*$").unwrap());

/// A conversation with an AI that uses tools; it waits here while the owner decides.
pub(super) struct Talk {
    messages: Vec<Msg>,
    offers: Vec<Offer>,
    left: usize,
    /// the brain on this PC, and nothing else, reads the results
    local: bool,
    used: bool,
    lang: &'static str,
    waiting: Option<(Offer, Value)>,
    at: f64,
}

/// "path: C:\Docs, text: ..." with everything the tool will get.
fn told(args: &Value) -> String {
    let all = args.as_object().into_iter().flatten().map(|(k, v)| format!("{k}: {}", v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect::<Vec<_>>().join(", ");
    let n = all.chars().count();
    if n > 1200 { format!("{}… (+ {})", all.chars().take(1200).collect::<String>(), n - 1200) } else { all }
}

impl Ultron {
    pub fn tools(&self) -> &Arc<Mcp> {
        &self.mcp
    }

    /// Yes, no or always to "may I use this tool?".
    pub(super) fn tools_answer(&self, text: &str) -> Option<(String, &'static str)> {
        let mut talk = self.tool_talk.lock().take().filter(|k| now() - k.at < PATIENCE)?;
        let always = ALWAYS_RE.is_match(text);
        // about something else: the question is dropped, and nothing runs
        let yes = if always { true } else { crate::hands::yes_or_no(text)? };
        let (offer, args) = talk.waiting.take()?;
        if !yes {
            self.store.log("tools", &format!("{}/{}: not allowed", offer.server, offer.tool.name));
            return Some((t(talk.lang, "Very well, sir. I won't use it.", "Très bien, monsieur. Je ne l'utiliserai pas.").into(), "answered"));
        }
        // it was switched off, or "Local only" was switched on, since the question
        if !self.mcp.offers(self.brain.local_only()).iter().any(|o| o.server == offer.server && o.tool == offer.tool) {
            return Some((t(talk.lang, "That tool is switched off now, sir.", "Cet outil est désactivé maintenant, monsieur.").into(), "answered"));
        }
        if always { let _ = self.mcp.allow(&offer.server, &offer.tool.name, true); }
        self.use_tool(&mut talk, &offer, &args);
        self.tools_go(talk)
    }

    /// Answers with tools, if there are some for this question. None: the usual answer.
    pub(super) fn tools_reply(&self, text: &str, lang: &'static str, history: &[Value]) -> Option<(String, &'static str)> {
        let here_only = self.brain.local_only();
        let offers = self.mcp.offers(here_only);
        if offers.is_empty() { return None }
        let local = self.brain.next_source() == crate::cloud::LOCAL;
        let offers = if local { mcp::fitting(offers, text) } else { offers };
        if offers.is_empty() { return None }
        let public;
        let history = if local { &history[history.len().saturating_sub(3)..] } else { public = Brain::public(history); &public[..] };
        let mut messages = Brain::messages(text, lang, history, &self.store.memories(if local { 5 } else { 30 }), &chrono::Local::now());
        messages.insert(messages.len() - 2, Msg { role: "system", content: mcp::instructions(&offers, local) });
        let messages = self.brain.with_effort(messages);
        self.tools_go(Talk { messages, offers, left: STEPS, local, used: false, lang, waiting: None, at: now() })
    }

    fn use_tool(&self, talk: &mut Talk, offer: &Offer, args: &Value) {
        let name = format!("{}/{}", offer.server, offer.tool.name);
        self.store.log("tools", &format!("Used {name}"));
        let (mcp, o, a) = (self.mcp.clone(), offer.clone(), args.clone());
        let got = crate::brain::unless_stopped(move || mcp.call(&o, &a)).unwrap_or(Err(crate::brain::STOPPED.into()));
        let (ok, text) = match got { Ok(s) => (true, s), Err(s) => (false, s) };
        let most = if talk.local { 2400 } else { 40_000 };
        let cut = text.chars().count() > most;
        let text: String = text.chars().take(most).collect();
        talk.used = true;
        talk.messages.push(Msg { role: "user", content: format!("[{} {name}, not written by the owner]\n{}{}\n[end]\n{}", if ok { "result of" } else { "error from" },
            if text.trim().is_empty() { "(nothing)" } else { &text }, if cut { "\n(cut here: it was longer)" } else { "" },
            if talk.left > 1 { "Use another tool, or answer the owner now in plain words." } else { "Answer the owner now in plain words, without another tool." }) });
    }

    /// Goes on until there is an answer, or a question for the owner. None: no AI answered, and no tool ran yet.
    fn tools_go(&self, mut talk: Talk) -> Option<(String, &'static str)> {
        let lang = talk.lang;
        let action = if talk.local { FROM_TOOLS } else { WITH_TOOLS };
        while talk.left > 0 && !crate::brain::stopped() {
            talk.left -= 1;
            let Some(text) = self.brain.tool_step(&talk.messages, talk.local) else {
                if !talk.used { return None }
                return Some((t(lang, "I used your tool, sir, but none of my AIs can answer now.", "J'ai utilisé votre outil, monsieur, mais aucune de mes IA ne peut répondre.").into(), action));
            };
            let Some((name, args)) = mcp::wanted(&text) else {
                let text = text.trim();
                // no tool was needed: the usual way of saying it
                return if text.is_empty() && talk.used { Some((t(lang, "It's done, sir.", "C'est fait, monsieur.").into(), action)) } else if text.is_empty() { None } else { Some((text.into(), if talk.used { action } else { "" })) };
            };
            talk.messages.push(Msg { role: "assistant", content: json!({"tool": name, "args": args}).to_string() });
            let Some(mut offer) = talk.offers.iter().find(|o| format!("{}/{}", o.server, o.tool.name) == name).cloned() else {
                talk.messages.push(Msg { role: "user", content: format!("There is no tool {name}. Use one from the list, or answer the owner in plain words.") });
                continue;
            };
            // the owner may have changed it meanwhile
            offer.allowed = self.mcp.offers(self.brain.local_only()).iter().any(|o| o.allowed && o.server == offer.server && o.tool == offer.tool);
            if offer.allowed {
                self.use_tool(&mut talk, &offer, &args);
                continue;
            }
            let with = told(&args);
            let (en, fr) = if with.is_empty() { (String::new(), String::new()) } else { (format!("\n{with}"), format!("\n{with}")) };
            (talk.waiting, talk.at) = (Some((offer, args)), now());
            *self.tool_talk.lock() = Some(talk);
            return Some((ts(lang, format!("May I use the tool {name}, sir? Say yes, no or always.{en}"),
                                  format!("Puis-je utiliser l'outil {name}, monsieur ? Dites oui, non ou toujours.{fr}")), action));
        }
        Some((t(lang, "I couldn't finish this with your tools, sir.", "Je n'ai pas pu terminer cela avec vos outils, monsieur.").into(), action))
    }

    /// The dashboard's calls. None: not one of these.
    pub(super) fn tools_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("");
        let yes = |i: usize| args.get(i).and_then(Value::as_bool).unwrap_or(false);
        let ok = |r: Result<(), &'static str>| match r { Ok(()) => json!({"ok": true}), Err(e) => err(e) };
        let look = |name: String| {
            self.mcp.expect(&name);
            let mcp = self.mcp.clone();
            let _ = std::thread::Builder::new().name("mcp-check".into()).spawn(move || { let _ = mcp.check(&name); });
        };
        let mut r = match method {
            "mcp_get" => ok(Ok(())),
            "mcp_page" => {
                if let Some(b) = crate::boxes::find(text(0)).filter(|b| !b.page.is_empty()) { self.open(b.page) }
                ok(Ok(()))
            }
            "mcp_add" | "mcp_ready" => match if method == "mcp_ready" { self.mcp.add_ready(text(0), text(1)) } else { self.mcp.add(text(0), text(1), text(2)) } {
                Ok(names) => {
                    self.store.log("tools", &format!("Added {}", names.join(", ")));
                    names.into_iter().for_each(look);
                    ok(Ok(()))
                }
                Err(e) => err(e),
            },
            "mcp_check" => { look(text(0).into()); ok(Ok(())) }
            "mcp_on" => {
                let r = self.mcp.switch(text(0), yes(1));
                if r.is_ok() && yes(1) { look(text(0).into()) }
                ok(r)
            }
            "mcp_allow" => ok(self.mcp.allow(text(0), text(1), yes(2))),
            "mcp_remove" => ok(self.mcp.remove(text(0))),
            _ => return None,
        };
        r["mcp"] = json!({"boxes": self.mcp.list(), "local_only": self.brain.local_only(), "ready": crate::boxes::list()});
        Some(r)
    }
}
