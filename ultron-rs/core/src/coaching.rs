//! Ultron as the owner's coach: he answers about steps, calories and food, proposes meals, and reminds (coach.rs knows and
//! remembers). What he says here is kept from the AIs on the internet: only the brain on this PC may read it.
use super::*;
use crate::coach::{self, big, key, Coach, Day, Eaten, Idea, Profile, Said};
use crate::learn::Found;
use crate::i18n::ts;
use chrono::{DateTime, Datelike, Timelike};

/// The mark of these answers in the chat. An internet AI never gets them (brain.rs `public`).
pub const FROM_COACH: &str = "coach";

pub(super) struct Coaching {
    pub(super) book: Coach,
    last: Mutex<Option<(Idea, f64)>>,
    ticked: Mutex<f64>,
}
impl Coaching {
    pub(super) fn new(root: &Path) -> anyhow::Result<Self> {
        Ok(Self { book: Coach::open(root)?, last: Mutex::new(None), ticked: Mutex::new(0.0) })
    }
}

fn kcal(n: f64, lang: &str) -> String { format!("{} {}", big((n / 10.0).round() * 10.0, lang), t(lang, "calories", "calories")) }

impl Ultron {
    fn today_key() -> String { key(Local::now().date_naive()) }

    /// Tests read and fill the notebook.
    pub fn coach(&self) -> &Coach { &self.coaching.book }

    /// (reply, action)
    pub(super) fn coach_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        let b = &self.coaching.book;
        let (at, p) = (Local::now(), b.profile());
        let today = Self::today_key();
        let said = coach::read(text)?;
        // he only takes these words for himself after an idea of his
        let last = || self.coaching.last.lock().clone().filter(|l| now() - l.1 < 3600.0).map(|l| l.0);
        let reply = match said {
            Said::Ate(what, yesterday, sure) => {
                let (found, unknown) = coach::read_foods(&what, lang, &b.own());
                if found.is_empty() || (!sure && !unknown.is_empty()) {
                    static NOT_FOOD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^(?:at|in|out|too|so|very|a lot|nothing|well|badly|already|enough|less|more|with|trop|beaucoup|rien|bien|mal|déjà|assez|moins|chez|dehors|au|à)\b").unwrap());
                    if !sure || NOT_FOOD.is_match(&what) || what.split_whitespace().count() > 6 { return None }
                    Self::coach_unknown(&unknown, lang)
                } else {
                    let day = if yesterday { key(at.date_naive() - chrono::Duration::days(1)) } else { today.clone() };
                    b.ate(&day, now(), &found);
                    self.coach_noted(&found, &unknown, &p, yesterday, lang)
                }
            }
            Said::Worth(name, n) => {
                let bare = regex::Regex::new(r"(?i)^(?:i (?:just )?(?:ate|had)|j'ai (?:mangé|pris)) (?:an? |une? |the |some |du |de la |des )?").unwrap();
                let eaten = bare.is_match(&name);
                let name = bare.replace(&name, "").trim().to_string();
                if eaten {
                    b.ate(&today, now(), &[Eaten { name: name.clone(), has: [n, 0.0, 0.0, 0.0], water: 0.0, tags: String::new() }]);
                    format!("{}{}", ts(lang, format!("Noted, sir: {name}, {}.", kcal(n, lang)), format!("C'est noté, monsieur : {name}, {}.", kcal(n, lang))), self.coach_left(&p, lang))
                } else {
                    b.learn(&name, n);
                    ts(lang, format!("I'll remember it, sir: {name}, {}. Say \"I ate {name}\" and I note it.", kcal(n, lang)), format!("Je m'en souviendrai, monsieur : {name}, {}. Dites « j'ai mangé {name} » et je le note.", kcal(n, lang)))
                }
            }
            Said::Contains(what) => {
                let (found, unknown) = coach::read_foods(&what, lang, &b.own());
                if found.is_empty() || !unknown.is_empty() { return None }
                let (names, sum) = Self::coach_sum(&found);
                ts(lang, format!("About {} in {names}, with {:.0} g of protein, sir.", kcal(sum[0], lang), sum[1]), format!("Environ {} pour {names}, dont {:.0} g de protéines, monsieur.", kcal(sum[0], lang), sum[1]))
            }
            Said::Steps(n) => { b.counted(&today, Some(n), None); self.coach_moved(&p, lang) }
            Said::Goal(n) => {
                b.set_profile(&Profile { steps: n, ..p });
                ts(lang, format!("Your goal is {} steps a day now, sir.", big(n, lang)), format!("Votre objectif est maintenant de {} pas par jour, monsieur.", big(n, lang)))
            }
            Said::Weight(kg) => {
                if !b.weighed(&today, kg) { return None }
                ts(lang, format!("Noted, sir: {kg:.1} kg."), format!("C'est noté, monsieur : {kg:.1} kg.").replace('.', ",").replace("kg,", "kg."))
            }
            Said::Did(s, min) => {
                let n = (s.met - 1.0) * if p.kg > 0.0 { p.kg } else { 70.0 } * min / 60.0;
                b.trained(&today, s.en, n, s.foot);
                let watch = b.day(&today).active.is_some();
                let more = if watch { t(lang, " Your watch counts it already, so I don't add it twice.", " Votre montre le compte déjà, je ne l'ajoute donc pas deux fois.") } else { "" };
                ts(lang, format!("Well done, sir: {min:.0} minutes of {}, about {} burned.{more}", s.en, kcal(n, lang)), format!("Bravo, monsieur : {min:.0} minutes de {}, environ {} brûlées.{more}", s.fr, kcal(n, lang)))
            }
            Said::Burned(n) => {
                b.trained(&today, "sport", n, false);
                ts(lang, format!("Noted, sir: {} burned.", kcal(n, lang)), format!("C'est noté, monsieur : {} brûlées.", kcal(n, lang)))
            }
            Said::Undo => match b.undo(&today) {
                Some(w) => ts(lang, format!("Removed, sir: {w}."), format!("Retiré, monsieur : {w}.")),
                None => t(lang, "I have noted no meal today, sir.", "Je n'ai noté aucun repas aujourd'hui, monsieur.").into(),
            },
            Said::HowSteps => self.coach_moved(&p, lang),
            Said::HowCalories | Said::HowDay => self.coach_day(&at, &p, lang),
            Said::HowWeek => self.coach_week(&at, &p, lang),
            Said::Eat => self.coach_say_idea(&at, &p, text, lang),
            Said::Another => { last()?; self.coach_say_idea(&at, &p, "", lang) }
            Said::EatIt => {
                let i = last()?;
                let e = coach::eat_idea(i.id, i.kcal, lang)?;
                *self.coaching.last.lock() = None;
                b.ate(&today, now(), &[e.clone()]);
                self.coach_noted(&[e], &[], &p, false, lang)
            }
            Said::Plan => self.coach_plan(&p, lang),
            Said::Train => coach::session(&p, at.date_naive(), lang),
            Said::Open => t(lang, "The heart at the top of the dashboard opens it, sir.", "Le cœur en haut du tableau de bord l'ouvre, monsieur.").into(),
            Said::Ask => {
                // only with a notebook to answer from, and only by the brain on this PC
                if !p.known() || !self.brain.usable() { return None }
                let mut history = self.store.dialogue(0);
                shorten(&mut history);
                let facts = Found { title: t(lang, "The owner's own numbers", "Les chiffres du propriétaire").into(), text: self.coach_facts(&at, &p, lang), own: true };
                self.brain.reply_with(text, lang, &history, &[], &[facts]).ok()?
            }
        };
        Some((reply, FROM_COACH))
    }

    fn coach_sum(found: &[Eaten]) -> (String, [f64; 4]) {
        let names = found.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(", ");
        (names, found.iter().fold([0.0; 4], |mut a, e| { for (x, y) in a.iter_mut().zip(e.has) { *x += y } a }))
    }
    fn coach_unknown(unknown: &[String], lang: &str) -> String {
        let w = unknown.join(", ");
        let first = unknown.first().cloned().unwrap_or_default();
        ts(lang, format!("I don't know {w} yet, sir. Tell me its calories once, like \"{first} is 300 calories\", and I'll remember."), format!("Je ne connais pas encore {w}, monsieur. Dites-moi ses calories une fois, comme « {first} fait 300 calories », et je m'en souviendrai."))
    }
    /// " 1,450 calories left today."
    fn coach_left(&self, p: &Profile, lang: &str) -> String {
        let today = Local::now().date_naive();
        let b = &self.coaching.book;
        let Some(target) = b.target(p, today) else { return String::new() };
        let left = target - b.day(&key(today)).eaten[0];
        if left >= 50.0 { ts(lang, format!(" {} left today.", kcal(left, lang)), format!(" Il vous reste {} aujourd'hui.", kcal(left, lang))) }
        else { t(lang, " That makes your day's calories. Eat if you're still hungry, sir, something light.", " Vos calories du jour y sont. Mangez si vous avez encore faim, monsieur, quelque chose de léger.").into() }
    }
    fn coach_noted(&self, found: &[Eaten], unknown: &[String], p: &Profile, yesterday: bool, lang: &str) -> String {
        let (names, sum) = Self::coach_sum(found);
        let mut s = if sum[0] < 5.0 { ts(lang, format!("Noted, sir: {names}."), format!("C'est noté, monsieur : {names}.")) }
            else { ts(lang, format!("Noted, sir: {names}, about {}.", kcal(sum[0], lang)), format!("C'est noté, monsieur : {names}, environ {}.", kcal(sum[0], lang))) };
        if let Some(w) = found.iter().find_map(|e| p.warns(e)) {
            s += &ts(lang, format!(" Careful: you told me to avoid {w}."), format!(" Attention : vous m'avez dit d'éviter {w}."));
        }
        if found.iter().any(|e| e.water > 0.0) {
            let l = self.coaching.book.day(&Self::today_key()).water / 1000.0;
            s += &ts(lang, format!(" {l:.1} litres of water today."), format!(" {} litre{} d'eau aujourd'hui.", format!("{l:.1}").replace('.', ","), if l >= 2.0 { "s" } else { "" }));
        }
        if sum[0] >= 5.0 && !yesterday { s += &self.coach_left(p, lang) }
        if !unknown.is_empty() { s += &format!(" {}", Self::coach_unknown(unknown, lang)) }
        s
    }
    fn coach_moved(&self, p: &Profile, lang: &str) -> String {
        let today = Local::now().date_naive();
        let d = self.coaching.book.day(&key(today));
        let Some(n) = d.steps else {
            return t(lang, "I have no steps for today yet, sir. Let your watch send them (Home, My watches), or tell me: \"I walked 6,000 steps\".", "Je n'ai pas encore vos pas d'aujourd'hui, monsieur. Laissez votre montre les envoyer (Maison, Mes montres), ou dites-moi : « j'ai fait 6 000 pas ».").into();
        };
        let mut s = ts(lang, format!("{} steps today, sir", big(n, lang)), format!("{} pas aujourd'hui, monsieur", big(n, lang)));
        if let Some((a, _)) = d.moved(p) { s += &ts(lang, format!(", and about {} burned by moving", kcal(a, lang)), format!(", et environ {} brûlées en bougeant", kcal(a, lang))) }
        s + &if n >= p.steps {
            let row = self.coaching.book.row(today, p.steps);
            if row > 1 { ts(lang, format!(". Goal reached, {row} days in a row."), format!(". Objectif atteint, {row} jours de suite.")) } else { t(lang, ". Goal reached.", ". Objectif atteint.").to_string() }
        } else { ts(lang, format!(". {} to go.", big(p.steps - n, lang)), format!(". Encore {}.", big(p.steps - n, lang))) }
    }
    /// Burned since midnight, resting included.
    fn coach_burned(d: &Day, p: &Profile, at: &DateTime<Local>) -> Option<f64> {
        p.known().then(|| p.rest() * f64::from(at.hour() * 60 + at.minute()) / 1440.0 + d.moved(p).map_or(0.0, |m| m.0))
    }
    fn coach_day(&self, at: &DateTime<Local>, p: &Profile, lang: &str) -> String {
        let b = &self.coaching.book;
        let d = b.day(&key(at.date_naive()));
        let mut s = vec![];
        if d.steps.is_some() { s.push(self.coach_moved(p, lang)) }
        if let Some(n) = Self::coach_burned(&d, p, at) { s.push(ts(lang, format!("Burned so far, resting included: about {}.", kcal(n, lang)), format!("Brûlées jusqu'ici, repos compris : environ {}.", kcal(n, lang)))) }
        match b.target(p, at.date_naive()) {
            Some(target) => {
                s.push(ts(lang, format!("Eaten: {} of about {}, and {:.0} of {:.0} g of protein.", big(d.eaten[0], lang), kcal(target, lang), d.eaten[1], p.protein()),
                    format!("Mangées : {} sur environ {}, et {:.0} g de protéines sur {:.0}.", big(d.eaten[0], lang), kcal(target, lang), d.eaten[1], p.protein())));
            }
            None => s.push(ts(lang, format!("Eaten: {}. Tell me your age, height and weight in the Coach window (the heart at the top) and I'll count the rest.", kcal(d.eaten[0], lang)),
                format!("Mangées : {}. Donnez-moi votre âge, votre taille et votre poids dans la fenêtre Coach (le cœur en haut) et je calculerai le reste.", kcal(d.eaten[0], lang)))),
        }
        if d.water > 0.0 { s.push(ts(lang, format!("Water: {:.1} L.", d.water / 1000.0), format!("Eau : {} L.", format!("{:.1}", d.water / 1000.0).replace('.', ",")))) }
        s.join(" ")
    }
    fn coach_week(&self, at: &DateTime<Local>, p: &Profile, lang: &str) -> String {
        let week = self.coaching.book.week(at.date_naive());
        let mean = |v: Vec<f64>| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        let steps: Vec<f64> = week.iter().filter_map(|d| d.steps).collect();
        let good = steps.iter().filter(|s| **s >= p.steps).count();
        let mut s = vec![];
        if let Some(m) = mean(steps) { s.push(ts(lang, format!("{} steps a day on average, goal reached on {good} day{}.", big(m, lang), if good == 1 { "" } else { "s" }), format!("{} pas par jour en moyenne, objectif atteint {good} jour{}.", big(m, lang), if good > 1 { "s" } else { "" }))) }
        // a day with one snack noted says nothing about what was eaten
        let full: Vec<&Day> = week.iter().filter(|d| d.meals >= 2).collect();
        if let (Some(k), Some(g)) = (mean(full.iter().map(|d| d.eaten[0]).collect()), mean(full.iter().map(|d| d.eaten[1]).collect())) {
            s.push(ts(lang, format!("On the {} you noted your meals: {} and {g:.0} g of protein a day.", if full.len() == 1 { "day".into() } else { format!("{} days", full.len()) }, kcal(k, lang)), format!("{} où vous avez noté vos repas : {} et {g:.0} g de protéines par jour.", if full.len() == 1 { "Le jour".into() } else { format!("Sur les {} jours", full.len()) }, kcal(k, lang))));
        }
        let w: Vec<f64> = week.iter().filter_map(|d| d.weight).collect();
        if let (Some(a), Some(z)) = (w.first(), w.last()).into() { if w.len() > 1 { s.push(ts(lang, format!("Weight: {a:.1} kg, then {z:.1} kg."), format!("Poids : {a:.1} kg, puis {z:.1} kg."))) } }
        if s.is_empty() { return t(lang, "I have nothing for this week yet, sir. Tell me what you eat and let your watch send your steps.", "Je n'ai encore rien pour cette semaine, monsieur. Dites-moi ce que vous mangez et laissez votre montre envoyer vos pas.").into() }
        ts(lang, format!("Your week, sir. {}", s.join(" ")), format!("Votre semaine, monsieur. {}", s.join(" ")))
    }

    fn coach_idea(&self, at: &DateTime<Local>, p: &Profile, when: char, lang: &str) -> Option<Idea> {
        let b = &self.coaching.book;
        let d = b.day(&key(at.date_naive()));
        // without a profile: an ordinary plate
        let target = b.target(p, at.date_naive());
        let room = coach::room(target.unwrap_or(2000.0) - d.eaten[0], target.unwrap_or(2000.0), when);
        let hungry = target.is_some() && d.eaten[1] < p.protein() * d.eaten[0] / target.unwrap_or(1.0);
        let i = coach::idea(p, when, room, hungry, &b.lately(), lang)?;
        b.proposed(i.id);
        *self.coaching.last.lock() = Some((i.clone(), now()));
        Some(i)
    }
    fn coach_say_idea(&self, at: &DateTime<Local>, p: &Profile, text: &str, lang: &str) -> String {
        let s = text.to_lowercase();
        let has = |w: &[&str]| w.iter().any(|x| s.contains(x));
        // "petit-déjeuner" contains "déjeuner"
        let when = if has(&["breakfast", "petit-déj", "petit déj", "morning", "matin"]) { 'b' } else if has(&["lunch", "déjeuner", "midi"]) { 'l' } else if has(&["dinner", "dîner", "tonight", "evening", "soir"]) { 'd' } else if has(&["snack", "goûter"]) { 's' }
            else { self.coaching.last.lock().as_ref().filter(|_| text.is_empty()).map_or_else(|| coach::slot(at), |l| l.0.when) };
        match self.coach_idea(at, p, when, lang) {
            Some(i) => ts(lang, format!("For your {}, sir: {}. {}. About {} and {:.0} g of protein. Say \"something else\" for another idea, or \"I ate it\".", coach::slot_name(when, lang), i.name, i.parts, kcal(i.kcal, lang), i.protein),
                format!("Pour votre {}, monsieur : {}. {}. Environ {} et {:.0} g de protéines. Dites « autre chose » pour une autre idée, ou « je l'ai mangé ».", coach::slot_name(when, lang), i.name, i.parts, kcal(i.kcal, lang), i.protein)),
            None => t(lang, "None of my meals fits what you avoid, sir. Look at the list in the Coach window.", "Aucun de mes repas ne convient à ce que vous évitez, monsieur. Regardez la liste dans la fenêtre Coach.").into(),
        }
    }
    fn coach_plan(&self, p: &Profile, lang: &str) -> String {
        let b = &self.coaching.book;
        let target = b.target(p, Local::now().date_naive()).unwrap_or(2000.0);
        let all: Vec<Idea> = ['b', 'l', 's', 'd'].into_iter().filter_map(|c| {
            let i = coach::idea(p, c, coach::room(target, target, 'b') / 0.25 * match c { 'b' => 0.25, 'l' => 0.35, 's' => 0.1, _ => 0.3 }, false, &b.lately(), lang)?;
            b.proposed(i.id);
            Some(i)
        }).collect();
        if all.is_empty() { return t(lang, "None of my meals fits what you avoid, sir.", "Aucun de mes repas ne convient à ce que vous évitez, monsieur.").into() }
        let lines: Vec<String> = all.iter().map(|i| {
            let n = coach::slot_name(i.when, lang);
            let n: String = n.chars().take(1).flat_map(char::to_uppercase).chain(n.chars().skip(1)).collect();
            format!("{n}{} {} ({}), {}", t(lang, ":", " :"), i.name, i.parts, kcal(i.kcal, lang))
        }).collect();
        let sum: f64 = all.iter().map(|i| i.kcal).sum();
        let protein: f64 = all.iter().map(|i| i.protein).sum();
        ts(lang, format!("A day for you, sir:\n{}\nIn all about {} and {protein:.0} g of protein.", lines.join("\n"), kcal(sum, lang)), format!("Une journée pour vous, monsieur :\n{}\nEn tout environ {} et {protein:.0} g de protéines.", lines.join("\n"), kcal(sum, lang)))
    }
    /// What the brain on this PC reads to answer a free question.
    fn coach_facts(&self, at: &DateTime<Local>, p: &Profile, lang: &str) -> String {
        let b = &self.coaching.book;
        let (aim, why) = p.aim();
        let foods: Vec<String> = b.foods(&key(at.date_naive())).into_iter().map(|f| format!("{} ({:.0} kcal)", f.2, f.3)).collect();
        format!("Age {:.0}, {:.0} cm, {:.1} kg. Goal: {aim} weight{}. Eats: {}. Avoids: {}.\n{}\nEaten today: {}.\n{}\nUse only these numbers. Never advise eating less than the day's calories, skipping meals or losing weight fast. You are not a doctor: for an illness, a pregnancy or a worry, advise seeing one.",
            p.age, p.cm, p.kg, if why.is_empty() { "" } else { " (no diet: ask a doctor)" }, p.diet, if p.avoid.is_empty() { "-" } else { &p.avoid }, self.coach_day(at, p, lang), if foods.is_empty() { "-".into() } else { foods.join(", ") }, self.coach_week(at, p, lang))
    }

    // ------------------------------------------------------------------------------------------ the watch

    /// What a shortcut on the phone sends from the watch, and the words it gets back.
    pub(super) fn coach_watch(&self, steps: &str, active: &str, weight: &str, lang: &'static str) -> String {
        let b = &self.coaching.book;
        let (s, a, w) = (coach::watch_number(steps, true), coach::watch_number(active, false), coach::watch_number(weight, false));
        if s.is_none() && a.is_none() && w.is_none() {
            return t(lang, "I received no numbers, sir. Look at the steps of the shortcut again.", "Je n'ai reçu aucun nombre, monsieur. Revoyez les étapes du raccourci.").into();
        }
        let today = Self::today_key();
        b.counted(&today, s, a);
        if let Some(kg) = w.filter(|n| *n > 0.0) { b.weighed(&today, kg); }
        b.set_note("watch_at", &now().to_string());
        // a key may send, but nothing is told while he is locked
        if self.barred() { return t(lang, "Received, sir.", "Bien reçu, monsieur.").into() }
        self.coach_moved(&b.profile(), lang)
    }
    /// One line for the watch's page.
    pub(super) fn coach_line(&self, lang: &str) -> Option<String> {
        let at = Local::now();
        let (b, p) = (&self.coaching.book, self.coaching.book.profile());
        let d = b.day(&key(at.date_naive()));
        let mut s = vec![];
        if let Some(n) = d.steps { s.push(format!("{} {}", big(n, lang), t(lang, "steps", "pas"))) }
        if let Some(n) = Self::coach_burned(&d, &p, &at) { s.push(format!("{} {}", big(n, lang), t(lang, "kcal burned", "kcal brûlées"))) }
        if let Some(target) = b.target(&p, at.date_naive()) { s.push(format!("{} / {} {}", big(d.eaten[0], lang), big(target, lang), t(lang, "eaten", "mangées"))) }
        (!s.is_empty()).then(|| s.join(" · "))
    }

    // ------------------------------------------------------------------------------------------ his reminders

    pub(super) fn coach_tick(&self) {
        {
            let mut last = self.coaching.ticked.lock();
            if now() - *last < 60.0 { return }
            *last = now();
        }
        self.coach_remind(Local::now());
    }
    /// At most one reminder for each moment of a day, and only once the owner has filled in who he is.
    pub fn coach_remind(&self, at: DateTime<Local>) {
        let b = &self.coaching.book;
        let p = b.profile();
        if !p.known() || !p.nudge || self.barred() { return }
        let (today, min) = (key(at.date_naive()), at.hour() * 60 + at.minute());
        let lang = self.last_lang();
        let d = b.day(&today);
        // one look for each moment, or the idea for lunch would change every minute
        let what = match min { 750..=809 => "lunch", 1080..=1139 => "walk", 1260..=1319 => if at.weekday() == chrono::Weekday::Sun { "week" } else { "day" }, _ => return };
        let mark = format!("{today} {what}");
        if b.note("reminded").is_some_and(|m| m == mark) { return }
        b.set_note("reminded", &mark);
        let said = match what {
            "lunch" => self.coach_idea(&at, &p, 'l', lang).map(|i| ts(lang, format!("An idea for lunch, sir: {}, about {}.", i.name, kcal(i.kcal, lang)), format!("Une idée pour le déjeuner, monsieur : {}, environ {}.", i.name, kcal(i.kcal, lang)))),
            "walk" => d.steps.filter(|s| *s < p.steps * 0.7).map(|s| {
                let left = p.steps - s;
                ts(lang, format!("{} steps so far, sir. A walk of about {:.0} minutes reaches your goal.", big(s, lang), (left / 105.0 / 5.0).ceil() * 5.0), format!("{} pas pour l'instant, monsieur. Une marche d'environ {:.0} minutes et l'objectif est atteint.", big(s, lang), (left / 105.0 / 5.0).ceil() * 5.0))
            }),
            "week" => Some(self.coach_week(&at, &p, lang)).filter(|_| d.steps.is_some() || d.meals > 0),
            _ => Some(self.coach_day(&at, &p, lang)).filter(|_| d.steps.is_some() || d.meals > 0),
        };
        let Some(said) = said else { return };
        self.store.add_message("ultron", &said, "system", Some(FROM_COACH), lang);
        self.push_event(json!({"type": "coach", "text": said, "lang": lang}));
        if p.phone { self.phone.notify(&format!("❤️ {said}")); }
    }

    // ------------------------------------------------------------------------------------------ the Coach window

    fn coach_view(&self) -> Value {
        let at = Local::now();
        let (b, p) = (&self.coaching.book, self.coaching.book.profile());
        let today = at.date_naive();
        let d = b.day(&key(today));
        let foods: Vec<Value> = b.foods(&key(today)).into_iter().map(|f| json!({"id": f.0, "ts": f.1, "name": f.2, "kcal": f.3.round()})).collect();
        let week: Vec<Value> = b.week(today).into_iter().map(|x| json!({"day": x.day, "steps": x.steps})).collect();
        let (aim, why) = p.aim();
        json!({"profile": p, "known": p.known(), "aim": aim, "why": why, "steps": d.steps, "moved": d.moved(&p).map(|m| m.0.round()), "felt": d.active.is_some(),
            "burned": Self::coach_burned(&d, &p, &at).map(f64::round), "eaten": d.eaten.map(f64::round), "target": b.target(&p, today), "protein": p.known().then(|| p.protein()), "water": d.water,
            "foods": foods, "week": week, "row": b.row(today, p.steps), "watch_at": b.note("watch_at").and_then(|s| s.parse::<f64>().ok()),
            "idea": self.coaching.last.lock().as_ref().filter(|l| now() - l.1 < 3600.0).map(|l| json!({"name": l.0.name, "parts": l.0.parts, "kcal": l.0.kcal, "protein": l.0.protein}))})
    }
    pub(super) fn coach_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        let b = &self.coaching.book;
        let at = Local::now();
        let text = args.first().and_then(Value::as_str).unwrap_or("").trim().to_string();
        let lang = self.last_lang();
        let mut r = ok();
        match method {
            "coach_get" => {}
            "coach_profile" => {
                // one field at a time, over what is there
                let mut v = serde_json::to_value(b.profile()).unwrap_or_default();
                if let Some(new) = args.first().and_then(Value::as_object) { for (k, x) in new { if v.get(k).is_some() { v[k] = x.clone() } } }
                let old = b.profile();
                match serde_json::from_value::<Profile>(v) {
                    Ok(p) if b.set_profile(&p) => if p.kg != old.kg && p.kg > 0.0 { b.weighed(&key(at.date_naive()), p.kg); },
                    _ => r = err("range"),
                }
            }
            "coach_food" => {
                let lang = detect_lang(&text);
                let said = if coach::read(&text).is_some_and(|s| !matches!(s, Said::Ask)) { text.clone() } else { format!("{} {text}", t(lang, "I ate", "j'ai mangé")) };
                match self.coach_reply(&said, lang) { Some((s, _)) => r["said"] = json!(s), None => r["said"] = json!(Self::coach_unknown(&[text], lang)) }
            }
            "coach_water" => b.drank(&key(at.date_naive()), args.first().and_then(Value::as_f64).unwrap_or(250.0)),
            "coach_remove" => b.remove(args.first().and_then(Value::as_i64).unwrap_or(0)),
            "coach_idea" => if self.coach_idea(&at, &b.profile(), coach::slot(&at), lang).is_none() { r = err("no_meal") },
            "coach_eat" => if let Some(i) = self.coaching.last.lock().take() { if let Some(e) = coach::eat_idea(i.0.id, i.0.kcal, lang) { b.ate(&key(at.date_naive()), now(), &[e]) } },
            "coach_wipe" => { b.wipe(); *self.coaching.last.lock() = None; }
            _ => return None,
        }
        r["coach"] = self.coach_view();
        Some(r)
    }
}
