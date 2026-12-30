//! Part of Ultron (ultron.rs): "make a 3D model of a dragon", "turn a photo into 3D" in the chat. What can be asked and
//! the 3D files: sculptor.rs. The models themselves: voice/src/sculptor.rs.
use super::*;
use crate::blender;
use crate::motion;
use crate::sculptor::{self, Maker, Mesh, Order, Stop, Want};
use crate::studio::{self, Artist, Opinion, Studio, Try, LOOKS};
use std::time::Duration;

type PhotoPicker = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

pub(super) struct Carver {
    pub(super) maker: Mutex<Option<Maker>>,
    picker: Mutex<Option<Arc<PhotoPicker>>>,
    /// waits for the owner's yes to the download
    waiting: Mutex<Option<(f64, Order)>>,
    artist: Mutex<Option<Arc<dyn Artist>>>,
    pub studio: Studio,
    /// the last model made: (when, which)
    pub(super) last: Mutex<Option<(f64, i64)>>,
    /// practice stops: the owner is here
    pub pause: Stop,
    /// one at a time at the models: a model for the owner, or practice
    pub(super) desk: Mutex<()>,
}
impl Carver {
    pub fn new(root: &Path) -> anyhow::Result<Self> {
        Ok(Self { maker: Mutex::default(), picker: Mutex::default(), waiting: Mutex::default(), artist: Mutex::default(), studio: Studio::open(&root.join("data"))?,
                  last: Mutex::default(), pause: Stop::default(), desk: Mutex::default() })
    }
}

/// "I like it" is about the model for this long.
const JUST: f64 = 15.0 * 60.0;

/// A model, and where it came from.
struct Made {
    mesh: Mesh,
    /// what the painter was told (nothing: a photo) and the look
    words: String,
    look: usize,
    /// it was already there
    old: Option<i64>,
}

/// The brain and the sculptor together need more than this (GB): the brain rests meanwhile.
const ROOM: f64 = 12.0;

impl Ultron {
    pub fn set_sculptor(&self, f: Maker) {
        *self.carver.maker.lock() = Some(f);
    }
    pub fn set_artist(&self, f: Arc<dyn Artist>) {
        *self.carver.artist.lock() = Some(f);
    }
    /// What was made and the photos that were given.
    pub fn studio(&self) -> &Studio {
        &self.carver.studio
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
                Some(false) if order.another => return Some((t(lang, "Very well, sir. I'll remember your taste.", "Très bien, monsieur. Je me souviendrai de vos goûts.").into(), "blender")),
                Some(false) => return Some((t(lang, "Very well, sir. I won't download it.", "Très bien, monsieur. Je ne le télécharge pas.").into(), "blender")),
                None => {} // about something else: the question is dropped
            }
        }
        self.carver.maker.lock().as_ref()?;
        if let Some(r) = self.sculpt_opinion(text, lang) {
            return Some(r);
        }
        // "make the same dragon again", when there is one ("make my dragon fly" is for the one in Blender)
        let again = || {
            let (task, motion) = motion::split(blender::without_blender(text).trim());
            let x = studio::again(&task).filter(|_| motion::existing(text).is_none())?;
            self.carver.studio.named(&x)?;
            Some(Order { want: Want::Words(format!("my {x}")), blender: false, motion, another: false })
        };
        Some(self.sculpt_start(sculptor::ask(text).or_else(again)?, lang))
    }

    /// "a figurine of my dog would be nice": the brain on this PC says whether it is for the sculptor.
    pub(super) fn sculpt_guess(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        self.carver.maker.lock().as_ref()?;
        if !sculptor::maybe(text) || !self.brain.usable() {
            return None;
        }
        let answer = self.brain.work(&sculptor::choose(text));
        let me = self.me.upgrade()?;
        std::thread::Builder::new().name("brain-warm".into()).spawn(move || me.brain.warm()).ok();
        Some(self.sculpt_start(Order { want: Want::Words(sculptor::chosen(&answer?)?), blender: false, motion: motion::split(text).1, another: false }, lang))
    }

    /// "make a dragon in Blender": better than an AI putting cubes together, once the sculptor is downloaded.
    pub(super) fn sculpt_instead(&self, task: &str) -> Option<Order> {
        self.carver.maker.lock().as_ref()?;
        let (task, motion) = motion::split(task);
        let x = sculptor::one_thing(&task)?;
        sculptor::missing(&self.root, true).is_empty().then_some(Order { want: Want::Words(x), blender: true, motion, another: false })
    }

    /// "I like it", "I don't like it", "another one", just after a model.
    fn sculpt_opinion(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let id = self.carver.last.lock().filter(|l| now() - l.0 < JUST)?.1;
        let what = studio::opinion(text)?;
        let w = self.carver.studio.get(id)?;
        let another = Order { want: Want::Words(w.name.clone()), blender: false, motion: None, another: true };
        Some((match what {
            Opinion::Another if !w.words.is_empty() => return Some(self.sculpt_start(another, lang)),
            Opinion::Another => return None,
            Opinion::Good => {
                self.carver.studio.like(id, 1);
                t(lang, "Thank you, sir. I'll remember what you like for the next ones.", "Merci, monsieur. Je me souviendrai de ce que vous aimez pour les prochains.")
            }
            Opinion::Bad => {
                self.carver.studio.like(id, -1);
                if w.words.is_empty() {
                    t(lang, "Noted, sir. Another photo may work better: the whole thing, seen a little from the side.", "C'est noté, monsieur. Une autre photo ira peut-être mieux : l'objet entier, vu un peu de côté.")
                } else {
                    *self.carver.waiting.lock() = Some((now(), another));
                    t(lang, "Noted, sir. I'll avoid that look. Shall I try another one? Say yes or no.", "C'est noté, monsieur. J'éviterai ce style. J'en essaie un autre ? Dites oui ou non.")
                }
            }
        }.into(), "blender"))
    }

    pub(super) fn sculpt_start(&self, order: Order, lang: &'static str) -> (String, &'static str) {
        if self.modeler.busy.load(Ordering::SeqCst) {
            return (t(lang, "I'm still working on the last one, sir. Say stop to cancel.", "Je travaille encore sur le précédent, monsieur. Dites stop pour annuler.").into(), "blender");
        }
        if matches!(&order.want, Want::Words(w) if sculptor::refused(w)) {
            return (t(lang, "I won't make that, sir.", "Je ne ferai pas cela, monsieur.").into(), "blender");
        }
        if let Some(no) = self.not_now(lang) { return (no, "blender") }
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
        if let Some(no) = self.not_now(lang) { return (no, "blender") }
        let get = !sculptor::missing(&self.root, matches!(order.want, Want::Words(_))).is_empty();
        if get && self.setup_busy.load(Ordering::SeqCst) {
            return (t(lang, "I'm already downloading something, sir. Ask me again when it's done.", "Je télécharge déjà quelque chose, monsieur. Redemandez-moi quand ce sera fini.").into(), "blender");
        }
        let Some(me) = self.me.upgrade() else { return (String::new(), "blender") };
        self.in_background("model", lang, move || me.sculpt_work(order, lang).unwrap_or_else(|said| said));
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
        let (mut old, mut show) = (None, None);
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
                    let Some(pick) = picker else { return Err(say("I can't show you a window to choose a photo, sir. Tell me where it is instead.", "Je ne peux pas vous montrer de fenêtre pour choisir une photo, monsieur. Dites-moi plutôt où elle est.")) };
                    *p = pick().ok_or_else(|| say("No photo, then, sir.", "Pas de photo, donc, monsieur."))?;
                }
                if !p.is_file() {
                    return Err(say("I can't find that photo, sir.", "Je ne trouve pas cette photo, monsieur."));
                }
                p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Want::Words(w) => {
                // "my cat", "the same dragon": by its name, else by what is on the photos he has
                let wanted = studio::mine(w).map(String::from);
                let name = wanted.clone().unwrap_or_else(|| w.clone());
                old = wanted.as_ref().and_then(|x| self.carver.studio.named(x));
                *w = name.clone();
                if old.is_none() {
                    // the painter only knows English (the brain on this PC translates, never an AI on the internet)
                    if lang == "fr" || !w.is_ascii() {
                        if let Some(x) = self.brain.work(&sculptor::translate(w)).and_then(|a| sculptor::translated(&a)) { *w = x }
                    }
                    if sculptor::refused(w) {
                        return Err(say("I won't make that, sir.", "Je ne ferai pas cela, monsieur."));
                    }
                    show = wanted.is_some().then(|| w.clone());
                    *w = motion::pose(w, order.motion);
                }
                name
            }
        };
        stopped()?;
        let maker = self.carver.maker.lock().clone().ok_or("no sculptor")?;
        let link = &self.modeler.link;
        let (file, picture) = (link.file("models", "glb"), link.file("models", "png"));
        let _desk = self.carver.desk.lock();
        let rested = Specs::detect().ram_gb < ROOM && self.brain.rest();
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.sculpt_make(&maker, want, old, show, order.another, &picture)));
        self.sculpt_wake(rested);
        stopped()?;
        let made = made.unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped by itself"))).map_err(|e| {
            self.store.log("3d", &format!("no model: {e:#}"));
            ts(lang, format!("I couldn't make that model, sir: {e:#}."), format!("Je n'ai pas pu faire ce modèle, monsieur : {e:#}."))
        })?;
        let mesh = &made.mesh;
        std::fs::write(&file, mesh.glb()).map_err(|e| ts(lang, format!("I couldn't save the model, sir: {e}"), format!("Je n'ai pas pu enregistrer le modèle, monsieur : {e}")))?;
        let learns = self.carver.artist.lock().is_some();
        if learns {
            let id = made.old.or_else(|| self.carver.studio.add(&name, &made.words, made.look, &picture, Some(&mesh.raw()), None));
            *self.carver.last.lock() = id.map(|id| (now(), id));
        }
        self.shelf.forget();
        self.easel.forget();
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
        self.sculpt_look();
        let at = file.display();
        let done = match sent {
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
        };
        Ok(if learns && made.old.is_none() { format!("{done}{}", t(lang, "\nDo you like it? I learn from your answer.", "\nVous plaît-il ? J'apprends de votre réponse.")) } else { done })
    }

    fn sculpt_make(&self, maker: &Maker, mut want: Want, mut old: Option<studio::Work>, show: Option<String>, another: bool, picture: &Path) -> anyhow::Result<Made> {
        let (dir, threads, stop, st) = (sculptor::dir(&self.root), crate::calm::threads(self.brain.threads()), &self.modeler.cancel, &self.carver.studio);
        let artist = self.carver.artist.lock().clone();
        if let (Some(a), Some(x), None) = (&artist, show, &old) {
            self.sculpt_look();
            old = a.read(&dir, &x, threads).ok().and_then(|r| st.shown(&r));
        }
        if let Some(w) = old {
            std::fs::copy(st.picture(w.id), picture)?;
            // the model itself is there: nothing to work out
            if let Some(mesh) = std::fs::read(st.mesh(w.id)).ok().and_then(|b| Mesh::from_raw(&b)) {
                return Ok(Made { mesh, words: w.words, look: w.look, old: Some(w.id) });
            }
            let mesh = maker(&dir, &Want::Photo(st.picture(w.id)), picture, threads, stop)?;
            return Ok(Made { mesh, words: w.words, look: w.look, old: None });
        }
        let (mut words, mut look) = (String::new(), 0);
        if let (Want::Words(w), Some(a)) = (&want, &artist) {
            words = w.clone();
            let sketch = if let Some((f, l)) = st.best(w).filter(|_| !another) {
                look = l;
                f
            } else {
                look = st.look_for(w, another);
                let seed = now().to_bits();
                let desk = st.desk();
                let first = a.draw(&dir, w, &[Try { look, seed }], &desk, threads, stop)?.remove(0);
                if first.edge > studio::CUT_OFF {
                    // cut off by the edge of the picture: the best of three more
                    let tries = [Try { look, seed: seed ^ 1 }, Try { look: (look + 1) % LOOKS.len(), seed }, Try { look: (look + 2) % LOOKS.len(), seed }];
                    let more = a.draw(&dir, w, &tries, &desk, threads, stop)?;
                    let i = (0..more.len()).max_by(|a, b| more[*a].score().total_cmp(&more[*b].score())).ok_or_else(|| anyhow::anyhow!("nothing was drawn"))?;
                    look = tries[i].look;
                    more[i].file.clone()
                } else { first.file }
            };
            want = Want::Photo(sketch);
        }
        let mesh = maker(&dir, &want, picture, threads, stop)?;
        Ok(Made { mesh, words, look, old: None })
    }

    pub(super) fn sculpt_wake(&self, rested: bool) {
        if rested {
            if let Some(me) = self.me.upgrade() {
                std::thread::Builder::new().name("brain-load".into()).spawn(move || me.brain.wake()).ok();
            }
        } else {
            self.brain.warm();
        }
    }

    /// Looks at the photos and models he hasn't seen yet (their small pictures, and what is on them).
    pub(super) fn sculpt_look(&self) {
        let (Some(a), st) = (self.carver.artist.lock().clone(), &self.carver.studio) else { return };
        for id in st.unseen() {
            match a.see(&sculptor::dir(&self.root), &st.picture(id), &st.small(id), crate::calm::threads(self.brain.threads())) {
                Ok(v) => st.seen(id, &v),
                Err(e) => { println!("[studio] picture {id}: {e:#}"); st.seen(id, &[]) }
            }
        }
    }

    /// Photos chosen in the Training window. Returns how many are new.
    pub(super) fn studio_photos(&self, photos: &[PathBuf]) -> usize {
        let n = photos.iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() < 40_000_000)).filter_map(|p| {
            self.carver.studio.add(&p.file_stem()?.to_string_lossy(), "", 0, p, None, Some(&p.to_string_lossy()))
        }).count();
        if let Some(me) = self.me.upgrade().filter(|_| n > 0 && sculptor::dir(&self.root).join(sculptor::SEE).is_file()) {
            std::thread::Builder::new().name("photos".into()).spawn(move || { let _desk = me.carver.desk.lock(); me.sculpt_look() }).ok();
        }
        n
    }

    /// Training: what the owner asked for is drawn again in other ways, and the best picture kept. Returns how many were drawn.
    pub(super) fn practise(&self, session: i64, until: f64, stop: &(dyn Fn() -> bool + Sync), step: &dyn Fn(String)) -> usize {
        let Some(artist) = self.carver.artist.lock().clone().filter(|_| sculptor::missing(&self.root, true).is_empty()) else { return 0 };
        let (st, pause) = (&self.carver.studio, &self.carver.pause);
        let (mut drawn, mut failed, mut rested) = (0, 0, false);
        while failed < 3 && !stop() && now() < until {
            // the owner is talking to Ultron, or waits for a model
            if now() - *self.teacher.spoke.lock() < 30.0 || self.modeler.busy.load(Ordering::SeqCst) {
                if std::mem::take(&mut rested) { self.sculpt_wake(true) }
                step("Waiting while you use me".into());
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            let Some((words, tries)) = st.to_practise() else { break };
            step(format!("Drawing: {words}"));
            pause.0.store(false, Ordering::SeqCst);
            let desk = self.carver.desk.lock();
            rested = rested || (Specs::detect().ram_gb < ROOM && self.brain.rest());
            let watch = AtomicBool::new(false);
            let made = std::thread::scope(|s| {
                // "Stop training" stops the painter too
                s.spawn(|| while !watch.load(Ordering::SeqCst) { if stop() { pause.0.store(true, Ordering::SeqCst) } std::thread::sleep(Duration::from_millis(50)) });
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| artist.draw(&sculptor::dir(&self.root), &words, &tries, &st.desk(), crate::calm::threads(self.brain.threads()), pause)));
                watch.store(true, Ordering::SeqCst);
                made.unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped by itself")))
            });
            drop(desk);
            match made {
                Ok(m) => { drawn += m.len(); st.practised(&words, &tries, &m, session) }
                Err(_) if pause.now() => {} // interrupted: this one again, later
                Err(e) => { failed += 1; println!("[studio] practice: {e:#}") }
            }
        }
        if rested { self.sculpt_wake(true) }
        drawn
    }
}
