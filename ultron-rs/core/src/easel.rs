//! Part of Ultron (ultron.rs): "make a picture of a castle", "make a video of a horse running" in the chat.
//! What can be asked and the models: picture.rs. They run in voice/src/picture.rs, one at a time, while the brain rests.
use super::*;
use crate::picture::{self, Job, Maker, Want};
use crate::sculptor;
use crate::setup;
use crate::sound;
use crate::studio::{self, Opinion};

/// "another one", "make it move" is about the picture for this long.
const JUST: f64 = 15.0 * 60.0;
/// With less memory than this (GB), the brain rests while the painter works.
const ROOM: f64 = 12.0;

#[derive(Clone)]
struct Last {
    at: f64,
    want: Want,
    /// what the models were told, in English
    english: String,
    /// the picture as the models see it: "make it move" starts from it
    seen: Arc<Vec<f32>>,
    /// the same one again, only changed (longer, with sound): the same noise. None: another one
    seed: Option<u64>,
}

#[derive(Default)]
pub(super) struct Easel {
    maker: Mutex<Option<Maker>>,
    /// waits for the owner's yes to the download
    waiting: Mutex<Option<(f64, Want, Option<Last>)>>,
    last: Mutex<Option<Last>>,
}
impl Easel {
    /// Something else was made since.
    pub fn forget(&self) {
        *self.last.lock() = None;
    }
}

impl Ultron {
    pub fn set_easel(&self, f: Maker) {
        *self.easel.maker.lock() = Some(f);
    }

    /// (reply, action)
    pub(super) fn picture_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let say = |en: &str, fr: &str| Some((t(lang, en, fr).to_string(), "picture"));
        self.easel.maker.lock().as_ref()?;
        let waiting = self.easel.waiting.lock().take().filter(|w| now() - w.0 < 180.0);
        if let Some((_, want, before)) = waiting {
            match hands::yes_or_no(text) {
                Some(true) => return self.picture_go(want, before, lang),
                Some(false) => return say("Very well, sir. I won't download it.", "Très bien, monsieur. Je ne le télécharge pas."),
                None => {}
            }
        }
        let last = self.easel.last.lock().clone().filter(|l| now() - l.at < JUST);
        if let Some(l) = last {
            if let Some(style) = picture::moves(text) {
                let style = l.want.style.with(style);
                return self.picture_start(Want { video: true, style, ..l.want.clone() }, Some(Last { seed: None, ..l }), lang);
            }
            if let Some(style) = l.want.video.then(|| picture::restyle(text, &l.want.style)).flatten() {
                return self.picture_start(Want { style, ..l.want.clone() }, Some(l), lang);
            }
            match studio::opinion(text) {
                Some(Opinion::Good) => return say("I'm glad you like it, sir.", "Je suis ravi que cela vous plaise, monsieur."),
                Some(_) => return self.picture_start(l.want.clone(), Some(Last { seed: None, ..l }), lang),
                None => {}
            }
        }
        self.picture_start(picture::ask(text)?, None, lang)
    }

    /// "draw a cat": when nothing before knew what to do with it.
    pub(super) fn draw_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        self.easel.maker.lock().as_ref()?;
        self.picture_start(picture::draw(text)?, None, lang)
    }

    fn picture_start(&self, want: Want, before: Option<Last>, lang: &'static str) -> Option<(String, &'static str)> {
        if self.modeler.busy.load(Ordering::SeqCst) {
            return Some((t(lang, "I'm still working on the last one, sir. Say stop to cancel.", "Je travaille encore sur le précédent, monsieur. Dites stop pour annuler.").into(), "picture"));
        }
        if picture::refused(&want.words) {
            return Some((t(lang, "I won't make that, sir.", "Je ne ferai pas cela, monsieur.").into(), "picture"));
        }
        let mb: u64 = self.picture_missing(&want).iter().map(|p| p.mb).sum();
        if let Some(no) = self.not_now(lang) { return Some((no, "picture")) }
        if mb == 0 {
            return self.picture_go(want, before, lang);
        }
        let gb = format!("{:.1}", mb as f64 / 1000.0);
        let only_sound = picture::ready(&self.root);
        *self.easel.waiting.lock() = Some((now(), want, before));
        if only_sound {
            return Some((ts(lang, format!("I need one more thing to make sounds, sir: {gb} GB to download from Hugging Face, only once. After that it works on this PC, without the internet. Shall I download it? Say yes or no."),
                format!("Il me manque de quoi faire les sons, monsieur : {} Go à télécharger depuis Hugging Face, une seule fois. Ensuite cela marche sur ce PC, sans internet. Je le télécharge ? Dites oui ou non.", gb.replace('.', ","))), "picture"));
        }
        Some((ts(lang, format!("I need my painter for that, sir (pictures and videos): {gb} GB to download from Hugging Face, only once. After that it works on this PC, without the internet. Shall I download it? Say yes or no."),
            format!("Il me faut mon peintre pour cela, monsieur (images et vidéos) : {} Go à télécharger depuis Hugging Face, une seule fois. Ensuite il travaille sur ce PC, sans internet. Je le télécharge ? Dites oui ou non.", gb.replace('.', ","))), "picture"))
    }

    /// The sound of this video is made too: asked for, or nothing said and what it takes is there.
    fn picture_sound(&self, want: &Want) -> bool {
        want.video && !want.style.is_gif() && want.style.sound.unwrap_or_else(|| sound::ready(&self.root))
    }
    fn picture_missing(&self, want: &Want) -> Vec<setup::Part> {
        let mut todo = picture::missing(&self.root);
        if self.picture_sound(want) { todo.extend(sound::missing(&self.root)) }
        todo
    }

    fn picture_go(&self, want: Want, before: Option<Last>, lang: &'static str) -> Option<(String, &'static str)> {
        if let Some(no) = self.not_now(lang) { return Some((no, "picture")) }
        let get = !self.picture_missing(&want).is_empty();
        if get && self.setup_busy.load(Ordering::SeqCst) {
            return Some((t(lang, "I'm already downloading something, sir. Ask me again when it's done.", "Je télécharge déjà quelque chose, monsieur. Redemandez-moi quand ce sera fini.").into(), "picture"));
        }
        let me = self.me.upgrade()?;
        let (video, style) = (want.video, want.style);
        self.in_background(if video { "video" } else { "picture" }, lang, move || me.picture_work(want, before, lang).unwrap_or_else(|said| said));
        let (long, about) = (style.seconds(), picture::minutes(&style));
        let mut said = match (get, video) {
            (true, _) => t(lang, "I'm downloading it, sir. I'll start as soon as it's here.", "Je le télécharge, monsieur. Je commencerai dès qu'il sera là.").to_string(),
            (_, true) => ts(lang, format!("I'm making your video, sir: {long} seconds. It takes about {about} minutes; I'll tell you when it's ready."),
                format!("Je fais votre vidéo, monsieur : {long} secondes. Cela prend environ {about} minutes ; je vous dirai quand elle sera prête.")),
            _ => t(lang, "I'm painting it, sir. It takes about a minute.", "Je la peins, monsieur. Cela prend environ une minute.").to_string(),
        };
        if video && style.seconds.is_some_and(|s| s > picture::LONGEST) {
            said += &ts(lang, format!(" {} seconds is the longest I can do.", picture::LONGEST), format!(" {} secondes, c'est le plus long que je puisse faire.", picture::LONGEST));
        }
        Some((said, "picture"))
    }

    /// Err: what to tell the owner instead.
    fn picture_work(&self, want: Want, before: Option<Last>, lang: &'static str) -> Result<String, String> {
        let say = |en: &str, fr: &str| t(lang, en, fr).to_string();
        let stopped = || if self.stopped() { Err(say("Cancelled, sir.", "Annulé, monsieur.")) } else { Ok(()) };
        let failed = |e: String| {
            self.store.log("picture", &format!("not made: {e}"));
            ts(lang, format!("I couldn't make it, sir: {e}."), format!("Je n'ai pas pu la faire, monsieur : {e}."))
        };
        let todo = self.picture_missing(&want);
        if !todo.is_empty() {
            if self.setup_busy.swap(true, Ordering::SeqCst) {
                return Err(say("I'm already downloading something, sir. Ask me again when it's done.", "Je télécharge déjà quelque chose, monsieur. Redemandez-moi quand ce sera fini."));
            }
            let r = setup::run(&todo, &self.setup);
            self.setup_busy.store(false, Ordering::SeqCst);
            r.map_err(|e| {
                self.store.log("setup", &format!("download failed: the painter: {e}"));
                ts(lang, format!("I couldn't download it, sir: {e}. Ask me again and I'll pick up where I stopped."), format!("Je n'ai pas pu le télécharger, monsieur : {e}. Redemandez-moi et je reprendrai où j'en étais."))
            })?;
        }
        stopped()?;
        let (english, seen, seed) = before.map_or((None, Arc::default(), None), |l| (Some(l.english), l.seen, l.seed));
        let english = match english {
            Some(e) => e,
            // the painter only knows English (the brain on this PC translates, never an AI on the internet)
            None if lang == "fr" || !want.words.is_ascii() => self.brain.work(&picture::translate(&want.words)).and_then(|a| picture::translated(&a)).unwrap_or_else(|| want.words.clone()),
            None => want.words.clone(),
        };
        if picture::refused(&english) {
            return Err(say("I won't make that, sir.", "Je ne ferai pas cela, monsieur."));
        }
        stopped()?;
        let maker = self.easel.maker.lock().clone().ok_or("no painter")?;
        let dir = self.root.join("data").join(if want.video { "videos" } else { "pictures" });
        std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
        let out = dir.join(format!("{}-{}.{}", picture::file_name(&english), chrono::Local::now().format("%y%m%d-%H%M%S"), if !want.video { "png" } else if want.style.is_gif() { "gif" } else { "mp4" }));
        let sound = self.picture_sound(&want);
        let _desk = self.carver.desk.lock();
        let rested = Specs::detect().ram_gb < ROOM && self.brain.rest();
        let (threads, stop) = (crate::calm::threads(self.brain.threads()), &self.modeler.cancel);
        if let Err(e) = picture::prepare(&self.root, threads, stop).and_then(|_| if sound { sound::prepare(&self.root, threads, stop) } else { Ok(()) }) {
            self.sculpt_wake(rested);
            stopped()?;
            return Err(failed(format!("{e:#}")));
        }
        let folder = picture::dir(&self.root);
        let seed = seed.unwrap_or_else(|| now().to_bits());
        let job = Job { dir: &folder, sculptor: &sculptor::dir(&self.root), words: &picture::told(&english, want.video), video: want.video, seed, start: (want.video && !seen.is_empty()).then_some(&seen[..]),
                        shape: want.style.shape.unwrap_or_default(), seconds: want.style.seconds(), sound: sound.then_some(&english[..]), out: &out, threads, stop };
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| maker(&job)));
        self.sculpt_wake(rested);
        stopped()?;
        let made = made.unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped by itself"))).map_err(|e| failed(format!("{e:#}")))?;
        self.store.log("picture", &format!("{}: {}", if want.video { "video" } else { "picture" }, want.words));
        self.carver.last.lock().take();
        self.shelf.forget();
        let Want { video, style, .. } = want;
        *self.easel.last.lock() = Some(Last { at: now(), want, english, seen: if video { seen } else { Arc::new(made) }, seed: Some(seed) });
        self.open(&out.to_string_lossy());
        let at = out.display();
        Ok(if video {
            let hint = if sound || style.is_gif() { "" } else { t(lang, ", \"add sound\"", ", « ajoute du son »") };
            ts(lang, format!("Your video is ready, sir: {at}\nSay \"another one\" for a different one, or \"make it longer\", \"make it vertical\"{hint}."),
                format!("Votre vidéo est prête, monsieur : {at}\nDites « une autre » pour en voir une différente, ou « plus longue », « en vertical »{hint}."))
        } else {
            ts(lang, format!("Your picture is ready, sir: {at}\nSay \"another one\" for a different one, or \"make it move\" to bring it to life."),
                format!("Votre image est prête, monsieur : {at}\nDites « une autre » pour en voir une différente, ou « fais une vidéo » pour lui donner vie."))
        })
    }
}
