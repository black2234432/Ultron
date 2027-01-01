//! Ultron's two languages (English / French). Port of app/i18n.py.
use regex::Regex;
use std::sync::LazyLock;

static FR_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(le|la|les|un|une|des|du|mets|mettre|ouvre|ouvrir|lance|minuteur|rappelle|ajoute|cherche|recherche|souviens|retiens|verrouille|bonjour|bonsoir|salut|merci|quoi|est-ce|c'est|qu'est|pour|moi|toi|dans|avec|quel|quelle|comment|pourquoi|aujourd'hui|demain|météo|heure|objectif|tâche|s'il|stp|svp|je|tu|nous|vous|mon|ma|mes|joue|jouer|ferme|fermer|quitte|quitter|chanson|chansons|musique|suivant|suivante|titre|morceau|baisse|monte|coupe|reprends|passe|sourdine|capture|ordinateur|ordi|plus|moins|fort|j['’]ai|pas|faim|repas|bilan|manger|combien)\b",
    )
    .unwrap()
});
static FR_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[éèêàâçùûôîœ]").unwrap());

/// "fr" if the text looks French, else "en".
pub fn detect_lang(text: &str) -> &'static str {
    if FR_CHARS.is_match(text) || FR_WORDS.is_match(text) {
        "fr"
    } else {
        "en"
    }
}

/// Pick the English or French sentence.
pub fn t<'a>(lang: &str, en: &'a str, fr: &'a str) -> &'a str {
    if lang == "fr" {
        fr
    } else {
        en
    }
}

/// Owned version for formatted strings.
pub fn ts(lang: &str, en: String, fr: String) -> String {
    if lang == "fr" {
        fr
    } else {
        en
    }
}

pub fn fmt_duration(seconds: f64, lang: &str) -> String {
    let seconds = seconds.round() as i64;
    let (h, rem) = (seconds / 3600, seconds % 3600);
    let (m, s) = (rem / 60, rem % 60);
    let mut parts = vec![];
    if h > 0 {
        parts.push(format!("{h} {}", t(lang, if h == 1 { "hour" } else { "hours" }, if h == 1 { "heure" } else { "heures" })));
    }
    if m > 0 {
        parts.push(format!("{m} minute{}", if m == 1 { "" } else { "s" }));
    }
    if s > 0 && h == 0 {
        parts.push(format!("{s} {}", t(lang, if s == 1 { "second" } else { "seconds" }, if s == 1 { "seconde" } else { "secondes" })));
    }
    if parts.is_empty() {
        return t(lang, "0 seconds", "0 seconde").into();
    }
    parts.join(t(lang, " and ", " et "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn languages() {
        assert_eq!(detect_lang("Mets un minuteur"), "fr");
        assert_eq!(detect_lang("météo"), "fr");
        assert_eq!(detect_lang("Set a timer for 5 minutes"), "en");
        assert_eq!(fmt_duration(3720.0, "en"), "1 hour and 2 minutes");
        assert_eq!(fmt_duration(90.0, "fr"), "1 minute et 30 secondes");
        assert_eq!(fmt_duration(0.0, "en"), "0 seconds");
    }
}
