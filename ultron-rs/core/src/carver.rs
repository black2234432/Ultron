//! Part of Ultron (ultron.rs): "make a 3D model of a dragon", "turn a photo into 3D" in the chat. What can be asked and
//! the 3D files: sculptor.rs. The models themselves: voice/src/sculptor.rs.
use super::*;
use crate::blender;
use crate::motion;
use crate::sculptor::{self, Maker, Order, Want};
use std::time::Duration;

type PhotoPicker = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

#[derive(Default)]
pub(super) struct Carver {
    maker: Mutex<Option<Maker>>,
    picker: Mutex<Option<Arc<PhotoPicker>>>,
    /// waits for the owner's yes to the download
    waiting: Mutex<Option<(f64, Order)>>,
}

/// The brain and the sculptor together need more than this (GB): the brain rests meanwhile.
const ROOM: f64 = 12.0;

impl Ultron {
    pub fn set_sculptor(&self, f: Maker) {
        *self.carver.maker.lock() = Some(f);
    }
    pub fn set_photo_picker(&self, f: PhotoPicker) {
        *self.carver.picker.lock() = Some(Arc::new(f));
    }

    /// (reply, action)
    pub(super) fn sculpt_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let waiting = self.carver.waiting.lock().take().filter(|w| now() - w.0 < 180.0);
        if let Some((_, order)) = waiting {
            match hands::yes_or_no(text) {
                Some(true) => return Some(self.sculpt_go(order, lang)),
                Some(false) => return Some((t(lang, "Very well, sir. I won't download it.", "Très bien, monsieur. Je ne le télécharge pas.").into(), "blender")),
                None => {} // about something else: the question is dropped
            }
        }
        self.carver.maker.lock().as_ref()?;
        Some(self.sculpt_start(sculptor::ask(text)?, lang))
    }

    /// "a figurine of my dog would be nice": the brain on this PC says whether it is for the sculptor.
    pub(super) fn sculpt_guess(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        self.carver.maker.lock().as_ref()?;
        if !sculptor::maybe(text) || self.brain.status() != "ready" {
            return None;
        }
        let answer = self.brain.work(&sculptor::choose(text));
        let me = self.me.upgrade()?;
        std::thread::Builder::new().name("brain-warm".into()).spawn(move || me.brain.warm()).ok();
        Some(self.sculpt_start(Order { want: Want::Words(sculptor::chosen(&answer?)?), blender: false, motion: motion::split(text).1 }, lang))
    }

    /// "make a dragon in Blender": better than an AI putting cubes together, once the sculptor is downloaded.
    pub(super) fn sculpt_instead(&self, task: &str) -> Option<Order> {
        self.carver.maker.lock().as_ref()?;
        let (task, motion) = motion::split(task);
        let x = sculptor::one_thing(&task)?;
        sculptor::missing(&self.root, true).is_empty().then_some(Order { want: Want::Words(x), blender: true, motion })
    }

    pub(super) fn sculpt_start(&self, order: Order, lang: &'static str) -> (String, &'static str) {
        if self.modeler.busy.load(Ordering::SeqCst) {
            return (t(lang, "I'm still working on the last one, sir. Say stop to cancel.", "Je travaille encore sur le précédent, monsieur. Dites stop pour annuler.").into(), "blender");
        }
        if matches!(&order.want, Want::Words(w) if sculptor::refused(w)) {
            return (t(lang, "I won't make that, sir.", "Je ne ferai pas cela, monsieur.").into(), "blender");
        }
        let mb: u64 = sculptor::missing(&self.root, matches!(order.want, Want::Words(_))).iter().map(|p| p.mb).sum();
        if mb == 0 {
            return self.sculpt_go(order, lang);
        }
        *self.carver.waiting.lock() = Some((now(), order));
        let gb = format!("{:.1}", mb as f64 / 1000.0);
        (ts(lang, format!("I need my sculptor for that, sir: {gb} GB to download from Hugging Face, only once. After that it works on this PC, without the internet. Shall I download it? Say yes or no."),
            format!("Il me faut mon sculpteur pour cela, monsieur : {} Go à télécharger depuis Hugging Face, une seule fois. Ensuite il travaille sur ce PC, sans internet. Je le télécharge ? Dites oui ou non.", gb.replace('.', ","))), "blender")
    }

    fn sculpt_go(&self, order: Order, lang: &'static str) -> (String, &'static str) {
        let photo = matches!(&order.want, Want::Photo(p) if p.as_os_str().is_empty());
        if photo && from_phone_now() {
            return (t(lang, "Ask me on the PC, sir: you'll choose the photo there.", "Demandez-le-moi sur le PC, monsieur : vous y choisirez la photo.").into(), "blender");
        }
        let get = !sculptor::missing(&self.root, matches!(order.want, Want::Words(_))).is_empty();
        if get && self.setup_busy.load(Ordering::SeqCst) {
            return (t(lang, "I'm already downloading something, sir. Ask me again when it's done.", "Je télécharge déjà quelque chose, monsieur. Redemandez-moi quand ce sera fini.").into(), "blender");
        }
        let Some(me) = self.me.upgrade() else { return (String::new(), "blender") };
        self.in_background(lang, move || me.sculpt_work(order, lang).unwrap_or_else(|said| said));
        (match (get, photo) {
            (true, _) => t(lang, "I'm downloading my sculptor, sir. I'll start on your model as soon as it's here.", "Je télécharge mon sculpteur, monsieur. Je commencerai votre modèle dès qu'il sera là."),
            (_, true) => t(lang, "Choose the photo, sir. One thing, seen whole, works best.", "Choisissez la photo, monsieur. Un seul objet, vu en entier, donne le meilleur résultat."),
            _ => t(lang, "I'm sculpting it, sir. It takes a minute or two.", "Je le sculpte, monsieur. Cela prend une minute ou deux."),
        }.into(), "blender")
    }

    /// Err: what to tell the owner instead.
    fn sculpt_work(&self, order: Order, lang: &'static str) -> Result<String, String> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        let stopped = || if self.stopped() { Err(say("Cancelled, sir.", "Annulé, monsieur.")) } else { Ok(()) };
        let mut want = order.want;
        let todo = sculptor::missing(&self.root, matches!(want, Want::Words(_)));
        if !todo.is_empty() {
            if self.setup_busy.swap(true, Ordering::SeqCst) {
                return Err(say("I'm already downloading something, sir. Ask me again when it's done.", "Je télécharge déjà quelque chose, monsieur. Redemandez-moi quand ce sera fini."));
            }
            let r = setup::run(&todo, &self.setup);
            self.setup_busy.store(false, Ordering::SeqCst);
            r.map_err(|e| {
                self.store.log("setup", &format!("download failed: the sculptor: {e}"));
                ts(lang, format!("I couldn't download my sculptor, sir: {e}. Ask me again and I'll pick up where I stopped."),
                   format!("Je n'ai pas pu télécharger mon sculpteur, monsieur : {e}. Redemandez-moi et je reprendrai où j'en étais."))
            })?;
        }
        stopped()?;
        let name = match &mut want {
            Want::Photo(p) => {
                if p.as_os_str().is_empty() {
                    let picker = self.carver.picker.lock().clone();
                    let Some(pick) = picker else { return Err(say("I can only let you choose a photo on Windows, sir. Tell me where it is instead.", "Je ne peux vous laisser choisir une photo que sous Windows, monsieur. Dites-moi plutôt où elle est.")) };
                    *p = pick().ok_or_else(|| say("No photo, then, sir.", "Pas de photo, donc, monsieur."))?;
                }
                if !p.is_file() {
                    return Err(say("I can't find that photo, sir.", "Je ne trouve pas cette photo, monsieur."));
                }
                p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Want::Words(w) => {
                let name = w.clone();
                // the painter only knows English (the brain on this PC translates, never an AI on the internet)
                if lang == "fr" || !w.is_ascii() {
                    if let Some(x) = self.brain.work(&sculptor::translate(w)).and_then(|a| sculptor::translated(&a)) { *w = x }
                }
                if sculptor::refused(w) {
                    return Err(say("I won't make that, sir.", "Je ne ferai pas cela, monsieur."));
                }
                *w = motion::pose(w, order.motion);
                name
            }
        };
        stopped()?;
        let maker = self.carver.maker.lock().clone().ok_or("no sculptor")?;
        let link = &self.modeler.link;
        let (file, picture) = (link.file("models", "glb"), link.file("models", "png"));
        let rested = Specs::detect().ram_gb < ROOM && self.brain.rest();
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| maker(&sculptor::dir(&self.root), &want, &picture, self.brain.threads(), &self.modeler.cancel)));
        if rested {
            if let Some(me) = self.me.upgrade() {
                std::thread::Builder::new().name("brain-load".into()).spawn(move || me.brain.wake()).ok();
            }
        } else {
            self.brain.warm();
        }
        stopped()?;
        let mesh = made.unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped by itself"))).map_err(|e| {
            self.store.log("3d", &format!("no model: {e:#}"));
            ts(lang, format!("I couldn't make that model, sir: {e:#}."), format!("Je n'ai pas pu faire ce modèle, monsieur : {e:#}."))
        })?;
        std::fs::write(&file, mesh.glb()).map_err(|e| ts(lang, format!("I couldn't save the model, sir: {e}"), format!("Je n'ai pas pu enregistrer le modèle, monsieur : {e}")))?;
        self.store.log("3d", &format!("3D model: {name}"));
        // into Blender when it is there; else the file is opened by what Windows opens 3D files with
        let raw = link.dir().join("model.mesh");
        self.blender_where();
        let sent = std::fs::write(&raw, mesh.raw()).map_err(|e| blender::Fail::Said(e.to_string())).and_then(|_| {
            let mut actions = if link.start()? { vec![json!({"do": "fresh"})] } else { vec![] };
            actions.push(sculptor::action(&raw, &name));
            actions.extend(order.motion.map(|m| motion::action("last", Some(m))));
            actions.push(json!({"do": "view", "show": "material", "frame": true}));
            link.run(&actions, Duration::from_secs(90))
        });
        let _ = std::fs::remove_file(&raw);
        let at = file.display();
        Ok(match sent {
            Ok(_) if order.motion.is_some() => ts(lang, format!("Your model is in Blender and it moves, sir. Say \"make a video of it\" to film it. The model is saved: {at}"),
                format!("Votre modèle est dans Blender et il bouge, monsieur. Dites « fais une vidéo » pour le filmer. Le modèle est enregistré : {at}")),
            Ok(_) => ts(lang, format!("Your model is in Blender, sir. I also saved it: {at}"), format!("Votre modèle est dans Blender, monsieur. Je l'ai aussi enregistré : {at}")),
            Err(blender::Fail::NotFound) if !order.blender => {
                self.open(&file.to_string_lossy());
                if order.motion.is_some() {
                    ts(lang, format!("Your model is ready, sir, but I need Blender to make it move: {at}"), format!("Votre modèle est prêt, monsieur, mais il me faut Blender pour le faire bouger : {at}"))
                } else {
                    ts(lang, format!("Your model is ready, sir: {at}"), format!("Votre modèle est prêt, monsieur : {at}"))
                }
            }
            Err(e) => {
                println!("[sculptor] not in Blender: {e:?}");
                ts(lang, format!("Your model is ready, sir, but I couldn't put it in Blender: {} You can open it yourself: {at}", modeler::fail(&e, lang)),
                   format!("Votre modèle est prêt, monsieur, mais je n'ai pas pu le mettre dans Blender : {} Vous pouvez l'ouvrir : {at}", modeler::fail(&e, lang)))
            }
        })
    }
}
