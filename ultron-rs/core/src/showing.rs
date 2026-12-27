//! "Watch me" in the chat and on the dashboard (show.rs does the watching): start, explain, stop, then "continue" or "do it again".
use super::{err, from_phone_now, Ultron};
use crate::hands::Job;
use crate::i18n::{t, ts};
use crate::show::Lesson;
use crate::storage::now;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;

macro_rules! rx {
    ($name:ident, $p:expr) => {
        static $name: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($p).unwrap());
    };
}
rx!(DONE_RE, r"(?i)^(?:ok(?:ay)?,? )?(?:stop(?: watching(?: me)?)?|(?:i'm |i am |it's |that's )?(?:done|finished|all|it|enough)|(?:i've |i )?finished(?: showing you)?|arr[êe]te(?: de (?:me )?regarder)?|(?:j'ai|c'est) (?:fini|termin[ée]|bon|tout)|voil[àa](?:,? c'est tout)?)[ .!]*$");
rx!(GO_ON_RE, r"(?i)^(?:ok(?:ay)?,? |now |maintenant,? |please )*(?:(?:you )?(?:continue|carry on|go on|keep going|take over|finish it)(?: (?:like (?:that|this|me)|doing (?:it|this|that)|the same way|from here|for me))?|your turn|now you|(?:à|a) toi(?: de jouer| maintenant)?|continue(?:s|r)?(?: comme (?:ça|moi|cela)| à ma place| pour moi)?|prends la suite|vas[- ]y,? continue)[ .!]*$");
rx!(AGAIN_RE, r"(?i)^(?:(?:do|repeat) (?:it|that|this|the same)(?: (?:again|once more))?(?: (\d{1,2}) times)?(?: again)?|(?:refais|répète|repete)[- ](?:le|ça|la)(?: (\d{1,2}) fois)?)[ .!]*$");
rx!(NAMED_RE, r#"(?i)^(?:do|repeat|run|refais|répète|repete|lance) (?:the lesson |my lesson |la leçon |ma leçon )?["“«]?\s*(.+?)\s*["”»]?(?: again| encore(?: une fois)?)?[ .!]*$"#);

/// How long "continue" and "do it again" mean what was just shown, rather than the music.
const FRESH: f64 = 15.0 * 60.0;

impl Ultron {
    pub fn show(&self) -> &Arc<crate::show::Show> {
        &self.show
    }

    /// (reply, action)
    pub(super) fn show_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        if self.show.watching() {
            // what is said meanwhile explains what is being done; from the phone it's about something else
            if from_phone_now() { return None }
            if DONE_RE.is_match(text) || GO_ON_RE.is_match(text) {
                self.show_after.store(GO_ON_RE.is_match(text), Ordering::SeqCst);
                self.show.stop();
                return Some((say("Very well, sir.", "Très bien, monsieur."), "watched"));
            }
            self.show.explain(text);
            return Some((say("Noted, sir.", "C'est noté, monsieur."), "explained"));
        }
        if let Some(how) = crate::show::asks(text) {
            if from_phone_now() { return Some((say("I can only watch when you're at the PC, sir.", "Je ne peux regarder que si vous êtes devant le PC, monsieur."), "show")) }
            return Some(match self.show_start(None, &how, lang) {
                Ok(()) => (say("I'm watching, sir. Do it as usual and tell me what matters. Open me, or say \"done\", when you have finished.",
                               "Je regarde, monsieur. Faites comme d'habitude et dites-moi ce qui compte. Ouvrez-moi, ou dites « c'est fini », quand vous avez terminé."), "watching"),
                Err(e) => (self.show_problem(e, lang), "show"),
            });
        }
        let fresh = self.show.fresh.lock().filter(|f| now() - f.1 < FRESH).and_then(|f| self.show.lesson(f.0));
        if let Some(l) = &fresh {
            if GO_ON_RE.is_match(text) { return Some(self.show_go(l, None, lang)) }
            if let Some(c) = AGAIN_RE.captures(text) {
                let n = c.get(1).or(c.get(2)).and_then(|n| n.as_str().parse().ok()).unwrap_or(1);
                return Some(self.show_go(l, Some(n), lang));
            }
        }
        let l = self.show.named(&NAMED_RE.captures(text)?[1])?;
        Some(self.show_go(&l, Some(1), lang))
    }

    fn show_problem(&self, e: &str, lang: &str) -> String {
        match e {
            "busy" => t(lang, "I'm busy with the PC, sir. Say stop first.", "Je suis occupé avec le PC, monsieur. Dites d'abord stop."),
            "wayland" => t(lang, "This desktop (Wayland) doesn't let me see your clicks, sir. Sign in with an X11 session to show me.", "Ce bureau (Wayland) ne me laisse pas voir vos clics, monsieur. Ouvrez une session X11 pour me montrer."),
            _ => t(lang, "I can't watch on this computer, sir.", "Je ne peux pas regarder sur cet ordinateur, monsieur."),
        }.into()
    }

    /// Starts watching. `more`: the steps are added to this lesson.
    fn show_start(&self, more: Option<i64>, how: &str, lang: &'static str) -> Result<(), &'static str> {
        let (Some(me), Some(maker)) = (self.me.upgrade(), self.hands.maker()) else { return Err("no_screen") };
        if cfg!(target_os = "linux") && !cfg!(test) && std::env::var_os("WAYLAND_DISPLAY").is_some() { return Err("wayland") }
        if self.hands.running() || !self.show.take() { return Err("busy") }
        self.show_after.store(false, Ordering::SeqCst);
        self.store.log("pc", "Watching what you show");
        let how = how.trim().to_string();
        let _ = std::thread::Builder::new().name("show".into()).spawn(move || {
            let got = me.show.watch(&maker, &|| me.barred());
            let tell = |msg: String| {
                me.store.add_message("ultron", &msg, "system", Some("watched"), lang);
                me.push_event(json!({"type": "pc", "text": msg, "lang": lang}));
            };
            let steps = match got {
                Ok(s) => s,
                Err(e) => {
                    *me.show.problem.lock() = e.clone();
                    return tell(ts(lang, format!("I can't see the screen, sir: {e}"), format!("Je ne vois pas l'écran, monsieur : {e}")));
                }
            };
            if steps.is_empty() {
                *me.show.problem.lock() = "nothing".into();
                return tell(t(lang, "I saw nothing to remember, sir.", "Je n'ai rien vu à retenir, monsieur.").into());
            }
            let n = steps.len();
            let id = me.show.keep(more, &how, steps, now());
            me.store.log("pc", "Lesson kept");
            if me.show_after.swap(false, Ordering::SeqCst) {
                if let Some(l) = me.show.lesson(id) {
                    let (msg, _) = me.show_go(&l, None, lang);
                    return tell(msg);
                }
            }
            tell(ts(lang, format!("I have {n} steps, sir. Say \"continue\" and I go on the same way, or \"do it again\" for exactly the same."),
                    format!("J'ai {n} étapes, monsieur. Dites « continue » et je poursuis de la même façon, ou « refais-le » pour refaire exactement pareil.")));
        });
        Ok(())
    }

    /// Some(n): exactly the same, n times, by himself. None: goes on with it, with an AI.
    fn show_go(&self, l: &Lesson, again: Option<usize>, lang: &'static str) -> (String, &'static str) {
        let said: Vec<&str> = l.steps.iter().filter(|s| s.kind == "note").map(|s| s.text.as_str()).collect();
        let task = [l.how.trim(), &said.join(" ")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        self.hands_ask(Job { task, shown: l.steps.clone(), again: again.map(|n| n.clamp(1, 50)) }, lang)
    }

    /// The dashboard's calls. None: not one of these.
    pub(super) fn show_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("");
        let num = |i: usize| args.get(i).and_then(Value::as_i64);
        let lang = self.last_lang();
        let ok = |b: bool| json!({"ok": b});
        let mut r = match method {
            "show_get" => ok(true),
            "show_start" => match self.show_start(num(0), text(1), lang) {
                Ok(()) => ok(true),
                Err(e) => err(e),
            },
            // only explained, not shown
            "show_new" if !text(0).trim().is_empty() => json!({"ok": true, "id": self.show.keep(None, text(0), vec![], now())}),
            "show_stop" => { self.show.stop(); ok(true) }
            "show_go" => match num(0).and_then(|id| self.show.lesson(id)) {
                Some(l) => {
                    let (msg, action) = self.show_go(&l, num(1).map(|n| n.max(1) as usize), lang);
                    // the answer, or the question to say yes to, is in the chat
                    self.store.add_message("ultron", &msg, "system", Some(action), lang);
                    json!({"ok": action == "using the pc", "say": msg})
                }
                None => err("gone"),
            },
            "show_edit" => ok(self.show.edit(num(0).unwrap_or(0), text(1), num(2).unwrap_or(0).max(0) as usize, text(3))),
            "show_forget" => ok(self.show.forget(num(0).unwrap_or(0))),
            _ => return None,
        };
        r["show"] = self.show.all();
        r["show"]["ai"] = json!(self.brain.next_cloud().map(|id| self.ai_label(&id)));
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show::asks;

    #[test]
    fn hears_watch_done_and_continue() {
        for s in ["watch me", "Watch what I do", "let me show you how to do it", "I'll show you", "watch my screen", "regarde-moi faire", "regarde ce que je fais", "je vais te montrer comment faire", "watch me: fill the table"] {
            assert!(asks(s).is_some(), "{s}");
        }
        assert_eq!(asks("watch me: fill the table").as_deref(), Some("fill the table"));
        for s in ["watch a movie", "show me the weather", "watch me on youtube", "regarde la météo"] { assert!(asks(s).is_none(), "{s}") }
        for s in ["done", "I'm done", "stop watching", "stop", "that's all", "c'est fini", "j'ai fini", "voilà"] { assert!(DONE_RE.is_match(s), "{s}") }
        for s in ["it goes in the second column", "I finish every line with enter", "stop at the last line"] { assert!(!DONE_RE.is_match(s), "{s}") }
        for s in ["continue", "Now you continue", "your turn", "carry on like that", "continue comme ça", "à toi", "prends la suite"] { assert!(GO_ON_RE.is_match(s), "{s}") }
        for s in ["continue the music", "continue the story of the fox"] { assert!(!GO_ON_RE.is_match(s), "{s}") }
        let n = |s: &str| AGAIN_RE.captures(s).map(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()));
        assert_eq!((n("do it again"), n("repeat that 5 times"), n("refais-le 3 fois"), n("do my homework")), (Some(None), Some(Some("5".into())), Some(Some("3".into())), None));
    }
}
