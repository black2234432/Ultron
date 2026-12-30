//! Blender through its own scripting: "in Blender, add a red cube", "make a small house in Blender", "render", "undo".
//!
//! Ultron opens Blender with a small connector (blender_link.py: Blender only understands Python). They talk through files in
//! data\blender: no network port. What is sent is a list of actions from the table below, checked here field by field; never code.
//! Everyday requests are understood here (`parse`); the others become actions with an AI (`messages`, `from_answer`).
use crate::blender_things as things;
use crate::brain::Msg;
use crate::motion;
use crate::skin::json_in;
use crate::storage::now;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

const LINK: &str = include_str!("blender_link.py");
pub const ANSWER_TOKENS: u32 = 4000;
const MAX_ACTIONS: usize = 80;

macro_rules! rx {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

macro_rules! pub_rx {
    ($name:ident, $re:expr) => {
        pub(crate) static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

// ------------------------------------------------------------------------------------------------- the connection

#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// Blender isn't installed (or not where it usually is)
    NotFound,
    /// it is open, but Ultron didn't open it: the connector isn't in it
    NotLinked,
    Slow,
    Closed,
    /// Blender's own words
    Said(String),
}

type Starter = Box<dyn Fn(&Path) -> Result<(), Fail> + Send + Sync>;

pub struct Link {
    dir: PathBuf,
    starter: Mutex<Option<Starter>>,
    pub path: Mutex<Option<PathBuf>>,
    one: Mutex<()>,
    child: Mutex<Option<std::process::Child>>,
    /// the objects seen last, for "delete the roof"
    pub names: Mutex<Vec<String>>,
}

impl Link {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, starter: Mutex::new(None), path: Mutex::new(None), one: Mutex::new(()), child: Mutex::new(None), names: Mutex::new(vec![]) }
    }
    /// Tests put a pretend Blender here.
    pub fn set_starter(&self, f: Starter) {
        *self.starter.lock() = Some(f);
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Is a Blender with the connector open? (It writes alive.json every second, except while it is busy rendering.)
    pub fn alive(&self) -> bool {
        let f = self.dir.join("alive.json");
        let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).ok()
            .is_some_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < Duration::from_secs(5));
        fresh || std::fs::read(&f).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["pid"].as_u64())
            .is_some_and(|pid| processes(Some(pid as u32)))
    }

    /// Opens Blender with the connector and waits until it answers. Ok(false): it was open already.
    pub fn start(&self) -> Result<bool, Fail> {
        if self.alive() {
            return Ok(false);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if n.starts_with("job-") || n.starts_with("done-") || n.starts_with("alive.json") {
                let _ = std::fs::remove_file(f.path());
            }
        }
        if let Some(f) = &*self.starter.lock() {
            f(&self.dir)?;
        } else {
            let exe = self.path.lock().clone().filter(|p| p.is_file()).or_else(find_exe).ok_or(Fail::NotFound)?;
            if processes(None) {
                return Err(Fail::NotLinked);
            }
            let script = self.dir.join("connector.py");
            std::fs::write(&script, LINK).map_err(|e| Fail::Said(e.to_string()))?;
            let mut c = crate::platform::command(exe);
            c.arg("--python").arg(&script).arg("--").arg(&self.dir).current_dir(&self.dir)
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000); // no console window
            }
            *self.child.lock() = Some(crate::calm::as_usual(|| c.spawn()).map_err(|e| Fail::Said(e.to_string()))?);
        }
        let t = Instant::now();
        while !self.dir.join("alive.json").exists() {
            if t.elapsed() > Duration::from_secs(150) { return Err(Fail::Slow) }
            if self.closed() { return Err(Fail::Closed) }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(true)
    }

    /// Blender's process.
    pub fn pid(&self) -> Option<u32> {
        serde_json::from_slice::<Value>(&std::fs::read(self.dir.join("alive.json")).ok()?).ok()?["pid"].as_u64().map(|p| p as u32)
    }

    fn closed(&self) -> bool {
        self.child.lock().as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
    }

    /// Sends checked actions and waits for the answer: the scene afterwards.
    pub fn run(&self, actions: &[Value], wait: Duration) -> Result<Value, Fail> {
        let _one = self.one.lock();
        let live = actions.iter().all(|a| a["do"] == "live");
        let id = format!("{:.0}", now() * 1e6);
        let (tmp, job, done) = (self.dir.join("next.tmp"), self.dir.join(format!("job-{id}.json")), self.dir.join(format!("done-{id}.json")));
        std::fs::write(&tmp, json!(actions).to_string()).and_then(|_| std::fs::rename(&tmp, &job)).map_err(|e| Fail::Said(e.to_string()))?;
        let t = Instant::now();
        let answer = loop {
            if let Some(v) = std::fs::read(&done).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                let _ = std::fs::remove_file(&done);
                break v;
            }
            if t.elapsed() > wait || self.closed() || (t.elapsed() > Duration::from_secs(8) && job.exists() && !self.alive()) {
                let _ = std::fs::remove_file(&job); // it must not happen by surprise later
                return Err(if self.alive() { Fail::Slow } else { Fail::Closed });
            }
            std::thread::sleep(Duration::from_millis(if live { 8 } else { 40 }));
        };
        if answer["ok"] != true {
            return Err(Fail::Said(answer["error"].as_str().unwrap_or("?").to_string()));
        }
        if let Some(all) = answer["scene"]["objects"].as_array() {
            *self.names.lock() = all.iter().filter_map(|o| o["name"].as_str().map(str::to_lowercase)).collect();
        }
        Ok(answer)
    }

    /// Where the pictures, scenes and exports go.
    pub fn file(&self, folder: &str, ext: &str) -> PathBuf {
        let d = self.dir.join(folder);
        let _ = std::fs::create_dir_all(&d);
        d.join(format!("{}.{ext}", chrono::Local::now().format("%Y-%m-%d %Hh%M.%S")))
    }
}

/// Is this process (or any) a Blender?
fn processes(pid: Option<u32>) -> bool {
    let Ok(mut sys) = sysinfo::System::new() else { return false };
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    // (Linux lists threads and ended programs too)
    let is = |p: &sysinfo::Process| p.thread_kind().is_none() && p.status() != sysinfo::ProcessStatus::Zombie && p.name().to_string_lossy().to_lowercase().trim_end_matches(".exe") == "blender";
    sys.processes().iter().any(|(id, p)| pid.is_none_or(|w| id.as_u32() == w) && is(p))
}

/// The blender.exe a Start menu shortcut points to: wherever it was installed.
pub fn exe_in_shortcut(lnk: &[u8]) -> Option<PathBuf> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)([a-z]:\\[^\x00"<>|*?\r\n]{0,240}\\)blender(?:-launcher)?\.exe"#).unwrap());
    let latin: String = lnk.iter().map(|b| *b as char).collect();
    // the same path is also there as UTF-16, at an even or an odd place
    let wide = |from: usize| String::from_utf16_lossy(&lnk.get(from..).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
    [wide(0), wide(1), latin].iter().find_map(|s| RE.captures_iter(s).map(|c| PathBuf::from(format!("{}blender.exe", &c[1]))).find(|p| p.is_file() || cfg!(test)))
}

/// The newest Blender: Program Files (Mac: Applications), Steam, or the PATH; Linux also Snap and Flatpak.
fn find_exe() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "blender.exe" } else { "blender" };
    let mut found: Vec<(Vec<u32>, PathBuf)> = vec![];
    for root in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from) {
        for home in [root.join("Blender Foundation"), root.join("Programs").join("Blender Foundation")] {
            for d in std::fs::read_dir(home).into_iter().flatten().flatten() {
                let version = d.file_name().to_string_lossy().split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
                found.push((version, d.path().join(exe)));
            }
        }
        found.push((vec![], root.join("Steam").join("steamapps").join("common").join("Blender").join(exe)));
    }
    let home = crate::platform::home();
    if cfg!(target_os = "macos") {
        for d in [PathBuf::from("/Applications"), home.join("Applications")] {
            for a in std::fs::read_dir(d).into_iter().flatten().flatten().filter(|a| a.file_name().to_string_lossy().to_lowercase().starts_with("blender")) {
                found.push((vec![1], a.path().join("Contents").join("MacOS").join("Blender")));
            }
        }
        found.push((vec![], home.join("Library/Application Support/Steam/steamapps/common/Blender/Blender.app/Contents/MacOS/Blender")));
    } else if cfg!(target_os = "linux") && crate::platform::which(exe).is_none() {
        let flatpak = "flatpak/exports/bin/org.blender.Blender";
        found.extend([PathBuf::from("/snap/bin/blender"), Path::new("/var/lib").join(flatpak), home.join(".local/share").join(flatpak),
                      home.join(".local/share/Steam/steamapps/common/Blender/blender"), home.join(".steam/steam/steamapps/common/Blender/blender")].map(|p| (vec![], p)));
    }
    found.retain(|f| f.1.is_file());
    found.sort();
    found.pop().map(|f| f.1).or_else(|| std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file()))
}

// ------------------------------------------------------------------------------------------------- the actions

/// Every action: its name, the fields it needs, the fields it may have.
const ACTIONS: &[(&str, &[&str], &[&str])] = &[
    ("add", &["shape"], &["name", "at", "size", "rot", "color", "metal", "rough", "glow", "glass", "text", "power", "look", "sides", "points", "faces", "on", "by", "side"]),
    ("build", &["name", "parts"], &["at", "on", "by", "side", "scale", "size", "rot"]),
    ("change", &["what"], &["at", "on", "by", "side", "move", "size", "scale", "rot", "turn", "look", "name", "text", "power"]),
    ("paint", &["what"], &["color", "metal", "rough", "glow", "glass"]),
    ("modify", &["what", "kind"], &["amount", "count", "axis", "offset", "with"]),
    ("copy", &["what"], &["times", "offset"]),
    ("delete", &["what"], &[]),
    ("smooth", &["what"], &[]),
    ("animate", &["what"], &["move", "turn", "scale", "from", "to"]),
    ("scene", &["background"], &[]),
    ("view", &[], &["show", "frame"]),
    ("motion", &["what", "kind"], &["seconds"]),
    ("render", &[], &[]),
    ("film", &[], &[]),
    ("save", &[], &[]),
    ("export", &["as"], &[]),
    ("undo", &[], &[]),
    ("redo", &[], &[]),
    ("info", &[], &[]),
];

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| n.is_finite())
}
fn vec3(v: &Value, max: f64) -> Option<Value> {
    let l = v.as_array().filter(|l| l.len() == 3)?;
    let n: Vec<f64> = l.iter().filter_map(number).map(|n| n.clamp(-max, max)).collect();
    (n.len() == 3).then(|| json!(n))
}
/// A positive number, or three.
fn amount(v: &Value, zero: f64) -> Option<Value> {
    if let Some(n) = number(v) {
        return (n > 0.0).then(|| json!(n.clamp(0.001, 1000.0)));
    }
    let l: Vec<f64> = v.as_array()?.iter().filter_map(number).map(|n| n.clamp(zero, 1000.0)).collect();
    (l.len() == 3).then(|| json!(l))
}

fn field(key: &str, v: &Value) -> Option<Value> {
    let one_of = |l: &[&str]| v.as_str().map(|s| s.trim().to_lowercase()).filter(|s| l.contains(&s.as_str())).map(|s| json!(s));
    let within = |a: f64, b: f64| number(v).map(|n| json!(n.clamp(a, b)));
    let whole = |a: f64, b: f64| number(v).map(|n| json!(n.round().clamp(a, b) as i64));
    match key {
        "what" | "with" | "on" | "by" | "name" | "text" => v.as_str().map(|s| s.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(if key == "text" { 300 } else { 60 }).collect::<String>())
            .filter(|s| !s.is_empty()).map(|s| json!(s)),
        "at" | "move" | "offset" | "look" => vec3(v, 1000.0),
        "rot" | "turn" => vec3(v, 36000.0),
        "size" => amount(v, 0.0),
        "scale" => amount(v, 0.001),
        "color" | "background" => colour(v.as_str()?).map(|c| json!(c)),
        "metal" | "rough" => within(0.0, 1.0),
        "glow" => within(0.0, 100.0),
        "power" => within(0.0, 1e6),
        "amount" => within(0.0001, 100.0),
        "count" | "times" => whole(1.0, 100.0),
        "sides" => whole(3.0, 256.0),
        "from" | "to" => whole(0.0, 10000.0),
        "glass" | "frame" => v.as_bool().map(|b| json!(b)),
        "side" => one_of(&["left", "right", "front", "behind"]),
        "axis" => one_of(&["x", "y", "z"]),
        "shape" => one_of(&["cube", "sphere", "cylinder", "cone", "torus", "plane", "circle", "monkey", "text", "mesh", "light", "sun", "spot", "area", "camera"]),
        "kind" => one_of(&["bevel", "subdivide", "mirror", "array", "thicken", "wireframe", "cut", "join", "intersect",
                           "fly", "spin", "bounce", "float", "swim", "walk", "dance", "shake", "sway", "grow", "alive", "none"]),
        "seconds" => within(1.0, 20.0),
        "show" => one_of(&["rendered", "material", "solid", "wireframe"]),
        "as" => one_of(&["glb", "fbx", "obj", "stl"]),
        "points" => {
            let l = v.as_array().filter(|l| (3..=4000).contains(&l.len()))?;
            let p: Vec<Value> = l.iter().filter_map(|p| vec3(p, 1000.0)).collect();
            (p.len() == l.len()).then(|| json!(p))
        }
        _ => None,
    }
}

/// Actions written by an AI, checked: only known actions and fields, sensible numbers. `task`: what the owner asked.
pub fn check(list: &[Value], task: &str) -> Result<Vec<Value>, String> {
    if list.is_empty() || list.len() > MAX_ACTIONS {
        return Err(format!("between 1 and {MAX_ACTIONS} actions"));
    }
    let mut out = vec![];
    for a in list {
        // small brains sometimes leave half an action
        if a["do"].is_null() && list.len() > 1 { continue }
        let ready;
        let a = if a["do"] == "build" && !a["thing"].is_null() {
            let known = a["thing"].as_str().and_then(things::named)
                .ok_or_else(|| format!("there is no ready-made {}, only {}. Make it from 2 to 8 \"add\" shapes instead, each one \"on\" the one below",
                    a["thing"].as_str().unwrap_or("model like this").chars().take(30).collect::<String>(), things::names()))?;
            ready = built(a, known);
            &ready
        } else { a };
        let name = a["do"].as_str().unwrap_or("");
        let (name, needs, may) = ACTIONS.iter().find(|x| x.0 == name).ok_or(format!("there is no action \"{}\"", name.chars().take(30).collect::<String>()))?;
        // files are only written when the owner said so, and what he did before is his
        if (matches!(*name, "save" | "export") && !SAVE_RE.is_match(task)) || matches!(*name, "undo" | "redo" | "info") {
            continue;
        }
        let mut b = Map::new();
        b.insert("do".into(), json!(name));
        for k in needs.iter().chain(*may).filter(|k| !a[**k].is_null() && !["faces", "parts"].contains(*k)) {
            b.insert(k.to_string(), field(k, &a[*k]).ok_or(format!("{name}: \"{k}\" can't be {}", a[*k].to_string().chars().take(60).collect::<String>()))?);
        }
        if *name == "build" {
            let parts = a["parts"].as_array().ok_or("build needs \"parts\"")?;
            if parts.iter().any(|p| p["do"] == "build") { return Err("a part can't be a build".into()) }
            let parts: Vec<Value> = parts.iter().map(|p| { let mut p = p.clone(); if p["do"].is_null() && p.is_object() { p["do"] = json!("add") } p }).collect();
            let parts = check(&parts, "")?;
            if parts.iter().any(|p| p["do"] != "add") { return Err("the parts of a build must all be \"add\"".into()) }
            b.insert("parts".into(), json!(parts));
        }
        if let Some(k) = needs.iter().find(|k| !b.contains_key(**k)) {
            return Err(format!("{name} needs \"{k}\""));
        }
        if b.get("shape") == Some(&json!("mesh")) {
            let n = b.get("points").and_then(Value::as_array).map(Vec::len).ok_or("a mesh needs \"points\" and \"faces\"")? as u64;
            let faces = a["faces"].as_array().filter(|f| (1..=4000).contains(&f.len())).ok_or("a mesh needs \"faces\"")?;
            let good = |f: &Value| f.as_array().is_some_and(|f| {
                let mut i: Vec<u64> = f.iter().filter_map(Value::as_u64).filter(|i| *i < n).collect();
                let all = i.len() == f.len();
                i.sort_unstable();
                i.dedup();
                all && i.len() == f.len() && (3..=64).contains(&i.len())
            });
            if !faces.iter().all(good) {
                return Err(format!("each face needs 3 or more different numbers from 0 to {}", n - 1));
            }
            b.insert("faces".into(), json!(faces));
        }
        out.push(Value::Object(b));
    }
    if out.is_empty() { Err("no action to do".into()) } else { Ok(out) }
}

/// A ready-made model as a "build" with its parts.
fn built(a: &Value, thing: &str) -> Value {
    let color = a["color"].as_str().and_then(colour);
    let mut b = a.clone();
    b["parts"] = json!(things::parts(thing, color.as_deref()));
    if b["name"].is_null() {
        b["name"] = json!(thing[..1].to_uppercase() + &thing[1..]);
    }
    let m = b.as_object_mut().unwrap();
    m.remove("thing");
    m.remove("color");
    b
}

// ------------------------------------------------------------------------------------------------- what the owner says

rx!(SAVE_RE, r"(?i)\b(save|export|enregistre|sauvegarde|exporte)");
rx!(IN_RE, r"(?i)\b(?:in|on|to|with|using|inside|into|from|dans|sur|avec|depuis|à)\s+(?:my\s+|mon\s+)?blender\b|^blender\s*[,:]|\b(?:my|the|ma|la)\s+blender\s+(?:scene|file|project)|\b(?:scène|projet|fichier)\s+blender\b");
rx!(STRIP_RE, r"(?i)^(?:open|launch|start|ouvre|lance|démarre)\s+blender\s*(?:,|and|et|then|puis)+\s*|[,\s]*\b(?:in|on|to|with|using|inside|into|from|dans|sur|avec|depuis|à)\s+(?:my\s+|mon\s+)?blender\b[,:]?\s*|^blender\s*[,:]\s*");
rx!(SCENE_RE, r"(?i)\bblender\s+(scene|file|project)\b|\b(scène|projet|fichier)\s+blender\b");
rx!(OPEN_RE, r"(?i)^(?:open|launch|start|run|ouvre|ouvrir|lance|lancer|démarre)(?:-moi)?\s+blender[ .!]*$");
rx!(THEN_RE, r"(?i)^(?:open|launch|start|ouvre|lance|démarre)\s+blender\s*(?:,|and\b|et\b|then\b|puis\b)");
pub_rx!(POLITE_RE, r"(?i)^(?:(?:please|now|then|ok|okay|and|like|just|also|juste|genre|alors|maintenant|ensuite|s'il te pla[iî]t|can you|could you|would you|i want you to|peux[- ]tu|tu peux|pourrais[- ]tu|je veux que tu)[,\s]+)+|[,\s]*(?:please|for me|s'il (?:te|vous) pla[iî]t|pour moi|sir)?[\s.!?]*$");
pub_rx!(QUESTION_RE, r"(?i)^(?:how|what|why|when|where|which|who|explain|tell|teach|is|are|does|do|did|comment|pourquoi|quand|où|quel|quelle|qu|c'est|est|explique|dis|apprends|learn|study|search|look up|find|cherche|remind|rappelle|play|use|utilise)\b");
rx!(VERB_RE, r"(?i)^(?:add|create|make|build|model|design|draw|put|place|insert|generate|sculpt|set|give|delete|remove|erase|clear|move|rotate|turn|spin|scale|resize|paint|colou?r|change|animate|smooth|bevel|round|cut|join|mirror|duplicate|copy|render|save|export|undo|redo|replace|stack|arrange|light|ajoute|crée|cree|fais|fabrique|construis|modélise|modelise|dessine|mets|pose|place|supprime|efface|enlève|enleve|retire|vide|déplace|deplace|bouge|tourne|pivote|agrandis|réduis|rétrécis|peins|colorie|change|rends|anime|lisse|coupe|duplique|copie|enregistre|sauvegarde|exporte|annule|refais|rétablis|remplace|génère|donne)\b");
rx!(NOT_3D_RE, r"(?i)\b(?:dashboard|reminder|objective|timer|alarm|calendar|agenda|rappel|objectif|minuteur|playlist|song|musique|tableau de bord|volume|training|habit)s?\b");

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Open,
    /// understood here
    Do(Vec<Value>),
    /// for an AI
    Think(String),
}

/// `recent`: the last thing said was about Blender too, so "make it bigger" is enough. `names`: the objects in the scene.
pub fn ask(text: &str, recent: bool, names: &[String]) -> Option<Ask> {
    let text = POLITE_RE.replace_all(text.trim(), "").into_owned();
    let text = HYPHEN_RE.replace(&text, "$1 $2").into_owned();
    if OPEN_RE.is_match(&text) {
        return Some(Ask::Open);
    }
    let named = IN_RE.is_match(&text) || THEN_RE.is_match(&text);
    if (!named && !recent) || NOT_3D_RE.is_match(&text) {
        return None;
    }
    let task = SCENE_RE.replace_all(&text, "$1$2");
    let task = STRIP_RE.replace_all(&task, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let task = POLITE_RE.replace_all(task.trim(), "").trim_matches(|c: char| " ,.!:".contains(c)).to_string();
    if let Some(a) = parse(&task, names) {
        return Some(Ask::Do(a));
    }
    (VERB_RE.is_match(&task) && !QUESTION_RE.is_match(&task) && (named || about(&task, names))).then_some(Ask::Think(task))
}

// "supprime-le" -> "supprime le"
rx!(HYPHEN_RE, r"(?i)^(supprime|efface|enlève|enleve|retire|enregistre|sauvegarde|exporte|déplace|deplace|tourne|pivote|agrandis|réduis|rétrécis|peins|colorie|duplique|copie|lisse)-(le|la|les)\b");

/// "open Blender and make ...": the owner sits in front of it.
pub fn opens(text: &str) -> bool {
    THEN_RE.is_match(&POLITE_RE.replace_all(text.trim(), ""))
}

/// "make a dragon in Blender" -> "make a dragon". The same text if Blender isn't named.
pub fn without_blender(text: &str) -> String {
    if !IN_RE.is_match(text) && !THEN_RE.is_match(text) {
        return text.into();
    }
    STRIP_RE.replace_all(text, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Without "in Blender": the sentence must speak of an object, a shape or a colour.
fn about(task: &str, names: &[String]) -> bool {
    let low = task.to_lowercase();
    low.split(|c: char| !c.is_alphanumeric()).any(|w| shape(w).is_some() || things::named(w).is_some_and(|t| t != "table") || matches!(w, "scene" | "scène" | "object" | "objet" | "mesh")) || names.iter().any(|n| n.len() > 2 && low.contains(n.as_str()))
}

const COLOURS: &[(&str, &str)] = &[
    ("red|rouge", "#d01010"), ("green|vert|verte", "#18a030"), ("blue|bleu|bleue", "#1450e0"), ("yellow|jaune", "#f0c810"), ("orange", "#f07010"),
    ("purple|violet|violette|mauve", "#7a28c8"), ("pink|rose", "#f060a0"), ("white|blanc|blanche", "#f0f0f0"), ("black|noir|noire", "#080808"),
    ("grey|gray|gris|grise", "#808080"), ("brown|marron|brun|brune", "#6b3a1a"), ("cyan|turquoise", "#18c8d0"), ("beige", "#d8c4a0"),
    ("light blue|bleu clair", "#78b4ff"), ("dark blue|navy|bleu foncé|bleu marine", "#0a1a58"), ("light green|vert clair", "#80e080"), ("dark green|vert foncé", "#0a4a18"),
    ("dark red|rouge foncé|bordeaux", "#600808"), ("light grey|light gray|gris clair", "#c0c0c0"), ("dark grey|dark gray|gris foncé", "#303030"),
];
pub fn colour(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    let hex = s.trim_start_matches('#');
    if s.starts_with('#') && hex.is_ascii() && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return match hex.len() {
            6 => Some(s),
            3 => Some(format!("#{}", hex.chars().flat_map(|c| [c, c]).collect::<String>())),
            _ => None,
        };
    }
    // "des sphères bleues"
    let find = |s: &str| COLOURS.iter().find(|c| c.0.split('|').any(|n| n == s)).map(|c| c.1.to_string());
    find(&s).or_else(|| find(s.strip_suffix('s')?))
}
fn shape(w: &str) -> Option<&'static str> {
    Some(match w {
        "cube" | "box" | "boxe" | "boîte" => "cube",
        "sphere" | "ball" | "sphère" | "boule" => "sphere",
        "cylinder" | "cylindre" => "cylinder",
        "cone" | "cône" => "cone",
        "torus" | "donut" | "doughnut" | "tore" | "ring" | "anneau" => "torus",
        "plane" | "floor" | "ground" | "sol" => "plane",
        "circle" | "cercle" | "disc" | "disque" => "circle",
        "monkey" | "suzanne" | "singe" => "monkey",
        "light" | "lumière" => "light",
        "sun" | "soleil" => "sun",
        "spot" | "spotlight" => "spot",
        "camera" | "caméra" => "camera",
        _ => return shape(w.strip_suffix('s').filter(|w| w.len() > 3)?),
    })
}
fn material(w: &str) -> Option<Value> {
    Some(match w {
        "gold" | "golden" | "doré" | "dorée" => json!({"color": "#ffc040", "metal": 1, "rough": 0.25}),
        "silver" | "argenté" | "argentée" => json!({"color": "#d8d8d8", "metal": 1, "rough": 0.2}),
        "metal" | "metallic" | "métal" | "métallique" => json!({"metal": 1, "rough": 0.3}),
        "wood" | "wooden" | "bois" => json!({"color": "#8a5a2b", "rough": 0.7}),
        "stone" | "pierre" => json!({"color": "#8c8a84", "rough": 0.95}),
        "glass" | "verre" | "transparent" | "transparente" => json!({"glass": true}),
        "shiny" | "glossy" | "brillant" | "brillante" => json!({"rough": 0.08}),
        "matte" | "mat" | "mate" => json!({"rough": 0.95}),
        "glowing" | "lumineux" | "lumineuse" => json!({"glow": 5}),
        _ => return None,
    })
}
fn count(w: &str) -> Option<i64> {
    Some(match w {
        "a" | "an" | "one" | "un" | "une" => 1,
        "two" | "deux" => 2, "three" | "trois" => 3, "four" | "quatre" => 4, "five" | "cinq" => 5, "six" => 6,
        "seven" | "sept" => 7, "eight" | "huit" => 8, "nine" | "neuf" => 9, "ten" | "dix" => 10,
        _ => return w.parse().ok().filter(|n| (1..=50).contains(n)),
    })
}

rx!(CLAUSES_RE, r"(?i)\s*,\s*(?:and|then|et|puis)?\s*|\s+(?:and then|and|then|et puis|et|puis)\s+");
rx!(ADD_RE, r"(?i)^(?:add|create|make|put|insert|place|build|model|design|draw|ajoute|crée|cree|mets|fais|pose|place|construis|fabrique|modélise|dessine)(?:-moi)?(?:\s+me)?\s+(.+)$");
rx!(TEXT_RE, "(?i)^(?:add|create|make|write|ajoute|crée|cree|écris)\\s+(?:a |an |the |un |le |du )?(?:3d )?(?:text|texte|words?|mots?)\\s*(?:saying|that says|with|qui dit|avec|:)?\\s*[\"“«']?\\s*(.+?)\\s*[\"”»']?(?:\\s+(?:3d|en 3d))?$");
rx!(UNDO_RE, r"(?i)^(?:undo|annule|reviens en arrière)(?:\s+(?:that|it|this|ça|cela|the last (?:change|step)|la dernière (?:action|étape)))?$");
rx!(REDO_RE, r"(?i)^(?:redo|rétablis|refais)(?:\s+(?:that|it|this|ça|cela))?$");
rx!(VIDEO_RE, r"(?i)^(?:(?:film|record|filme|enregistre)\s+(?:it|this|the scene|ça|la scène)|filme[- ](?:le|la)|(?:render|make|create|record|save|film|export|fais|crée|enregistre|filme)\s+(?:me\s+|moi\s+)?(?:the\s+|an?\s+|une\s+|l')?(?:animation|video|vidéo|film|movie|clip|mp4)(?:\s+(?:of|de)\s+(?:it|this|the scene|the animation|ça|l'animation|la scène))?)$");
rx!(RENDER_RE, r"(?i)^(?:(?:start|make|do|take|lance|fais)\s+(?:a|the|un|le)\s+(?:render|rendu)|render|take a picture|prends une photo)(?:\s+(?:it|this|(?:the|my|la|ma|an?|une?|de la|of the|of my)\s+(?:scene|image|picture|scène)))?$");
rx!(SAVE_IT_RE, r"(?i)^(?:save|enregistre|sauvegarde)(?:\s+(?:it|this|ça|(?:the|my|le|la|mon|ma)\s+(?:file|scene|project|work|fichier|scène|projet|travail)))?$");
rx!(EXPORT_RE, r"(?i)^(?:export|exporte)(?:\s+(?:it|this|ça|(?:the|my|le|la|mon|ma)\s+\w+))?\s+(?:as|to|in|en|au format)\s+(?:an?\s+|un\s+)?\.?(glb|gltf|fbx|obj|stl)(?:\s+(?:file|fichier))?$");
rx!(INFO_RE, r"(?i)^(?:what(?:'s| is| do i have) in (?:the|my) scene|list (?:the|my) objects|what objects (?:are there|do i have)|qu'est[- ]ce qu'il y a dans (?:la|ma) scène|liste les objets)$");
rx!(CLEAR_RE, r"(?i)^(?:delete|remove|clear|erase|supprime|efface|vide)\s+(?:everything|all|(?:the|my) (?:whole )?scene|tout|la scène)$");
rx!(DELETE_RE, r"(?i)^(?:delete|remove|erase|supprime|efface|enlève|enleve|retire)\s+(.+)$");
rx!(SMOOTH_RE, r"(?i)^(?:smooth|lisse)\s+(.+)$");
rx!(PAINT_RE, r"(?i)^(?:make|paint|colou?r|turn|change|mets|peins|colorie|rends)\s+(.+?)\s+(?:to |in |into |en )?((?:(?:light|dark)\s+)?\S+(?:\s+(?:clair|foncé|marine))?)$");
rx!(BIGGER_RE, r"(?i)^(?:make|scale|rends|agrandis|réduis|rétrécis)\s+(.+?)(?:\s+((?:a (?:bit|little) |much |un peu |beaucoup |bien )?(?:bigger|larger|smaller|taller|wider|up|down|plus (?:grand|gros|petit|haut|large)e?s?)|twice as big|two times bigger|half as big|deux fois plus grande?))?$");
rx!(MOVE_RE, r"(?i)^(?:move|déplace|deplace|bouge|monte|descends)\s+(.+?)(?:\s+(?:to the |vers (?:le |la )?|à |by )?(up|down|left|right|forwards?|backwards?|back|haut|bas|gauche|droite|avant|arrière))?(?:\s+(?:by |de |d')?([\d.,]+)\s*(?:m|meters?|metres?|mètres?|units?|unités?)?)?$");
rx!(TURN_RE, r"(?i)^(?:rotate|turn|spin|tourne|pivote)\s+(.+?)\s+(?:by |de |d')?(-?[\d.,]+)\s*(?:degrees?|degrés?|°)(?:\s+(?:around|on|about|sur|autour de)\s+(?:the |l'axe |axis )?([xyz])(?:\s+axis)?)?$");
rx!(COPY_RE, r"(?i)^(?:duplicate|copy|duplique|copie)\s+(.+?)(?:\s+(\S+)\s+(?:times|fois))?$");

rx!(ON_RE, r"(?i)^(.+?)\s+(?:on top of|on|onto|sur|au-dessus de)\s+(.+)$");
rx!(WITH_RE, r"(?i)\s+(?:with|and|avec|et)\s+");

/// The object a sentence speaks of. None: a word that isn't in the scene ("delete the reminder" isn't for Blender).
fn target(s: &str, names: &[String]) -> Option<String> {
    let s = s.trim().to_lowercase();
    if ["it", "last", "that", "this", "them", "ça", "cela", "le", "la", "les", "this object", "the object", "l'objet"].contains(&s.as_str()) {
        return Some("last".into());
    }
    let s = ["the ", "my ", "this ", "that ", "le ", "la ", "les ", "l'", "mon ", "ma ", "ce ", "cet ", "cette "].iter().find_map(|a| s.strip_prefix(a)).unwrap_or(&s);
    match s {
        "selected" | "selection" | "selected object" | "selected objects" | "sélection" | "objet sélectionné" => return Some("selected".into()),
        "everything" | "all" | "all objects" | "tout" => return Some("all".into()),
        _ => {}
    }
    if names.iter().any(|n| n == s) { return Some(s.into()) }
    shape(s).map(String::from).or_else(|| names.iter().any(|n| s.len() > 2 && n.contains(s)).then(|| s.into()))
}

/// Everyday requests, without any AI. None: at least one word isn't understood.
pub fn parse(task: &str, names: &[String]) -> Option<Vec<Value>> {
    if let Some(c) = TEXT_RE.captures(task) {
        return Some(vec![json!({"do": "add", "shape": "text", "text": c[1].chars().take(300).collect::<String>()})]);
    }
    if let Some(a) = clause(task, names) {
        return Some(a);
    }
    // "make a robot that dances": one of the ready-made models, then its motion
    if let (rest, Some(m)) = motion::split(task) {
        let mut a = clause(&rest, names).filter(|a| matches!(a[0]["do"].as_str(), Some("add" | "build")))?;
        a.push(motion::action("last", Some(m)));
        return Some(a);
    }
    let mut out: Vec<Value> = vec![];
    for part in CLAUSES_RE.split(task).filter(|p| !p.trim().is_empty()) {
        // "add a red cube and a blue sphere": the second part has no verb
        let adding = out.last().is_some_and(|a| a["do"] == "add");
        out.extend(clause(part, names).or_else(|| adding.then(|| clause(&format!("add {part}"), names)).flatten())?);
    }
    (!out.is_empty() && out.len() <= MAX_ACTIONS).then_some(out)
}

fn clause(s: &str, names: &[String]) -> Option<Vec<Value>> {
    let s = s.trim().trim_matches(|c: char| ".!?,".contains(c)).trim();
    let one = |v: Value| Some(vec![v]);
    if UNDO_RE.is_match(s) { return one(json!({"do": "undo"})) }
    if REDO_RE.is_match(s) { return one(json!({"do": "redo"})) }
    if VIDEO_RE.is_match(s) { return one(json!({"do": "film"})) }
    if let Some((w, m)) = motion::existing(s) {
        return one(motion::action(&target(&w, names)?, m));
    }
    if RENDER_RE.is_match(s) { return one(json!({"do": "render"})) }
    if SAVE_IT_RE.is_match(s) { return one(json!({"do": "save"})) }
    if INFO_RE.is_match(s) { return one(json!({"do": "info"})) }
    if CLEAR_RE.is_match(s) { return one(json!({"do": "delete", "what": "all"})) }
    if let Some(c) = EXPORT_RE.captures(s) {
        let k = c[1].to_lowercase();
        return one(json!({"do": "export", "as": if k == "gltf" { "glb" } else { k.as_str() }}));
    }
    let n = |m: Option<regex::Match>| m.and_then(|m| m.as_str().replace(',', ".").parse::<f64>().ok()).map(|n| n.clamp(-1000.0, 1000.0));
    if let Some(c) = TURN_RE.captures(s) {
        let (what, d) = (target(&c[1], names)?, n(c.get(2))?);
        let axis = c.get(3).map_or("z".into(), |m| m.as_str().to_lowercase());
        return one(json!({"do": "change", "what": what, "turn": [if axis == "x" { d } else { 0.0 }, if axis == "y" { d } else { 0.0 }, if axis == "z" { d } else { 0.0 }]}));
    }
    if let Some(what) = DELETE_RE.captures(s).and_then(|c| target(&c[1], names)) {
        return one(json!({"do": "delete", "what": what}));
    }
    if let Some(what) = SMOOTH_RE.captures(s).and_then(|c| target(&c[1], names)) {
        return one(json!({"do": "smooth", "what": what}));
    }
    if let Some((c, what)) = COPY_RE.captures(s).and_then(|c| { let w = target(&c[1], names)?; Some((c, w)) }) {
        let times = match c.get(2) { Some(m) => count(&m.as_str().to_lowercase())?, None => 1 };
        return one(json!({"do": "copy", "what": what, "times": times}));
    }
    let low = s.to_lowercase();
    if let Some((c, what)) = MOVE_RE.captures(s).and_then(|c| { let w = target(&c[1], names)?; Some((c, w)) }) {
        let d = n(c.get(3)).unwrap_or(1.0);
        let dir = c.get(2).map(|m| m.as_str().to_lowercase()).or_else(|| if low.starts_with("monte") { Some("up".into()) } else if low.starts_with("descends") { Some("down".into()) } else { None })?;
        let v = match dir.as_str() {
            "up" | "haut" => [0.0, 0.0, d], "down" | "bas" => [0.0, 0.0, -d],
            "left" | "gauche" => [-d, 0.0, 0.0], "right" | "droite" => [d, 0.0, 0.0],
            "back" | "backward" | "backwards" | "arrière" => [0.0, d, 0.0], _ => [0.0, -d, 0.0],
        };
        return one(json!({"do": "change", "what": what, "move": v}));
    }
    if let Some((c, what)) = BIGGER_RE.captures(s).and_then(|c| { let w = target(&c[1], names)?; Some((c, w)) }) {
        let how = c.get(2).map_or(String::new(), |m| m.as_str().to_lowercase());
        let small = low.starts_with("réduis") || low.starts_with("rétrécis") || how.contains("small") || how.contains("petit") || how.contains("half") || how.ends_with("down");
        if how.is_empty() && !small && !low.starts_with("agrandis") { return None }
        let f = if how.contains("bit") || how.contains("little") || how.contains("un peu") { 1.2 } else if how.contains("twice") || how.contains("two times") || how.contains("half") || how.contains("fois") || how.contains("much") || how.contains("beaucoup") { 2.0 } else { 1.5 };
        let scale = if how.contains("taller") || how.contains("haut") { json!([1.0, 1.0, f]) } else if how.contains("wider") || how.contains("large") && how.contains("plus") { json!([f, 1.0, 1.0]) } else { json!(if small { 1.0 / f } else { f }) };
        return one(json!({"do": "change", "what": what, "scale": scale}));
    }
    if let Some((c, what)) = PAINT_RE.captures(s).and_then(|c| { let w = target(&c[1], names)?; Some((c, w)) }) {
        let look = c[2].to_lowercase();
        let mut a = json!({"do": "paint", "what": what});
        if let Some(m) = material(&look) { merge(&mut a, m) } else { a["color"] = json!(colour(&look)?) }
        return one(a);
    }
    let what = ADD_RE.captures(s)?[1].to_lowercase();
    // "... on the table", "... sur la maison"
    if let Some(c) = ON_RE.captures(&what) {
        let on = target(&c[2], names)?;
        return added(&c[1]).filter(|a| a.len() == 1).map(|mut a| { a[0]["on"] = json!(on); a });
    }
    added(&what)
}

fn merge(a: &mut Value, b: Value) {
    for (k, v) in b.as_object().into_iter().flatten() {
        a[k] = v.clone();
    }
}

/// "three small red cubes", "a wooden table", "une maison avec un toit bleu": every word must be known.
fn added(s: &str) -> Option<Vec<Value>> {
    let mut parts = WITH_RE.split(s);
    let (mut a, n) = described(parts.next()?)?;
    let mut paint = vec![];
    for p in parts {
        // "with a red roof": a part the model has, in another colour. "with four legs": it has them
        let model = a["parts"].as_array()?;
        let mut look = json!({});
        let mut which = None;
        for w in p.split_whitespace() {
            if let Some(k) = things::part(w).filter(|k| model.iter().any(|m| m["name"].as_str().is_some_and(|n| n.to_lowercase().starts_with(k)))) {
                which = Some(k);
            } else if let Some(c) = colour(w) {
                look["color"] = json!(c);
            } else if let Some(m) = material(w) {
                merge(&mut look, m);
            } else if count(w).is_none() && !LITTLE.contains(&w) {
                return None;
            }
        }
        paint.push((which?, look));
    }
    for m in a.get_mut("parts").and_then(Value::as_array_mut).into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or("").to_lowercase();
        for (_, look) in paint.iter().filter(|(k, _)| name.starts_with(k)) {
            merge(m, look.clone());
        }
    }
    Some(vec![a; n])
}
const LITTLE: &[&str] = &["the", "some", "new", "another", "nouveau", "nouvelle", "autre", "des", "le", "la", "les", "en", "de", "its", "son", "sa"];

fn described(s: &str) -> Option<(Value, usize)> {
    let s = s.replace("bonhomme de neige", "snowman").replace("pine tree", "pine");
    let words: Vec<&str> = s.split_whitespace().collect();
    let (mut look, mut n, mut big, mut i) = (json!({}), 1, 0.0, 0);
    let (mut what, mut thing) = (None, None);
    while i < words.len() {
        let w = words[i];
        if let Some(c) = words.get(i + 1).and_then(|x| colour(&format!("{w} {x}"))) {
            look["color"] = json!(c);
            i += 1;
        } else if let Some(c) = colour(w) {
            look["color"] = json!(c);
        } else if let Some(m) = material(w) {
            merge(&mut look, m);
        } else if let Some(k) = count(w) {
            n = k;
        } else if let Some(t) = things::named(w).filter(|_| what.is_none() && thing.is_none()) {
            thing = Some(t);
        } else if let Some(s) = shape(w).filter(|_| what.is_none() && thing.is_none()) {
            what = Some(s);
            if matches!(w, "floor" | "ground" | "sol") { look["size"] = json!(20) }
        } else {
            match w {
                "big" | "large" | "grand" | "grande" | "grands" | "grandes" | "gros" | "grosse" => big = 4.0,
                "huge" | "giant" | "énorme" | "géant" | "géante" => big = 8.0,
                "small" | "little" | "petit" | "petite" | "petits" | "petites" => big = 1.0,
                "tiny" | "minuscule" => big = 0.4,
                _ if LITTLE.contains(&w) => {}
                _ => return None,
            }
        }
        i += 1;
    }
    let mut a = if let Some(t) = thing {
        let mut a = built(&json!({"do": "build", "color": look["color"]}), t);
        // "a gold sword": the other looks go to the parts that have the main colour
        let main = look["color"].clone();
        look.as_object_mut()?.remove("color");
        for m in a["parts"].as_array_mut()?.iter_mut().filter(|m| main.is_null() || m["color"] == main) {
            merge(m, look.clone());
        }
        if big > 0.0 { a["scale"] = json!(if big < 1.0 { 0.25 } else if big < 2.0 { 0.6 } else { big / 2.4 }) }
        a
    } else {
        let mut a = json!({"do": "add", "shape": what?});
        merge(&mut a, look);
        if big > 0.0 && !matches!(what?, "light" | "sun" | "spot" | "camera") { a["size"] = json!(big) }
        a
    };
    if a["color"].is_null() { a.as_object_mut()?.remove("color"); }
    Some((a, n as usize))
}

// ------------------------------------------------------------------------------------------------- for an AI

const PROMPT: &str = r##"You control Blender. Turn the request into actions. Answer with ONE JSON object only: {"actions":[...]} or {"cannot":"why"}.
Units: metres. Z is up, -Y is the front, the floor is z=0. "at" is the CENTRE of the object, "size" its real size [x,y,z]. To stand on the floor: at z = height/2.
Actions (fields after ? are optional):
{"do":"add","shape":"cube|sphere|cylinder|cone|torus|plane|circle|monkey|text|light|sun|spot|camera","name":"Leg 1","at":[0,0,0.5],"size":[1,1,1],"color":"#884422"} ? rot [degrees], metal 0-1, rough 0-1, glow, glass true, text, power, look [point], sides
{"do":"add","shape":"mesh","name":"Roof","points":[[x,y,z],...],"faces":[[0,1,2],...],"at":[0,0,0],"color":"#aa2222"}
{"do":"build","name":"Robot","parts":[{"do":"add",...},...],"at":[0,0,0]} one model made of parts, that moves as one ? on, scale, size, rot
"on":"Table" instead of "at" puts an object on top of another; "by":"Table","side":"left|right|front|behind" next to it.
{"do":"change","what":"Leg 1"} ? at, move [x,y,z], scale, turn [degrees], size, name
{"do":"paint","what":"Leg 1","color":"#ff0000"} ? metal, rough, glow, glass
{"do":"modify","what":"Seat","kind":"bevel|subdivide|mirror|array|thicken|wireframe|cut|join"} ? amount, count, axis, offset, with (the other object)
{"do":"copy","what":"Leg 1","times":2,"offset":[1,0,0]}
{"do":"delete","what":"Cube"} {"do":"smooth","what":"Seat"}
{"do":"animate","what":"Seat","turn":[0,0,360],"from":1,"to":100} ? move, scale
{"do":"scene","background":"#112244"} {"do":"render"} {"do":"save"} {"do":"export","as":"glb"}
"what" is an object's name, "last", "selected" or "all". Give every part a clear name, a place where the parts touch, and a colour.
Example. Request: a red stool
{"actions":[{"do":"add","shape":"cylinder","name":"Seat","at":[0,0,0.62],"size":[0.5,0.5,0.06],"color":"#cc1111"},{"do":"add","shape":"cylinder","name":"Leg 1","at":[0.15,0.15,0.3],"size":[0.05,0.05,0.6],"color":"#553311"},{"do":"add","shape":"cylinder","name":"Leg 2","at":[-0.15,0.15,0.3],"size":[0.05,0.05,0.6],"color":"#553311"},{"do":"add","shape":"cylinder","name":"Leg 3","at":[0,-0.18,0.3],"size":[0.05,0.05,0.6],"color":"#553311"}]}"##;

/// For the small brain on this PC: it chooses ready-made models and simple shapes, and says what stands on what.
const SMALL: &str = r##"You control Blender. Turn the request into actions. Answer with ONE JSON object only: {"actions":[...]}
Sizes are in metres.
Actions:
{"do":"build","thing":"THINGS","color":"#884422"} a complete ready-made model. Optional: "name", "scale":2, and its place
{"do":"add","shape":"cube|sphere|cylinder|cone|torus|plane|text|sun|camera","name":"Ball","size":[1,1,1],"color":"#ff0000"} Optional: "metal":1, "glow":5, "glass":true, "text", and its place
The place: "on":"Table" (on top of it), or "by":"House","side":"left|right|front|behind" (next to it). The first object needs no place. Never write coordinates.
{"do":"change","what":"Ball"} Optional: "move":[x,y,z], "scale":2, "turn":[0,0,45], or a place
{"do":"paint","what":"Ball","color":"#00ff00"} {"do":"delete","what":"Ball"} {"do":"animate","what":"Ball","turn":[0,0,360],"to":100} {"do":"render"}
Use "build" for everything in its list, never "add". Build other things from 2 to 8 shapes with "on". Names in "what", "on" and "by" exist in the scene or were given before.
Example. Request: a chair with a red ball, two trees behind it and a bed on its left
{"actions":[{"do":"build","thing":"chair","name":"Chair"},{"do":"add","shape":"sphere","name":"Ball","size":[0.2,0.2,0.2],"color":"#ff0000","on":"Chair"},{"do":"build","thing":"tree","name":"Tree 1","by":"Chair","side":"behind"},{"do":"build","thing":"tree","name":"Tree 2","by":"Chair","side":"behind"},{"do":"build","thing":"bed","name":"Bed","by":"Chair","side":"left"}]}
Example. Request: a mushroom
{"actions":[{"do":"add","shape":"cylinder","name":"Stem","size":[0.3,0.3,0.8],"color":"#f0e8d8"},{"do":"add","shape":"sphere","name":"Cap","size":[1,1,0.6],"color":"#cc2222","on":"Stem"}]}"##;

/// The question for an AI. `small`: the brain on this PC reads less. `wrong`: its first answer, and why it can't be used.
pub fn messages(task: &str, scene: &Value, small: bool, wrong: Option<(&str, &str)>) -> Vec<Msg> {
    let objects: Vec<Value> = scene["objects"].as_array().into_iter().flatten().rev().filter(|o| !small || o["part_of"].is_null()).take(if small { 8 } else { 40 }).cloned().collect();
    if small {
        // the usual names are enough for it: a complete scene would fill its memory
        // what is there: names only
        let there: Vec<&str> = objects.iter().filter_map(|o| o["name"].as_str()).collect();
        let system = SMALL.replace("THINGS", &things::names());
        // the ready-made models the request speaks of, or it draws its own table (badly)
        let mut ready: Vec<&str> = task.to_lowercase().replace("bonhomme de neige", "snowman").replace("pine tree", "pine").split(|c: char| !c.is_alphanumeric()).filter_map(things::named).collect();
        ready.dedup();
        let hint = ready.iter().map(|t| format!("\nUse {{\"do\":\"build\",\"thing\":\"{t}\"}} for the {t}.")).collect::<String>();
        let mut m = vec![Msg { role: "system", content: system }, Msg { role: "user", content: format!("Already in the scene: {}\nRequest: {task}{hint}", if there.is_empty() { "nothing".into() } else { there.join(", ") }) }];
        if let Some((_, why)) = wrong {
            m[1].content += &format!("\n(Your first answer couldn't be used: {why}. Write the whole JSON object.)");
        }
        return m;
    }
    let more = "\nBuild it with care: enough parts to be recognised at once, right proportions, up to 60 actions. Use mesh, bevel, mirror and cut where they help.";
    let mut m = vec![Msg { role: "system", content: format!("{PROMPT}{more}") },
                     Msg { role: "user", content: format!("In the scene now: {}\nRequest: {task}", json!(objects)) }];
    if let Some((answer, why)) = wrong {
        m.push(Msg { role: "assistant", content: answer.chars().take(6000).collect() });
        m.push(Msg { role: "user", content: format!("That can't be used: {why}. Answer again, the whole JSON object.") });
    }
    m
}

/// Ok(Err(why)): the AI says it can't be done.
pub fn from_answer(answer: &str, task: &str) -> Result<Result<Vec<Value>, String>, String> {
    let v = json_in(answer).ok_or("the answer isn't one complete JSON object")?;
    if let Some(why) = v["cannot"].as_str().filter(|s| !s.is_empty()) {
        return Ok(Err(why.chars().take(300).collect()));
    }
    let mut list = v["actions"].as_array().cloned().unwrap_or_else(|| if v["do"].is_string() { vec![v.clone()] } else { vec![] });
    meant(&mut list, task);
    check(&list, task).map(Ok)
}

/// What small brains mean when they write it a little wrong: "side":"right" (or "on", or "place") without saying of
/// what is of the first thing they made; a ready-made "cube" is the shape; the brown of the instructions' example,
/// copied onto a model, isn't what the owner asked for.
pub fn meant(list: &mut [Value], task: &str) {
    let brown = ["brown", "marron", "brun", "wood", "bois"].iter().any(|w| task.to_lowercase().contains(w));
    let mut first: Option<String> = None;
    for a in list.iter_mut().filter(|a| a["do"] == "build" || a["do"] == "add") {
        if let Some(shape) = a["thing"].as_str().filter(|t| things::named(t).is_none()).and_then(|t| field("shape", &json!(t))) {
            let a = a.as_object_mut().unwrap();
            a.remove("thing");
            a.insert("do".into(), json!("add"));
            a.insert("shape".into(), shape);
        }
        if !a["thing"].is_null() && a["color"] == "#884422" && !brown {
            a.as_object_mut().unwrap().remove("color");
        }
        for k in ["on", "place"] {
            if let Some(s) = field("side", &a[k]) {
                let a = a.as_object_mut().unwrap();
                a.remove(k);
                a.insert("side".into(), s);
            }
        }
        if let Some(f) = first.as_ref().filter(|_| !a["side"].is_null() && ["by", "on", "at"].iter().all(|k| a[*k].is_null())) {
            a["by"] = json!(f);
        }
        if first.is_none() {
            // (Blender finds names whatever their capitals)
            first = a["name"].as_str().or(a["thing"].as_str()).map(String::from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn does(s: &str) -> Vec<Value> {
        match ask(s, true, &["roof".into(), "leg 1".into()]) { Some(Ask::Do(a)) => a, x => panic!("{s}: {x:?}") }
    }

    #[test]
    fn half_said() {
        let read = |s: &str| from_answer(s, "x").unwrap().unwrap();
        let a = read(r#"{"actions":[{"do":"build","thing":"bed"},{"do":"build","thing":"lamp","on":"right"},{"do":"build","thing":"chair","side":"left"},{"do":"add","shape":"sphere","name":"Ball","on":"Chair"}]}"#);
        assert_eq!((&a[1]["by"], &a[1]["side"], &a[1]["on"]), (&json!("bed"), &json!("right"), &Value::Null));
        assert_eq!((&a[2]["by"], &a[2]["side"]), (&json!("bed"), &json!("left")));
        assert_eq!((&a[3]["on"], &a[3]["by"]), (&json!("Chair"), &Value::Null));
        let a = read(r##"{"actions":[{"do":"build","thing":"tree","color":"#884422"},{"do":"build","thing":"cube","color":"#ff0000","place":"left"}]}"##);
        assert_eq!((&a[1]["do"], &a[1]["shape"], &a[1]["side"], &a[1]["by"]), (&json!("add"), &json!("cube"), &json!("left"), &json!("tree")));
        assert_eq!(a[0]["parts"], read(r#"{"actions":[{"do":"build","thing":"tree"}]}"#)[0]["parts"]); // green leaves
        // what is already said stays
        let a = read(r#"{"actions":[{"do":"build","thing":"house"},{"do":"build","thing":"tree","by":"Barn","side":"left"}]}"#);
        assert_eq!(a[1]["by"], "Barn");
    }

    #[test]
    fn everyday_requests() {
        assert_eq!(does("add a red cube in Blender"), [json!({"do": "add", "shape": "cube", "color": "#d01010"})]);
        assert_eq!(does("Dans Blender, ajoute trois petites sphères bleues").len(), 3);
        assert_eq!(does("add a small light blue ball")[0], json!({"do": "add", "shape": "sphere", "color": "#78b4ff", "size": 1.0}));
        assert_eq!(does("open Blender and add a gold donut")[0]["metal"], 1);
        let two = does("add a red cube and a blue sphere, then render");
        assert_eq!((two.len(), &two[1]["shape"], &two[2]["do"]), (3, &json!("sphere"), &json!("render")));
        assert_eq!(does("make it bigger"), [json!({"do": "change", "what": "last", "scale": 1.5})]);
        assert_eq!(does("make the roof green"), [json!({"do": "paint", "what": "roof", "color": "#18a030"})]);
        assert_eq!(does("mets le cube en rouge")[0]["color"], "#d01010");
        assert_eq!(does("move the cube up 2"), [json!({"do": "change", "what": "cube", "move": [0.0, 0.0, 2.0]})]);
        assert_eq!(does("déplace la sphère à gauche de 3 mètres")[0]["move"], json!([-3.0, 0.0, 0.0]));
        assert_eq!(does("rotate it 45 degrees")[0]["turn"], json!([0.0, 0.0, 45.0]));
        assert_eq!(does("tourne le cube de 90 degrés sur x")[0]["turn"], json!([90.0, 0.0, 0.0]));
        assert_eq!(does("delete everything"), [json!({"do": "delete", "what": "all"})]);
        assert_eq!(does("supprime le roof")[0]["what"], "roof");
        assert!(matches!(ask("supprime-le", true, &[]), Some(Ask::Do(a)) if a[0] == json!({"do": "delete", "what": "last"})));
        assert_eq!(does("export it as an STL")[0]["as"], "stl");
        assert_eq!(does("add text saying \"Hello Rabat\"")[0]["text"], "Hello Rabat");
        // ready-made models, with their parts in other colours
        let h = &does("build a small house with a blue roof and a red door in Blender")[0];
        let part = |a: &Value, n: &str| a["parts"].as_array().unwrap().iter().find(|p| p["name"] == n).unwrap().clone();
        assert_eq!((&h["do"], &h["name"], &h["scale"], &part(h, "Roof")["color"], &part(h, "Door")["color"]), (&json!("build"), &json!("House"), &json!(0.6), &json!("#1450e0"), &json!("#d01010")));
        assert_eq!(part(&does("crée une table en bois avec quatre pieds dans Blender")[0], "Top")["color"], "#8a5a2b");
        assert_eq!(does("put a small gold sphere on the roof")[0]["on"], "roof");
        assert_eq!(does("add two trees").len(), 2);
        assert!(matches!(ask("make a house with a garden in Blender", false, &[]), Some(Ask::Think(_))));
        for (s, d) in [("save it", "save"), ("film it", "film"), ("make a video of it", "film"), ("fais une vidéo", "film"), ("undo", "undo"), ("annule", "undo"), ("render", "render"), ("render the scene in Blender", "render"), ("fais un rendu dans Blender", "render"),
                       ("save", "save"), ("save my Blender project", "save"), ("what's in my Blender scene?", "info"), ("smooth it", "smooth"), ("duplicate the cube 3 times", "copy")] {
            assert_eq!(does(s)[0]["do"], d, "{s}");
        }
        // everything it understands is accepted by the check too
        for s in ["add a big glass sphere", "add a floor", "make it gold", "make the cube taller", "add a glowing green torus", "add a sun and a camera"] {
            let a = does(s);
            assert_eq!(check(&a, s).unwrap().len(), a.len(), "{s}");
        }
    }

    #[test]
    fn blender_is_found_through_its_shortcut() {
        let wide: Vec<u8> = "\0D:\\Jeux été\\Blender 4.5\\blender-launcher.exe\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        for lnk in [wide.clone(), [vec![7u8], wide].concat(), b"L\0\0\x01C:\\Tools\\Blender 4.5\\blender.exe\0".to_vec()] {
            assert!(exe_in_shortcut(&lnk).unwrap().to_string_lossy().ends_with("Blender 4.5\\blender.exe"));
        }
        assert_eq!(exe_in_shortcut(b"C:\\Windows\\notepad.exe"), None);
    }

    #[test]
    fn only_what_is_for_blender() {
        assert_eq!(ask("open Blender", false, &[]), Some(Ask::Open));
        assert_eq!(ask("make a small hut with a chimney in Blender", false, &[]), Some(Ask::Think("make a small hut with a chimney".into())));
        assert_eq!(ask("Crée une table avec un vase dans Blender s'il te plaît", false, &[]), Some(Ask::Think("Crée une table avec un vase".into())));
        assert!(matches!(ask("put a hat on the roof", true, &["roof".into()]), Some(Ask::Think(_))));
        for s in ["add a red cube", "undo", "how do I extrude in Blender?", "comment lisser un objet dans Blender ?", "learn about lighting in Blender", "search for chairs in Blender",
                  "remind me to render in Blender at 6", "close Blender", "What is Blender?"] {
            assert_eq!(ask(s, false, &[]), None, "{s}");
        }
        // right after Blender, ordinary requests are still ordinary
        for s in ["delete the reminder", "make the dashboard blue", "add a 5 minute timer", "turn it up", "turn it off", "add milk to my list", "set the volume to 30", "play some music", "make me laugh",
                  "move the meeting to Friday", "what's the weather", "stop", "make a coffee reminder", "make a table of my expenses", "open Spotify"] {
            assert_eq!(ask(s, true, &["cube".into()]), None, "{s}");
        }
    }

    #[test]
    fn an_ai_can_only_do_what_is_on_the_list() {
        let ok = |s: &str, task: &str| from_answer(s, task);
        assert!(ok(r#"{"actions":[{"do":"python","code":"import os"}]}"#, "x").unwrap_err().contains("no action"));
        assert!(ok("import bpy", "x").is_err());
        let a = ok(r#"Here: {"actions":[{"do":"add","shape":"cube","at":[0,"1",1e9],"code":"evil","path":"C:\\x"},{"do":"save"},{"do":"undo"}]}"#, "make a cube").unwrap().unwrap();
        assert_eq!(a, [json!({"do": "add", "shape": "cube", "at": [0.0, 1.0, 1000.0]})]); // no path, no code, no saving nobody asked for
        assert_eq!(ok(r#"{"actions":[{"do":"save"}]}"#, "build it and save").unwrap().unwrap().len(), 1);
        for (bad, why) in [(r#"{"do":"add"}"#, "needs"), (r#"{"do":"add","shape":"house"}"#, "can't be"), (r#"{"do":"add","shape":"cube","size":-1}"#, "size"), (r#"{"do":"add","shape":"cube","color":"woody"}"#, "color"),
                           (r#"{"do":"add","shape":"mesh","points":[[0,0,0],[1,0,0],[0,1,0]],"faces":[[0,1,7]]}"#, "0 to 2"), (r#"{"do":"add","shape":"mesh"}"#, "points")] {
            assert!(ok(&format!("{{\"actions\":[{bad}]}}"), "x").unwrap_err().contains(why), "{bad}");
        }
        assert!(ok(r#"{"actions":[{"do":"build","thing":"dragon"}]}"#, "x").unwrap_err().contains("table|chair"));
        assert!(ok(r#"{"actions":[{"do":"build","name":"X","parts":[{"do":"delete","what":"all"}]}]}"#, "x").is_err());
        assert!(ok(r#"{"actions":[{"do":"build","thing":"car","color":"green","on":"Table"}]}"#, "x").unwrap().unwrap()[0]["parts"].as_array().unwrap().len() > 8);
        assert_eq!(ok(r#"{"cannot":"too hard"}"#, "x").unwrap(), Err("too hard".into()));
        assert!(messages("x", &json!({"objects": []}), false, Some(("a", "b"))).len() == 4);
    }
}
