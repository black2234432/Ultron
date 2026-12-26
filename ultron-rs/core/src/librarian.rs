//! Part of Ultron (ultron.rs): "find me a 3D model of a dragon" in the chat. The catalogue and what can be asked: library.rs.
use super::*;
use crate::blender;
use crate::library::{self, Model, Want};
use crate::motion;
use crate::sculptor;
use crate::setup::{self, Kind, Part};
use crate::studio::{self, Opinion};
use std::time::Duration;

/// "another one" is about the model for this long.
const JUST: f64 = 15.0 * 60.0;
const MANY: usize = 12;
/// No file of the catalogue is bigger (bytes).
const MOST: u64 = 20_000_000;

struct Shown {
    at: f64,
    want: Want,
    found: Vec<Model>,
    /// which one is in Blender
    i: usize,
}

pub(super) struct Shelf {
    /// waits for the owner's yes: files may come from Hugging Face
    waiting: Mutex<Option<(f64, Want)>>,
    last: Mutex<Option<Shown>>,
    from: Mutex<String>,
}
impl Default for Shelf {
    fn default() -> Self {
        Self { waiting: Mutex::default(), last: Mutex::default(), from: Mutex::new(library::FROM.into()) }
    }
}
impl Shelf {
    /// Something else was made since.
    pub fn forget(&self) {
        *self.last.lock() = None;
    }
}

impl Ultron {
    /// Tests: another place for the files.
    pub fn set_library(&self, from: &str) {
        *self.shelf.from.lock() = from.into();
    }

    /// (reply, action)
    pub(super) fn library_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| Some((t(lang, en, fr).to_string(), "blender"));
        let waiting = self.shelf.waiting.lock().take().filter(|w| now() - w.0 < 180.0);
        if let Some((_, want)) = waiting {
            match hands::yes_or_no(text) {
                Some(true) => {
                    self.prefs.set("library", json!(true));
                    return self.library_start(want, 0, lang);
                }
                Some(false) => return say("Very well, sir. I won't download it.", "Très bien, monsieur. Je ne le télécharge pas."),
                None => {}
            }
        }
        let shown = self.shelf.last.lock().as_ref().filter(|l| now() - l.at < JUST).map(|l| (l.want.clone(), l.i, l.found.len()));
        if let Some((want, i, n)) = shown {
            match studio::opinion(text) {
                Some(Opinion::Good) => return say("I'm glad you like it, sir.", "Je suis ravi qu'il vous plaise, monsieur."),
                Some(_) if i + 1 < n => return self.library_start(want, i + 1, lang),
                Some(_) => return say("That was the last one I know, sir. I can sculpt one instead: ask me to make it.", "C'était le dernier que je connais, monsieur. Je peux en sculpter un : demandez-moi de le faire."),
                None => {}
            }
        }
        let want = library::ask(text)?;
        if sculptor::refused(&want.what) {
            return say("I won't look for that, sir.", "Je ne chercherai pas cela, monsieur.");
        }
        if !self.prefs.get_bool("library") {
            *self.shelf.waiting.lock() = Some((now(), want));
            return say("I know 45,000 3D models made by artists, sir. I search on this PC, but the file of the one I choose comes from Hugging Face, 1 to 15 MB: they see which file is downloaded, never what you said. Shall I do that, now and the next times? Say yes or no.",
                       "Je connais 45 000 modèles 3D faits par des artistes, monsieur. Je cherche sur ce PC, mais le fichier choisi vient de Hugging Face, 1 à 15 Mo : ils voient quel fichier est téléchargé, jamais ce que vous avez dit. Je le fais, maintenant et les prochaines fois ? Dites oui ou non.");
        }
        self.library_start(want, 0, lang)
    }

    fn library_start(&self, want: Want, i: usize, lang: &'static str) -> Option<(String, &'static str)> {
        if self.modeler.busy.load(Ordering::SeqCst) {
            return Some((t(lang, "I'm still working on the last one, sir. Say stop to cancel.", "Je travaille encore sur le précédent, monsieur. Dites stop pour annuler.").into(), "blender"));
        }
        let me = self.me.upgrade()?;
        self.in_background("library", lang, move || me.library_work(want, i, lang).unwrap_or_else(|said| said));
        Some((t(lang, "I'm looking in my library, sir.", "Je cherche dans ma bibliothèque, monsieur.").into(), "blender"))
    }

    /// Err: what to tell the owner instead.
    fn library_work(&self, want: Want, i: usize, lang: &'static str) -> Result<String, String> {
        let stopped = || if self.stopped() { Err(t(lang, "Cancelled, sir.", "Annulé, monsieur.").to_string()) } else { Ok(()) };
        let before = self.shelf.last.lock().take().filter(|_| i > 0).map(|l| l.found);
        let found = match before {
            Some(f) => f,
            None => {
                // the catalogue is in English (the brain on this PC translates, never an AI on the internet)
                let english = if lang == "fr" || !want.what.is_ascii() { self.brain.work(&sculptor::translate(&want.what)).and_then(|a| sculptor::translated(&a)) } else { None };
                let what = english.unwrap_or_else(|| want.what.clone());
                if sculptor::refused(&what) {
                    return Err(t(lang, "I won't look for that, sir.", "Je ne chercherai pas cela, monsieur.").into());
                }
                library::find(&what, want.moving, MANY)
            }
        };
        let Some(m) = found.get(i).cloned() else {
            return Err(ts(lang, format!("I have no 3D model of that in my library, sir. I can sculpt one: say \"make a 3D model of {}\".", want.what),
                format!("Je n'ai pas de modèle 3D de cela dans ma bibliothèque, monsieur. Je peux en sculpter un : dites « fais un modèle 3D de {} ».", want.what)));
        };
        stopped()?;
        let link = &self.modeler.link;
        let dir = link.dir().join("library");
        let file = m.file(&dir);
        if !library::whole(&file) {
            let part = Part { group: "library", label: m.name.clone(), url: m.url(&self.shelf.from.lock()), dest: file.clone(), mb: m.kb / 1000, kind: Kind::File, done_when: vec![file.clone()] };
            setup::fetch(&part, &mut |done, all| !self.stopped() && done.max(all) <= MOST).and_then(|_| if library::whole(&file) { Ok(()) } else {
                let _ = std::fs::remove_file(&file);
                Err("the file is damaged".into())
            }).map_err(|e| {
                if e == setup::STOPPED { return t(lang, "Cancelled, sir.", "Annulé, monsieur.").to_string() }
                self.store.log("3d", &format!("library: {}: {e}", m.id));
                ts(lang, format!("I couldn't download that model, sir: {e}."), format!("Je n'ai pas pu télécharger ce modèle, monsieur : {e}."))
            })?;
            // the artists are named beside their models
            use std::io::Write;
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("credits.txt")).and_then(|mut f| writeln!(f, "{}", m.source()));
        }
        stopped()?;
        self.store.log("3d", &format!("3D model from the library: {}", m.source()));
        self.blender_where();
        let name: String = m.name.chars().filter(|c| !c.is_control()).take(40).collect();
        let mover = want.motion.filter(|_| !m.animated);
        let sent = link.start().and_then(|new| {
            let mut actions = if new { vec![json!({"do": "fresh"})] } else { vec![] };
            actions.push(json!({"do": "bring", "path": file.to_string_lossy(), "name": name}));
            actions.extend(mover.map(|m| motion::action("last", Some(m))));
            actions.push(json!({"do": "view", "show": "material", "frame": true}));
            link.run(&actions, Duration::from_secs(90))
        });
        let (credit, at, more) = (m.credit(), file.display(), i + 1 < found.len());
        let moves = m.animated || mover.is_some();
        *self.shelf.last.lock() = Some(Shown { at: now(), want, found, i });
        self.carver.last.lock().take();
        self.easel.forget();
        let mut said = match sent {
            Ok(_) => ts(lang, format!("{credit} is in Blender, sir."), format!("{credit} est dans Blender, monsieur.")),
            Err(blender::Fail::NotFound) => {
                self.open(&file.to_string_lossy());
                ts(lang, format!("Here is {credit}, sir: {at}"), format!("Voici {credit}, monsieur : {at}"))
            }
            Err(e) => return Err(ts(lang, format!("I have {credit}, sir, but I couldn't put it in Blender: {} You can open it yourself: {at}", modeler::fail(&e, lang)),
                format!("J'ai {credit}, monsieur, mais je n'ai pas pu le mettre dans Blender : {} Vous pouvez l'ouvrir : {at}", modeler::fail(&e, lang)))),
        };
        if moves { said += t(lang, " It moves: say \"make a video of it\" to film it.", " Il bouge : dites « fais une vidéo » pour le filmer.") }
        if more { said += t(lang, " Say \"another one\" to see the next.", " Dites « un autre » pour voir le suivant.") }
        Ok(said)
    }
}
