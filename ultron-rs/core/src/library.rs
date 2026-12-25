//! The 3D library: 45,000 models made by artists, a fifth of them animated, chosen from Objaverse (Hugging Face) with the
//! descriptions of Cap3D. The catalogue (data/library.zip) is inside Ultron: he searches it on this PC, without the internet.
//! Only the file of the chosen model is downloaded. What is said about it in the chat: librarian.rs.
use crate::blender::{self, POLITE_RE};
use crate::motion::{self, Motion};
use regex::Regex;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Objaverse, at the version the catalogue was made from.
pub const FROM: &str = "https://huggingface.co/datasets/allenai/objaverse/resolve/d77892b9b88fbd7967754d6f022fe8fe2bec15a9";

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    /// its folder at Hugging Face
    shelf: u32,
    pub free: bool,
    pub animated: bool,
    pub kb: u64,
    likes: u32,
    pub author: String,
    pub name: String,
    says: String,
    tags: String,
}

impl Model {
    fn read(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let mut next = || f.next();
        let id = next()?.to_string();
        if !(20..=40).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) { return None } // (it becomes the name of a file)
        Some(Self { id, shelf: next()?.parse().ok()?, free: next()? == "0", animated: next()? == "1", kb: next()?.parse().ok()?, likes: next()?.parse().ok()?,
                    author: next()?.into(), name: next()?.into(), says: next()?.into(), tags: next()?.into() })
    }
    pub fn url(&self, from: &str) -> String {
        format!("{from}/glbs/000-{:03}/{}.glb", self.shelf, self.id)
    }
    pub fn file(&self, dir: &Path) -> PathBuf {
        dir.join(format!("{}.glb", self.id))
    }
    /// The licence asks that the artist is named.
    pub fn credit(&self) -> String {
        format!("\"{}\" by {} ({})", self.name, self.author, if self.free { "CC0" } else { "CC BY 4.0" })
    }
    /// For the file of the credits: where the model comes from.
    pub fn source(&self) -> String {
        format!("{} https://sketchfab.com/3d-models/{}", self.credit(), self.id)
    }
}

/// Words without their plural.
fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
        .map(|w| if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w.to_string() }).collect()
}

/// They say nothing about what a model shows.
const PLAIN: &[&str] = &["a", "an", "the", "of", "in", "with", "and", "3d", "model", "low", "poly", "lowpoly", "free", "animated", "animation", "rigged", "rig", "stylized", "simple", "cartoon",
                         "realistic", "download", "game", "ready", "blender", "version", "new", "my", "v1", "v2"];

/// How well a model answers to the words; 0: it doesn't.
fn score(ask: &[String], m: &Model) -> f64 {
    let (name, says, tags) = (words(&m.name), words(&m.says), words(&m.tags));
    let mut s = 0.0;
    for w in ask {
        let one = if name.contains(w) { 3.0 } else { 0.0 } + if says.contains(w) { 2.0 } else { 0.0 } + if tags.contains(w) { 1.0 } else { 0.0 };
        if one < 2.0 { return 0.0 }
        s += one;
    }
    // the last word is the thing: a "dragon dagger" or a "castle door" isn't a dragon or a castle
    let more = name.iter().filter(|w| !ask.contains(w) && !PLAIN.contains(&w.as_str()) && w.parse::<u32>().is_err()).count();
    // one dragon, not a set of dragons
    let set = m.name.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w.ends_with('s') && !ask.iter().any(|a| a == w) && words(w).iter().any(|x| ask.contains(x)));
    s - 0.8 * more as f64 - if set { 0.8 } else { 0.0 } + 0.35 * (1.0 + m.likes as f64).log10()
}

/// The models that show it, the best first. `moving`: the animated ones before the others.
pub fn find(what: &str, moving: bool, n: usize) -> Vec<Model> {
    let mut ask = words(what);
    ask.retain(|w| !PLAIN.contains(&w.as_str()));
    if ask.is_empty() { return vec![] }
    let mut text = String::new();
    let read = zip::ZipArchive::new(std::io::Cursor::new(include_bytes!("../data/library.zip"))).ok().and_then(|mut z| z.by_index(0).ok()?.read_to_string(&mut text).ok());
    if read.is_none() { return vec![] }
    let first = ask[0].clone();
    let mut found: Vec<(f64, Model)> = text.lines().filter(|l| l.to_lowercase().contains(&first)).filter_map(|l| {
        let m = Model::read(l)?;
        let s = score(&ask, &m);
        (s > 0.0).then(|| (s + if m.animated { if moving { 4.0 } else { 0.3 } } else { 0.0 }, m))
    }).collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen = HashSet::new();
    found.into_iter().map(|f| f.1).filter(|m| seen.insert((m.name.to_lowercase(), m.author.clone()))).take(n).collect()
}

/// A downloaded file is what it should be.
pub fn whole(file: &Path) -> bool {
    let mut b = [0u8; 12];
    let Ok(size) = std::fs::metadata(file).map(|m| m.len()) else { return false };
    std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b[..4] == b"glTF" && u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as u64 == size
}

// ------------------------------------------------------------------------------------------------- what the owner says

macro_rules! rx {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("regex"));
    };
}
rx!(FIND_RE, r"(?i)^(?:find|get|fetch|bring|import|load|download|search(?: for)?|look for|show|trouve[rz]?|cherche[rz]?|importe[rz]?|récupère|recupere|montre|charge|télécharge|telecharge|apporte)(?:[- ](?:me|moi|us|nous))?\s+(.+)$");
rx!(FROM_RE, r"(?i)\s*\b(?:from|in|out of|dans|de|depuis|à partir de)\s+(?:the|your|my|la|ta|ma|votre)\s+(?:3[- ]?d\s+)?(?:library|catalogue?|bibliothèque|bibliotheque)(?:\s+3d)?\b");
rx!(MODEL_RE, r"(?i)^(?:(?:a|an|some|the|another|un|une|des|le|la|l'|un autre)\s*)?((?:animated|moving|animé|real|good|free|nice|bon|beau)\s+)?(?:(?:3[- ]?d\s+)(?:models?|objects?|modèles?|modeles?|objets?)|(?:models?|modèles?|modeles?|objets?)\s+3[- ]?d(?:\s+animée?)?|3[- ]?d)\s*(?:of|for|de|du|d'|:)?\s*(.+)$");
rx!(IN_3D_RE, r"(?i)\s+(?:in|en)\s+3[- ]?d$");
rx!(MOVING_RE, r"(?i)\s*\b(?:animated|moving|animée?s?|qui bouge|that moves)\b");
rx!(ARTICLE_RE, r"(?i)^(?:(?:a|an|the|some|another|un|une|des|le|la|les|de|du)\s+|[ld]'\s*)+");
rx!(ELSEWHERE_RE, r"(?i)\b(?:google|internet|web|online|en ligne|youtube|spotify|sketchfab|thingiverse|files?|fichiers?|folder|dossier|photos?|pictures?|images?|videos?|vidéos?|printers?|imprimantes?|software|logiciels?|games?|jeux?|movies?|films?|glasses|lunettes)\b");

#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// "red dragon", as the owner said it
    pub what: String,
    /// "a horse that walks"
    pub motion: Option<Motion>,
    /// an animated one
    pub moving: bool,
}

/// "find me a 3D model of a dragon", "import a walking horse in Blender", "get a castle from the library".
pub fn ask(text: &str) -> Option<Want> {
    let text = POLITE_RE.replace_all(text.trim(), "").replace('’', "'");
    let text = text.trim_matches(|c: char| " ,.!?".contains(c));
    let task = blender::without_blender(text);
    let task = POLITE_RE.replace_all(task.trim(), "").trim().to_string();
    let x = FIND_RE.captures(&task)?[1].to_string();
    let y = FROM_RE.replace(&x, "").into_owned();
    let (x, mut sure) = (y.trim().to_string(), y != x || task != text);
    let (x, moving) = match MOVING_RE.find(&x) {
        Some(_) => (MOVING_RE.replace_all(&x, "").trim().to_string(), true),
        None => (x, false),
    };
    let x = if let Some(c) = MODEL_RE.captures(&x) { sure = true; c[2].to_string() } else { x };
    let y = IN_3D_RE.replace(&x, "").into_owned();
    sure |= y != x;
    if !sure || ELSEWHERE_RE.is_match(&y) { return None }
    let (rest, motion) = motion::split(&format!("make a {}", ARTICLE_RE.replace(&y, "")));
    let what = rest.strip_prefix("make a ").unwrap_or(&y).trim_matches(|c: char| " ,.!:\"".contains(c)).to_string();
    let what = ARTICLE_RE.replace(&what, "").into_owned();
    // "import it in Blender", "show me the scene": nothing to look for
    let nothing = ["it", "this", "that", "me", "one", "ça", "cela", "scene", "scène", "model", "models", "modèle", "library", "bibliothèque", "something"];
    (what.chars().filter(|c| c.is_alphabetic()).count() >= 2 && what.chars().count() <= 60 && !nothing.contains(&what.to_lowercase().as_str()))
        .then_some(Want { what, motion, moving: moving || motion.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_is_asked() {
        for q in ["dragon", "horse", "eagle", "skeleton", "guitar", "penguin", "robot", "shark", "car", "castle", "phoenix", "butterfly", "chair", "sword", "tree", "treasure chest", "red car", "knight", "wolf", "spaceship"] {
            let f = find(q, false, 5);
            assert!(f.len() == 5, "{q}: {}", f.len());
            let last = q.split(' ').next_back().unwrap();
            assert!(f[0].name.to_lowercase().contains(last) || f[0].says.to_lowercase().contains(last), "{q}: {:?}", f[0]);
            println!("{q}: {}", f.iter().take(3).map(Model::credit).collect::<Vec<_>>().join(" | "));
        }
        assert!(find("horse", true, 3).iter().all(|m| m.animated));
        assert!(find("dragons", false, 1) == find("a dragon", false, 1) && find("zzyzx", false, 1).is_empty() && find("the", false, 1).is_empty());
    }

    #[test]
    fn the_catalogue_is_clean() {
        let mut text = String::new();
        zip::ZipArchive::new(std::io::Cursor::new(include_bytes!("../data/library.zip"))).unwrap().by_index(0).unwrap().read_to_string(&mut text).unwrap();
        let all: Vec<Model> = text.lines().map(|l| Model::read(l).unwrap_or_else(|| panic!("{l}"))).collect();
        assert_eq!(all.len(), 45_000);
        assert!(all.iter().filter(|m| m.animated).count() > 8_000);
        for m in &all {
            assert!(!crate::sculptor::refused(&format!("{} {} {}", m.name, m.says, m.tags)) && !m.author.is_empty() && !m.author.contains('@') && m.kb <= 15_000 && m.shelf < 1000, "{m:?}");
        }
        let m = &all[0];
        assert_eq!(m.url(FROM), format!("{FROM}/glbs/000-111/{}.glb", m.id));
        assert_eq!((m.credit(), m.source().contains(&m.id)), ("\"phoenix bird\" by NORBERTO-3D (CC BY 4.0)".into(), true));
    }

    #[test]
    fn what_the_owner_says() {
        let said = |t: &str| ask(t).map_or("-".into(), |w| format!("{}{}{}", w.what, if w.moving { " moving" } else { "" }, w.motion.map_or(String::new(), |m| format!(" {}", m.kind))));
        for (say, want) in [
            ("find me a 3D model of a dragon", "dragon"), ("Can you get me a red sports car from the library please?", "red sports car"), ("import a castle in Blender", "castle"),
            ("find an animated 3D model of a horse", "horse moving"), ("show me a 3D penguin", "penguin"), ("find a walking robot in the library", "robot moving walk"),
            ("get a 3D model of a dragon that flies", "dragon moving fly"), ("find a guitar in 3D", "guitar"), ("in Blender, bring a treasure chest", "treasure chest"),
            ("trouve-moi un modèle 3D de dragon", "dragon"), ("cherche un cheval animé dans la bibliothèque", "cheval moving"), ("importe un château dans Blender", "château"),
            ("trouve un objet 3D d'épée", "épée"),
            // for others
            ("find a restaurant", "-"), ("search for 3D printers", "-"), ("import it in Blender", "-"), ("find me a 3D game", "-"), ("search the web for 3D models of cars", "-"),
            ("make a 3D model of a dragon", "-"), ("show me my files", "-"), ("get the weather", "-"), ("show me the scene in Blender", "-"), ("play dragon", "-"), ("what is a 3D model of a dragon?", "-"),
        ] {
            assert_eq!(said(say), want, "{say}");
        }
    }

    #[test]
    fn a_whole_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.glb");
        assert!(!whole(&f));
        for (b, ok) in [(&b"glTF\x02\0\0\0\x0c\0\0\0"[..], true), (b"glTF\x02\0\0\0\xff\0\0\0", false), (b"<html>sorry</html>", false), (b"", false)] {
            std::fs::write(&f, b).unwrap();
            assert_eq!(whole(&f), ok);
        }
    }
}
