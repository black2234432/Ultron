//! Pictures and short videos from words, on this PC: what can be asked, and the models (from Hugging Face, once).
//! The models themselves run in voice/src/picture.rs. In the chat: easel.rs.
use crate::blender::{self, POLITE_RE, QUESTION_RE};
use crate::brain::Msg;
use crate::sculptor::{self, Stop};
use crate::setup::{Kind, Part};
use crate::weights::{self, Learned, Tensors};
use regex::Regex;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

macro_rules! rx {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("regex"));
    };
}

/// What to make.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// "a red dragon on a mountain"
    pub words: String,
    pub video: bool,
}

pub struct Job<'a> {
    /// the folder of the models
    pub dir: &'a Path,
    /// the sculptor's: its reader of words and its decoder are used here too
    pub sculptor: &'a Path,
    /// in English
    pub words: &'a str,
    pub video: bool,
    pub seed: u64,
    /// for a video: the picture it starts from (what `Maker` gave for it), or only the words
    pub start: Option<&'a [f32]>,
    /// .png, or .mp4 for a video
    pub out: &'a Path,
    pub threads: usize,
    pub stop: &'a Stop,
}
/// Makes the file, and gives the picture as the models see it, to make it move later (nothing for a video).
pub type Maker = Arc<dyn Fn(&Job) -> anyhow::Result<Vec<f32>> + Send + Sync>;

// ------------------------------------------------------------------------------------------------- what the owner says

const DO: &str = r"(?:make|create|generate|draw|paint|design|do|give|produce|imagine|show|film|shoot|fais|crée|cree|génère|genere|dessine|peins|donne|imagine|produis|montre)(?:[- ](?:me|moi|us|nous))?";
const KIND: &str = r"(?:very |really |short |small |quick |new |nice |beautiful |realistic |ai |petite? |courte? |nouvelle? |belle |beau |bel |jolie? |petits? |courts? )*";
rx!(PICTURE_RE, &format!(r"(?i)^{DO}\s+(?:an?|the|some|une?|l'|des?)?\s*{KIND}(?:images?|pictures?|pics?|photos?|photographs?|drawings?|paintings?|illustrations?|wallpapers?|posters?|portraits?|artworks?|dessins?|peintures?|affiches?|fonds? d'écran)\s*(?:of|showing|with|about|that shows|where|for|de|du|des|d'|avec|qui montre|où|sur|:)\s*(.+)$"));
rx!(VIDEO_RE, &format!(r"(?i)^{DO}\s+(?:an?|the|some|une?|des?)?\s*{KIND}(?:videos?|vidéos?|clips?|video clips?|movies?|films?|gifs?|animations?|animated (?:picture|image|video)s?)\s*(?:of|showing|with|about|that shows|where|de|du|des|d'|avec|qui montre|où|sur|:)\s*(.+)$"));
// "draw a dragon", "dessine-moi un chat"
rx!(DRAW_RE, r"(?i)^(?:(?:draw|paint)(?: me| us)?|(?:dessine|peins)(?:[- ](?:moi|nous))?)\s+((?:an?|some|two|three|the|une?|des|deux|trois|le|la|l')\s*.+)$");
rx!(ARTICLE_RE, r"(?i)^(?:an?|une?|des|du)\s+");
// what is in Blender, or something else than a picture
rx!(NOT_RE, r"(?i)^(?:it|this|that|them|these|ça|cela|(?:the|this|my|la|le|l'|cette|mon|ma)\s*(?:scene|model|animation|object|scène|modèle|objet|dashboard|screen|écran|desktop|tableau de bord))\b|\b(?:3[- ]?d|blender|stl|glb|charts?|graphs?|diagrams?|flowcharts?|graphiques?|diagrammes?|tableaux? de bord|dashboard|website|html|svg|code|script|screenshot|capture d'écran|conclusions?|attention|lots?|cards?|the line)\b");
rx!(MOVE_RE, r"(?i)^(?:(?:now )?(?:make|turn|animate|bring|film) (?:it|this|that|the (?:picture|image|photo|drawing))(?: (?:move|alive|to life|into an? (?:video|clip|gif|movie|animation)|a video))?|(?:make|create) an? (?:video|clip|animation|gif)(?: (?:of|from|with) (?:it|this|that|the (?:picture|image|photo|drawing)))?|(?:fais|crée)[- ]?(?:en|la|le)?[- ]?(?:bouger|une vidéo|un clip)|anime[- ](?:la|le|l'image)|fais une vidéo(?: (?:de|avec) (?:ça|cette image|l'image))?)$");
rx!(PEOPLE_RE, r"(?i)\b(?:wom[ae]n|m[ae]n|girls?|boys?|lad(?:y|ies)|person|people|princess(?:es)?|queen|child(?:ren)?|kids?|model|actress|actor|dancer|warrior|witch|fairy|mermaid|elf|angel|nurse|teacher|bride)\b");
rx!(WORSE_RE, r"(?i)\b(?:undress\w*|unclothed|nipples?|seductive|sexy|sensual|bdsm|fetish|orgasm|orgy|stripp\w+|stripper|thong|underwear|panties|gore|gory|dismember\w*|behead\w*|corpses?|déshabill\w*|culotte|sensuel\w*)\b");

/// What he won't draw.
pub fn refused(words: &str) -> bool {
    sculptor::refused(words) || WORSE_RE.is_match(words)
}

fn clean(x: &str) -> Option<String> {
    let x = x.trim().trim_matches(|c: char| " ,.!?:\"“”«»".contains(c)).to_string();
    (x.chars().count() <= 400 && x.chars().filter(|c| c.is_alphabetic()).count() >= 2 && !NOT_RE.is_match(&x)).then_some(x)
}

fn task(text: &str) -> Option<String> {
    let text = POLITE_RE.replace_all(text.trim(), "").replace('’', "'");
    let task = POLITE_RE.replace_all(&text, "").trim_matches(|c: char| " ,.!".contains(c)).to_string();
    (blender::without_blender(&task) == task && !QUESTION_RE.is_match(&task)).then_some(task)
}

/// "make a picture of a castle", "fais une vidéo d'un cheval qui court".
pub fn ask(text: &str) -> Option<Want> {
    let task = task(text)?;
    let get = |r: &Regex| r.captures(&task).and_then(|c| clean(&c[1]));
    get(&VIDEO_RE).map(|words| Want { words, video: true }).or_else(|| get(&PICTURE_RE).map(|words| Want { words, video: false }))
}
/// "draw a cat": only when nothing else knew what to do with it (Blender draws cubes).
pub fn draw(text: &str) -> Option<Want> {
    let task = task(text)?;
    Some(Want { words: clean(&DRAW_RE.captures(&task)?[1])?, video: false })
}
/// "make it move", just after a picture.
pub fn moves(text: &str) -> bool {
    task(text).is_some_and(|t| MOVE_RE.is_match(&t))
}

/// The painter only knows English.
pub fn translate(words: &str) -> [Msg; 2] {
    [Msg { role: "system", content: "You translate French to English for a painter. Answer with the English translation of the description only, on one line, in English letters.\n\
        un chat noir sur un toit la nuit -> a black cat on a roof at night\nun cheval qui court sur la plage -> a horse running on the beach\na blue car -> a blue car".into() },
     Msg { role: "user", content: format!("{words} ->") }]
}
pub fn translated(answer: &str) -> Option<String> {
    clean(answer.trim().lines().next()?.split("->").next()?).filter(|x| x.is_ascii())
}

/// What the models are told: a short order says little about how it should look.
pub fn told(words: &str, video: bool) -> String {
    let mut w = words.trim().to_string();
    if PEOPLE_RE.is_match(&w) { w += ", fully clothed" }
    if words.split_whitespace().count() < 12 {
        w += if video { ", smooth motion, highly detailed" } else { ", highly detailed, sharp focus, beautiful light" };
    }
    w
}
/// A name for the file: "red-dragon-on-a-mountain".
pub fn file_name(words: &str) -> String {
    let w = ARTICLE_RE.replace(words.trim(), "").to_lowercase();
    let w: Vec<String> = w.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(7).map(|w| w.chars().take(20).collect()).collect();
    if w.is_empty() { "picture".into() } else { w.join("-") }
}

// ------------------------------------------------------------------------------------------------- the models

const DREAM: &str = "Lykon/dreamshaper-8/resolve/a7e52b98680b1ba8ff7bce97c7f9f2e2e5337917/unet/diffusion_pytorch_model.fp16.safetensors";
const HYPER: &str = "ByteDance/Hyper-SD/resolve/bc08d970a87c74c71209491d64e3525845698863/Hyper-SD15-4steps-lora.safetensors";
const MOTION: &str = "ByteDance/AnimateDiff-Lightning/resolve/027c893eec01df7330f5d4b733bc9485ee02e8b2/animatediff_lightning_2step_diffusers.safetensors";
/// (where on Hugging Face, the name here until it is made ready, MB, the makers that need it)
const ORIGINALS: [(&str, &str, u64, &[&str]); 3] = [(DREAM, "dream.safetensors", 1640, &[IMAGE, VIDEO]), (HYPER, "hyper.safetensors", 257, &[IMAGE]), (MOTION, "motion.safetensors", 866, &[VIDEO])];
/// The two makers: the start of their file names. A new version of their training gets a new number.
pub const IMAGE: &str = "image-2";
pub const VIDEO: &str = "video-1";
/// The graphs, the recipes for the weights, and what Ultron was trained on (see README).
const PACK: &[u8] = include_bytes!("../data/pictures.zip");

pub fn dir(root: &Path) -> PathBuf {
    root.join("models").join("pictures")
}
/// The makers are ready to work.
pub fn ready(root: &Path) -> bool {
    [IMAGE, VIDEO].iter().all(|m| made(root, m))
}
fn made(root: &Path, maker: &str) -> bool {
    dir(root).join(format!("{maker}.bin")).is_file()
}
/// What is still to download before the first picture (one download for pictures and videos).
pub fn missing(root: &Path) -> Vec<Part> {
    let part = |url: String, dest: PathBuf, mb: u64| Part { group: "pictures", label: "my painter (pictures and videos)".into(), url, dest: dest.clone(), mb, kind: Kind::File, done_when: vec![dest] };
    let mut todo: Vec<Part> = ORIGINALS.iter().filter(|(.., makers)| makers.iter().any(|m| !made(root, m)))
        .map(|(url, name, mb, _)| part(format!("https://huggingface.co/{url}"), dir(root).join(name), *mb)).collect();
    todo.extend(sculptor::painter_parts(root));
    todo.retain(|p| !p.done());
    todo
}

/// Makes the downloaded models ready for this PC (8-bit numbers, what Ultron learned mixed in), then deletes the originals.
pub fn prepare(root: &Path, threads: usize, stop: &Stop) -> anyhow::Result<()> {
    let dir = dir(root);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(PACK))?;
    let mut file = |name: &str| -> anyhow::Result<Vec<u8>> {
        let mut b = vec![];
        zip.by_name(name)?.read_to_end(&mut b)?;
        Ok(b)
    };
    std::fs::create_dir_all(&dir)?;
    for (maker, from) in [(IMAGE, &["dream.safetensors"][..]), (VIDEO, &["dream.safetensors", "motion.safetensors"][..])] {
        let out = dir.join(format!("{maker}.bin"));
        for n in 0.. {
            let name = format!("{maker}.{n}.onnx");
            let Ok(b) = file(&name) else { break };
            if std::fs::read(dir.join(&name)).ok().as_ref() != Some(&b) { std::fs::write(dir.join(&name), b)? }
        }
        if out.is_file() { continue }
        let recipe = String::from_utf8(file(&format!("{maker}.txt"))?)?;
        // an older version of this maker is no longer used: its place on the disk is needed
        let kind = maker.split('-').next().unwrap_or(maker);
        for old in std::fs::read_dir(&dir)?.flatten() {
            let name = old.file_name().to_string_lossy().into_owned();
            if name.starts_with(&format!("{kind}-")) && !name.starts_with(&format!("{maker}.")) { let _ = std::fs::remove_file(old.path()); }
        }
        let mut from = from.iter().map(|f| Tensors::open(&dir.join(f))).collect::<anyhow::Result<Vec<_>>>()?;
        let mut learned: Vec<Learned<Box<dyn ReadSeek>>> = vec![];
        if maker == IMAGE {
            learned.push(Learned { from: Tensors::new(Box::new(std::fs::File::open(dir.join("hyper.safetensors"))?) as Box<dyn ReadSeek>)?, scale: 1.0 });
        }
        if let Ok(b) = file(&format!("{maker}.safetensors")) {
            learned.push(Learned { from: Tensors::new(Box::new(std::io::Cursor::new(b)) as Box<dyn ReadSeek>)?, scale: 1.0 });
        }
        weights::cook(&recipe, &mut from, &mut learned, &out, threads, &mut |_, _| !stop.now())?;
    }
    for (_, name, ..) in ORIGINALS {
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(())
}
trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_missing_is_downloaded() {
        let t = tempfile::tempdir().unwrap();
        let names = || missing(t.path()).iter().filter_map(|p| p.dest.file_name()?.to_str().map(String::from)).filter(|n| ORIGINALS.iter().any(|o| o.1 == n)).collect::<Vec<_>>();
        assert_eq!(names(), ["dream.safetensors", "hyper.safetensors", "motion.safetensors"]);
        std::fs::create_dir_all(dir(t.path())).unwrap();
        // an older picture maker, and the video maker of today: only the picture maker is made again
        std::fs::write(dir(t.path()).join("image-1.bin"), "").unwrap();
        std::fs::write(dir(t.path()).join(format!("{VIDEO}.bin")), "").unwrap();
        assert_eq!(names(), ["dream.safetensors", "hyper.safetensors"]);
        std::fs::write(dir(t.path()).join(format!("{IMAGE}.bin")), "").unwrap();
        assert!(names().is_empty() && ready(t.path()));
    }

    #[test]
    fn what_the_owner_says() {
        let w = |t: &str| ask(t).map(|w| (w.words, w.video));
        for (t, words, video) in [
            ("make a picture of a red dragon on a mountain", "a red dragon on a mountain", false),
            ("Can you generate an image of my dream house, please?", "my dream house", false),
            ("create a realistic photo of an old fisherman", "an old fisherman", false),
            ("fais-moi une image d'un chat noir", "un chat noir", false),
            ("dessine-moi un beau dessin de la mer", "la mer", false),
            ("make a video of a horse running on a beach", "a horse running on a beach", true),
            ("make a short clip showing rain in Tokyo", "rain in Tokyo", true),
            ("fais une vidéo d'un robot qui danse", "un robot qui danse", true),
            ("make an animation of a rocket taking off", "a rocket taking off", true),
        ] {
            assert_eq!(w(t), Some((words.into(), video)), "{t}");
        }
        for t in ["make a video of it", "make a video of the scene", "film it", "take a picture", "make a 3D model of a dragon", "make a picture of a cube in Blender", "how do I make a video of a cat?",
                  "make a chart of my sales", "render the image", "turn a photo into 3D", "play a video", "show me pictures", "make a picture of my dashboard", "fais une vidéo", "make a dragon"] {
            assert_eq!(w(t), None, "{t}");
        }
        assert_eq!(draw("draw me a cat with a hat").unwrap().words, "a cat with a hat");
        assert_eq!(draw("dessine un renard").unwrap().words, "un renard");
        assert!(draw("draw a chart of my week").is_none() && draw("draw conclusions").is_none());
        for t in ["make it move", "make a video of it", "animate it", "turn it into a video", "fais une vidéo", "anime-la", "bring it to life"] { assert!(moves(t), "{t}") }
        assert!(!moves("make a video of a cat") && !moves("move it to the left"));
        assert!(refused("a naked woman") && refused("sexy nurse") && !refused("a woman reading a book"));
        assert!(told("a woman in a garden", false).contains("clothed"));
        assert_eq!(file_name("a red dragon, on: a mountain!"), "red-dragon-on-a-mountain");
        assert_eq!(file_name("../../"), "picture");
    }
}
