//! The coach's knowledge and his notebook: what foods contain, what a body burns, what fits in the rest of the day.
//! No AI and no internet here. Everything is in data\coach.db on this PC, and "Forget everything" empties it.
//!
//! The numbers are estimates. Resting calories: Mifflin-St Jeor. Steps: a step is 0.414 of the height, and walking costs
//! 0.5 kcal per kilo and kilometre. Other sports: their usual MET value.
use crate::i18n::t;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike};
use parking_lot::Mutex;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;

// ------------------------------------------------------------------------------------------------- foods

pub struct Food {
    en: &'static str,
    fr: &'static str,
    /// its names, as `words` makes them
    names: Vec<Vec<String>>,
    pub portion: f64,
    slice: Option<f64>,
    /// per 100 g: kcal, protein, carbs, fat
    per: [f64; 4],
    pub tags: &'static str,
}

fn fold(s: &str) -> String {
    s.to_lowercase().replace("thé", "tea").replace(['é', 'è', 'ê', 'ë'], "e").replace(['à', 'â', 'ä'], "a").replace(['î', 'ï'], "i").replace(['ô', 'ö'], "o")
        .replace(['û', 'ù', 'ü'], "u").replace('ç', "c").replace('œ', "oe").replace('’', "'")
}
/// Words that say nothing about the food.
const EMPTY: &[&str] = &["of", "the", "some", "my", "de", "du", "des", "d", "la", "le", "les", "l", "au", "aux", "mon", "ma", "mes", "en"];
fn word(w: &str) -> String {
    let w = if w.len() > 3 { w.strip_suffix("oes").map(|x| format!("{x}o")).unwrap_or_else(|| w.strip_suffix(['s', 'x']).unwrap_or(w).to_string()) } else { w.to_string() };
    w
}
fn words(s: &str) -> Vec<String> {
    // "à" joins the words of a dish, "a" is one of something
    let s = s.to_lowercase().replace(" à la ", " ").replace(" à ", " ");
    fold(&s).split(|c: char| !(c.is_alphanumeric() || c == '.')).map(|w| w.trim_matches('.')).filter(|w| !w.is_empty() && !EMPTY.contains(w)).map(word).collect()
}

static FOODS: LazyLock<Vec<Food>> = LazyLock::new(|| include_str!("foods.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(|l| {
    let f: Vec<&str> = l.split(';').collect();
    let n = |i: usize| f[i].parse::<f64>().unwrap_or_else(|_| panic!("{l}"));
    let (portion, slice) = f[2].split_once('/').unwrap_or((f[2], ""));
    Food { en: f[0].split(',').next().unwrap(), fr: f[1].split(',').next().unwrap(), names: f[0].split(',').chain(f[1].split(',')).map(words).collect(),
        portion: portion.parse().unwrap(), slice: slice.parse().ok(), per: [n(3), n(4), n(5), n(6)], tags: f[7] }
}).collect());

impl Food {
    fn named(en: &str) -> &'static Food {
        let w = words(en);
        FOODS.iter().find(|f| f.names.contains(&w)).unwrap_or_else(|| panic!("no food {en}"))
    }
    pub fn name(&self, lang: &str) -> &'static str { t(lang, self.en, self.fr) }
    fn is(&self, tag: char) -> bool { self.tags.contains(tag) }
    fn of(&self, g: f64) -> [f64; 4] { self.per.map(|x| x * g / 100.0) }
    fn water(&self) -> bool { self.en == "water" }
}

/// Something eaten.
#[derive(Debug, Clone, PartialEq)]
pub struct Eaten {
    pub name: String,
    /// kcal, protein, carbs, fat
    pub has: [f64; 4],
    pub water: f64,
    pub tags: String,
}

fn number(w: &str) -> Option<f64> {
    Some(match w {
        "a" | "an" | "one" | "un" | "une" => 1.0, "two" | "deux" | "deu" | "couple" => 2.0, "three" | "troi" | "trois" => 3.0, "four" | "quatre" => 4.0, "five" | "cinq" => 5.0,
        "six" => 6.0, "seven" | "sept" => 7.0, "eight" | "huit" => 8.0, "nine" | "neuf" => 9.0, "ten" | "dix" => 10.0, "half" | "demi" | "demie" => 0.5,
        _ => w.parse().ok().filter(|n: &f64| *n > 0.0 && *n < 5000.0)?,
    })
}
/// Grams of one unit: fixed, or Err(what it means for this food).
fn unit(w: &str) -> Option<Result<f64, char>> {
    Some(match w {
        "g" | "gr" | "gram" | "gramme" | "ml" => Ok(1.0), "kg" | "kilo" | "litre" | "liter" | "l" => Ok(1000.0), "cl" => Ok(10.0), "oz" | "ounce" => Ok(28.35),
        "tablespoon" | "spoon" | "spoonful" | "cuillere" | "cuilleree" => Ok(15.0), "teaspoon" => Ok(5.0), "handful" | "poignee" => Ok(30.0),
        "glas" | "glasse" | "verre" | "cup" | "tasse" | "mug" => Err('c'), "can" | "canette" => Err('k'), "bottle" | "bouteille" => Err('b'),
        "slice" | "tranche" | "part" => Err('s'), "bowl" | "bol" | "plate" | "assiette" | "plat" | "portion" | "serving" | "piece" | "morceau" | "morceaux" => Err('p'),
        _ => return None,
    })
}
const PLAIN: &[&str] = &["grilled", "fried", "fresh", "homemade", "hot", "cold", "boiled", "baked", "roasted", "cooked", "raw", "plain", "good", "deliciou", "little", "bit", "more", "other", "hard",
    "grille", "grillee", "frit", "fraiche", "frai", "chaud", "chaude", "froid", "bouilli", "roti", "cuit", "cuite", "cru", "nature", "bon", "bonne", "peu", "maison", "dur", "encore", "autre"];

/// The owner's own foods: words, name, kcal of one.
pub type Own = (Vec<String>, String, f64);

/// Reads a list of foods. What isn't known comes second, as it was said.
pub fn read_foods(text: &str, lang: &str, own: &[Own]) -> (Vec<Eaten>, Vec<String>) {
    static JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*(?:[,;+&]\s+|[;+&]|\b(?:and then|and|with|plus|et puis|puis|et|avec)\b)\s*").unwrap());
    static GLUED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d+(?:[.,]\d+)?)\s*(g|gr|kg|ml|cl|l)\b").unwrap());
    static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d),(\d)").unwrap());
    let text = COMMA.replace_all(text, "$1.$2");
    let text = GLUED.replace_all(&text, |c: &regex::Captures| format!("{} {} ", &c[1], if c[2].eq_ignore_ascii_case("l") { "litre" } else { &c[2] }));
    let (mut found, mut unknown) = (vec![], vec![]);
    for part in JOIN.split(&text) {
        let w = words(part);
        if w.is_empty() { continue }
        match read_part(&w, lang, own) {
            Some(mut v) => found.append(&mut v),
            None => {
                static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:a|an|some|the|my|one|un|une|des|du|de la|le|la|mon|ma)\s+").unwrap());
                unknown.push(COUNT.replace(part.trim().trim_end_matches(['.', '!', '?']), "").to_string());
            }
        }
    }
    (found, unknown)
}

fn read_part(w: &[String], lang: &str, own: &[Own]) -> Option<Vec<Eaten>> {
    let (mut i, mut out) = (0, vec![]);
    let (mut count, mut size, mut big): (Option<f64>, Option<Result<f64, char>>, f64) = (None, None, 1.0);
    while i < w.len() {
        let here = &w[i..];
        let mine = own.iter().filter(|o| here.starts_with(&o.0)).max_by_key(|o| o.0.len());
        let food = FOODS.iter().flat_map(|f| f.names.iter().map(move |n| (n, f))).filter(|(n, _)| here.starts_with(n)).max_by_key(|(n, _)| n.len());
        if let Some(o) = mine.filter(|o| food.is_none_or(|f| o.0.len() >= f.0.len())) {
            let n = count.unwrap_or(1.0) * big;
            out.push(Eaten { name: times(n, &o.1, lang), has: [o.2 * n, 0.0, 0.0, 0.0], water: 0.0, tags: String::new() });
            i += o.0.len();
            (count, size, big) = (None, None, 1.0);
        } else if let Some((name, f)) = food {
            let n = count.unwrap_or(1.0);
            let g = big * n * match size {
                Some(Ok(g)) => g,
                Some(Err('s')) => f.slice.unwrap_or(f.portion),
                Some(Err('c')) if f.is('l') => 250.0,
                Some(Err('k')) => 330.0,
                Some(Err('b')) if f.is('l') => 500.0,
                _ => f.portion,
            };
            let said = match size { Some(Ok(u)) if u >= 1.0 && u != 15.0 && u != 5.0 && u != 30.0 => format!("{} {} {}", num(n * u), if f.is('l') { "ml" } else { "g" }, f.name(lang)), _ if f.water() => f.name(lang).into(), _ => times(n, f.name(lang), lang) };
            out.push(Eaten { name: said, has: f.of(g), water: if f.water() { g } else { 0.0 }, tags: f.tags.into() });
            i += name.len();
            (count, size, big) = (None, None, 1.0);
        } else {
            let x = &w[i];
            if let Some(n) = number(x) {
                // "half a pizza", "a couple", "2 and a half"
                count = Some(match count { Some(c) if n == 1.0 || c == 1.0 => c * n, _ => n });
            } else if let Some(u) = unit(x) { size = Some(u) }
            else if ["small", "petit", "petite"].contains(&x.as_str()) { big = 0.7 }
            else if ["big", "large", "huge", "gros", "grosse", "gro", "grand", "grande"].contains(&x.as_str()) { big = 1.35 }
            else if !PLAIN.contains(&x.as_str()) { return None }
            i += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}
fn num(n: f64) -> String { if n.fract().abs() < 0.05 { format!("{n:.0}") } else { format!("{n:.1}") } }
/// "2 eggs", "3 pains au chocolat", "half pizza": as it is said aloud.
fn times(n: f64, name: &str, lang: &str) -> String {
    if (n - 1.0).abs() < 0.01 { return name.to_string() }
    if (n - 0.5).abs() < 0.01 { return format!("{} {name}", t(lang, "half", "demi")) }
    if n < 2.0 { return format!("{} {name}", num(n)) }
    let (head, tail) = if lang == "fr" { name.split_once(' ').unwrap_or((name, "")) } else { (name, "") };
    let end = if head.ends_with(['s', 'x']) { "" } else if lang == "fr" { if head.ends_with("eau") { "x" } else { "s" } } else if ["to", "ch", "go"].iter().any(|e| head.ends_with(e)) { "es" } else { "s" };
    format!("{} {head}{end}{}{tail}", num(n), if tail.is_empty() { "" } else { " " })
}
/// 12345 -> "12,345" or "12 345"
pub fn big(n: f64, lang: &str) -> String {
    let s = format!("{:.0}", n.max(0.0));
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push_str(t(lang, ",", "\u{202f}")) }
        out.push(c);
    }
    out
}

/// "8432", "8 432", "8,432 count", "412,7 kcal": what a watch writes. Several lines are added up.
pub fn watch_number(s: &str, whole: bool) -> Option<f64> {
    let one = |line: &str| -> Option<f64> {
        let d: String = line.trim().chars().filter(|c| !c.is_whitespace()).take_while(|c| c.is_ascii_digit() || ".,'".contains(*c)).filter(|c| *c != '\'').collect();
        let d = d.trim_end_matches(['.', ',']);
        let n = match (d.rfind(['.', ',']), d.matches(['.', ',']).count()) {
            (None, _) => d.parse::<f64>().ok()?,
            (Some(i), n) => {
                let (a, b) = (d[..i].replace(['.', ','], ""), &d[i + 1..]);
                let small: f64 = a.parse().ok()?;
                let same = n > 1 && { let c = d.as_bytes()[i] as char; d[..i].contains(c) };
                // three digits after the sign: thousands, unless that makes no sense
                if b.len() == 3 && (same || (n == 1 && a.len() <= 3 && a != "0" && (whole || small < 20.0))) { format!("{a}{b}").parse().ok()? } else { format!("{a}.{b}").parse().ok()? }
            }
        };
        Some(n)
    };
    let all: Vec<f64> = s.lines().filter_map(one).collect();
    (!all.is_empty()).then(|| all.iter().sum())
}

// ------------------------------------------------------------------------------------------------- the owner

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Profile {
    /// "m", "f" or "" (between both)
    pub sex: String,
    pub age: f64,
    pub cm: f64,
    pub kg: f64,
    /// "lose", "keep" or "gain"
    pub goal: String,
    /// "all", "vegetarian" or "vegan"
    pub diet: String,
    /// "nuts, milk, tuna"
    pub avoid: String,
    /// pregnant, ill, or once had trouble with eating: no diet from him
    pub care: bool,
    pub steps: f64,
    pub nudge: bool,
    /// his reminders go to the phone too, through Telegram
    pub phone: bool,
}
impl Default for Profile {
    fn default() -> Self {
        Self { sex: String::new(), age: 0.0, cm: 0.0, kg: 0.0, goal: "keep".into(), diet: "all".into(), avoid: String::new(), care: false, steps: 8000.0, nudge: true, phone: false }
    }
}
impl Profile {
    pub fn known(&self) -> bool { self.age > 0.0 && self.cm > 0.0 && self.kg > 0.0 }
    pub fn fits(&self) -> bool {
        let ok = |n: f64, a: f64, b: f64| n == 0.0 || (a..=b).contains(&n);
        ok(self.age, 13.0, 110.0) && ok(self.cm, 120.0, 230.0) && ok(self.kg, 30.0, 300.0) && (1000.0..=50000.0).contains(&self.steps) && self.avoid.chars().count() <= 200
            && ["", "m", "f"].contains(&self.sex.as_str()) && ["lose", "keep", "gain"].contains(&self.goal.as_str()) && ["all", "vegetarian", "vegan"].contains(&self.diet.as_str())
    }
    fn bmi(&self) -> f64 { self.kg / (self.cm / 100.0).powi(2) }
    /// What the body burns at rest in a day.
    pub fn rest(&self) -> f64 {
        10.0 * self.kg + 6.25 * self.cm - 5.0 * self.age + match self.sex.as_str() { "m" => 5.0, "f" => -161.0, _ => -78.0 }
    }
    /// The goal he really helps with, and why it isn't the one asked for: "young", "care" or "thin".
    pub fn aim(&self) -> (&str, &'static str) {
        if self.goal == "keep" || !self.known() { return ("keep", "") }
        if self.age < 18.0 { return ("keep", "young") }
        if self.care { return ("keep", "care") }
        if self.goal == "lose" && self.bmi() < 20.0 { return ("keep", "thin") }
        (&self.goal, "")
    }
    pub fn steps_kcal(&self, steps: f64) -> f64 {
        let (cm, kg) = (if self.cm > 0.0 { self.cm } else { 170.0 }, if self.kg > 0.0 { self.kg } else { 70.0 });
        steps * cm * 0.414 / 100_000.0 * kg * 0.5
    }
    /// Calories to eat in a day that costs `active` beside resting. `felt`: measured by the watch, else counted from steps.
    pub fn target(&self, active: Option<f64>, felt: bool) -> f64 {
        let spent = match active { Some(a) => self.rest() * if felt { 1.1 } else { 1.2 } + a, None => self.rest() * 1.4 };
        let n = match self.aim().0 {
            // gently: at most 500 less, and never under what the body needs at rest
            "lose" => (spent - (spent * 0.15).min(500.0)).max(self.rest()).max(if self.sex == "m" { 1500.0 } else { 1200.0 }),
            "gain" => spent + (spent * 0.1).min(400.0),
            _ => spent,
        };
        (n / 10.0).round() * 10.0
    }
    pub fn protein(&self) -> f64 {
        let kg = self.kg.min(25.0 * (self.cm / 100.0).powi(2));
        let per = if self.care || self.age < 18.0 { 1.0 } else if self.aim().0 == "keep" { 1.2 } else { 1.6 };
        (kg * per / 5.0).round() * 5.0
    }
    /// A word for what this food has that the owner doesn't eat.
    fn refuses(&self, tags: &str, names: &[Vec<String>]) -> Option<String> {
        let no = match self.diet.as_str() { "vegetarian" => "mf", "vegan" => "mfedh", _ => "" };
        if tags.chars().any(|c| no.contains(c)) { return Some(self.diet.clone()) }
        self.avoid.split([',', ';', '\n']).map(str::trim).filter(|a| !a.is_empty()).find(|a| {
            let w = words(a);
            let tag = w.iter().find_map(|x| Some(match x.as_str() {
                "nut" | "noi" | "peanut" | "cacahuete" | "arachide" | "almond" | "amande" => 'n', "milk" | "lait" | "lactose" | "dairy" | "laitage" | "laitier" => 'd', "gluten" | "wheat" | "ble" => 'g',
                "egg" | "oeuf" => 'e', "fish" | "poisson" | "seafood" | "shellfish" | "crustace" => 'f', "meat" | "viande" => 'm', "honey" | "miel" => 'h', _ => return None }));
            tag.is_some_and(|c| tags.contains(c)) || (!w.is_empty() && names.iter().any(|n| n.windows(w.len()).any(|x| x == w)))
        }).map(String::from)
    }
    pub fn warns(&self, e: &Eaten) -> Option<String> {
        self.refuses(&e.tags, &[words(&e.name)]).filter(|w| *w != self.diet)
    }
}

// ------------------------------------------------------------------------------------------------- meals

struct Meal { id: usize, when: char, en: &'static str, fr: &'static str, of: Vec<(&'static Food, f64)> }
static MEALS: LazyLock<Vec<Meal>> = LazyLock::new(|| include_str!("meals.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty()).enumerate().map(|(id, l)| {
    let f: Vec<&str> = l.split(';').collect();
    Meal { id, when: f[0].chars().next().unwrap(), en: f[1], fr: f[2], of: f[3].split(',').map(|x| { let (n, g) = x.split_once(':').unwrap(); (Food::named(n), g.parse().unwrap()) }).collect() }
}).collect());

/// A meal he proposes, in the right size.
#[derive(Debug, Clone, Serialize)]
pub struct Idea { pub id: usize, pub when: char, pub name: String, pub parts: String, pub kcal: f64, pub protein: f64 }

/// The next meal at this hour.
pub fn slot(now: &DateTime<Local>) -> char {
    match now.hour() * 60 + now.minute() { 240..=659 => 'b', 660..=929 => 'l', 930..=1109 => 's', _ => 'd' }
}
pub fn slot_name(c: char, lang: &str) -> &'static str {
    match c { 'b' => t(lang, "breakfast", "petit-déjeuner"), 'l' => t(lang, "lunch", "déjeuner"), 's' => t(lang, "snack", "goûter"), _ => t(lang, "dinner", "dîner") }
}
/// The share of a day's calories.
fn share(c: char) -> f64 { match c { 'b' => 0.25, 'l' => 0.35, 's' => 0.1, _ => 0.3 } }
/// Calories for this meal when `left` remain for it and the next ones. Never a punishment: a real meal stays a meal.
pub fn room(left: f64, target: f64, c: char) -> f64 {
    let rest: f64 = ['b', 'l', 's', 'd'].into_iter().skip_while(|x| *x != c).map(share).sum();
    let usual = target * share(c);
    (left * share(c) / rest).clamp(usual * 0.7, usual * 1.3)
}

/// The meal for this moment: what the owner eats, near `kcal`, with protein if it is missing, and not one of `lately`.
pub fn idea(p: &Profile, c: char, kcal: f64, lacks_protein: bool, lately: &[usize], lang: &str) -> Option<Idea> {
    let can: Vec<&Meal> = MEALS.iter().filter(|m| m.when == c && m.of.iter().all(|(f, _)| p.refuses(f.tags, &f.names).is_none())).collect();
    let (i, m) = can.iter().enumerate().min_by(|a, b| {
        let cost = |(i, m): &(usize, &&Meal)| {
            // the longest ago first
            let seen = lately.iter().position(|x| *x == m.id).map_or(0.0, |at| 100.0 - at as f64);
            let sum = m.sum(1.0);
            seen - if lacks_protein { sum[1] / sum[0] * 100.0 } else { 0.0 } + *i as f64 * 0.01
        };
        cost(a).total_cmp(&cost(b))
    })?;
    let _ = i;
    Some(m.sized(kcal, lang))
}
impl Meal {
    fn grams(&self, by: f64) -> Vec<(&'static Food, f64)> {
        self.of.iter().map(|(f, g)| (*f, if f.is('u') { (g * by / f.portion).round().max(1.0) * f.portion } else if *g <= 30.0 { (g * by / 5.0).round().max(1.0) * 5.0 } else { (g * by / 10.0).round() * 10.0 })).collect()
    }
    fn sum(&self, by: f64) -> [f64; 4] {
        self.grams(by).iter().fold([0.0; 4], |mut a, (f, g)| { for (x, y) in a.iter_mut().zip(f.of(*g)) { *x += y } a })
    }
    fn sized(&self, kcal: f64, lang: &str) -> Idea {
        let by = (kcal / self.sum(1.0)[0]).clamp(0.7, 1.5);
        let parts: Vec<String> = self.grams(by).iter().map(|(f, g)| if f.is('u') { times(g / f.portion, f.name(lang), lang) } else { format!("{g:.0} {} {}", if f.is('l') { "ml" } else { "g" }, f.name(lang)) }).collect();
        let sum = self.sum(by);
        Idea { id: self.id, when: self.when, name: t(lang, self.en, self.fr).into(), parts: parts.join(", "), kcal: (sum[0] / 10.0).round() * 10.0, protein: sum[1].round() }
    }
}
/// One of his ideas was eaten.
pub fn eat_idea(id: usize, kcal: f64, lang: &str) -> Option<Eaten> {
    let m = MEALS.iter().find(|m| m.id == id)?;
    let has = m.sum((kcal / m.sum(1.0)[0]).clamp(0.7, 1.5));
    Some(Eaten { name: t(lang, m.en, m.fr).into(), has, water: 0.0, tags: m.of.iter().map(|(f, _)| f.tags).collect() })
}

/// (words, MET, on foot)
const SPORTS: &[(&str, f64, bool, &str, &str)] = &[
    (r"ran|run|running|jogged|jogging|couru|course|footing", 9.0, true, "running", "course"), (r"walked|walking|walk|marche|marcher", 3.5, true, "walking", "marche"),
    (r"cycled|cycling|biked|bike|velo", 7.0, false, "cycling", "vélo"), (r"swam|swimming|swim|nage|natation|piscine", 6.5, false, "swimming", "natation"),
    (r"football|soccer|foot", 7.0, false, "football", "football"), (r"basketball|basket", 6.5, false, "basketball", "basket"), (r"tennis|padel", 7.0, false, "tennis", "tennis"),
    (r"weights|lifted|gym|musculation|muscu|salle|workout|trained|entraine|entrainement", 5.0, false, "training", "entraînement"), (r"yoga|stretching|stretched|etirements", 2.8, false, "yoga", "yoga"),
    (r"boxing|boxed|boxe|karate|judo", 7.5, false, "boxing", "boxe"), (r"danced|dancing|dance|danse", 5.0, false, "dancing", "danse"), (r"hiked|hiking|hike|randonnee", 6.0, true, "hiking", "randonnée")];

#[derive(Debug, Clone, PartialEq)]
pub struct Sport { pub en: &'static str, pub fr: &'static str, pub met: f64, pub foot: bool }

// ------------------------------------------------------------------------------------------------- what the owner says

#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// what, yesterday?, sure it's about food ("I ate"), not only maybe ("I had")
    Ate(String, bool, bool),
    /// "a shawarma is 650 calories"
    Worth(String, f64),
    Contains(String),
    Steps(f64),
    Goal(f64),
    Weight(f64),
    Did(Sport, f64),
    Burned(f64),
    Undo,
    HowSteps, HowCalories, HowDay, HowWeek,
    Eat, Another, EatIt, Plan, Train, Open,
    /// another question about his body, his food or his shape
    Ask,
}

macro_rules! rx { ($n:ident, $p:expr) => { static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).unwrap()); }; }
rx!(ATE, r"(?i)^(?:(?:hey|ok|okay|so|well|bon|alors),? )*(?:for (?:breakfast|lunch|dinner|my snack),? |(?:ce matin|ce midi|ce soir|à midi|au (?:petit[- ]déjeuner|déjeuner|dîner|goûter)|this morning|today|aujourd'hui|hier|yesterday),? )?(?:(i(?:'ve| have)?(?: just| also)? (?:ate|eaten|drank|drunk)|i(?:'m| am) (?:eating|drinking)|j'ai (?:juste |aussi )?(?:mangé|bu)|je (?:mange|bois))|(i(?:'ve| have)?(?: just| also)? had|j'ai (?:juste |aussi )?(?:pris|eu)|je prends)) (.+?)[.!]*$");
rx!(WHEN, r"(?i)[, ]*\b(?:for (?:my )?(?:breakfast|lunch|dinner|supper|(?:a )?snack)|this (?:morning|afternoon|evening)|today|tonight|yesterday|just now|right now|now|at (?:noon|lunch)|ce (?:matin|midi|soir)|cet après-midi|aujourd'hui|hier(?: soir)?|maintenant|à midi|pour (?:le |mon )?(?:petit[- ]déjeuner|déjeuner|dîner|goûter)|au (?:petit[- ]déjeuner|déjeuner|dîner|goûter))\b");
rx!(WORTH, r"(?i)^(?:an? |one |my |un |une |mon |ma |le |la )?(.{2,60}?)(?:,? (?:is|has|contains|makes|are|fait|font|contient|c'est|=|:)|,)?\s+(?:about |around |environ )?(\d{1,4})\s*(?:k?cal|kilo ?calories|calories)\b[.!]*$");
rx!(CONTAINS, r"(?i)^(?:how many calories (?:are |is )?(?:there )?in|calories (?:in|for|dans|pour)|combien de calories (?:y a-t-il |il y a |contient |a |fait )?(?:dans )?)\s*(.+?)\s*\??$");
rx!(STEPS, r"(?i)(?:\b(?:i(?:'ve| have)?(?: just)? (?:walked|did|made|took|done|taken)|i'm at|i am at|my watch (?:says|shows)|j'ai (?:fait|marché)|je suis à|ma montre (?:dit|affiche|indique))\b.{0,12}?)([\d][\d .,\u{202f}\u{a0}]*)(k?)\s*(?:steps|pas)\b");
rx!(GOAL, r"(?i)\b(?:step(?:s)? goal|goal (?:of|is|to)|objectif (?:de pas|est|à|de))\b.*?([\d][\d .,\u{202f}\u{a0}]*)(k?)\s*(?:steps|pas)?[.!]*$");
rx!(WEIGHT, r"(?i)^(?:today |now |aujourd'hui |maintenant )?(?:i(?: now)? weigh|my weight is|je pèse|je pese|mon poids est(?: de)?)(?: now| maintenant)? (\d{2,3}(?:[.,]\d)?)\s*(kg|kilos?|kilogram(?:me)?s?|lbs?|pounds?|livres)?[.!]*$");
rx!(BURNED, r"(?i)^(?:i(?:'ve| have)? burne?[dt]|j'ai (?:brûlé|brulé|brule|dépensé)) (?:about |around |environ )?(\d{1,4})\s*(?:k?cal|calories)\b");
rx!(DURING, r"(?i)\b(\d{1,3}|an?|one|une|half an|une demi|deux|two)[ -]*(min(?:ute)?s?\b|h(?:(?:ours?|eures?)?\b|\d))(?:(?: et)? ?(\d{1,2})\b)?");
rx!(UNDO, r"(?i)^(?:undo|remove|delete|forget|cancel|efface|annule|supprime|retire|enlève)\s+(?:my |the |mon |le |ma |la )?(?:last |dernier |dernière )?(?:meal|food|snack|repas|aliment|plat|goûter)(?: dernier| i (?:ate|logged))?[.!]*$");
rx!(HOW_STEPS, r"(?i)^(?:(?:so|and|et),? )?(?:how many steps|(?:what(?:'s| is| are) )?my steps?(?: count)?(?: today| so far)?\s*\??$|combien de pas|mes pas(?: aujourd'hui)?\s*\??$|j'ai fait combien de pas)");
rx!(HOW_CAL, r"(?i)^(?:how many calories (?:have i|did i|do i|can i|are left|left)|(?:what(?:'s| is| are) )?my calories|calories (?:left|today|restantes)|combien de calories (?:j'ai|ai-je|il me reste|me reste|puis-je|je peux|restantes?)|mes calories|il me reste combien de calories)");
rx!(HOW_DAY, r"(?i)^(?:how(?:'s| is) my (?:day|health|diet|fitness)(?: going)?|how am i doing(?: today)?|my (?:health|fitness) (?:today|summary|report)|(?:show|tell|give) me my (?:health|fitness)(?: summary| report)?|mon bilan(?: santé| du jour)?|comment va ma (?:santé|forme)|(?:donne|montre)[- ]moi mon bilan)\s*\??$");
rx!(HOW_WEEK, r"(?i)^(?:how was my week|my (?:health |fitness )?week|(?:give me )?my weekly (?:health |fitness )?(?:report|summary)|mon bilan de la semaine|ma semaine(?: santé| sport)?|bilan de (?:la|ma) semaine)\s*\??$");
rx!(EAT, r"(?i)^(?:what (?:should|can|could|do) i (?:eat|have|cook)(?: for (?:breakfast|lunch|dinner|a snack|my snack))?(?: (?:now|today|tonight|next|this morning|this evening))?|(?:give me |suggest |propose )(?:me )?(?:a |an |something for |an idea for )?(?:healthy )?(?:meal|breakfast|lunch|dinner|snack)(?: idea)?|i(?:'m| am) hungry|qu'est-ce que je (?:peux |dois |devrais |pourrais )?(?:manger|mange)(?: (?:maintenant|ce soir|ce midi|aujourd'hui|ce matin|au (?:petit[- ]déjeuner|déjeuner|dîner|goûter)))?|(?:que|quoi) (?:dois-je |puis-je |devrais-je )?manger(?: (?:maintenant|ce soir|ce midi|aujourd'hui|ce matin))?|j'ai faim|(?:propose|donne)[- ]moi (?:un |une idée de )(?:repas|petit[- ]déjeuner|déjeuner|dîner|goûter))\s*[?.!]*$");
rx!(ANOTHER, r"(?i)^(?:(?:something|anything) else|another (?:idea|one|meal)|(?:give me |suggest )?(?:another|a different) (?:meal|idea)|i don't (?:like|want) (?:it|that)|autre chose|une autre idée|(?:propose|donne)[- ]moi autre chose|un autre repas|je n'aime pas ça|j'aime pas ça)\s*[?.!]*$");
rx!(EAT_IT, r"(?i)^(?:(?:ok(?:ay)?,? |yes,? |oui,? )?(?:i(?:'ll| will)? (?:ate|have|eat|had|eaten) (?:it|that)|i ate your (?:idea|meal)|log it|je l'ai mangé|j'ai mangé ça|je vais manger ça|je prends ça|note[- ]le))\s*[.!]*$");
rx!(PLAN, r"(?i)^(?:(?:can you |please |peux-tu )?(?:plan|make|give|create|prépare|fais|donne|planifie)(?:[- ]moi| me)? (?:my |me |a |the |mes |un |une |le )*(?:meals?|meal plan|diet plan|menu|eating plan|food plan|repas|plan de repas|menu du jour|plan alimentaire)(?: plan)?(?: for (?:me|today|the day))*(?: pour (?:moi|aujourd'hui|la journée))*(?: du jour)?|what should i eat (?:all day|for the day))\s*[?.!]*$");
rx!(TRAIN, r"(?i)^(?:(?:give|suggest|make|create|propose|plan|donne|fais)(?:[- ]moi| me)?(?: a| my| an| un| une| mon)? ?(?:quick |short |petit |petite )?(?:workout|training session|exercise|exercises|entraînement|entrainement|séance(?: de sport)?|exercice)s?(?: for (?:me|today))?(?: pour (?:moi|aujourd'hui))?|(?:coach|train|entraîne|entraine)[- ](?:me|moi)|what (?:workout|exercise)s? should i do(?: today)?|quel (?:sport|entraînement|exercice) (?:dois-je |je dois |devrais-je )?faire(?: aujourd'hui)?)\s*[?.!]*$");
rx!(OPEN, r"(?i)^(?:open|show(?: me)?|ouvre|montre(?:-moi)?) (?:the |my |le |mon )?coach\s*[.!]*$");
rx!(ABOUT, r"(?i)\b(?:calories?|proteins?|protéines?|diet|régime|weight|poids|maigrir|mincir|overweight|healthy|healthier|sain|nutrition|meals?|repas|eat(?:ing)?|manger|vitamins?|vitamines?|workouts?|muscles?|muscle|fitness|steps|hydrat\w+|carbs|glucides|lose fat|belly fat|ventre)\b");
rx!(ME, r"(?i)\b(?:i|i'm|me|my|je|j'ai|moi|mon|ma|mes|m')\b");

fn thousands(n: &str, k: &str) -> Option<f64> {
    let k = if k.is_empty() { 1.0 } else { 1000.0 };
    let v = watch_number(n.trim(), k == 1.0)? * k;
    (v < 200_000.0).then_some(v)
}

pub fn read(text: &str) -> Option<Said> {
    use Said::*;
    let s = text.trim().replace('’', "'");
    if s.chars().count() > 300 { return None }
    for (r, what) in [(&*UNDO, Undo), (&HOW_WEEK, HowWeek), (&HOW_DAY, HowDay), (&HOW_STEPS, HowSteps), (&HOW_CAL, HowCalories), (&EAT_IT, EatIt), (&PLAN, Plan), (&EAT, Eat), (&TRAIN, Train), (&OPEN, Open), (&ANOTHER, Another)] {
        if r.is_match(&s) { return Some(what) }
    }
    if let Some(c) = CONTAINS.captures(&s) { return Some(Contains(c[1].into())) }
    if let Some(c) = WEIGHT.captures(&s) {
        let n: f64 = c[1].replace(',', ".").parse().ok()?;
        let lb = c.get(2).is_some_and(|u| ["l", "p"].iter().any(|x| u.as_str().to_lowercase().starts_with(x)));
        return Some(Weight(if lb { n * 0.4536 } else { n }));
    }
    if let Some(c) = BURNED.captures(&s) { return Some(Burned(c[1].parse().ok()?)) }
    let question = s.ends_with('?');
    if !question {
        if let Some(c) = GOAL.captures(&s).filter(|_| Regex::new(r"(?i)\b(?:steps?|pas)\b").unwrap().is_match(&s)) { return thousands(&c[1], &c[2]).filter(|n| (1000.0..=50000.0).contains(n)).map(Goal) }
        if let Some(c) = STEPS.captures(&s) { return thousands(&c[1], &c[2]).map(Steps) }
        if let Some((sp, min)) = sport(&s) { return Some(Did(sp, min)) }
        if let Some(c) = ATE.captures(&s) {
            let past = Regex::new(r"(?i)\b(?:yesterday|hier)\b").unwrap().is_match(&s);
            let what = WHEN.replace_all(&c[3], "").trim().to_string();
            if !what.is_empty() { return Some(Ate(what, past, c.get(1).is_some())) }
        }
        if let Some(c) = WORTH.captures(&s) { return Some(Worth(c[1].trim().into(), c[2].parse().ok()?)) }
    }
    (ABOUT.is_match(&s) && ME.is_match(&s) && (question || Regex::new(r"(?i)^(?:how|what|should|can|am|is|do|does|why|which|help|i want|i need|i'd like|comment|est-ce|combien|pourquoi|quel|aide|je veux|je voudrais|dois-je|puis-je)\b").unwrap().is_match(&s))).then_some(Ask)
}

/// "I ran for 30 minutes", "j'ai fait une heure de vélo"
fn sport(s: &str) -> Option<(Sport, f64)> {
    if !Regex::new(r"(?i)^(?:(?:today|this morning|ce matin|aujourd'hui|hier),? )?(?:i(?:'ve| have)?(?: just)? |j'ai |je viens de |je me suis )").unwrap().is_match(s) { return None }
    let c = DURING.captures(s)?;
    let n = match c[1].to_lowercase().as_str() { "a" | "an" | "one" | "une" => 1.0, "half an" | "une demi" => 0.5, "deux" | "two" => 2.0, x => x.parse().ok()? };
    // "1h30": its first digit came with the h
    let after = c[2].chars().last().filter(char::is_ascii_digit).and_then(|a| format!("{a}{}", s[c.get(2)?.end()..].chars().take_while(char::is_ascii_digit).collect::<String>()).parse::<f64>().ok());
    let min = if let Some(a) = after { n * 60.0 + a } else if c[2].to_lowercase().starts_with('h') { n * 60.0 + c.get(3).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.0) } else { n };
    let f = fold(s);
    let x = SPORTS.iter().find(|x| Regex::new(&format!(r"\b(?:{})\b", x.0)).unwrap().is_match(&f))?;
    (1.0..=600.0).contains(&min).then_some((Sport { en: x.3, fr: x.4, met: x.1, foot: x.2 }, min))
}

// ------------------------------------------------------------------------------------------------- the notebook

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day {
    pub day: String,
    pub steps: Option<f64>,
    /// active calories measured by the watch
    pub active: Option<f64>,
    pub water: f64,
    pub weight: Option<f64>,
    /// kcal told by the owner: on foot, and other sports
    pub foot: f64,
    pub sport: f64,
    /// kcal, protein, carbs, fat
    pub eaten: [f64; 4],
    pub meals: i64,
}
impl Day {
    /// Calories burned by moving, and whether the watch measured them.
    pub fn moved(&self, p: &Profile) -> Option<(f64, bool)> {
        if let Some(a) = self.active { return Some((a, true)) }
        if self.steps.is_none() && self.foot + self.sport == 0.0 { return None }
        // a run is in the steps already
        Some((self.steps.map_or(0.0, |s| p.steps_kcal(s)).max(self.foot) + self.sport, false))
    }
}

pub struct Coach { db: Mutex<Connection> }

pub fn key(d: NaiveDate) -> String { d.format("%Y-%m-%d").to_string() }

impl Coach {
    pub fn open(root: &Path) -> rusqlite::Result<Self> {
        let dir = root.join("data");
        let _ = std::fs::create_dir_all(&dir);
        let db = Connection::open(dir.join("coach.db"))?;
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS day (day TEXT PRIMARY KEY, steps REAL, active REAL, water REAL NOT NULL DEFAULT 0, weight REAL);
            CREATE TABLE IF NOT EXISTS food (id INTEGER PRIMARY KEY AUTOINCREMENT, day TEXT NOT NULL, ts REAL NOT NULL, name TEXT NOT NULL, kcal REAL, protein REAL, carbs REAL, fat REAL, meal INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS sport (id INTEGER PRIMARY KEY AUTOINCREMENT, day TEXT NOT NULL, name TEXT NOT NULL, kcal REAL NOT NULL, foot INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS own (name TEXT PRIMARY KEY, kcal REAL NOT NULL);
            CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")?;
        Ok(Self { db: Mutex::new(db) })
    }
    fn run(&self, sql: &str, args: impl rusqlite::Params) -> i64 {
        let db = self.db.lock();
        match db.execute(sql, args) { Ok(_) => db.last_insert_rowid(), Err(e) => { eprintln!("[coach] {e}"); 0 } }
    }
    pub fn note(&self, k: &str) -> Option<String> {
        self.db.lock().query_row("SELECT value FROM meta WHERE key = ?1", [k], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn set_note(&self, k: &str, v: &str) {
        self.run("INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![k, v]);
    }
    pub fn profile(&self) -> Profile {
        self.note("profile").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn set_profile(&self, p: &Profile) -> bool {
        p.fits() && { self.set_note("profile", &serde_json::to_string(p).unwrap_or_default()); true }
    }
    fn put(&self, day: &str, what: &str, n: f64) {
        self.run(&format!("INSERT INTO day(day, {what}) VALUES(?1, ?2) ON CONFLICT(day) DO UPDATE SET {what} = excluded.{what}"), params![day, n]);
    }
    /// What the watch counted so far today. The last word wins.
    pub fn counted(&self, day: &str, steps: Option<f64>, active: Option<f64>) {
        if let Some(n) = steps.filter(|n| (0.0..200_000.0).contains(n)) { self.put(day, "steps", n.round()) }
        if let Some(n) = active.filter(|n| (0.0..15_000.0).contains(n)) { self.put(day, "active", n) }
    }
    pub fn weighed(&self, day: &str, kg: f64) -> bool {
        let mut p = self.profile();
        p.kg = (kg * 10.0).round() / 10.0;
        p.kg > 0.0 && self.set_profile(&p) && { self.put(day, "weight", p.kg); true }
    }
    pub fn drank(&self, day: &str, ml: f64) {
        let ml = (self.day(day).water + ml).clamp(0.0, 15_000.0);
        self.put(day, "water", ml);
    }
    /// What is noted together is one meal: "undo" takes it back whole.
    pub fn ate(&self, day: &str, ts: f64, all: &[Eaten]) {
        let meal = self.db.lock().query_row("SELECT COALESCE(MAX(meal), 0) + 1 FROM food", [], |r| r.get::<_, i64>(0)).unwrap_or(1);
        for e in all {
            if e.water > 0.0 { self.drank(day, e.water); continue }
            self.run("INSERT INTO food(day, ts, name, kcal, protein, carbs, fat, meal) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", params![day, ts, e.name, e.has[0], e.has[1], e.has[2], e.has[3], meal]);
        }
    }
    pub fn undo(&self, day: &str) -> Option<String> {
        let all: Vec<(i64, String)> = {
            let db = self.db.lock();
            let mut st = db.prepare("SELECT meal, name FROM food WHERE meal = (SELECT MAX(meal) FROM food WHERE day = ?1) ORDER BY id").ok()?;
            let rows = st.query_map([day], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
            rows.flatten().collect()
        };
        self.run("DELETE FROM food WHERE meal = ?1", [all.first()?.0]);
        Some(all.into_iter().map(|a| a.1).collect::<Vec<_>>().join(", "))
    }
    pub fn remove(&self, id: i64) { self.run("DELETE FROM food WHERE id = ?1", [id]); }
    pub fn foods(&self, day: &str) -> Vec<(i64, f64, String, f64)> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT id, ts, name, kcal FROM food WHERE day = ?1 ORDER BY id") else { return vec![] };
        st.query_map([day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|r| r.flatten().collect()).unwrap_or_default()
    }
    pub fn trained(&self, day: &str, name: &str, kcal: f64, foot: bool) {
        self.run("INSERT INTO sport(day, name, kcal, foot) VALUES(?1,?2,?3,?4)", params![day, name, kcal, foot]);
    }
    pub fn learn(&self, name: &str, kcal: f64) {
        self.run("INSERT INTO own(name, kcal) VALUES(?1, ?2) ON CONFLICT(name) DO UPDATE SET kcal = excluded.kcal", params![name.trim().to_lowercase(), kcal]);
    }
    pub fn own(&self) -> Vec<Own> {
        let db = self.db.lock();
        let Ok(mut st) = db.prepare("SELECT name, kcal FROM own") else { return vec![] };
        let all = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default();
        all.into_iter().map(|(n, k)| (words(&n), n, k)).filter(|o| !o.0.is_empty()).collect()
    }
    pub fn day(&self, day: &str) -> Day {
        let db = self.db.lock();
        let (steps, active, water, weight) = db.query_row("SELECT steps, active, water, weight FROM day WHERE day = ?1", [day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap_or((None, None, 0.0, None));
        let (eaten, meals) = db.query_row("SELECT TOTAL(kcal), TOTAL(protein), TOTAL(carbs), TOTAL(fat), COUNT(DISTINCT meal) FROM food WHERE day = ?1", [day],
            |r| Ok(([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?], r.get(4)?))).unwrap_or_default();
        let (foot, sport) = db.query_row("SELECT TOTAL(CASE WHEN foot THEN kcal END), TOTAL(CASE WHEN NOT foot THEN kcal END) FROM sport WHERE day = ?1", [day], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or_default();
        Day { day: day.into(), steps, active, water, weight, foot, sport, eaten, meals }
    }
    /// The last 7 days, today last.
    pub fn week(&self, today: NaiveDate) -> Vec<Day> {
        (0..7).rev().map(|i| self.day(&key(today - Duration::days(i)))).collect()
    }
    /// How many days in a row reached the step goal. Today counts once it's reached.
    pub fn row(&self, today: NaiveDate, goal: f64) -> u32 {
        let good = |i: i64| self.day(&key(today - Duration::days(i))).steps.is_some_and(|s| s >= goal);
        let from = i64::from(!good(0));
        (from..400).take_while(|i| good(*i)).count() as u32
    }
    /// What to eat today: it follows how much the owner moves, and doesn't fall in the morning before he has.
    pub fn target(&self, p: &Profile, today: NaiveDate) -> Option<f64> {
        if !p.known() { return None }
        let week = self.week(today);
        let moved = |d: &Day| d.moved(p);
        let past: Vec<f64> = week[..6].iter().filter_map(|d| moved(d).map(|m| m.0)).collect();
        let usual = (!past.is_empty()).then(|| past.iter().sum::<f64>() / past.len() as f64);
        let now = moved(&week[6]);
        let active = match (now, usual) { (Some(a), Some(b)) => Some(a.0.max(b)), (Some(a), None) => Some(a.0.max(p.rest() * 0.15)), (None, b) => b };
        let felt = now.map_or_else(|| week[..6].iter().rev().find_map(moved).is_some_and(|m| m.1), |m| m.1);
        Some(p.target(active, felt))
    }
    pub fn lately(&self) -> Vec<usize> {
        self.note("lately").map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default()
    }
    pub fn proposed(&self, id: usize) {
        let mut l = self.lately();
        l.retain(|x| *x != id);
        l.insert(0, id);
        l.truncate(20);
        self.set_note("lately", &l.iter().map(usize::to_string).collect::<Vec<_>>().join(","));
    }
    pub fn wipe(&self) {
        let _ = self.db.lock().execute_batch("DELETE FROM day; DELETE FROM food; DELETE FROM sport; DELETE FROM own; DELETE FROM meta; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

/// Twenty minutes without any equipment; another one each day.
pub fn session(p: &Profile, today: NaiveDate, lang: &str) -> String {
    if p.care || p.age >= 65.0 {
        return t(lang, "A calm session, sir: walk 15 minutes at a pace where you can still talk, then 5 minutes of gentle stretching. Ask your doctor before anything harder.",
            "Une séance calme, monsieur : marchez 15 minutes en pouvant encore parler, puis étirez-vous doucement 5 minutes. Demandez à votre médecin avant d'en faire plus.").into();
    }
    let all = [
        ("Legs and heart: 12 squats, 10 lunges on each side, 20 jumping jacks, a 30 second wall sit", "Jambes et cœur : 12 squats, 10 fentes de chaque côté, 20 jumping jacks, 30 secondes de chaise contre un mur"),
        ("Upper body: 10 push-ups (on your knees if needed), 10 chair dips, a 30 second plank, 12 shoulder taps on each side", "Haut du corps : 10 pompes (sur les genoux si besoin), 10 dips sur une chaise, 30 secondes de planche, 12 touches d'épaules de chaque côté"),
        ("Core: 15 glute bridges, 12 dead bugs on each side, a 20 second side plank on each side, 20 mountain climbers", "Abdos et dos : 15 ponts fessiers, 12 dead bugs de chaque côté, 20 secondes de planche latérale de chaque côté, 20 mountain climbers"),
    ];
    let x = all[today.num_days_from_ce() as usize % 3];
    t(lang, "Today's session, sir, about 20 minutes. Warm up for 3 minutes, then 3 rounds with a minute of rest between them. {}. Stop if something hurts. Tell me when it's done: \"I trained for 20 minutes\".",
        "Votre séance du jour, monsieur, environ 20 minutes. Échauffez-vous 3 minutes, puis 3 tours avec une minute de repos entre chaque. {}. Arrêtez si quelque chose fait mal. Dites-moi ensuite : « je me suis entraîné 20 minutes ».").replace("{}", t(lang, x.0, x.1))
}

#[cfg(test)]
#[path = "coach_tests.rs"]
mod tests;
