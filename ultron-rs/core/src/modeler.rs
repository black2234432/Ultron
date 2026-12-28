//! Part of Ultron (ultron.rs): Blender in the chat. What can be done and how it is checked: blender.rs.
use super::*;
use crate::blender::{self, Ask, Fail, Link};
use std::time::Duration;

/// How long "make it bigger" still means Blender.
const TALK: f64 = 5.0 * 60.0;

pub(super) struct Modeler {
    pub link: Link,
    /// the last time something was said about Blender; 0: something else came after
    last: Mutex<f64>,
    pub(super) busy: AtomicBool,
    pub(super) cancel: crate::sculptor::Stop,
    /// what the long job is ("video", "picture", "model", "library", "blender") and since when: the face in the bar shows it
    doing: Mutex<(&'static str, f64)>,
    /// the first answer is in the chat: the result may follow
    pub said: AtomicBool,
}
impl Modeler {
    pub fn new(root: &Path) -> Self {
        Self { link: Link::new(root.join("data").join("blender")), last: Mutex::new(0.0), busy: AtomicBool::new(false), cancel: Default::default(), doing: Mutex::new(("", 0.0)), said: AtomicBool::new(true) }
    }
    /// Blender was what we just talked about.
    pub fn recent(&self) -> bool {
        now() - *self.last.lock() < TALK
    }
    /// What an answer was about, for the next sentence.
    pub fn follows(&self, action: Option<&str>) {
        match action {
            Some(a) if a.starts_with("blender") => *self.last.lock() = now(),
            _ => *self.last.lock() = 0.0,
        }
        self.said.store(true, Ordering::SeqCst);
    }
}

struct Busy<'a>(&'a Modeler);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl Ultron {
    /// Tests put a pretend Blender here.
    pub fn blender(&self) -> &Link {
        &self.modeler.link
    }

    /// "in Blender, add a red cube", "make a small house in Blender", then "make it bigger", "undo". (reply, action)
    pub(super) fn blender_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let m = &self.modeler;
        let busy = m.busy.load(Ordering::SeqCst);
        if busy && hands::is_stop(text) {
            m.cancel.0.store(true, Ordering::SeqCst);
            return Some((t(lang, "I stop there, sir.", "Je m'arrête là, monsieur.").into(), "blender"));
        }
        let recent = m.recent();
        let ask = blender::ask(text, recent, &m.link.names.lock())?;
        if busy {
            return Some((t(lang, "I'm still working in Blender, sir. Say stop to cancel.", "Je travaille encore dans Blender, monsieur. Dites stop pour annuler.").into(), "blender"));
        }
        if let Ask::Think(task) = &ask {
            if let Some(x) = self.sculpt_instead(task) {
                return Some(self.sculpt_start(x, lang));
            }
        }
        // quick things in an open Blender are answered at once
        if let Ask::Do(a) = &ask {
            if m.link.alive() && !a.iter().any(|a| matches!(a["do"].as_str(), Some("render" | "film" | "export"))) {
                return Some((self.blender_do(a.clone(), false, lang, Duration::from_secs(12)).unwrap_or_else(|e| fail(&e, lang)), "blender"));
            }
        }
        if let Ask::Think(_) = &ask {
            if self.brain.next_cloud().is_none() && !self.brain.usable() {
                return Some((t(lang, "I need my brain to work that out, sir, and it isn't ready yet. Simple orders such as \"add a red cube in Blender\" work without it.",
                    "J'ai besoin de mon cerveau pour cela, monsieur, et il n'est pas encore prêt. Les ordres simples comme « ajoute un cube rouge dans Blender » marchent sans lui.").into(), "blender"));
            }
        }
        let me = self.me.upgrade()?;
        let first = match &ask {
            Ask::Open => t(lang, "Opening Blender, sir.", "J'ouvre Blender, monsieur."),
            Ask::Think(_) if self.brain.next_cloud().is_none() => t(lang, "I'm working on it with the brain on this PC, sir. It can take a few minutes.", "J'y travaille avec le cerveau de ce PC, monsieur. Cela peut prendre quelques minutes."),
            Ask::Do(a) if a.iter().any(|a| a["do"] == "film") => t(lang, "Filming it, sir. It takes a few minutes.", "Je le filme, monsieur. Cela prend quelques minutes."),
            Ask::Do(a) if a.iter().any(|a| a["do"] == "render") => t(lang, "Rendering, sir. I'll show you the picture.", "Je lance le rendu, monsieur. Je vous montrerai l'image."),
            _ => t(lang, "Right away, sir.", "Tout de suite, monsieur."),
        };
        self.in_background("blender", lang, move || me.blender_work(ask, lang).unwrap_or_else(|e| fail(&e, lang)));
        Some((first.into(), "blender"))
    }

    /// One long job at a time: "stop" cancels it, and its result comes in the chat, by voice or on the phone.
    pub(super) fn in_background(&self, what: &'static str, lang: &'static str, work: impl FnOnce() -> String + Send + 'static) {
        let Some(me) = self.me.upgrade() else { return };
        let turn = from_phone_now().then(|| self.phone.this_turn());
        let m = &self.modeler;
        *m.doing.lock() = (what, now());
        m.busy.store(true, Ordering::SeqCst);
        m.cancel.0.store(false, Ordering::SeqCst);
        m.said.store(false, Ordering::SeqCst);
        let spawned = std::thread::Builder::new().name("blender".into()).spawn(move || {
            let msg = {
                let _busy = Busy(&me.modeler);
                work()
            };
            for _ in 0..500 {
                if me.modeler.said.load(Ordering::SeqCst) { break }
                std::thread::sleep(Duration::from_millis(10));
            }
            me.store.add_message("ultron", &msg, "system", Some("blender"), lang);
            *me.modeler.last.lock() = now();
            if let Some(turn) = turn {
                me.phone.wait_for_reply(turn);
                me.phone.notify(&msg);
            } else {
                me.push_event(json!({"type": "pc", "text": msg, "lang": lang}));
            }
        });
        if spawned.is_err() {
            m.busy.store(false, Ordering::SeqCst);
        }
    }

    /// The long job Ultron is on, for the face in the bar: {"what", "seconds"}, and "percent" of a download. Null: none.
    pub(super) fn working(&self) -> Value {
        let (what, since) = *self.modeler.doing.lock();
        let seconds = (now() - since).max(0.0).round();
        if let Some(since) = *self.coding.since.lock() {
            json!({"what": "coding", "seconds": (now() - since).max(0.0).round()})
        } else if let Some(app) = self.opening.doing() {
            json!({"what": "opening", "app": app})
        } else if self.setup_busy.load(Ordering::SeqCst) {
            json!({"what": "download", "percent": self.setup.get()["percent"]})
        } else if self.modeler.busy.load(Ordering::SeqCst) {
            json!({"what": what, "seconds": seconds})
        } else if self.designing.load(Ordering::SeqCst) {
            json!({"what": "design"})
        } else {
            Value::Null
        }
    }

    pub(super) fn stopped(&self) -> bool {
        self.modeler.cancel.now() || self.barred()
    }

    /// Where Blender is: config\apps.yaml, else the Start menu's shortcut, else the usual folders.
    pub(super) fn blender_where(&self) {
        *self.modeler.link.path.lock() = self.find_app("blender").and_then(|(a, _)| a.get("open")?.as_str().map(PathBuf::from)).filter(|p| p.is_file())
            .or_else(|| blender::exe_in_shortcut(&std::fs::read(start_menu("blender")?.1).ok()?));
    }

    fn blender_work(&self, ask: Ask, lang: &'static str) -> Result<String, Fail> {
        let link = &self.modeler.link;
        self.blender_where();
        let fresh = match link.start() {
            Err(Fail::NotLinked) if ask == Ask::Open => return Ok(t(lang, "Blender is already open, sir, but I didn't open it, so I can't work in it. Save, close it, and ask me again to open it.",
                "Blender est déjà ouvert, monsieur, mais pas par moi : je ne peux pas y travailler. Enregistrez, fermez-le, puis redemandez-moi de l'ouvrir.").into()),
            r => r?,
        };
        self.store.log("app", "Blender");
        let (mut actions, built) = match ask {
            Ask::Open => return Ok(if fresh { t(lang, "Blender is open, sir. Tell me what to make.", "Blender est ouvert, monsieur. Dites-moi quoi faire.") }
                                   else { t(lang, "Blender is already open, sir, and I'm connected to it.", "Blender est déjà ouvert, monsieur, et j'y suis connecté.") }.into()),
            Ask::Do(a) => (a, false),
            Ask::Think(task) => match self.blender_think(&task, fresh, lang)? { Ok(a) => (a, true), Err(said) => return Ok(said) },
        };
        if self.stopped() {
            return Ok(t(lang, "Cancelled, sir. I changed nothing in Blender.", "Annulé, monsieur. Je n'ai rien changé dans Blender.").into());
        }
        if fresh && matches!(actions[0]["do"].as_str(), Some("add" | "build")) {
            actions.insert(0, json!({"do": "fresh"}));
        }
        self.blender_do(actions, built, lang, Duration::from_secs(1800))
    }

    /// An AI turns the request into actions. Ok(Err(..)): what to tell the owner instead.
    pub(super) fn blender_think(&self, task: &str, fresh: bool, lang: &str) -> Result<Result<Vec<Value>, String>, Fail> {
        let scene = if fresh { json!({"objects": []}) } else { self.modeler.link.run(&[json!({"do": "info"})], Duration::from_secs(20))?["scene"].clone() };
        let mut wrong: Option<(String, String)> = None;
        let mut local = false;
        for _ in 0..2 {
            let ask = |small| blender::messages(task, &scene, small, wrong.as_ref().map(|(a, w)| (a.as_str(), w.as_str())));
            let answer = self.brain.ask_clouds(&ask(false), blender::ANSWER_TOKENS).or_else(|| {
                local = true;
                self.brain.work(&ask(true))
            });
            let Some(answer) = answer else { break };
            if self.stopped() { break }
            match blender::from_answer(&answer, task) {
                Ok(r) => {
                    if local { self.brain.warm() }
                    return Ok(r.map_err(|why| ts(lang, format!("I can't do that in Blender, sir: {why}"), format!("Je ne peux pas faire cela dans Blender, monsieur : {why}"))));
                }
                Err(why) => {
                    println!("[blender] the answer can't be used: {why}");
                    wrong = Some((answer, why));
                }
            }
        }
        if local { self.brain.warm() }
        if self.stopped() { return Ok(Ok(vec![])) }
        Ok(Err(t(lang, "I didn't find how to build that, sir, so I changed nothing. Ask me for it in smaller steps.",
            "Je n'ai pas trouvé comment construire cela, monsieur ; je n'ai rien changé. Demandez-le-moi par petites étapes.").into()))
    }

    /// Sends the actions, and says what came of them.
    fn blender_do(&self, mut actions: Vec<Value>, built: bool, lang: &str, wait: Duration) -> Result<String, Fail> {
        let link = &self.modeler.link;
        let (mut picture, mut film, mut export) = (None, None, None);
        for a in &mut actions {
            let what = a["do"].as_str().unwrap_or("").to_string();
            let path = match what.as_str() {
                "render" => picture.insert(link.file("renders", "png")).clone(),
                "film" => film.insert(link.file("renders", "mp4")).clone(),
                "export" => export.insert(link.file("exports", a["as"].as_str().unwrap_or("glb"))).clone(),
                "save" => link.file("scenes", "blend"),
                _ => continue,
            };
            a["path"] = json!(path.to_string_lossy());
        }
        let saves = actions.iter().any(|a| a["do"] == "save");
        let one = actions.last().and_then(|a| a["do"].as_str()).unwrap_or("").to_string();
        if built && !actions.iter().any(|a| a["do"] == "view") {
            actions.push(json!({"do": "view", "frame": true}));
        }
        let r = link.run(&actions, wait)?;
        let mut said: Vec<String> = vec![];
        if let Some(p) = &picture {
            self.open(&p.to_string_lossy());
            said.push(t(lang, "The picture is ready, sir.", "L'image est prête, monsieur.").into());
        }
        if let Some(p) = &film {
            self.open(&p.to_string_lossy());
            said.push(ts(lang, format!("The video is ready, sir: {}", p.display()), format!("La vidéo est prête, monsieur : {}", p.display())));
        }
        if let Some(p) = &export {
            said.push(ts(lang, format!("Exported to {}, sir.", p.display()), format!("Exporté dans {}, monsieur.", p.display())));
        }
        if saves {
            let p = r["saved"].as_str().unwrap_or("");
            said.push(ts(lang, format!("Your scene is saved in {p}, sir."), format!("Votre scène est enregistrée dans {p}, monsieur.")));
        }
        if said.is_empty() {
            let names: Vec<&str> = r["scene"]["objects"].as_array().into_iter().flatten().filter_map(|o| o["name"].as_str()).collect();
            said.push(match one.as_str() {
                "info" if names.is_empty() => t(lang, "The scene is empty, sir.", "La scène est vide, monsieur.").into(),
                "info" => ts(lang, format!("There are {} objects, sir: {}.", r["scene"]["count"], names.join(", ")), format!("Il y a {} objets, monsieur : {}.", r["scene"]["count"], names.join(", "))),
                "undo" => t(lang, "I went back one step in Blender, sir.", "Je suis revenu une étape en arrière dans Blender, monsieur.").into(),
                "redo" => t(lang, "It's back, sir.", "C'est rétabli, monsieur.").into(),
                _ if built => t(lang, "It's in Blender, sir. Tell me what to change, or say undo.", "C'est dans Blender, monsieur. Dites-moi quoi changer, ou dites annule.").into(),
                _ => t(lang, "Done in Blender, sir.", "C'est fait dans Blender, monsieur.").into(),
            });
        }
        Ok(said.join(" "))
    }
}

pub(super) fn fail(e: &Fail, lang: &str) -> String {
    match e {
        Fail::NotFound => t(lang, "I can't find Blender on this PC, sir. Install it from blender.org, or write where it is in config/apps.yaml.",
            "Je ne trouve pas Blender sur ce PC, monsieur. Installez-le depuis blender.org, ou indiquez son emplacement dans config/apps.yaml.").into(),
        Fail::NotLinked => t(lang, "Blender is open, sir, but I didn't open it, so I can't work in it. Save, close it, and ask me again: I'll open it myself.",
            "Blender est ouvert, monsieur, mais pas par moi : je ne peux pas y travailler. Enregistrez, fermez-le et redemandez-moi : je l'ouvrirai moi-même.").into(),
        Fail::Slow => t(lang, "Blender doesn't answer, sir. It may be busy.", "Blender ne répond pas, monsieur. Il est peut-être occupé.").into(),
        Fail::Closed => t(lang, "Blender was closed, sir.", "Blender a été fermé, monsieur.").into(),
        Fail::Said(why) => ts(lang, format!("Blender couldn't do that, sir, so I left everything as it was: {why}"), format!("Blender n'a pas pu le faire, monsieur ; j'ai tout laissé comme avant : {why}")),
    }
}
