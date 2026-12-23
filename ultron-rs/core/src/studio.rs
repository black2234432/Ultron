//! What Ultron made and the photos he was given, kept on this PC (data\studio.db and data\studio) so that he gets better:
//! * the owner's "I like it" / "I don't like it" choose the look of the next pictures;
//! * in training mode he draws what was asked before again, in other ways, and keeps the best picture for the next time;
//! * "my cat", "the same dragon" bring back the photo or the model itself.
//! The AI models themselves don't change: retraining them needs a graphics card this PC doesn't have.
use crate::sculptor::Stop;
use parking_lot::Mutex;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Ways to ask the painter for the same thing. The first is the usual one.
pub const LOOKS: [(&str, &str); 5] = [
    ("render", "a {}, full object, centered, 3d render, isolated on a plain light gray background, studio light"),
    ("figurine", "a {}, toy figurine, whole body, white background, product photo"),
    ("clay", "a cute {}, clay model, full view, simple background, soft light"),
    ("sculpture", "a {}, highly detailed sculpture, three quarter view, full object, plain background"),
    ("low poly", "a single {}, low poly 3d game asset, isolated, white background"),
];
/// More of the thing than this against the edge of the picture: it is cut off.
pub const CUT_OFF: f32 = 0.03;
/// How sure CLIP must be that a photo shows what the owner names (a cat: 0.28 for "cat", 0.23 for "dog").
const SHOWS: f32 = 0.26;
/// Pictures drawn at a time in training, and how many times each request is practised.
const TRIES: usize = 5;
const ROUNDS: i64 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Try {
    pub look: usize,
    pub seed: u64,
}
/// A picture, cut out of its background.
#[derive(Debug, Clone)]
pub struct Sketch {
    pub file: PathBuf,
    /// how well it shows the words (CLIP), when several were asked for; else 0
    pub shows: f32,
    /// how much of it is against the edge of the picture
    pub edge: f32,
}
impl Sketch {
    /// Shows the words well, and whole.
    pub fn score(&self) -> f64 {
        self.shows as f64 - 0.4 * self.edge as f64
    }
}
/// The painter and its judge (voice/src/sculptor.rs). `dir`: the models' folder.
pub trait Artist: Send + Sync {
    /// One picture for each try, written in `out` as 0.png, 1.png...
    fn draw(&self, dir: &Path, words: &str, tries: &[Try], out: &Path, threads: usize, stop: &Stop) -> anyhow::Result<Vec<Sketch>>;
    /// A picture as numbers (CLIP); its small version goes to `small`.
    fn see(&self, dir: &Path, picture: &Path, small: &Path, threads: usize) -> anyhow::Result<Vec<f32>>;
    /// Words as numbers, to compare with pictures.
    fn read(&self, dir: &Path, words: &str, threads: usize) -> anyhow::Result<Vec<f32>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub id: i64,
    /// as the owner said it, or the name of the photo's file
    pub name: String,
    /// what the painter was told; empty: a photo
    pub words: String,
    pub look: usize,
    /// 1 liked, -1 not liked, 0 nothing said
    pub liked: i64,
}

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS works (id INTEGER PRIMARY KEY AUTOINCREMENT, ts REAL NOT NULL, name TEXT NOT NULL, words TEXT NOT NULL, look INTEGER NOT NULL,
    liked INTEGER NOT NULL DEFAULT 0, source TEXT UNIQUE, see BLOB);
CREATE TABLE IF NOT EXISTS best (words TEXT PRIMARY KEY, look INTEGER NOT NULL, score REAL NOT NULL, rounds INTEGER NOT NULL, session INTEGER NOT NULL, tries INTEGER NOT NULL);
";
const COLS: &str = "id, name, words, look, liked";
fn work(r: &Row) -> rusqlite::Result<Work> {
    Ok(Work { id: r.get(0)?, name: r.get(1)?, words: r.get(2)?, look: (r.get::<_, i64>(3)? as usize).min(LOOKS.len() - 1), liked: r.get(4)? })
}

pub struct Studio {
    db: Mutex<Connection>,
    dir: PathBuf,
}

impl Studio {
    /// `data`: the folder of Ultron's data.
    pub fn open(data: &Path) -> anyhow::Result<Self> {
        let dir = data.join("studio");
        std::fs::create_dir_all(&dir)?;
        let db = Connection::open(data.join("studio.db"))?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db: Mutex::new(db), dir })
    }
    fn run<T: Default>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> T {
        f(&self.db.lock()).unwrap_or_else(|e| {
            eprintln!("[studio] {e}");
            T::default()
        })
    }
    pub fn picture(&self, id: i64) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }
    pub fn small(&self, id: i64) -> PathBuf {
        self.dir.join(format!("{id}-small.png"))
    }
    pub fn mesh(&self, id: i64) -> PathBuf {
        self.dir.join(format!("{id}.mesh"))
    }
    /// Where the pictures of one practice go.
    pub fn desk(&self) -> PathBuf {
        let d = self.dir.join("practice");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    // -- what was made
    /// Keeps a model (`mesh`) or a photo (`source`: where it was) with its picture.
    pub fn add(&self, name: &str, words: &str, look: usize, picture: &Path, mesh: Option<&[u8]>, source: Option<&str>) -> Option<i64> {
        let id = self.run(|db| {
            if let Some(s) = source {
                if db.query_row("SELECT 1 FROM works WHERE source = ?1", [s], |_| Ok(())).optional()?.is_some() { return Ok(None) }
            }
            db.execute("INSERT INTO works(ts, name, words, look, source) VALUES (?1,?2,?3,?4,?5)", params![crate::storage::now(), name, words, look as i64, source])?;
            Ok(Some(db.last_insert_rowid()))
        })?;
        let kept = std::fs::copy(picture, self.picture(id)).and_then(|_| mesh.map_or(Ok(()), |m| std::fs::write(self.mesh(id), m)));
        if let Err(e) = kept {
            eprintln!("[studio] not kept: {e}");
            self.forget(id);
            return None;
        }
        Some(id)
    }
    pub fn get(&self, id: i64) -> Option<Work> {
        self.run(|db| db.query_row(&format!("SELECT {COLS} FROM works WHERE id = ?1"), [id], work).optional())
    }
    pub fn like(&self, id: i64, liked: i64) {
        let Some(w) = self.get(id) else { return };
        self.run(|db| {
            db.execute("UPDATE works SET liked = ?2 WHERE id = ?1", params![id, liked.clamp(-1, 1)])?;
            // a practised picture that isn't liked isn't used again
            if liked < 0 { db.execute("DELETE FROM best WHERE words = ?1 AND look = ?2", params![w.words, w.look as i64])?; }
            Ok(())
        });
    }
    pub fn forget(&self, id: i64) {
        self.run(|db| db.execute("DELETE FROM works WHERE id = ?1", [id]));
        for f in [self.picture(id), self.small(id), self.mesh(id)] { let _ = std::fs::remove_file(f); }
    }
    pub fn wipe(&self) {
        self.run(|db| db.execute_batch("DELETE FROM works; DELETE FROM best; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);"));
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let p = f.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
        }
    }

    // -- the owner's taste
    /// How much the owner likes each look, from 0 to 1.
    pub fn taste(&self) -> [f64; LOOKS.len()] {
        let mut good = [1.0; LOOKS.len()];
        let mut all = [2.0; LOOKS.len()];
        // until the owner says something, the usual one
        good[0] += 0.1;
        all[0] += 0.1;
        for (look, liked) in self.run(|db| db.prepare("SELECT look, liked FROM works WHERE liked != 0 AND words != ''")?.query_map([], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)?)))?.collect::<Result<Vec<_>, _>>()) {
            if look >= LOOKS.len() { continue }
            all[look] += 1.0;
            if liked > 0 { good[look] += 1.0 }
        }
        std::array::from_fn(|i| good[i] / all[i])
    }
    /// The looks, the best liked first.
    pub fn looks(&self) -> Vec<usize> {
        let t = self.taste();
        let mut o: Vec<usize> = (0..LOOKS.len()).collect();
        o.sort_by(|a, b| t[*b].total_cmp(&t[*a]));
        o
    }
    /// The look for a new picture. `another`: not one the owner has already seen of this thing, if possible.
    pub fn look_for(&self, words: &str, another: bool) -> usize {
        let seen: Vec<i64> = self.run(|db| db.prepare(if another { "SELECT look FROM works WHERE words = ?1" } else { "SELECT look FROM works WHERE words = ?1 AND liked < 0" })?
            .query_map([words], |r| r.get(0))?.collect());
        let looks = self.looks();
        looks.iter().find(|l| !seen.contains(&(**l as i64))).copied().unwrap_or(looks[0])
    }

    // -- practice
    fn best_file(&self, words: &str) -> PathBuf {
        use sha2::Digest;
        self.dir.join(format!("best-{}.png", sha2::Sha256::digest(words.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect::<String>()))
    }
    /// The picture found in training for these words, unless the owner clearly prefers another look (three "I like it").
    pub fn best(&self, words: &str) -> Option<(PathBuf, usize)> {
        let look = self.run(|db| db.query_row("SELECT look FROM best WHERE words = ?1", [words], |r| r.get::<_, i64>(0)).optional())? as usize;
        let t = self.taste();
        let file = self.best_file(words);
        (t.get(look)? + 0.28 >= t.iter().copied().fold(0.0, f64::max) && file.is_file()).then_some((file, look))
    }
    /// What to draw next, and how; None: everything was practised.
    pub fn to_practise(&self) -> Option<(String, Vec<Try>)> {
        let (words, round) = self.run(|db| db.query_row("SELECT w.words, coalesce(b.rounds, 0) r FROM works w LEFT JOIN best b ON b.words = w.words WHERE w.words != '' AND coalesce(b.rounds, 0) < ?1
            GROUP BY w.words ORDER BY r, max(w.ts) DESC LIMIT 1", [ROUNDS], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).optional())?;
        // first every look; then the two that are liked most
        let looks = if round == 0 { (0..LOOKS.len()).collect() } else { self.looks()[..2].to_vec() };
        let tries = (0..TRIES).map(|i| Try { look: looks[i % looks.len()], seed: (round as u64 * 100 + i as u64 + 1).wrapping_mul(0x9E37_79B9) }).collect();
        Some((words, tries))
    }
    /// The pictures of one practice: the best is kept if it beats the one from before.
    pub fn practised(&self, words: &str, tries: &[Try], made: &[Sketch], session: i64) {
        let taste = self.taste();
        let score = |t: &Try, s: &Sketch| s.score() + 0.1 * (taste[t.look] - 0.5);
        let Some((t, s)) = tries.iter().zip(made).max_by(|a, b| score(a.0, a.1).total_cmp(&score(b.0, b.1))) else { return };
        let new = score(t, s);
        // one in a look that isn't used any more doesn't count
        let old: Option<f64> = self.best(words).and_then(|_| self.run(|db| db.query_row("SELECT score FROM best WHERE words = ?1", [words], |r| r.get(0)).optional()));
        let n = made.len() as i64;
        let better = old.is_none_or(|o| new > o) && std::fs::copy(&s.file, self.best_file(words)).is_ok();
        self.run(|db| if better {
            db.execute("INSERT INTO best VALUES (?1,?2,?3,1,?4,?5) ON CONFLICT(words) DO UPDATE SET look = ?2, score = ?3, rounds = rounds + 1, session = ?4, tries = tries + ?5", params![words, t.look as i64, new, session, n])
        } else {
            db.execute("UPDATE best SET rounds = rounds + 1, tries = tries + ?2 WHERE words = ?1", params![words, n])
        });
    }
    /// The last training that improved something.
    pub fn last_session(&self) -> Option<i64> {
        self.run(|db| db.query_row("SELECT max(session) FROM best", [], |r| r.get(0)))
    }
    pub fn undo(&self, session: i64) {
        let gone: Vec<String> = self.run(|db| db.prepare("SELECT words FROM best WHERE session = ?1")?.query_map([session], |r| r.get(0))?.collect());
        for w in &gone { let _ = std::fs::remove_file(self.best_file(w)); }
        self.run(|db| db.execute("DELETE FROM best WHERE session = ?1", [session]));
    }

    // -- finding things again
    /// Photos and models without their small picture yet.
    pub fn unseen(&self) -> Vec<i64> {
        self.run(|db| db.prepare("SELECT id FROM works WHERE see IS NULL ORDER BY id DESC LIMIT 200")?.query_map([], |r| r.get(0))?.collect())
    }
    pub fn seen(&self, id: i64, see: &[f32]) {
        let b: Vec<u8> = see.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.run(|db| db.execute("UPDATE works SET see = ?2 WHERE id = ?1", params![id, b]));
    }
    /// By name: "dragon" finds "red dragon", the newest first, one that isn't liked last.
    pub fn named(&self, x: &str) -> Option<Work> {
        let want = words_of(x);
        if want.is_empty() { return None }
        let all: Vec<Work> = self.run(|db| db.prepare(&format!("SELECT {COLS} FROM works ORDER BY liked < 0, id DESC"))?.query_map([], work)?.collect());
        all.into_iter().find(|w| { let has = [words_of(&w.name), words_of(&w.words)].concat(); want.iter().all(|x| has.contains(x)) })
    }
    /// By what is on it: the photo that shows this best.
    pub fn shown(&self, read: &[f32]) -> Option<Work> {
        let all: Vec<(i64, Vec<u8>)> = self.run(|db| db.prepare("SELECT id, see FROM works WHERE words = '' AND see IS NOT NULL")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
        let like = |b: &[u8]| b.chunks_exact(4).zip(read).map(|(c, r)| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) * r).sum::<f32>();
        let (id, s) = all.iter().map(|(id, b)| (*id, like(b))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        if s > SHOWS { self.get(id) } else { None }
    }

    // -- for the Training window
    pub fn counts(&self) -> [i64; 4] {
        self.run(|db| db.query_row("SELECT (SELECT count(*) FROM works WHERE words != ''), (SELECT count(*) FROM works WHERE words = ''), (SELECT count(*) FROM works WHERE liked > 0), (SELECT coalesce(sum(tries), 0) FROM best)",
            [], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])))
    }
    pub fn view(&self) -> Value {
        use base64::Engine;
        let all: Vec<Work> = self.run(|db| db.prepare(&format!("SELECT {COLS} FROM works ORDER BY id DESC LIMIT 24"))?.query_map([], work)?.collect());
        let c = self.counts();
        json!({"models": c[0], "photos": c[1], "liked": c[2], "drawn": c[3], "works": all.iter().map(|w| json!({
            "id": w.id, "name": w.name, "liked": w.liked, "photo": w.words.is_empty(), "look": if w.words.is_empty() { "" } else { LOOKS[w.look].0 },
            "small": std::fs::read(self.small(w.id)).map(|b| base64::engine::general_purpose::STANDARD.encode(b)).unwrap_or_default(),
        })).collect::<Vec<_>>()})
    }
}

fn words_of(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 1 && !["the", "my", "of", "le", "la", "les", "de", "du", "un", "une", "mon", "ma"].contains(w)).map(String::from).collect()
}

/// The photos among chosen files and folders.
pub fn photos(paths: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(p: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            let Ok(k) = e.file_type() else { continue };
            if out.len() >= 300 || k.is_symlink() || e.file_name().to_string_lossy().starts_with('.') { continue }
            if k.is_dir() { if depth < 4 { walk(&e.path(), depth + 1, out) } } else if is_photo(&e.path()) { out.push(e.path()) }
        }
    }
    let mut out = vec![];
    for p in paths { if p.is_dir() { walk(p, 0, &mut out) } else if is_photo(p) { out.push(p.clone()) } }
    out
}
pub fn is_photo(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["png", "jpg", "jpeg", "webp", "bmp"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

// ------------------------------------------------------------------------------------------------- the chat

macro_rules! rx { ($n:ident, $p:expr) => { static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($p).expect("regex")); }; }
rx!(MINE_RE, r"(?i)^(?:my|(?:the |that )?same|that|mon|ma|mes|(?:le |la )?même|ce|cette)\s+(.+?)(?:\s+(?:again|as before|encore|qu'avant))?$");
rx!(AGAIN_RE, r"(?i)^(?:(?:make|do|create|build|show|sculpt|animate|bring back|fais|refais|crée|recrée|montre|anime)(?:[- ](?:me|moi))?\s+((?:my|the same|that same|mon|ma|le même|la même)\s+.+)|(?:remake|redo|recreate|refais|recrée)(?:[- ](?:me|moi))?\s+(?:the |that |my |le |la |mon |ma )?(.+))$");

/// "my cat", "the same red dragon" -> "cat", "red dragon".
pub fn mine(words: &str) -> Option<&str> {
    MINE_RE.captures(words.trim()).map(|c| c.get(1).expect("a name").as_str())
}
/// "make the same dragon again", "redo the knight" (without "3D"): only when something has that name.
pub fn again(text: &str) -> Option<String> {
    let c = AGAIN_RE.captures(text.trim().trim_end_matches(['.', '!']))?;
    let x = c.get(1).or(c.get(2))?.as_str();
    Some(mine(x).unwrap_or(x).trim_end_matches(" again").trim_end_matches(" encore").to_string())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Opinion {
    Good,
    Bad,
    Another,
}
rx!(BAD_RE, r"(?i)^(?:(?:no,? )?i (?:really )?(?:don'?t|do not) (?:really )?like (?:it|this|that|this one)(?: at all)?|i hate (?:it|this)|(?:it'?s |this is |that's )?(?:ugly|bad|not good|not great|terrible|horrible)|je n'aime pas(?: (?:ça|du tout))?|j'aime pas(?: ça)?|je ne l'aime pas|(?:c'est )?(?:moche|nul|pas (?:bien|beau|terrible)|raté))$");
rx!(GOOD_RE, r"(?i)^(?:(?:yes,? )?i (?:really )?(?:like|love) (?:it|this|that|this one)(?: a lot| very much)?|(?:it'?s |this is |that's |it looks |looks )?(?:very |really |so )?(?:beautiful|perfect|great|nice|good|amazing|awesome|cool|excellent)|(?:oui,? )?(?:j'aime(?: (?:bien|beaucoup|ça))?|je l'aime(?: bien| beaucoup)?|j'adore(?: ça)?)|(?:c'est |il est |elle est )?(?:très |trop |vraiment )?(?:beau|belle|parfait|super|génial|bien|magnifique))$");
rx!(MORE_RE, r"(?i)^(?:(?:make |show |give |try |do )?(?:me )?another (?:one|look|version|try)|try (?:it )?again|(?:do|make) it again|un autre|une autre(?: version)?|(?:fais|montre)(?:[- ]?m'?en|[- ]moi)? (?:un|une) autre|réessaie|recommence)$");

/// What the owner thinks of the model that was just made.
pub fn opinion(text: &str) -> Option<Opinion> {
    let t = text.trim().replace('’', "'");
    let t = t.trim_matches(|c: char| " .!,".contains(c)).trim_end_matches(", ultron").trim_end_matches(" ultron").trim_end_matches(',');
    if BAD_RE.is_match(t) { Some(Opinion::Bad) } else if GOOD_RE.is_match(t) { Some(Opinion::Good) } else if MORE_RE.is_match(t) { Some(Opinion::Another) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new() -> (tempfile::TempDir, Studio, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let s = Studio::open(d.path()).unwrap();
        let p = d.path().join("p.png");
        std::fs::write(&p, "png").unwrap();
        (d, s, p)
    }

    #[test]
    fn the_owner_s_taste_decides_the_look() {
        let (_d, s, p) = new();
        assert_eq!(s.look_for("dragon", false), 0);
        let a = s.add("dragon", "dragon", 0, &p, None, None).unwrap();
        s.like(a, -1);
        // not that one again, for anything
        assert_eq!((s.look_for("dragon", false), s.look_for("cat", false)), (1, 1));
        let b = s.add("cat", "cat", 3, &p, None, None).unwrap();
        s.like(b, 1);
        assert_eq!((s.look_for("castle", false), s.look_for("cat", false), s.look_for("cat", true)), (3, 3, 1));
        s.like(b, 0);
        s.like(a, 0);
        assert_eq!(s.look_for("castle", false), 0);
    }

    #[test]
    fn practice_keeps_the_best_picture() {
        let (d, s, p) = new();
        assert!(s.to_practise().is_none());
        s.add("dragon", "red dragon", 0, &p, None, None);
        let (w, t) = s.to_practise().unwrap();
        assert_eq!((w.as_str(), t.iter().map(|t| t.look).collect::<Vec<_>>()), ("red dragon", vec![0, 1, 2, 3, 4]));
        let sketch = |i: usize, shows: f32, edge: f32| { let f = d.path().join(format!("{i}")); std::fs::write(&f, i.to_string()).unwrap(); Sketch { file: f, shows, edge } };
        // the second shows it best but is cut off
        s.practised(&w, &t[..3], &[sketch(0, 0.28, 0.0), sketch(1, 0.31, 0.2), sketch(2, 0.29, 0.0)], 7);
        let (f, look) = s.best(&w).unwrap();
        assert_eq!((std::fs::read_to_string(&f).unwrap().as_str(), look), ("2", 2));
        // a worse one later changes nothing; after three rounds it is enough
        for _ in 0..2 { let (w, t) = s.to_practise().unwrap(); s.practised(&w, &t[..1], &[sketch(3, 0.2, 0.0)], 8); }
        assert!(s.to_practise().is_none() && std::fs::read_to_string(&f).unwrap() == "2");
        assert_eq!((s.counts(), s.last_session()), ([1, 0, 0, 5], Some(7)));
        // one "I like it" for another look doesn't throw it away, three do
        for i in 0..3 {
            assert!(s.best(&w).is_some(), "{i}");
            let id = s.add("cat", "red dragon", 3, &p, None, None).unwrap();
            s.like(id, 1);
        }
        assert!(s.best(&w).is_none());
        // then a picture in the look he likes takes its place, whatever its score
        s.practised(&w, &[Try { look: 3, seed: 1 }], &[sketch(5, 0.21, 0.0)], 8);
        assert_eq!(s.best(&w).unwrap().1, 3);
        s.practised(&w, &[Try { look: 2, seed: 1 }], &[sketch(2, 0.5, 0.0)], 8);
        // not liked: not used again
        let id = s.add("dragon", "red dragon", 2, &p, None, None).unwrap();
        s.like(id, -1);
        assert!(s.best(&w).is_none());
        s.practised("red dragon", &t[..1], &[sketch(4, 0.3, 0.0)], 9);
        s.undo(9);
        assert!(s.best("red dragon").is_none() && s.last_session().is_none());
    }

    #[test]
    fn finds_things_again() {
        let (_d, s, p) = new();
        let a = s.add("dragon rouge", "red dragon", 0, &p, Some(b"m"), None).unwrap();
        let b = s.add("IMG_2031", "", 0, &p, None, Some("c:/IMG_2031.jpg")).unwrap();
        assert!(s.add("IMG_2031", "", 0, &p, None, Some("c:/IMG_2031.jpg")).is_none(), "the same photo twice");
        assert_eq!((s.named("Dragon").unwrap().id, s.named("the red dragon").unwrap().id, s.named("cat"), s.named("the")), (a, a, None, None));
        assert_eq!(s.unseen(), [b, a]);
        s.seen(b, &[0.6, 0.8]);
        assert_eq!((s.shown(&[0.6, 0.8]).unwrap().id, s.shown(&[0.8, -0.6])), (b, None));
        assert!(s.mesh(a).is_file() && s.view()["works"].as_array().unwrap().len() == 2);
        s.forget(a);
        assert!(!s.picture(a).exists() && s.named("dragon").is_none());
        s.wipe();
        assert!(s.counts() == [0; 4] && !s.picture(b).exists());
    }

    #[test]
    fn what_the_owner_says() {
        for (say, want) in [("I like it!", Some(Opinion::Good)), ("perfect", Some(Opinion::Good)), ("J'adore", Some(Opinion::Good)), ("I don't like it.", Some(Opinion::Bad)), ("c'est moche", Some(Opinion::Bad)),
            ("je n’aime pas", Some(Opinion::Bad)), ("another one", Some(Opinion::Another)), ("try again", Some(Opinion::Another)), ("I like this song", None), ("good morning", None), ("I like it bigger", None)] {
            assert_eq!(opinion(say), want, "{say}");
        }
        assert_eq!((mine("my cat"), mine("same red dragon"), mine("the same dragon again"), mine("red dragon"), mine("mon chat")), (Some("cat"), Some("red dragon"), Some("dragon"), None, Some("chat")));
        assert_eq!((again("make the same dragon again").as_deref(), again("redo the knight").as_deref(), again("make my cat").as_deref(), again("make a dragon")), (Some("dragon"), Some("knight"), Some("cat"), None));
    }
}
