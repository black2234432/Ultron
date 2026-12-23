//! How a 3D model moves: "a dragon that flies", "make it dance", "animate it". Blender's side is do_motion in
//! blender_link.py: it moves the whole thing in a loop, and bends the wings, legs or body of a sculpted model.
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub kind: &'static str,
    /// one loop
    pub seconds: f64,
}

/// (kind, words)
const KINDS: &[(&str, &str)] = &[
    ("fly", r"fl(?:y|ies|ying)|vole(?:r|nt)?|volant(?:e|s|es)?|s'envoler?|en vol"),
    ("spin", r"spin(?:s|ning)?|rotat(?:e|es|ing)|turn(?:s|ing)?(?: (?:a)?round)?|tourne(?:r|nt)?|tournant(?:e|s)?|pivoter?"),
    ("bounce", r"bounc(?:e|es|ing)|jump(?:s|ing)?|hop(?:s|ping)?|saute(?:r|nt)?|sautant|rebondi(?:r|t|ssant)"),
    ("float", r"float(?:s|ing)?|hover(?:s|ing)?|flotte(?:r|nt)?|flottant(?:e|s)?"),
    ("swim", r"swim(?:s|ming)?|nage(?:r|nt)?|nageant"),
    ("walk", r"walk(?:s|ing)?|run(?:s|ning)?|marche(?:r|nt)?|marchant|cour(?:ir|t|ant)"),
    ("dance", r"danc(?:e|es|ing)|danse(?:r|nt)?|dansant"),
    ("shake", r"shak(?:e|es|ing)|trembl(?:e|es|ing|er|ant)|vibrat(?:e|es|ing)|vibrer?"),
    ("sway", r"sway(?:s|ing)?|swing(?:s|ing)?|(?:se )?balance(?:r|nt)?"),
    ("grow", r"grow(?:s|ing)?|grandi(?:r|t|ssant)|pousser?"),
    ("alive", r"breath(?:e|es|ing)|respire(?:r|nt)?|move(?:s)?|moving|bouge(?:r|nt)?|come(?:s)? alive|animate[ds]?|animé(?:e|s|es)?"),
];
static WORDS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| KINDS.iter().map(|k| (k.0, Regex::new(&format!("(?i)^(?:{})$", k.1)).expect("regex"))).collect());
fn any() -> String {
    KINDS.iter().map(|k| k.1).collect::<Vec<_>>().join("|")
}
const HOW: &str = r"(?:\s+(?:around|away|about|in the (?:air|sky|wind|water)|on the spot|dans (?:l'air|le ciel|le vent|l'eau)|en l'air|sur place|too|as well|aussi))*((?:\s+(?:very|really|très))?\s+(?:slowly|fast|quickly|lentement|doucement|vite|rapidement))?(?:\s+(?:around|in the (?:air|sky|wind|water)))?";
static SLOW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)slowly|lentement|doucement").expect("regex"));
/// "a dragon that flies", "a dragon and make it fly", "a flying dragon" said with "animated"
static AFTER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(
    r"(?i)^(.+?)(?:\s*,)?\s+(?:(?:that|which|who|qui|and|et|then|puis|avec|with)\s+)?(?:(?:is|are|can|est|peut|make (?:it|him|her)|let it|fais[- ](?:le|la)|en train d(?:e |'))\s*)?({}){HOW}$", any())).expect("regex"));
static BEFORE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(flying|dancing|swimming|spinning|bouncing|floating|jumping|walking|animated|moving)\s+(\p{L}+)").expect("regex"));
static AND_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^((?:make|create|model|build|sculpt|generate|design|fais|crée|cree|modélise|modelise|sculpte|génère)(?:[- ](?:me|moi))?)\s+(?:and|et)\s+anim(?:ate|e)\s+").expect("regex"));
static NEW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:animate|anime)\s+((?:a|an|un|une)\s+.+)$").expect("regex"));
static FILM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:an?\s+|une\s+)?(?:3[- ]?d\s+)?animation\s+(?:3[- ]?d\s+)?(?:of|de|d')\s*").expect("regex"));
/// names of things, not of movements
const THINGS: &[&str] = &["pool", "shoe", "shoes", "carpet", "stick", "wheel", "castle", "chair", "saucer", "machine"];

fn kind(w: &str) -> Option<&'static str> {
    WORDS.iter().find(|k| k.1.is_match(w.trim())).map(|k| k.0)
}
fn motion(w: &str, how: Option<&str>) -> Option<Motion> {
    let kind = kind(w)?;
    Some(Motion { kind, seconds: how.map_or(4.0, |h| if SLOW_RE.is_match(h) { 8.0 } else { 2.0 }) })
}

/// "make a dragon that flies" -> ("make a dragon", fly). The same text when nothing moves.
pub fn split(text: &str) -> (String, Option<Motion>) {
    let alive = Some(Motion { kind: "alive", seconds: 4.0 });
    let mut text = text.trim().to_string();
    let mut said = None;
    if let Some(c) = AND_RE.captures(&text) {
        (text, said) = (format!("{} {}", &c[1], &text[c[0].len()..]), alive);
    } else if let Some(c) = NEW_RE.captures(&text) {
        (text, said) = (format!("make {}", &c[1]), alive);
    } else if FILM_RE.is_match(&text) {
        (text, said) = (FILM_RE.replace(&text, "a 3D model of ").into_owned(), alive);
    }
    if let Some(c) = AFTER_RE.captures(&text) {
        // "make it fly" isn't a new thing (blender.rs), "make a run" isn't a motion
        if let Some(m) = motion(&c[2], c.get(3).map(|m| m.as_str())).filter(|_| c[1].split_whitespace().count() >= 3 || said.is_some() || c[1].starts_with("sculpt")) {
            let rest = c[1].to_string();
            return (split(&rest).0, Some(m));
        }
    }
    if let Some(c) = BEFORE_RE.captures(&text).filter(|c| !THINGS.contains(&c[2].to_lowercase().as_str())) {
        let m = motion(if c[1].eq_ignore_ascii_case("moving") { "moving" } else { &c[1] }, None);
        let at = c.get(1).expect("a word");
        let rest = format!("{}{}", &text[..at.start()], text[at.end()..].trim_start());
        return (rest, m.or(said));
    }
    (text, said)
}

static IT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:make|let|have)\s+(.+?)\s+({}){HOW}$", any())).expect("regex"));
static FR_IT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^fais[- ](le|la|les)\s+({}){HOW}$", any())).expect("regex"));
static FR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^fais\s+({})\s+((?:le|la|les|l')\s*.+?)((?:\s+très)?\s+(?:lentement|doucement|vite|rapidement))?$", any())).expect("regex"));
static ANIMATE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:animate\s+(.+)|anime[- ](?:le|la|les)|anime\s+(.+))$").expect("regex"));
static STILL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:(?:stop|remove|delete|clear|arrête|supprime|enlève|retire)\s+(?:the |its |l'|son )?(?:animation|motion|movement|mouvement)|(?:make|let)\s+it\s+(?:stop|still|stand still)|stop\s+(?:moving|dancing|flying|spinning))$").expect("regex"));

/// About something that is already there: "make it fly", "animate the robot", "fais-le danser", "stop the animation".
/// (what, motion); None as the motion: it stops.
pub fn existing(text: &str) -> Option<(String, Option<Motion>)> {
    let text = text.trim();
    if STILL_RE.is_match(text) {
        return Some(("last".into(), None));
    }
    let new = |w: &str| ["a ", "an ", "un ", "une ", "me "].iter().any(|a| w.to_lowercase().starts_with(a))
        // "the same dragon again that flies"
        || [" that", " which", " who", " and", " again"].iter().any(|a| w.to_lowercase().ends_with(a));
    if let Some(c) = IT_RE.captures(text).filter(|c| !new(&c[1])) {
        return Some((c[1].into(), Some(motion(&c[2], c.get(3).map(|m| m.as_str()))?)));
    }
    if let Some(c) = FR_IT_RE.captures(text) {
        return Some(("last".into(), Some(motion(&c[2], c.get(3).map(|m| m.as_str()))?)));
    }
    if let Some(c) = FR_RE.captures(text) {
        return Some((c[2].into(), Some(motion(&c[1], c.get(3).map(|m| m.as_str()))?)));
    }
    let c = ANIMATE_RE.captures(text)?;
    let what = c.get(1).or(c.get(2)).map_or("last", |m| m.as_str());
    (!new(what)).then(|| (what.into(), motion("moving", None)))
}

pub fn action(what: &str, m: Option<Motion>) -> Value {
    match m {
        Some(m) => json!({"do": "motion", "what": what, "kind": m.kind, "seconds": m.seconds}),
        None => json!({"do": "motion", "what": what, "kind": "none"}),
    }
}

static WINGLESS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:rocket|plane|airplane|aircraft|jet|helicopter|drone|ship|spaceship|ufo|balloon|car|robot|astronaut|cloud|wings?)\b").expect("regex"));
/// What the painter should show, so that there is something to move.
pub fn pose(thing: &str, m: Option<Motion>) -> String {
    match m.map(|m| m.kind) {
        Some("fly") if WINGLESS_RE.is_match(thing) => format!("{thing} flying"),
        Some("fly") => format!("{thing} flying with wings spread wide"),
        Some("swim") => format!("{thing} swimming"),
        Some("walk") => format!("{thing} standing on its legs"),
        Some("dance") => format!("{thing} standing"),
        _ => thing.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_things_that_move() {
        for (say, rest, kind) in [
            ("make a red dragon that flies", "make a red dragon", "fly"), ("make a dragon flying in the sky", "make a dragon", "fly"), ("make a 3D model of a robot and make it dance", "make a 3D model of a robot", "dance"),
            ("make a flying dragon", "make a dragon", "fly"), ("model and animate a dragon", "model a dragon", "alive"), ("create and animate a fish swimming", "create a fish", "swim"),
            ("animate a cat", "make a cat", "alive"), ("make a 3D animation of an eagle flying", "make a 3D model of an eagle", "fly"), ("fais un dragon rouge qui vole", "fais un dragon rouge", "fly"),
            ("crée un robot en train de danser", "crée un robot", "dance"), ("fais un dragon 3D animé", "fais un dragon 3D", "alive"), ("make a robot which walks slowly", "make a robot", "walk"),
            ("make a red dragon", "make a red dragon", ""), ("make a running shoe", "make a running shoe", ""), ("make a flying carpet", "make a flying carpet", ""), ("add a red cube", "add a red cube", ""),
        ] {
            let (r, m) = split(say);
            assert_eq!((r.as_str(), m.map_or("", |m| m.kind)), (rest, kind), "{say}");
        }
        assert_eq!(split("make a robot which walks slowly").1.unwrap().seconds, 8.0);
        assert_eq!(pose("red dragon", split("make a dragon that flies").1), "red dragon flying with wings spread wide");
    }

    #[test]
    fn things_already_there() {
        for (say, what, kind) in [
            ("make it fly", "it", "fly"), ("make the red dragon dance fast", "the red dragon", "dance"), ("animate it", "it", "alive"), ("animate the robot", "the robot", "alive"),
            ("fais-le voler", "last", "fly"), ("fais danser le robot", "le robot", "dance"), ("anime-le", "last", "alive"), ("stop the animation", "last", ""), ("make it spin slowly", "it", "spin"),
        ] {
            let (w, m) = existing(say).expect(say);
            assert_eq!((w.as_str(), m.map_or("", |m| m.kind)), (what, kind), "{say}");
        }
        for say in ["make it bigger", "make a dragon fly", "make the roof green", "animate a cat", "add a cube", "rotate it 45 degrees", "make the same dragon again that flies"] {
            assert_eq!(existing(say), None, "{say}");
        }
    }
}
