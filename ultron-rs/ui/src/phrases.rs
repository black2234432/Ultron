//! The chat bar's shortcuts: "@web", "/picture"... Each one is only a quicker way to write a sentence Ultron already
//! understands, and that sentence is what is sent. (No other code here: Ultron's own tests read this file too, and check
//! that each sentence starts the right thing.)

pub struct Short {
    pub key: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// the sentence in English and in French; {} is what the owner wrote
    pub en: &'static str,
    pub fr: &'static str,
}

const fn s(key: &'static str, name: &'static str, about: &'static str, en: &'static str, fr: &'static str) -> Short {
    Short { key, name, about, en, fr }
}

/// "@": where to look.
pub const PLACES: [Short; 3] = [
    s("web", "Web search", "Live results", "search {}", "cherche {}"),
    s("youtube", "YouTube", "Find a video", "search youtube for {}", "cherche sur youtube {}"),
    s("spotify", "Spotify", "Play a song or an artist", "play {} on spotify", "joue {} sur spotify"),
];
/// "/": what to do.
pub const ORDERS: [Short; 9] = [
    s("picture", "/picture", "Paint what you describe", "make a picture of {}", "fais une image de {}"),
    s("video", "/video", "A short video of it", "make a video of {}", "fais une vidéo de {}"),
    s("3d", "/3d", "A 3D model", "make a 3D model of {}", "fais un modèle 3D de {}"),
    s("code", "/code", "Write a program", "write code for {}", "écris le code pour {}"),
    s("timer", "/timer", "\"10 minutes\"", "set a timer for {}", "mets un minuteur de {}"),
    s("remind", "/remind", "\"at 18:30 to call mom\"", "remind me {}", "rappelle-moi {}"),
    s("pc", "/pc", "Use this PC for you", "use my PC to {}", "utilise mon PC pour {}"),
    s("show", "/show", "Show him how, he watches", "watch me: {}", "regarde-moi : {}"),
    s("design", "/design", "Change this dashboard", "change the dashboard: {}", "modifie le tableau de bord : {}"),
];

/// The shortcut being written at the end of the text: its sign, what follows it, and where it starts.
pub fn token(draft: &str) -> Option<(char, String, usize)> {
    let start = draft.rfind(char::is_whitespace).map_or(0, |i| i + draft[i..].chars().next().map_or(1, char::len_utf8));
    let word = &draft[start..];
    let sign = word.chars().next().filter(|c| "@/".contains(*c))?;
    let rest = &word[1..];
    rest.chars().all(|c| c.is_alphanumeric() || c == '-').then(|| (sign, rest.to_lowercase(), start))
}

/// The shortcuts that fit what is written after the sign.
pub fn matching(sign: char, query: &str) -> Vec<&'static Short> {
    let list: &'static [Short] = if sign == '@' { &PLACES } else { &ORDERS };
    list.iter().filter(|x| x.key.starts_with(query) || (sign == '@' && x.name.to_lowercase().contains(query))).collect()
}

fn french(text: &str) -> bool {
    text.chars().any(|c| "àâçéèêëîïôùûœ".contains(c)) || text.to_lowercase().split(|c: char| !c.is_alphanumeric())
        .any(|w| ["le", "la", "les", "un", "une", "des", "du", "et", "avec", "dans", "pour", "sur", "qui", "mon", "ma", "mes"].contains(&w))
}

pub enum Said {
    /// what to send
    Send(String),
    /// a shortcut with nothing after it: there is nothing to do yet
    Empty,
}

/// The sentence to send for what is in the bar. `fr`: the last answer was in French (used when the words don't tell).
pub fn expand(draft: &str, fr: bool) -> Said {
    let draft = draft.trim();
    let mut found = None;
    for (i, w) in draft.split_whitespace().enumerate() {
        let list: &'static [Short] = match w.chars().next() { Some('@') => &PLACES, Some('/') => &ORDERS, _ => continue };
        if let Some(x) = list.iter().find(|x| x.key == w[1..].to_lowercase()) {
            found = Some((i, w, x));
            break;
        }
    }
    let Some((_, word, x)) = found else { return if draft.is_empty() { Said::Empty } else { Said::Send(draft.into()) } };
    let (before, after) = draft.split_once(word).unwrap_or((draft, ""));
    let rest = [before.trim(), after.trim()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ");
    if rest.is_empty() {
        return Said::Empty;
    }
    Said::Send(if french(&rest) || (fr && rest.split_whitespace().count() < 3) { x.fr } else { x.en }.replace("{}", &rest).replace(" de un ", " d'un ").replace(" de une ", " d'une "))
}
