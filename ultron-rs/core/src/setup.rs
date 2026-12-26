//! R6: everything Ultron needs, downloaded by ultron.exe itself (no Python): the brain that fits this PC,
//! the two voices, Whisper, the wake word and voice ID. Plus the health check (`ultron.exe --check`).
//!
//! The same sources as the Python scripts: Hugging Face (Qwen2.5, Piper voices) and sherpa-onnx's GitHub
//! releases (Whisper, wake word, voice ID). Downloads resume where they stopped (`.part` files).
use crate::specs::{self, Plan, Specs};
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const HF: &str = "https://huggingface.co";
const SHERPA: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
pub const KWS_NAME: &str = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01";
pub const SPK_NAME: &str = "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// saved as `dest`
    File,
    /// the same, and only if its SHA-256 is this one
    Checked(&'static str),
    /// only these bytes of it (from, up to), saved as `dest`
    Piece(u64, u64),
    /// a .tar.bz2 unpacked into `dest` (a folder), flat, keeping only the names that end with one of these
    TarBz2(Vec<String>),
}

/// One thing to download.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// brain, voice, whisper, wake, voiceid
    pub group: &'static str,
    pub label: String,
    pub url: String,
    pub dest: PathBuf,
    pub mb: u64,
    pub kind: Kind,
    /// files that are there once it is done
    pub done_when: Vec<PathBuf>,
}

impl Part {
    pub fn done(&self) -> bool {
        self.done_when.iter().all(|f| f.is_file())
    }
}

/// models/voices path of a Piper voice in rhasspy/piper-voices ("en_GB-alan-medium" -> en/en_GB/alan/medium/...).
fn piper_path(name: &str) -> Option<String> {
    let (lang_region, rest) = name.split_once('-')?;
    let (voice, quality) = rest.split_once('-')?;
    let fam = lang_region.split('_').next()?;
    Some(format!("{fam}/{lang_region}/{voice}/{quality}/{name}"))
}

/// Other Piper voices to compare with `ultron.exe --voice-test --compare` (`ultron.exe --setup --extra-voices`).
pub const EXTRA_VOICES: [&str; 4] = ["en_US-ryan-high", "en_GB-northern_english_male-medium", "en_US-joe-medium", "fr_FR-gilles-low"];

/// The download of one Piper voice (model and its .json).
fn voice_parts(models: &Path, name: &str, label: &str) -> Vec<Part> {
    let Some(path) = piper_path(name) else { return vec![] };
    let dir = models.join("voices");
    [".onnx", ".onnx.json"].into_iter().map(|ext| {
        let dest = dir.join(format!("{name}{ext}"));
        Part { group: "voice", label: label.to_string(), url: format!("{HF}/rhasspy/piper-voices/resolve/main/{path}{ext}"),
               dest: dest.clone(), mb: if ext == ".onnx" { 63 } else { 1 }, kind: Kind::File, done_when: vec![dest] }
    }).collect()
}

/// The extra voices not downloaded yet.
pub fn extra_voices(root: &Path) -> Vec<Part> {
    let models = root.join("models");
    EXTRA_VOICES.iter().flat_map(|n| voice_parts(&models, n, &format!("the voice {n}"))).filter(|p| !p.done()).collect()
}

/// The files of a brain.
pub fn brain_parts(models: &Path, m: &specs::Model) -> Vec<Part> {
    let per = ((m.size_gb * 1024.0) as u64 / m.parts.len() as u64).max(1);
    let files = m.parts.iter().map(|p| (*p, *p, per)).chain(m.extra.iter().map(|(from, here)| (*from, *here, 57)));
    files.enumerate().map(|(i, (from, here, mb))| {
        let dest = models.join(here);
        Part { group: "brain", label: format!("my brain ({})", m.label), url: format!("{HF}/{}/resolve/{}/{from}", m.repo, m.rev),
               dest: dest.clone(), mb, kind: m.sha256.get(i).map_or(Kind::File, |s| Kind::Checked(s)), done_when: vec![dest] }
    }).collect()
}

/// Face ID's four models (MIT and Apache-2.0).
const FACE: [(&str, &str, &str, &str, u64); 4] = [
    ("opencv/face_detection_yunet", "3cc26e7f1014a5ee5d74a42acee58bafc9d0a310", "face_detection_yunet_2023mar.onnx",
     "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4", 1),
    ("t9749/mediapipe-face-landmarker-onnx", "5c3cc92b90fee044d05504404ed52983b3fd8eab", "face_landmarks_detector.onnx",
     "3cdfb2d9d9b3cfea1420e399e4a580b020083f91440ca68d3682bd0f2626a2e3", 5),
    ("garciafido/minifasnet-v2-anti-spoofing-onnx", "d29c87568ca9b5662da803b10f217c4db20b142b", "minifasnet_v2.onnx",
     "d7b3cd9ba8a7ceb13baa8c4720902e27ca3112eff52f926c08804af6b6eecc7b", 2),
    ("opencv/face_recognition_sface", "3d7082438a6e4551e840c9b2bb60b71e8da4b524", "face_recognition_sface_2021dec.onnx",
     "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79", 37),
];

/// Everything Ultron can use, for this PC and these settings (done or not).
pub fn parts(root: &Path, settings: &crate::settings::Settings, plan: &Plan) -> Vec<Part> {
    let models = root.join("models");
    let mut out = vec![];
    // the brain: the one that fits this PC (a model of your own named in settings is never replaced)
    out.extend(brain_parts(&models, plan.model));
    // the voices
    for (lang, default) in [("en", "en_GB-alan-medium.onnx"), ("fr", "fr_FR-tom-medium.onnx")] {
        let file = settings.str(&format!("voice.{lang}"), default);
        let name = file.trim_end_matches(".onnx");
        out.extend(voice_parts(&models, name, &format!("my {} voice", if lang == "en" { "English" } else { "French" })));
    }
    // the ears: Whisper (the size in settings), the wake word, voice ID
    let size = settings.str("listen.model", plan.whisper);
    let dir = models.join("whisper");
    let keep: Vec<String> = ["encoder.int8.onnx", "decoder.int8.onnx", "tokens.txt"].iter().map(|k| format!("{size}-{k}")).collect();
    out.push(Part { group: "whisper", label: format!("my ears (Whisper {size})"),
                    url: format!("{SHERPA}/asr-models/sherpa-onnx-whisper-{size}.tar.bz2"), dest: dir.clone(),
                    mb: match size.as_str() { "tiny" => 116, "base" => 208, "small" => 640, _ => 1900 },
                    done_when: keep.iter().map(|k| dir.join(k)).collect(), kind: Kind::TarBz2(keep) });
    let wake = models.join("wake").join(KWS_NAME);
    out.push(Part { group: "wake", label: "the wake word \"Ultron\"".into(), url: format!("{SHERPA}/kws-models/{KWS_NAME}.tar.bz2"),
                    dest: wake.clone(), mb: 18, done_when: vec![wake.join("tokens.txt")],
                    kind: Kind::TarBz2(["tokens.txt", "bpe.model", ".int8.onnx", "README.md"].map(String::from).to_vec()) });
    let spk = models.join("voiceid").join(SPK_NAME);
    // (sic: sherpa-onnx's release tag is spelled "recongition")
    // Face ID's models: finding a face, its 468 points, photo or real, and whose it is (voice/src/face.rs)
    for (repo, rev, file, sha, mb) in FACE {
        let dest = models.join("faceid").join(file);
        out.push(Part { group: "faceid", label: "Face ID".into(), url: format!("{HF}/{repo}/resolve/{rev}/{file}"),
                        dest: dest.clone(), mb, kind: Kind::Checked(sha), done_when: vec![dest] });
    }
    out.push(Part { group: "voiceid", label: "voice ID".into(), url: format!("{SHERPA}/speaker-recongition-models/{SPK_NAME}"),
                    dest: spk.clone(), mb: 28, kind: Kind::File, done_when: vec![spk] });
    out
}

/// What is still missing. The brain counts as there if any brain that fits is downloaded (or your own model).
pub fn missing(root: &Path, settings: &crate::settings::Settings, plan: &Plan) -> Vec<Part> {
    let configured = settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
    let (picked, _) = specs::pick_model(&root.join("models"), &configured, plan);
    let have_brain = root.join("models").join(&picked).is_file();
    parts(root, settings, plan).into_iter().filter(|p| !p.done() && !(p.group == "brain" && have_brain)).collect()
}

pub const STOPPED: &str = "stopped";
pub const DAMAGED: &str = "the file arrived damaged";

fn sha256(path: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut buf) = (std::fs::File::open(path)?, Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&buf[..n]),
        }
    }
}

type Hook = Box<dyn Fn(&Value) + Send + Sync>;

/// Progress, for the dashboard and the chat.
#[derive(Default)]
pub struct Progress(Mutex<Value>, Mutex<Option<Hook>>);

impl Progress {
    pub fn get(&self) -> Value {
        let v = self.0.lock().clone();
        if v.is_null() { json!({"stage": "idle"}) } else { v }
    }
    pub fn set(&self, v: Value) {
        if let Some(hook) = self.1.lock().as_ref() {
            hook(&v);
        }
        *self.0.lock() = v;
    }
    /// Called on every change (the brain shows how far its own download is).
    pub fn on_change(&self, hook: Hook) {
        *self.1.lock() = Some(hook);
    }
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION"), " (personal desktop assistant; setup)"))
        .connect_timeout(Duration::from_secs(30)).timeout(None::<Duration>)
        .build().map_err(|e| e.to_string())
}

/// Download one part, resuming a `.part` file if there is one. `tick(bytes so far, total bytes)`: false stops there
/// (Err is then STOPPED), and the next time goes on from there.
pub fn fetch(part: &Part, tick: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    let name = part.dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let tmp = match part.kind {
        Kind::File | Kind::Checked(_) | Kind::Piece(..) => part.dest.with_file_name(format!("{name}.part")),
        Kind::TarBz2(_) => part.dest.with_file_name(format!("{name}.tar.bz2.part")),
    };
    if let Some(d) = tmp.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let have = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    let mut req = client()?.get(&part.url);
    if let Kind::Piece(from, to) = part.kind {
        if have >= to - from {
            return std::fs::rename(&tmp, &part.dest).map_err(|e| e.to_string());
        }
        req = req.header("Range", format!("bytes={}-{}", from + have, to - 1));
    } else if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let mut resp = req.send().map_err(|e| format!("couldn't reach {}: {e}", host(&part.url)))?;
    let status = resp.status().as_u16();
    let (mut done, mut file) = match status {
        206 => (have, std::fs::OpenOptions::new().create(true).append(true).open(&tmp).map_err(|e| e.to_string())?),
        200 if matches!(part.kind, Kind::Piece(..)) => return Err(format!("{} can't send a part of a file", host(&part.url))),
        200 => (0, std::fs::File::create(&tmp).map_err(|e| e.to_string())?),
        416 => (have, std::fs::OpenOptions::new().append(true).open(&tmp).map_err(|e| e.to_string())?), // already complete
        _ => return Err(format!("{} answered {status}", host(&part.url))),
    };
    let total = if status == 416 { done } else { done + resp.content_length().unwrap_or(0) };
    let mut buf = vec![0u8; 1 << 20];
    let mut more = status != 416; // 416: already complete, nothing to read
    while more {
        let n = resp.read(&mut buf).map_err(|e| format!("download cut off: {e}"))?;
        if n == 0 {
            more = false;
            continue;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("couldn't save (disk full?): {e}"))?;
        done += n as u64;
        if !tick(done, total.max(done)) {
            return Err(STOPPED.into());
        }
    }
    drop(file);
    if total > done {
        return Err("download cut off".into());
    }
    match &part.kind {
        Kind::Checked(sha) => {
            if sha256(&tmp).map_err(|e| e.to_string())? != *sha {
                let _ = std::fs::remove_file(&tmp);
                return Err(DAMAGED.into());
            }
            std::fs::rename(&tmp, &part.dest).map_err(|e| e.to_string())?
        }
        Kind::File | Kind::Piece(..) => std::fs::rename(&tmp, &part.dest).map_err(|e| e.to_string())?,
        Kind::TarBz2(keep) => {
            unpack(&tmp, &part.dest, keep)?;
            let _ = std::fs::remove_file(&tmp);
        }
    }
    if !part.done() {
        return Err(format!("{} didn't contain what I need", part.url.rsplit('/').next().unwrap_or("")));
    }
    Ok(())
}

/// Unpack only the wanted files of a .tar.bz2, flat into `dir` (never a path from the archive).
pub fn unpack(archive: &Path, dir: &Path, keep: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(std::io::BufReader::new(f)));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let name = entry.path().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        if name.is_empty() || !keep.iter().any(|k| name.ends_with(k.as_str())) {
            continue;
        }
        let mut out = std::fs::File::create(dir.join(&name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn host(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Download everything missing, one after the other. Returns the groups that were downloaded, or the first error.
pub fn run(todo: &[Part], progress: &Progress) -> Result<Vec<&'static str>, String> {
    let total_mb: u64 = todo.iter().map(|p| p.mb).sum::<u64>().max(1);
    let group_mb = |g: &str| todo.iter().filter(|p| p.group == g).map(|p| p.mb).sum::<u64>().max(1);
    let mut before = 0u64;
    let mut group_before = 0u64;
    let mut got = vec![];
    for (i, part) in todo.iter().enumerate() {
        if i > 0 && todo[i - 1].group != part.group {
            group_before = 0;
        }
        let gmb = group_mb(part.group);
        let mut last = 0u64;
        let res = fetch(part, &mut |done, _total| {
            let mb = done / (1 << 20);
            if mb != last {
                last = mb;
                let pct = ((before + mb) * 100 / total_mb).min(99);
                let group = ((group_before + mb) * 100 / gmb).min(99);
                progress.set(json!({"stage": "downloading", "label": part.label, "group": part.group, "step": i + 1,
                                    "steps": todo.len(), "percent": pct, "group_percent": group, "total_mb": total_mb}));
            }
            true
        });
        if let Err(e) = res {
            progress.set(json!({"stage": "error", "label": part.label, "group": part.group, "error": e}));
            return Err(e);
        }
        before += part.mb;
        group_before += part.mb;
        if !got.contains(&part.group) {
            got.push(part.group);
        }
    }
    progress.set(json!({"stage": "done", "percent": 100}));
    Ok(got)
}

// --- start with Windows ----------------------------------------------------------------------

/// The Startup launcher still starts the Python version (Ultron.vbs runs pythonw.exe).
pub fn autostart_is_python() -> bool {
    crate::autostart::launcher().is_some_and(|text| text.to_lowercase().contains("pythonw"))
}

// --- the health check ------------------------------------------------------------------------

/// `ultron.exe --check`, the whole report (also when settings.yaml can't be read).
pub fn check(root: &Path) -> String {
    let s = Specs::detect();
    let plan = specs::recommend(&s);
    let (settings, err) = match crate::settings::Settings::load(root) {
        Ok(v) => (v, None),
        Err(e) => (Default::default(), Some(format!("  -> config/settings.yaml can't be read: {e}"))),
    };
    let mut lines = health(root, &settings, &s, &plan);
    if let Some(e) = err {
        lines.insert(3, e);
    }
    lines.join("\n")
}

/// `ultron.exe --setup`: download everything missing now, telling `say` how it goes.
/// With `extra_voices`, also the other voices to compare (EXTRA_VOICES).
pub fn download_now(root: &Path, extra_voices: bool, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let s = Specs::detect();
    let plan = specs::recommend(&s);
    let settings = crate::settings::Settings::load(root).map_err(|e| format!("config/settings.yaml: {e}"))?;
    let mut todo = missing(root, &settings, &plan);
    if extra_voices {
        todo.extend(self::extra_voices(root));
    }
    if todo.is_empty() {
        say("Everything is already downloaded.");
        return Ok(());
    }
    for p in &todo {
        say(&format!("to download: {} (about {} MB) from {}", p.label, p.mb, host(&p.url)));
    }
    let progress = Progress::default();
    let last = Mutex::new(String::new());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    progress.on_change(Box::new(move |v| {
        if v["stage"] == "downloading" {
            let line = format!("{}: {}% (all: {}%)", v["label"].as_str().unwrap_or(""), v["group_percent"], v["percent"]);
            let mut l = last.lock();
            if *l != line {
                *l = line.clone();
                let _ = tx.send(line);
            }
        }
    }));
    let res = std::thread::scope(|sc| {
        let h = sc.spawn(|| run(&todo, &progress));
        while !h.is_finished() {
            while let Ok(line) = rx.try_recv() {
                say(&line);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        h.join().unwrap_or_else(|_| Err("the download crashed".into()))
    });
    let groups = res?;
    say(&format!("Done: {} downloaded.", groups.join(", ")));
    Ok(())
}

/// `ultron.exe --check`: what this PC has, what is installed, what is missing and what to do.
pub fn health(root: &Path, settings: &crate::settings::Settings, s: &Specs, plan: &Plan) -> Vec<String> {
    let mut out = vec![format!("Ultron health check, {}", chrono::Local::now().format("%Y-%m-%d %H:%M"))];
    let ok = |b: bool| if b { "ok" } else { "MISSING" };
    out.push(format!("PC: {} ({} cores, {} {}), {:.1} GB memory", s.cpu, s.physical_cores, specs::MATHS, if s.avx2 { "yes" } else { "NO" }, s.ram_gb));
    if !s.avx2 {
        out.push(format!("  -> this processor lacks AVX2: {} needs it (Intel from 2013, AMD from 2015)", crate::platform::PROGRAM));
    }
    out.push(format!("settings: {}", ok(root.join("config").join("settings.yaml").is_file())));
    let data = root.join("data");
    let writable = std::fs::create_dir_all(&data).is_ok() && std::fs::write(data.join(".write-test"), b"x").is_ok();
    let _ = std::fs::remove_file(data.join(".write-test"));
    out.push(format!("data folder: {}", if writable { "ok" } else { if cfg!(windows) { "CAN'T WRITE (move Ultron out of Program Files?)" } else { "CAN'T WRITE" } }));
    let configured = settings.str("brain.model_file", "qwen2.5-3b-instruct-q4_k_m.gguf");
    let (using, note) = specs::pick_model(&root.join("models"), &configured, plan);
    out.push(format!("brain: {} ({})", using, ok(root.join("models").join(&using).is_file())));
    out.push(format!("  best for this PC: {} ({})", plan.model.label, plan.why));
    out.push(match specs::card() {
        Some(c) => format!("graphics card: {} ({:.1} GB of its own): {}", c.name, c.gb, specs::card_says(&root.join("models").join(&using))),
        None => "graphics card: none with memory of its own (the processor does the work)".into(),
    });
    // who answers: ChatGPT, then Claude, then this PC (nothing is sent: this only reads the saved keys)
    let clouds = crate::cloud::Clouds::new(root, &serde_json::to_value(settings.get("ai")).unwrap_or(Value::Null), Arc::new(crate::net::RealHttp));
    let order: Vec<String> = clouds.status().as_array().map(|a| a.iter().map(|v| {
        let id = v["id"].as_str().unwrap_or("");
        if id == crate::cloud::LOCAL { "this PC".to_string() }
        else { format!("{} ({})", v["label"].as_str().unwrap_or(id), v["state"].as_str().unwrap_or("?").replace('_', " ")) }
    }).collect()).unwrap_or_default();
    out.push(format!("AI order: {}", order.join(", then ")));
    if let Some(n) = note {
        out.push(format!("  note: {n}"));
    }
    for p in parts(root, settings, plan).iter().filter(|p| p.group != "brain") {
        let name = p.done_when.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(format!("{}: {name} ({})", p.label, ok(p.done())));
    }
    let todo = missing(root, settings, plan);
    if todo.is_empty() {
        out.push("downloads: everything is there".into());
    } else {
        let mb: u64 = todo.iter().map(|p| p.mb).sum();
        out.push(format!("downloads: {} missing (about {mb} MB): Ultron downloads them by itself when it starts", todo.len()));
    }
    out.push(format!("start with {}: {}", crate::platform::NAME, if !crate::autostart::is_on() { "off".into() } else if autostart_is_python() { "on, but it starts the PYTHON version".into() } else { format!("on ({})", crate::platform::PROGRAM) }));
    let secrets = root.join("secrets");
    let client_id = !settings.str("spotify.client_id", "").trim().is_empty()
        || std::fs::read_to_string(secrets.join("spotify.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v["client_id"].as_str().is_some_and(|c| !c.trim().is_empty()));
    out.push(format!("Spotify: {}", match (settings.bool("spotify.enabled", true), client_id, secrets.join("spotify_token.json").is_file()) {
        (false, ..) => "turned off in settings.yaml (spotify: enabled: false)",
        (_, false, _) => "not connected: no Client ID yet (Settings > Spotify, from developer.spotify.com)",
        (_, true, false) => "Client ID saved, but not approved yet: press Connect in Settings > Spotify (redirect URI http://127.0.0.1:8765/callback)",
        _ => "connected (Premium needed to control playback)",
    }));
    let tg: Value = std::fs::read_to_string(secrets.join("telegram.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    out.push(format!("phone (Telegram): {}", match (tg["token"].as_str().is_some_and(|t| !t.is_empty()), tg["chat_id"].as_i64().is_some()) {
        (false, _) => "not connected: no bot token yet (Settings > Phone, from @BotFather)".to_string(),
        (true, false) => format!("bot @{} saved, but your chat isn't paired: Connect, press Start in the bot, then send it the 6-digit code",
                                 tg["bot"].as_str().unwrap_or("?")),
        _ => format!("connected to {} through @{}", tg["owner"].as_str().filter(|o| !o.is_empty()).unwrap_or("your chat"), tg["bot"].as_str().unwrap_or("?")),
    }));
    out.push(format!("Google Calendar: {}", if secrets.join("google_token.json").is_file() { "connected" } else { "not connected" }));
    let log = data.join("ultron.log");
    if let Ok(text) = std::fs::read_to_string(&log) {
        let crashes = text.matches("[crash]").count();
        if crashes > 0 {
            out.push(format!("crashes recorded: {crashes} (details in data/ultron.log)"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(dir: &Path, extra: &str) -> crate::settings::Settings {
        let cfg = dir.join("config");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("settings.yaml"), format!("brain:\n  model_file: \"qwen2.5-3b-instruct-q4_k_m.gguf\"\n{extra}")).unwrap();
        crate::settings::Settings::load(dir).unwrap()
    }

    fn laptop() -> Plan {
        specs::recommend(&Specs { cpu: "i5".into(), physical_cores: 4, logical_cores: 8, avx2: true, ram_gb: 7.9, free_ram_gb: 4.0, os: String::new() })
    }

    #[test]
    fn what_to_download() {
        let dir = tempfile::tempdir().unwrap();
        let s = settings(dir.path(), "");
        let todo = missing(dir.path(), &s, &laptop());
        let urls: Vec<&str> = todo.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, vec![
            "https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf",
            "https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/mtp-gemma-4-E2B-it.gguf",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alan/medium/en_GB-alan-medium.onnx",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alan/medium/en_GB-alan-medium.onnx.json",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fr/fr_FR/tom/medium/fr_FR-tom-medium.onnx.json",
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-small.tar.bz2",
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
            "https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx",
            "https://huggingface.co/t9749/mediapipe-face-landmarker-onnx/resolve/5c3cc92b90fee044d05504404ed52983b3fd8eab/face_landmarks_detector.onnx",
            "https://huggingface.co/garciafido/minifasnet-v2-anti-spoofing-onnx/resolve/d29c87568ca9b5662da803b10f217c4db20b142b/minifasnet_v2.onnx",
            "https://huggingface.co/opencv/face_recognition_sface/resolve/3d7082438a6e4551e840c9b2bb60b71e8da4b524/face_recognition_sface_2021dec.onnx",
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
        ]);
        // with the 1.5B already there (lighter than the best one): the brain counts as there
        std::fs::create_dir_all(dir.path().join("models")).unwrap();
        std::fs::write(dir.path().join("models/qwen2.5-1.5b-instruct-q4_k_m.gguf"), "x").unwrap();
        assert!(missing(dir.path(), &s, &laptop()).iter().all(|p| p.group != "brain"));
        // Whisper base when settings say so
        let s = settings(dir.path(), "listen:\n  model: \"base\"\n");
        assert!(missing(dir.path(), &s, &laptop()).iter().any(|p| p.url.ends_with("whisper-base.tar.bz2")));
    }

    #[test]
    fn extra_voices_to_compare() {
        let dir = tempfile::tempdir().unwrap();
        let all = extra_voices(dir.path());
        assert_eq!(all.len(), 8);
        assert_eq!(all[0].url, "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/high/en_US-ryan-high.onnx");
        assert!(all.iter().any(|p| p.url.ends_with("fr/fr_FR/gilles/low/fr_FR-gilles-low.onnx.json")));
        // one already there: not downloaded again
        std::fs::create_dir_all(dir.path().join("models/voices")).unwrap();
        std::fs::write(dir.path().join("models/voices/en_US-joe-medium.onnx"), b"x").unwrap();
        assert_eq!(extra_voices(dir.path()).len(), 7);
    }

    #[test]
    fn unpacks_only_what_is_needed_flat() {
        let dir = tempfile::tempdir().unwrap();
        let arc = dir.path().join("a.tar.bz2");
        {
            let f = std::fs::File::create(&arc).unwrap();
            let bz = bzip2::write::BzEncoder::new(f, bzip2::Compression::fast());
            let mut t = tar::Builder::new(bz);
            for (name, body) in [("pack/small-encoder.int8.onnx", "enc"), ("pack/small-encoder.onnx", "big"),
                                 ("pack/test_wavs/0.wav", "w"), ("pack/small-tokens.txt", "tok")] {
                let mut h = tar::Header::new_gnu();
                h.set_size(body.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                t.append_data(&mut h, name, body.as_bytes()).unwrap();
            }
            t.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.path().join("out");
        unpack(&arc, &out, &["small-encoder.int8.onnx".into(), "small-tokens.txt".into()]).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        names.sort();
        assert_eq!(names, vec!["small-encoder.int8.onnx", "small-tokens.txt"]);
        assert_eq!(std::fs::read_to_string(out.join("small-tokens.txt")).unwrap(), "tok");
    }

    #[test]
    fn health_report() {
        let dir = tempfile::tempdir().unwrap();
        let s = settings(dir.path(), "");
        let plan = laptop();
        let sp = Specs::detect();
        let lines = health(dir.path(), &s, &sp, &plan);
        assert!(lines.iter().any(|l| l.starts_with("brain: qwen2.5-3b-instruct-q4_k_m.gguf (MISSING)")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("downloads: 13 missing")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("Spotify: not connected: no Client ID yet")));
        std::fs::create_dir_all(dir.path().join("secrets")).unwrap();
        std::fs::write(dir.path().join("secrets/spotify.json"), r#"{"client_id": "abc"}"#).unwrap();
        let lines = health(dir.path(), &s, &sp, &plan);
        assert!(lines.iter().any(|l| l.starts_with("Spotify: Client ID saved, but not approved yet")), "{lines:?}");
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/ultron.log"), "[crash] x\n[crash] y\n").unwrap();
        assert!(health(dir.path(), &s, &sp, &plan).iter().any(|l| l.starts_with("crashes recorded: 2")));
    }
}
