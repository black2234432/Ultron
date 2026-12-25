//! The sculptor's side in the core: what it can be asked, the models it needs (from Hugging Face, once) and the 3D
//! files. The models themselves run in voice/src/sculptor.rs, next to the other ONNX models.
use crate::blender::{self, POLITE_RE, QUESTION_RE};
use crate::blender_things as things;
use crate::brain::Msg;
use crate::motion::{self, Motion};
use crate::setup::{Kind, Part};
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

pub const TEXT: &str = "text_encoder.onnx";
pub const PAINTER: &str = "unet.onnx";
pub const VAE: &str = "vae_decoder.onnx";
pub const VOCAB: &str = "vocab.json";
pub const MERGES: &str = "merges.txt";
pub const CUT: &str = "u2netp.onnx";
pub const ENCODER: &str = "triposr_encoder_int8.onnx";
pub const DECODER: &str = "triposr_decoder.onnx";
/// CLIP: says how well a picture shows some words
pub const SEE: &str = "vision_model_quantized.onnx";
pub const READ: &str = "text_model_quantized.onnx";

/// Where each comes from, at the version that was tested, and its size in MB.
const SDXS: &str = "skillsafeai/sdxs-512-dreamshaper-onnx-webgpu/resolve/b23bf8f4f809a0beb6d095bf52b5854e0b66caef";
const TRIPO: &str = "fernandotonon/QtMeshEditor-triposr-onnx/resolve/01b2f1add36601f964a89fd8a3159919ced4aa40";
const U2NET: &str = "nfa04/u2netp-onnx/resolve/8e72726f035efc3d1918c96b020d536f2b69ba0c";
const CLIP: &str = "Xenova/clip-vit-base-patch32/resolve/6b7c523703ae26e39be4b03774966f8571c7f523/onnx";
const FILES: [(&str, &str, u64); 10] = [
    (TRIPO, ENCODER, 416), (TRIPO, DECODER, 1), (U2NET, CUT, 5), (SDXS, PAINTER, 603), (SDXS, TEXT, 235), (SDXS, VAE, 3),
    (SDXS, "tokenizer/vocab.json", 1), (SDXS, "tokenizer/merges.txt", 1),
    (CLIP, SEE, 90), (CLIP, READ, 65),
];

pub fn dir(root: &Path) -> PathBuf {
    root.join("models").join("sculptor")
}
/// What is still to download before the first model. From a photo, the painter isn't needed.
pub fn missing(root: &Path, words: bool) -> Vec<Part> {
    FILES.iter().filter(|f| words || f.0 != SDXS).map(|(repo, file, mb)| {
        let dest = dir(root).join(file.rsplit('/').next().unwrap_or(file));
        Part { group: "sculptor", label: "my sculptor (3D models from words and photos)".into(), url: format!("https://huggingface.co/{repo}/{file}"),
               dest: dest.clone(), mb: *mb, kind: Kind::File, done_when: vec![dest] }
    }).filter(|p| !p.done()).collect()
}
/// What the maker of pictures shares with the sculptor: the reader of words, and the decoder (picture.rs).
pub fn painter_parts(root: &Path) -> Vec<Part> {
    missing(root, true).into_iter().filter(|p| p.url.contains(SDXS) && !p.url.ends_with(PAINTER)).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// what it is, in English: "red dragon"
    Words(String),
    Photo(PathBuf),
}

/// The owner said stop, or locked Ultron.
#[derive(Clone, Default)]
pub struct Stop(pub Arc<AtomicBool>);
impl Stop {
    pub fn now(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// (the models' folder, what to make, where its picture goes, processor threads, stop) -> the 3D model
pub type Maker = Arc<dyn Fn(&Path, &Want, &Path, usize, &Stop) -> anyhow::Result<Mesh> + Send + Sync>;

/// A coloured 3D model. z is up and it faces -y, as in Blender; in metres.
#[derive(Default, Clone, Debug)]
pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 3]>,
    pub faces: Vec<[u32; 3]>,
}

impl Mesh {
    /// Small loose pieces floating around the thing go away.
    pub fn drop_crumbs(&mut self) {
        let mut up: Vec<u32> = (0..self.points.len() as u32).collect();
        fn top(up: &mut [u32], mut i: u32) -> u32 {
            while up[i as usize] != i {
                up[i as usize] = up[up[i as usize] as usize];
                i = up[i as usize];
            }
            i
        }
        for f in &self.faces {
            let a = top(&mut up, f[0]);
            for v in &f[1..] {
                let b = top(&mut up, *v);
                up[b as usize] = a;
            }
        }
        let mut size = vec![0usize; self.points.len()];
        for f in &self.faces {
            size[top(&mut up, f[0]) as usize] += 1;
        }
        let least = size.iter().max().copied().unwrap_or(0) / 20;
        let mut new = vec![u32::MAX; self.points.len()];
        let mut points = vec![];
        for (i, p) in self.points.iter().enumerate() {
            if size[top(&mut up, i as u32) as usize] > least {
                new[i] = points.len() as u32;
                points.push(*p);
            }
        }
        self.points = points;
        self.faces.retain(|f| f.iter().all(|v| new[*v as usize] != u32::MAX));
        for f in &mut self.faces {
            *f = f.map(|v| new[v as usize]);
        }
    }

    /// From TripoSR's space (it faces +x) to Blender's: facing -y, on the ground, in the middle, 2 m at its longest.
    pub fn stand(&mut self) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &mut self.points {
            *p = [p[1], -p[0], p[2]];
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let k = 2.0 / (0..3).map(|i| hi[i] - lo[i]).fold(1e-6, f32::max);
        for p in &mut self.points {
            *p = [(p[0] - (lo[0] + hi[0]) / 2.0) * k, (p[1] - (lo[1] + hi[1]) / 2.0) * k, (p[2] - lo[2]) * k];
        }
    }
    /// What `raw` wrote.
    pub fn from_raw(b: &[u8]) -> Option<Self> {
        let u = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
        let (n, f) = (u(4)? as usize, u(8)? as usize);
        if b.get(..4)? != b"ULT3" || b.len() != 12 + n.checked_mul(15)? + f.checked_mul(12)? { return None }
        let (c, t) = (12 + n * 12, 12 + n * 15);
        let point = |i: usize| Some(f32::from_bits(u(i)?));
        Some(Self {
            points: (0..n).map(|i| Some([point(12 + i * 12)?, point(16 + i * 12)?, point(20 + i * 12)?])).collect::<Option<_>>()?,
            colors: (0..n).map(|i| [b[c + i * 3], b[c + i * 3 + 1], b[c + i * 3 + 2]]).collect(),
            faces: (0..f).map(|i| Some([u(t + i * 12)?, u(t + i * 12 + 4)?, u(t + i * 12 + 8)?])).collect::<Option<_>>()?,
        })
    }

    /// For Blender (blender_link.py, do_sculpt): "ULT3", two counts, then points, colours and faces.
    pub fn raw(&self) -> Vec<u8> {
        let mut b = b"ULT3".to_vec();
        b.extend((self.points.len() as u32).to_le_bytes());
        b.extend((self.faces.len() as u32).to_le_bytes());
        b.extend(self.points.iter().flatten().flat_map(|v| v.to_le_bytes()));
        b.extend(self.colors.iter().flatten());
        b.extend(self.faces.iter().flatten().flat_map(|v| v.to_le_bytes()));
        b
    }

    /// The usual file for 3D models: Windows' 3D Viewer, Blender, game engines and slicers read it.
    pub fn glb(&self) -> Vec<u8> {
        let turn = |p: &[f32; 3]| [p[0], p[2], -p[1]]; // glTF: y is up
        let mut normals = vec![[0f32; 3]; self.points.len()];
        for f in &self.faces {
            let [a, b, c] = f.map(|i| turn(&self.points[i as usize]));
            let (u, v): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            for i in f {
                for d in 0..3 { normals[*i as usize][d] += n[d] }
            }
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut bin: Vec<u8> = vec![];
        for p in self.points.iter().map(turn) {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
            bin.extend(p.iter().flat_map(|v| v.to_le_bytes()));
        }
        for n in &normals {
            let l = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            let n = if l > 1e-12 { n.map(|v| v / l) } else { [0.0, 1.0, 0.0] };
            bin.extend(n.iter().flat_map(|v| v.to_le_bytes()));
        }
        // glTF's colours are linear
        for c in &self.colors {
            let c = c.map(|v| { let v = v as f32 / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } });
            bin.extend(c.iter().flat_map(|v| ((v * 65535.0) as u16).to_le_bytes()));
            bin.extend(65535u16.to_le_bytes());
        }
        bin.extend(self.faces.iter().flatten().flat_map(|v| v.to_le_bytes()));
        let (n, f) = (self.points.len(), self.faces.len() * 3);
        let json = serde_json::json!({
            "asset": {"version": "2.0", "generator": "Ultron"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "COLOR_0": 2}, "indices": 3, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 0.8}}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": n * 12, "target": 34962}, {"buffer": 0, "byteOffset": n * 12, "byteLength": n * 12, "target": 34962},
                            {"buffer": 0, "byteOffset": n * 24, "byteLength": n * 8, "target": 34962}, {"buffer": 0, "byteOffset": n * 32, "byteLength": f * 4, "target": 34963}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": n, "type": "VEC3", "min": lo, "max": hi}, {"bufferView": 1, "componentType": 5126, "count": n, "type": "VEC3"},
                          {"bufferView": 2, "componentType": 5123, "normalized": true, "count": n, "type": "VEC4"}, {"bufferView": 3, "componentType": 5125, "count": f, "type": "SCALAR"}]});
        let mut json = json.to_string().into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let mut out = b"glTF".to_vec();
        for v in [2, (28 + json.len() + bin.len()) as u32, json.len() as u32, 0x4E4F_534A] { out.extend(v.to_le_bytes()) }
        out.extend(json);
        for v in [bin.len() as u32, 0x004E_4942] { out.extend(v.to_le_bytes()) }
        out.extend(bin);
        out
    }
}

// ------------------------------------------------------------------------------------------------- what the owner says

macro_rules! rx {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("regex"));
    };
}
rx!(BAD_RE, r"(?i)\b(nud(e|es|ity|ité)|naked|nue?s?|porno?\w*|sex\w*|erotic\w*|érotique\w*|nsfw|topless|genital\w*|penis|pénis|vagin\w*|breasts?|seins|hentai|lingerie|bikini)\b");
rx!(TURN_RE, r"(?i)^(?:turn|convert|transform|change|make|put|transforme|convertis|change|mets|passe|fais)\b.{0,60}\b(?:photo|picture|pic|image)s?\b.{0,30}\b3[- ]?d\b");
rx!(FROM_RE, r"(?i)\b3[- ]?d\b.{0,30}\b(?:from|of|out of|with|using|de|à partir d(?:e|')|depuis|avec)\s*(?:this|my|a|the|that|one of my|cette|ma|mon|une|la|l'|d'une)?\s*(?:photo|picture|pic|image)s?(?:\s+(?:of|de)\s.*)?$");
rx!(PATH_RE, r#"(?i)((?:[a-z]:\\|\\\\|/)[^"<>|*?\n]+\.(?:png|jpe?g|webp|bmp))"#);
rx!(THREE_RE, r"(?i)\b3[- ]?d\b");
// "make a 3D model of a dragon", "make a 3D dragon", "3D model of a dragon"
rx!(MODEL_RE, r"(?i)^(?:(?:make|create|generate|build|design|model|sculpt|give|do|print|fais|crée|cree|génère|genere|modélise|modelise|construis|fabrique|donne|imprime)(?:[- ](?:me|moi))?\s+(?:a|an|the|some|un|une|le|la)?\s*(?:\w+\s+)?|(?:a|an|un|une)?\s*)(?:3[- ]?d(?:\s+(?:printed\s+)?(?:model|object|sculpture|figure|figurine|statue|version|print|mesh|modèle|objet)s?\s*(?:of|for|de|du|d'|:)?)?|(?:model|object|sculpture|figurine|statue|mesh|modèle|modele|objet)s?\s+(?:in\s+|en\s+)?3[- ]?d\s*(?:of|de|du|d'|:)?)\s*(.+)$");
// "make a dragon in 3D"
rx!(IN_3D_RE, r"(?i)^(?:make|create|generate|build|design|model|sculpt|draw|fais|crée|cree|génère|genere|modélise|modelise|construis|fabrique|dessine)(?:[- ](?:me|moi))?\s+(.+?)\s+(?:in|en)\s+3[- ]?d$");
rx!(SCULPT_RE, r"(?i)^(?:sculpt|sculpte|sculpter)(?:[- ](?:me|moi))?\s+(.+)$");
rx!(ARTICLE_RE, r"(?i)^(?:(?:a|an|the|some|un|une|des|le|la|les|de|du)\s+|[ld]'\s*)+");
rx!(OTHER_RE, r"(?i)\b(?:games?|charts?|graphs?|websites?|pages?|dashboard|animations?|effects?|videos?|movies?|films?|software|programs?|apps?|jeux?|graphiques?|vidéos?|tableau de bord|scenes?|scènes?|code|script|lists?|plans?|business|story|stories|poems?|songs?|excuses?|listes?|histoires?|poèmes?|chansons?|tables? of)\b");
rx!(ONE_RE, r"(?i)^(?:make|create|generate|build|design|model|add|put|fais|crée|cree|génère|genere|modélise|modelise|construis|fabrique|ajoute|mets)(?:[- ](?:me|moi))?\s+(?:a|an|un|une)\s+(.+)$");
rx!(JOINED_RE, r"(?i)[,;:\d]|\b(?:with|and|on|in|for|next|under|beside|near|from|to|avec|et|sur|dans|pour|sous|près|de chaque|text|texte|camera|caméra|light|lumière|scene|scène|room|pièce|village|city|ville|material|matériau)\b");
rx!(HINT_RE, r"(?i)\b(?:3[- ]?d|figurines?|statues?|statuettes?|sculptures?)\b");

/// What the sculptor won't make.
pub fn refused(words: &str) -> bool {
    BAD_RE.is_match(words)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    /// Photo with no path: the owner chooses it
    pub want: Want,
    /// they said "in Blender"
    pub blender: bool,
    /// "... that flies"
    pub motion: Option<Motion>,
    /// not like the ones before
    pub another: bool,
}

fn thing(x: &str) -> Option<String> {
    let x = ARTICLE_RE.replace(x.trim(), "").trim_matches(|c: char| " ,.!?:\"".contains(c)).to_string();
    (x.chars().count() <= 100 && x.chars().filter(|c| c.is_alphabetic()).count() >= 2 && !OTHER_RE.is_match(&x)).then_some(x)
}

/// "make a 3D model of a red dragon", "turn a photo into 3D".
pub fn ask(text: &str) -> Option<Order> {
    let text = POLITE_RE.replace_all(text.trim(), "").replace('’', "'");
    let task = blender::without_blender(&text);
    let blender = task != text;
    let task = POLITE_RE.replace_all(task.trim(), "").trim_matches(|c: char| " ,.!:".contains(c)).to_string();
    if QUESTION_RE.is_match(&task) {
        return None;
    }
    let (task, motion) = motion::split(&task);
    if let Some(p) = PATH_RE.captures(&task).filter(|_| THREE_RE.is_match(&task)) {
        return Some(Order { want: Want::Photo(p[1].into()), blender, motion, another: false });
    }
    if TURN_RE.is_match(&task) || FROM_RE.is_match(&task) {
        return Some(Order { want: Want::Photo(PathBuf::new()), blender, motion, another: false });
    }
    // "animate a dragon", "make a dragon that flies": it can only be a model
    let moving = motion.and_then(|_| ONE_RE.captures(&task)).and_then(|c| thing(&c[1])).filter(|x| !JOINED_RE.is_match(x));
    let x = [&*MODEL_RE, &IN_3D_RE, &SCULPT_RE].iter().find_map(|r| thing(&r.captures(&task)?[1])).or(moving)?;
    // Blender has its own cubes and ready-made tables
    if blender && (things::named(&x).is_some() || blender::parse(&format!("add a {x}"), &[]).is_some()) {
        return None;
    }
    Some(Order { want: Want::Words(x), blender, motion, another: false })
}

/// "make a dragon", said about Blender: one thing it has no ready-made model for.
pub fn one_thing(task: &str) -> Option<String> {
    let x = thing(&ONE_RE.captures(task)?[1])?;
    (x.split_whitespace().count() <= 5 && !JOINED_RE.is_match(&x) && !x.split_whitespace().any(|w| things::named(w).is_some())).then_some(x)
}

/// It may be for the sculptor, but the rules above aren't sure: the brain on this PC chooses.
pub fn maybe(text: &str) -> bool {
    HINT_RE.is_match(text) && text.chars().count() < 300 && !OTHER_RE.is_match(text)
}
pub fn choose(text: &str) -> [Msg; 2] {
    [Msg { role: "system", content: "Two helpers work for the owner. MAKER makes a new 3D model or figurine of one thing. TALKER answers questions and explains. \
        Choose who gets the message. If the owner wants a 3D model, figurine or statue made for them, answer MAKER: and the thing in English, in 1 to 8 words. \
        Otherwise answer TALKER.\nExamples:\n\"I'd love a little statue of my dog, a brown labrador\" -> MAKER: brown labrador dog\n\"What is the best 3D printer?\" -> TALKER\n\
        \"Il me faudrait une figurine de chevalier\" -> MAKER: knight\n\"Who made the statue of David?\" -> TALKER".into() },
     Msg { role: "user", content: format!("\"{text}\" ->") }]
}
pub fn chosen(answer: &str) -> Option<String> {
    let line = answer.trim().lines().next()?;
    thing(line.strip_prefix("MAKER")?.trim_start_matches([':', ' ']))
}

/// The painter only knows English.
pub fn translate(words: &str) -> [Msg; 2] {
    [Msg { role: "system", content: "You are a French-English dictionary. The owner names a thing, usually in French. Answer with its exact English name only, in English letters.\n\
        chat noir -> black cat\nrenard -> fox\nchaise en bois -> wooden chair\ntortue -> turtle\nblue car -> blue car".into() },
     Msg { role: "user", content: format!("{words} ->") }]
}
pub fn translated(answer: &str) -> Option<String> {
    thing(answer.trim().lines().next()?.split("->").next()?).filter(|x| x.is_ascii() && x.split_whitespace().count() <= 15)
}

/// What Blender is told (never chosen by an AI: it isn't in the list of blender.rs).
pub fn action(mesh: &Path, name: &str) -> Value {
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let mut c = name.chars();
    let name = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "Model".into());
    serde_json::json!({"do": "sculpt", "path": mesh.to_string_lossy(), "name": name})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pyramid() -> Mesh {
        Mesh { points: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], colors: vec![[255, 0, 0]; 4], faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] }
    }

    #[test]
    fn a_glb_file() {
        let g = pyramid().glb();
        let u = |i: usize| u32::from_le_bytes(g[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!((&g[..4], u(4), u(8)), (&b"glTF"[..], 2, g.len()));
        let j: serde_json::Value = serde_json::from_slice(&g[20..20 + u(12)]).unwrap();
        assert_eq!((j["accessors"][0]["count"].as_u64(), j["accessors"][3]["count"].as_u64()), (Some(4), Some(12)));
        assert_eq!(j["buffers"][0]["byteLength"].as_u64().unwrap() as usize, u(20 + u(12)));
        assert_eq!(pyramid().raw().len(), 12 + 4 * 12 + 4 * 3 + 4 * 12);
        let again = Mesh::from_raw(&pyramid().raw()).unwrap();
        assert_eq!((again.glb(), Mesh::from_raw(b"ULT3").is_none()), (g, true));
    }

    #[test]
    fn it_stands_on_the_ground_and_crumbs_go() {
        let mut m = pyramid();
        m.stand();
        assert!(m.points.iter().all(|p| p[2] >= -1e-5) && m.points.iter().any(|p| (p[2] - 2.0).abs() < 1e-4));
        // a big closed strip and one loose triangle
        let mut m = Mesh { points: (0..203).map(|i| [i as f32, 0.0, 0.0]).collect(), colors: vec![], faces: (0..198).map(|i| [i, i + 1, i + 2]).collect() };
        m.faces.push([200, 201, 202]);
        m.drop_crumbs();
        assert_eq!((m.points.len(), m.faces.len()), (200, 198));
    }

    #[test]
    fn what_the_owner_says() {
        let words = |t: &str| match ask(t) { Some(Order { want: Want::Words(w), blender, .. }) => format!("{w}{}", if blender { " +blender" } else { "" }), Some(_) => "photo".into(), None => "-".into() };
        for (say, want) in [
            ("make a 3D model of a red dragon", "red dragon"), ("Can you make me a 3d dragon please?", "dragon"), ("make a dragon in 3D", "dragon"),
            ("sculpt an old lighthouse", "old lighthouse"), ("create a 3D model of a guitar in Blender", "guitar +blender"), ("3D model of a spaceship", "spaceship"),
            ("fais un modèle 3D de dragon rouge", "dragon rouge"), ("crée-moi une figurine 3D d'un chevalier", "chevalier"), ("fais un dragon en 3D", "dragon"),
            ("dans Blender, sculpte un dragon", "dragon +blender"), ("turn this photo into 3D", "photo"), ("make a 3D model from a picture", "photo"),
            ("transforme cette photo en 3D", "photo"), ("fais un modèle 3D à partir d'une photo", "photo"),
            ("make a 3D model of a picture frame", "picture frame"),
            ("make a red dragon that flies", "red dragon"), ("animate a 3D cat", "cat"), ("make a 3D animation of an eagle flying in Blender", "eagle +blender"),
            ("fais un modèle 3D de dragon qui vole", "dragon"), ("make a dancing robot in 3D", "robot"),
            // not for the sculptor
            ("make a list that grows", "-"), ("make a robot that dances in Blender", "-"),
            ("what is a 3D model of a dragon?", "-"), ("make a 3D game", "-"), ("make a 3D model of a table in Blender", "-"), ("make a 3D cube in Blender", "-"),
            ("make a table in Blender", "-"), ("what's 3D printing", "-"), ("play sculpture by the xx", "-"), ("make the dashboard 3D", "-"), ("open blender", "-"),
        ] {
            assert_eq!(words(say), want, "{say}");
        }
        assert_eq!(ask(r"turn C:\Users\me\My cat.jpg into 3D").unwrap().want, Want::Photo(r"C:\Users\me\My cat.jpg".into()));
        for (task, x) in [("make a dragon", Some("dragon")), ("create an old pirate ship", Some("old pirate ship")), ("make a small house", None), ("make a village with trees", None), ("make a red robot", None), ("make it bigger", None)] {
            assert_eq!(one_thing(task).as_deref(), x, "{task}");
        }
        assert!(maybe("I'd really like a figurine of a knight") && !maybe("hello") && !maybe("make a 3D game"));
        assert_eq!((chosen("MAKER: knight on a horse"), chosen("TALKER"), translated("\"Red dragon.\"\n"), translated("hot气球")), (Some("knight on a horse".into()), None, Some("Red dragon".into()), None));
    }

    #[test]
    fn what_is_downloaded() {
        let d = tempfile::tempdir().unwrap();
        let mb = |w| missing(d.path(), w).iter().map(|p| p.mb).sum::<u64>();
        assert_eq!((mb(true), mb(false)), (1420, 577));
        std::fs::create_dir_all(dir(d.path())).unwrap();
        std::fs::write(dir(d.path()).join(ENCODER), "x").unwrap();
        assert_eq!(mb(false), 161);
        assert!(missing(d.path(), true).iter().all(|p| p.url.starts_with("https://huggingface.co/")));
    }

    #[test]
    fn some_things_are_refused() {
        assert!(refused("a naked woman") && refused("une femme nue") && !refused("red dragon") && !refused("un nuage"));
    }
}
