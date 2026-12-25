//! Pictures and short videos from words, on this PC: what can be asked, and the models (from Hugging Face, once).
//! The models themselves run in voice/src/picture.rs. In the chat: easel.rs.
use crate::blender::{self, POLITE_RE, QUESTION_RE};
use crate::brain::Msg;
use crate::sculptor::{self, Stop};
use crate::setup::{Kind, Part};
use crate::weights::{self, Learned, ReadSeek, Tensors};
use regex::Regex;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

macro_rules! rx {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("regex"));
    };
}

/// The shape of a video. (Pictures are square.)
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Shape { #[default] Wide, Tall, Square }
impl Shape {
    /// Width and height of a frame before it is made sharper (then twice that).
    pub fn size(self) -> (usize, usize) {
        match self { Shape::Wide => (512, 320), Shape::Tall => (320, 512), Shape::Square => (384, 384) }
    }
    /// What comes after the maker's name in the names of its graphs.
    pub fn graphs(self) -> &'static str {
        match self { Shape::Wide => "", Shape::Tall => ".tall", Shape::Square => ".square" }
    }
}

/// How a video should be. Nothing said: `None`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Style {
    pub shape: Option<Shape>,
    pub seconds: Option<u32>,
    pub sound: Option<bool>,
    pub gif: Option<bool>,
}
/// Seconds of a video when nothing is said, when it should be long, and at most.
pub const SHORT: u32 = 3;
pub const LONG: u32 = 10;
pub const LONGEST: u32 = 30;
impl Style {
    pub fn seconds(&self) -> u32 {
        self.seconds.unwrap_or(SHORT).clamp(1, LONGEST)
    }
    pub fn is_gif(&self) -> bool {
        self.gif == Some(true)
    }
    /// The same, changed by what `new` says.
    pub fn with(self, new: Style) -> Style {
        // a GIF has no sound: asking for sound is asking for a video
        let gif = if new.sound == Some(true) { Some(false) } else { new.gif.or(self.gif) };
        Style { shape: new.shape.or(self.shape), seconds: new.seconds.or(self.seconds), sound: new.sound.or(self.sound), gif }
    }
}

/// About how many minutes a video takes on an 8th generation i5 (estimated: see README).
pub fn minutes(style: &Style) -> u32 {
    let steps = 1 + windows(keys(style.seconds()));
    (1.0 + steps as f32 * 1.2 + if style.is_gif() { 0.0 } else { keys(style.seconds()) as f32 * 0.05 }).round() as u32
}
/// The video model imagines 8 frames a second; those between them are worked out from what moved.
pub const FPS: usize = 8;
/// It sees 16 frames at a time; to go on, it is given the last 4 again.
pub const FRAMES: usize = 16;
pub const KNOWN: usize = 4;
pub fn keys(seconds: u32) -> usize {
    seconds as usize * FPS + 1
}
pub fn windows(keys: usize) -> usize {
    1 + keys.saturating_sub(FRAMES).div_ceil(FRAMES - KNOWN)
}

/// What to make.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// "a red dragon on a mountain"
    pub words: String,
    pub video: bool,
    pub style: Style,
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
    pub shape: Shape,
    pub seconds: u32,
    /// for a video: what is heard, in English
    pub sound: Option<&'a str>,
    /// .png, or .mp4 or .gif for a video
    pub out: &'a Path,
    pub threads: usize,
    pub stop: &'a Stop,
}
/// Makes the file, and gives the picture as the models see it, to make it move later (nothing for a video).
pub type Maker = Arc<dyn Fn(&Job) -> anyhow::Result<Vec<f32>> + Send + Sync>;

// ------------------------------------------------------------------------------------------------- what the owner says

const DO: &str = r"(?:make|create|generate|draw|paint|design|do|give|produce|imagine|show|film|shoot|fais|crée|cree|génère|genere|dessine|peins|donne|imagine|produis|montre)(?:[- ](?:me|moi|us|nous))?";
const KIND: &str = r"(?:very |really |short |long |longue |small |quick |new |nice |beautiful |realistic |ai |petite? |courte? |nouvelle? |belle |beau |bel |jolie? |petits? |courts? )*";
rx!(PICTURE_RE, &format!(r"(?i)^{DO}\s+(?:an?|the|some|une?|l'|des?)?\s*{KIND}(?:images?|pictures?|pics?|photos?|photographs?|drawings?|paintings?|illustrations?|wallpapers?|posters?|portraits?|artworks?|dessins?|peintures?|affiches?|fonds? d'écran)\s*(?:of|showing|with|about|that shows|where|for|de|du|des|d'|avec|qui montre|où|sur|:)\s*(.+)$"));
rx!(VIDEO_RE, &format!(r"(?i)^{DO}\s+(?:an?|the|some|une?|des?)?\s*{KIND}(?:videos?|vidéos?|clips?|video clips?|movies?|films?|gifs?|animations?|animated (?:picture|image|video)s?)\s*(?:of|showing|with|about|that shows|where|de|du|des|d'|avec|qui montre|où|sur|:)\s*(.+)$"));
// "draw a dragon", "dessine-moi un chat"
rx!(DRAW_RE, r"(?i)^(?:(?:draw|paint)(?: me| us)?|(?:dessine|peins)(?:[- ](?:moi|nous))?)\s+((?:an?|some|two|three|the|une?|des|deux|trois|le|la|l')\s*.+)$");
// how a video should be: said before what it shows, or at the end
const NOUN: &str = r"(?:videos?|vidéos?|clips?|movies?|films?|animations?|gifs?)";
const NUMBER: &str = r"(\d{1,3}|a|one|two|three|four|five|six|seven|eight|nine|ten|twelve|fifteen|twenty|thirty|une?|deux|trois|quatre|cinq|sept|huit|neuf|dix|douze|quinze|vingt|trente)";
rx!(TIME_RE, &format!(r"(?i),?\s*\b(?:(?:for|of|lasting|that lasts|pendant|de|qui dure|sur)\s+)?{NUMBER}[- ]?(seconds?|secondes?|secs?|s|minutes?|min)\b(?:[- ]long\b)?"));
rx!(LONG_RE, &format!(r"(?i)\b(?:long|longue)\s+((?:\w+\s+)?{NOUN})\b|\b({NOUN})\s+longue?\b"));
rx!(NEAR_RE, &format!(r"(?i)\b(vertical|tall|portrait|square|wide|widescreen|horizontal|landscape)\s+((?:\w+\s+)?{NOUN})\b"));
rx!(NEXT_RE, &format!(r"(?i)\b({NOUN})\s+(verticale?|carrée?|horizontale?|portrait|paysage)\b"));
rx!(LAST_RE, r"(?i),?\s+(?:in|en|for|pour|as)\s+(?:(?:an?|the|my|le|un|mon|ma)\s+)?(?:format\s+)?(vertical|portrait|tall|square|carré|widescreen|landscape|paysage|horizontal|9:16|16:9|1:1|tiktok|reels?|shorts|instagram|youtube|phone|téléphone)(\s+(?:format|mode|shape|video|screen))?$");
rx!(SOUND_RE, r"(?i),?\s*\b(?:with|avec|and|et)\s+(?:du\s+|le\s+|some\s+)?(?:sounds?(?:\s+effects?)?|audio|son)\b");
rx!(HEARD_RE, r"(?i)\b(?:with|avec|and|et)\s+(?:the|le|les|its?|son)\s+(?:sounds?|noises?|bruits?|sons?)\b");
rx!(QUIET_RE, r"(?i),?\s*\b(?:(?:without|with no|no|sans)\s+(?:any\s+|the\s+|le\s+)?(?:sounds?|audio|son))\b|\b(?:silent|muted?|muette?)\s+|\s+muette?\b");
rx!(GIF_RE, r"(?i)\bgifs?\b");
rx!(AS_GIF_RE, r"(?i)\s+(?:as|in|into|en|to)\s+(?:an?\s+|un\s+)?(?:animated\s+)?gif(?:\s+animé)?$");
// what is left of "make it longer", "the same in vertical" once the style is taken out
rx!(SAME_RE, r"(?i)^(?:(?:now|and|et|ok|okay|maintenant)\s+)*(?:(?:make|do|give|turn|put|add|try|fais|refais|mets|ajoute|donne)(?:[- ](?:me|moi))?)?[- ]?(?:it|that|this|the same(?: (?:one|video|thing|gif))?|the (?:video|gif|clip)|one|la même(?: chose)?|le même|la|le|la vidéo|une|un)?(?:\s+(?:again|be|last|encore|dure))?(?:\s+(?:with|avec|in|en|a|an|une?))?$");
rx!(LONGER_RE, r"(?i)\s*\b(?:much |a (?:bit|little) |un peu |beaucoup )?(?:longer|plus longue?)\b");
rx!(SHORTER_RE, r"(?i)\s*\b(?:much |a (?:bit|little) |un peu |beaucoup )?(?:shorter|plus courte?)\b");
rx!(ONLY_RE, r"(?i)^(?:(?:(?:make|turn|do|put|fais|mets)[- ](?:it|that|this|la|le)\s+)(?:(?:in|en|into|as)\s+(?:an?\s+)?)?)(vertical|tall|portrait|square|wide|widescreen|horizontal|landscape|verticale|carrée?|horizontale|paysage)(?: format| video)?$");
rx!(A_GIF_RE, r"(?i)^(?:(?:make|turn|give|do|fais|donne)(?:[- ](?:me|moi))?[- ](?:it|that|this|the video|en|la|le)\s+)?(?:(?:in|en|into|as)\s+)?(?:an?\s+|un\s+)?(?:animated\s+)?gif(?:\s+animé)?$");
rx!(ADD_RE, r"(?i)^(?:(?:now |and )?(?:add|ajoute|mets|put)(?:[- ]?(?:y|lui))?\s+(?:some\s+|the\s+|a\s+|du\s+|le\s+|un\s+)?(?:sounds?(?: effects?)?|audio|son)(?: (?:to|on|à|sur) (?:it|that|the video|la vidéo))?)$");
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

fn number(w: &str) -> Option<u32> {
    if let Ok(n) = w.parse() { return Some(n) }
    Some(match w.to_lowercase().as_str() {
        "a" | "one" | "un" | "une" => 1, "two" | "deux" => 2, "three" | "trois" => 3, "four" | "quatre" => 4, "five" | "cinq" => 5, "six" => 6,
        "seven" | "sept" => 7, "eight" | "huit" => 8, "nine" | "neuf" => 9, "ten" | "dix" => 10, "twelve" | "douze" => 12, "fifteen" | "quinze" => 15,
        "twenty" | "vingt" => 20, "thirty" | "trente" => 30, _ => return None,
    })
}
fn shape(w: &str) -> Shape {
    match w.to_lowercase().as_str() {
        "square" | "carré" | "carrée" | "1:1" | "instagram" => Shape::Square,
        "wide" | "widescreen" | "landscape" | "paysage" | "horizontal" | "horizontale" | "16:9" | "youtube" => Shape::Wide,
        _ => Shape::Tall,
    }
}

/// How the video should be, and the order without it: "make a 10 second vertical video of a cat with sound" -> "make a video of a cat".
fn style(task: &str) -> (String, Style) {
    let (mut t, mut s) = (task.to_string(), Style::default());
    if AS_GIF_RE.is_match(&t) { s.gif = Some(true); t = AS_GIF_RE.replace(&t, "").into() }
    // the end can say several things: "... in vertical with sound for 5 seconds"
    for _ in 0..3 {
        if let Some(c) = LAST_RE.captures(&t) { s.shape = Some(shape(&c[1])); t = LAST_RE.replace(&t, "").into() }
        if let Some(c) = TIME_RE.captures(&t) {
            let minutes = c[2].to_lowercase().starts_with('m');
            // "a second" is rather "another one" than a length
            if let Some(n) = number(&c[1]).filter(|_| minutes || !c[1].eq_ignore_ascii_case("a")) {
                s.seconds = Some(if minutes { n * 60 } else { n }.max(1));
                t = TIME_RE.replace(&t, "").into();
            }
        }
        if QUIET_RE.is_match(&t) { s.sound = Some(false); t = QUIET_RE.replace(&t, " ").into() }
        else if SOUND_RE.is_match(&t) { s.sound = Some(true); t = SOUND_RE.replace(&t, "").into() }
        t = t.trim().trim_end_matches([',', '.']).to_string();
    }
    // "with the sound of the waves": this says what to hear
    if s.sound.is_none() && HEARD_RE.is_match(&t) { s.sound = Some(true) }
    if let Some(c) = NEAR_RE.captures(&t) { s.shape = Some(shape(&c[1])); t = NEAR_RE.replace(&t, "$2").into() }
    if let Some(c) = NEXT_RE.captures(&t) { s.shape = Some(shape(&c[2])); t = NEXT_RE.replace(&t, "$1").into() }
    if LONG_RE.is_match(&t) { s.seconds = s.seconds.or(Some(LONG)); t = LONG_RE.replace(&t, "$1$2").into() }
    (t.split_whitespace().collect::<Vec<_>>().join(" "), s)
}

/// "make it longer", "in vertical with sound", "add sound", just after a video: what changes.
pub fn restyle(text: &str, now: &Style) -> Option<Style> {
    let mut t = task(text)?;
    if ADD_RE.is_match(&t) { return Some(now.with(Style { sound: Some(true), ..Style::default() })) }
    if A_GIF_RE.is_match(&t) { return Some(now.with(Style { gif: Some(true), ..Style::default() })) }
    if let Some(c) = ONLY_RE.captures(&t) { return Some(now.with(Style { shape: Some(shape(&c[1])), ..Style::default() })) }
    let mut new = Style::default();
    if LONGER_RE.is_match(&t) { new.seconds = Some((now.seconds() * 2).min(LONGEST)); t = LONGER_RE.replace(&t, "").into() }
    else if SHORTER_RE.is_match(&t) { new.seconds = Some((now.seconds() / 2).max(1)); t = SHORTER_RE.replace(&t, "").into() }
    let (rest, said) = style(&format!(" {}", t.trim()));
    new = new.with(said);
    (new != Style::default() && SAME_RE.is_match(rest.trim())).then(|| now.with(new))
}

/// "make a picture of a castle", "fais une vidéo d'un cheval qui court".
pub fn ask(text: &str) -> Option<Want> {
    let task = task(text)?;
    let get = |r: &Regex, t: &str| r.captures(t).and_then(|c| clean(&c[1]));
    let (short, mut style) = style(&task);
    if let Some(words) = get(&VIDEO_RE, &short) {
        // "a gif of a cat"
        let said = short.len() - words.len().min(short.len());
        if short.get(..said).is_some_and(|b| GIF_RE.is_match(b)) { style.gif = Some(true) }
        return Some(Want { words, video: true, style });
    }
    get(&PICTURE_RE, &task).map(|words| Want { words, video: false, style: Style::default() })
}
/// "draw a cat": only when nothing else knew what to do with it (Blender draws cubes).
pub fn draw(text: &str) -> Option<Want> {
    let task = task(text)?;
    Some(Want { words: clean(&DRAW_RE.captures(&task)?[1])?, video: false, style: Style::default() })
}
/// "make it move", "make a 10 second video of it with sound", just after a picture.
pub fn moves(text: &str) -> Option<Style> {
    let (t, mut style) = style(&task(text)?);
    if GIF_RE.is_match(&t) { style.gif = Some(true) }
    // "turn it into a gif": the gif is the whole order
    let t = if style.is_gif() && !GIF_RE.is_match(&t) { format!("{t} into a gif") } else { t };
    MOVE_RE.is_match(&t).then_some(style)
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
/// Makes pictures twice as large and sharp, and finds what moved between two frames.
pub const SHARP: &str = "sharp-1.onnx";
pub const SMOOTH: &str = "smooth-1.onnx";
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
    for name in [SHARP, SMOOTH] {
        let b = file(name)?;
        if std::fs::read(dir.join(name)).ok().as_ref() != Some(&b) { std::fs::write(dir.join(name), b)? }
    }
    for (maker, from) in [(IMAGE, &["dream.safetensors"][..]), (VIDEO, &["dream.safetensors", "motion.safetensors"][..])] {
        let out = dir.join(format!("{maker}.bin"));
        for shape in if maker == VIDEO { &[Shape::Wide, Shape::Tall, Shape::Square][..] } else { &[Shape::Wide] } {
            for n in 0.. {
                let name = format!("{maker}{}.{n}.onnx", shape.graphs());
                let Ok(b) = file(&name) else { break };
                if std::fs::read(dir.join(&name)).ok().as_ref() != Some(&b) { std::fs::write(dir.join(&name), b)? }
            }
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
        for t in ["make it move", "make a video of it", "animate it", "turn it into a video", "fais une vidéo", "anime-la", "bring it to life", "turn it into a gif", "make a 10 second video of it with sound"] { assert!(moves(t).is_some(), "{t}") }
        assert!(moves("make a video of a cat").is_none() && moves("move it to the left").is_none());
        assert!(moves("turn it into a gif").unwrap().is_gif() && !moves("make it move").unwrap().is_gif());
        assert_eq!(moves("make a 10 second video of it with sound").unwrap(), Style { seconds: Some(10), sound: Some(true), ..Style::default() });
        assert!(refused("a naked woman") && refused("sexy nurse") && !refused("a woman reading a book"));
        assert!(told("a woman in a garden", false).contains("clothed"));
        assert_eq!(file_name("a red dragon, on: a mountain!"), "red-dragon-on-a-mountain");
        assert_eq!(file_name("../../"), "picture");
    }

    #[test]
    fn how_the_video_should_be() {
        use Shape::*;
        let s = |shape, seconds, sound, gif: bool| Style { shape, seconds, sound, gif: gif.then_some(true) };
        for (t, words, style) in [
            ("make a video of a cat", "a cat", s(None, None, None, false)),
            ("make a 10 second video of a horse running on a beach", "a horse running on a beach", s(None, Some(10), None, false)),
            ("make a ten-second vertical video of a cat with sound", "a cat", s(Some(Tall), Some(10), Some(true), false)),
            ("make a long video of a river", "a river", s(None, Some(LONG), None, false)),
            ("make a video of a tall tower for 5 seconds", "a tall tower", s(None, Some(5), None, false)),
            ("make a square video of a fox, without sound", "a fox", s(Some(Square), None, Some(false), false)),
            ("make a silent video of a fox", "a fox", s(None, None, Some(false), false)),
            ("make a video of a beach with the sound of the waves", "a beach with the sound of the waves", s(None, None, Some(true), false)),
            ("make a video of rain in Tokyo for tiktok", "rain in Tokyo", s(Some(Tall), None, None, false)),
            ("make a one minute video of a train", "a train", s(None, Some(60), None, false)),
            ("make a gif of a dancing robot", "a dancing robot", s(None, None, None, true)),
            ("make a video of a gif machine", "a gif machine", s(None, None, None, false)),
            ("fais une vidéo verticale de 8 secondes d'un chat avec du son", "un chat", s(Some(Tall), Some(8), Some(true), false)),
            ("fais une longue vidéo d'une rivière", "une rivière", s(None, Some(LONG), None, false)),
            ("fais une vidéo carrée d'un renard sans son", "un renard", s(Some(Square), None, Some(false), false)),
        ] {
            assert_eq!(ask(t), Some(Want { words: words.into(), video: true, style }), "{t}");
        }
        assert_eq!(ask("make a picture of a tall square tower").unwrap().words, "a tall square tower");
        // just after a video
        let now = s(None, Some(4), None, false);
        for (t, style) in [
            ("make it longer", s(None, Some(8), None, false)), ("shorter", s(None, Some(2), None, false)), ("make it 10 seconds long", s(None, Some(10), None, false)),
            ("make it vertical", s(Some(Tall), Some(4), None, false)), ("the same in square", s(Some(Square), Some(4), None, false)), ("add sound", s(None, Some(4), Some(true), false)),
            ("with sound", s(None, Some(4), Some(true), false)), ("make it a gif", s(None, Some(4), None, true)), ("fais-en un gif", s(None, Some(4), None, true)), ("fais-la plus longue", s(None, Some(8), None, false)),
            ("ajoute du son", s(None, Some(4), Some(true), false)), ("la même en vertical", s(Some(Tall), Some(4), None, false)), ("fais-la en carré", s(Some(Square), Some(4), None, false)),
        ] {
            let got = restyle(t, &now).map(|g| Style { gif: g.gif.filter(|g| *g), ..g });
            assert_eq!(got, Some(style), "{t}");
        }
        for t in ["make it louder", "wait 10 seconds", "set a timer for 10 seconds", "turn the sound off", "what time is it", "play a longer song", "make a video of a cat", "thanks", "make it move"] {
            assert_eq!(restyle(t, &now), None, "{t}");
        }
        assert_eq!(Style { seconds: Some(600), ..now }.seconds(), LONGEST);
        // asked for sound: no longer a gif
        assert!(!restyle("add sound", &s(None, None, None, true)).unwrap().is_gif());
    }
}
