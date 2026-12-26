//! What this PC can run: memory, processor cores, AVX2, then the brain (and ears) that fit it best.
//!
//! The tiers keep a safe margin for the system, the dashboard and the voice: a model needs about three
//! times its file size in total memory to stay fast with everything else open.
use serde_json::{json, Value};
use std::path::Path;

/// One brain Ultron knows how to download.
#[derive(Debug, PartialEq)]
pub struct Model {
    pub key: &'static str,
    pub label: &'static str,
    /// the file to load (for a model in parts: its first part; llama.cpp finds the others next to it)
    pub file: &'static str,
    pub repo: &'static str,
    /// the version of the repo: "main", or one that never changes
    pub rev: &'static str,
    /// every file to download
    pub parts: &'static [&'static str],
    /// what goes with them: the file on Hugging Face, its name here
    pub extra: &'static [(&'static str, &'static str)],
    /// the fingerprints of the parts, then of the extra files (none: not checked)
    pub sha256: &'static [&'static str],
    /// file size on disk, in GB
    pub size_gb: f64,
    /// total memory it needs to run comfortably, in GB
    pub min_ram_gb: f64,
    /// real processor cores it needs to answer at a talking pace
    pub min_cores: usize,
}

/// The key of the brain for an 8 GB PC. The owner can turn it off (ultron.rs, gemma.rs): then it is the best of the others.
pub const GEMMA: &str = "gemma";

/// From the lightest to the smartest.
pub const MODELS: &[Model] = &[
    Model { key: "1.5b", label: "Qwen2.5 1.5B", file: "qwen2.5-1.5b-instruct-q4_k_m.gguf", repo: "Qwen/Qwen2.5-1.5B-Instruct-GGUF",
            rev: "main", parts: &["qwen2.5-1.5b-instruct-q4_k_m.gguf"], extra: &[], sha256: &[], size_gb: 1.1, min_ram_gb: 0.0, min_cores: 0 },
    Model { key: "3b", label: "Qwen2.5 3B", file: "qwen2.5-3b-instruct-q4_k_m.gguf", repo: "Qwen/Qwen2.5-3B-Instruct-GGUF",
            rev: "main", parts: &["qwen2.5-3b-instruct-q4_k_m.gguf"], extra: &[], sha256: &[], size_gb: 2.1, min_ram_gb: 6.0, min_cores: 2 },
    // made for 4 bits by Google ("QAT"), with a small helper that guesses the next words: the best of the small brains in both exams
    // (brain/tests/exam.rs and code.rs), and quicker than the 3B
    Model { key: GEMMA, label: "Gemma 4 E2B", file: "gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf", repo: "unsloth/gemma-4-E2B-it-qat-GGUF",
            rev: "66a399f68ddd113b06dff02fca9523e55465d11d", parts: &["gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf"],
            extra: &[("mtp-gemma-4-E2B-it.gguf", "gemma-4-E2B-it-qat-UD-Q4_K_XL.helper")],
            sha256: &["e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889", "586f2460b909008640981ec34060aa864e03c144fbabfb3173c4335087e4aae0"],
            size_gb: 2.5, min_ram_gb: 8.0, min_cores: 2 },
    Model { key: "7b", label: "Qwen2.5 7B", file: "qwen2.5-7b-instruct-q4_k_m-00001-of-00002.gguf", repo: "Qwen/Qwen2.5-7B-Instruct-GGUF",
            rev: "main", parts: &["qwen2.5-7b-instruct-q4_k_m-00001-of-00002.gguf", "qwen2.5-7b-instruct-q4_k_m-00002-of-00002.gguf"], extra: &[], sha256: &[],
            size_gb: 4.7, min_ram_gb: 14.0, min_cores: 6 },
];

/// A graphics card with memory of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub name: String,
    pub gb: f64,
}

/// The best one of this PC, if it has 2 GB or more of its own. The processor's own graphics (Intel UHD...) borrow the PC's
/// memory: they don't count. `ULTRON_CARD="name,4"` for tests.
pub fn card() -> Option<Card> {
    if let Some((name, gb)) = std::env::var("ULTRON_CARD").ok().as_deref().and_then(|v| v.rsplit_once(',')) {
        return Some(Card { name: name.into(), gb: gb.parse().ok()? });
    }
    cards().into_iter().filter(|c| c.gb >= 1.9).max_by(|a, b| a.gb.total_cmp(&b.gb))
}
#[cfg(windows)]
fn cards() -> Vec<Card> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    let mut out = vec![];
    // SAFETY: plain questions to Windows; every answer is checked
    unsafe {
        let Ok(all) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(a) = all.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                let n = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
                out.push(Card { name: String::from_utf16_lossy(&d.Description[..n]).trim().into(), gb: d.DedicatedVideoMemory as f64 / 1024f64.powi(3) });
            }
        }
    }
    out
}
#[cfg(target_os = "linux")]
fn cards() -> Vec<Card> {
    crate::linux::cards().into_iter().map(|(name, gb)| Card { name, gb }).collect()
}
/// Apple's own processors: their graphics part shares the Mac's memory and is several times quicker than the rest. macOS lends it
/// about two thirds of the memory.
#[cfg(target_os = "macos")]
fn cards() -> Vec<Card> {
    let s = Specs::detect();
    if cfg!(target_arch = "aarch64") { vec![Card { name: format!("{} graphics", s.cpu), gb: s.ram_gb * 0.66 }] } else { vec![] }
}
/// Can programs use the card at all? (Vulkan comes with its driver; a Mac always has Metal)
pub fn vulkan() -> bool {
    if cfg!(target_os = "macos") { return true }
    if cfg!(windows) { return std::env::var_os("SystemRoot").is_some_and(|r| Path::new(&r).join("System32").join("vulkan-1.dll").is_file()) }
    // the drivers present themselves there
    ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d", "/usr/local/share/vulkan/icd.d"].iter().any(|d| std::fs::read_dir(d).is_ok_and(|mut f| f.next().is_some()))
}
/// Where the brain writes down how the card did with a model (brain/src/card.rs).
pub fn card_notes(model: &Path) -> std::path::PathBuf {
    model.with_extension("card")
}
/// The same, in words.
pub fn card_says(model: &Path) -> String {
    let v: Value = std::fs::read_to_string(card_notes(model)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    match (v["use"].as_bool(), v["card_seconds"].as_f64(), v["processor_seconds"].as_f64()) {
        _ if !vulkan() => "not used: its driver has no Vulkan (update it)".into(),
        (Some(true), Some(c), Some(p)) => format!("my brain runs on it, {:.1} times quicker than on the processor", p / c.max(0.01)),
        (Some(false), Some(c), Some(p)) => format!("tried, but the processor stays the better one ({p:.1} s, the card {c:.1} s)"),
        (Some(false), ..) => "tried, but it didn't work with my brain: I use the processor".into(),
        _ => "not used by this brain".into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Specs {
    pub cpu: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    /// `MATHS`
    pub avx2: bool,
    pub ram_gb: f64,
    pub free_ram_gb: f64,
    pub os: String,
}

impl Specs {
    /// This PC, now.
    pub fn detect() -> Self {
        let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let physical = sysinfo::System::physical_core_count().ok().filter(|&n| n > 0).unwrap_or(logical.div_ceil(2).max(1));
        let (mut ram, mut free, mut cpu) = (0.0, 0.0, String::new());
        if let Ok(mut sys) = sysinfo::System::new() {
            sys.refresh_memory();
            sys.refresh_cpu_all();
            let gb = |b: u64| b as f64 / 1024f64.powi(3);
            (ram, free) = (gb(sys.total_memory()), gb(sys.available_memory()));
            cpu = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
        }
        Self {
            cpu: if cpu.is_empty() { "unknown processor".into() } else { cpu },
            physical_cores: physical,
            logical_cores: logical,
            avx2: has_avx2(),
            ram_gb: ram,
            free_ram_gb: free,
            os: sysinfo::System::long_os_version().unwrap_or_default(),
        }
    }

    pub fn to_json(&self) -> Value {
        let r = |x: f64| (x * 10.0).round() / 10.0;
        json!({"cpu": self.cpu, "physical_cores": self.physical_cores, "logical_cores": self.logical_cores,
               "avx2": self.avx2, "ram_gb": r(self.ram_gb), "free_ram_gb": r(self.free_ram_gb), "os": self.os})
    }
}

/// The processor's quick maths: AVX2 on Intel and AMD, NEON on ARM (every 64-bit one has it).
pub const MATHS: &str = if cfg!(target_arch = "aarch64") { "NEON" } else { "AVX2" };

fn has_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        cfg!(target_arch = "aarch64")
    }
}

/// What fits this PC best.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub model: &'static Model,
    pub threads: usize,
    pub context: u32,
    /// Whisper: "small" (more accurate) or "base" (faster)
    pub whisper: &'static str,
    pub why: String,
}

impl Plan {
    pub fn to_json(&self) -> Value {
        json!({"model": self.model.key, "label": self.model.label, "file": self.model.file, "threads": self.threads,
               "context": self.context, "whisper": self.whisper, "why": self.why})
    }
}

/// The smartest brain that runs comfortably, and the settings to go with it.
pub fn recommend(s: &Specs) -> Plan {
    choose(s, true)
}

/// The same; `gemma` false: any but Gemma.
pub fn choose(s: &Specs, gemma: bool) -> Plan {
    let ram = s.ram_gb.round(); // "7.9 GB" in Windows is an 8 GB laptop
    let model = if !s.avx2 {
        &MODELS[0]
    } else {
        MODELS.iter().rev().find(|m| (gemma || m.key != GEMMA) && ram >= m.min_ram_gb && s.physical_cores >= m.min_cores).unwrap_or(&MODELS[0])
    };
    // llama.cpp runs best on the real cores (not the hyper-threads), up to 8
    let threads = s.physical_cores.clamp(2, 8);
    let context = if ram >= 16.0 { 4096 } else { 2048 };
    let whisper = if s.physical_cores >= 4 && ram >= 6.0 { "small" } else { "base" };
    let why = if !s.avx2 {
        "no AVX2 on this processor: the lightest brain".to_string()
    } else {
        let bigger = MODELS.iter().find(|m| m.min_ram_gb > model.min_ram_gb);
        let limit = match bigger {
            Some(b) if b.key != GEMMA && ram >= b.min_ram_gb => format!(" ({} would need {} cores to answer quickly)", b.label, b.min_cores),
            _ => String::new(),
        };
        format!("{ram:.0} GB of memory and {} cores: {} fits with room for everything else{limit}", s.physical_cores, model.label)
    };
    Plan { model, threads, context, whisper, why }
}

fn downloaded(models_dir: &Path, m: &Model) -> bool {
    m.parts.iter().chain(m.extra.iter().map(|e| &e.1)).all(|p| models_dir.join(p).is_file())
}

/// The brain to load: the recommended one if it is downloaded, else the best downloaded one that still fits,
/// else the lightest one there is, else the file named in settings (so its "not found" message names it).
/// A model of your own (not in the list) named in settings is always kept.
pub fn pick_model(models_dir: &Path, configured: &str, plan: &Plan) -> (String, Option<String>) {
    if !MODELS.iter().any(|m| m.parts.contains(&configured)) && models_dir.join(configured).is_file() {
        return (configured.to_string(), None);
    }
    let fits = |m: &Model| m.min_ram_gb <= plan.model.min_ram_gb;
    if let Some(m) = MODELS.iter().rev().filter(|m| fits(m)).find(|m| downloaded(models_dir, m)) {
        let note = (m.key != plan.model.key).then(|| format!("{} would suit this PC better", plan.model.label));
        return (m.file.to_string(), note);
    }
    if models_dir.join(configured).is_file() {
        return (configured.to_string(), None);
    }
    if let Some(m) = MODELS.iter().find(|m| downloaded(models_dir, m)) {
        return (m.file.to_string(), Some(format!("only {} is downloaded, and it may be slow on this PC", m.label)));
    }
    (configured.to_string(), None)
}

/// The report of `ultron --check-specs`.
pub fn report(s: &Specs, plan: &Plan, models_dir: &Path) -> Vec<String> {
    let mut out = vec![
        format!("processor: {} ({} cores, {} threads, {MATHS} {})", s.cpu, s.physical_cores, s.logical_cores, if s.avx2 { "yes" } else { "no" }),
        format!("memory: {:.1} GB ({:.1} GB free now)", s.ram_gb, s.free_ram_gb),
        match card() {
            Some(c) => format!("graphics card: {} ({:.1} GB of its own)", c.name, c.gb),
            None => "graphics card: none with memory of its own (the processor does the work)".into(),
        },
        format!("system: {}", s.os),
        format!("best brain: {} ({}), {} threads, context {}", plan.model.label, plan.model.file, plan.threads, plan.context),
        format!("best ears: Whisper {}", plan.whisper),
        format!("why: {}", plan.why),
    ];
    for m in MODELS {
        out.push(format!("  {:<14} {:>4.1} GB  {}", m.label, m.size_gb,
                         if downloaded(models_dir, m) { "downloaded" } else if m.min_ram_gb > plan.model.min_ram_gb { "too big for this PC" } else { "not downloaded" }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(ram: f64, cores: usize, avx2: bool) -> Specs {
        Specs { cpu: "test".into(), physical_cores: cores, logical_cores: cores * 2, avx2, ram_gb: ram, free_ram_gb: ram / 2.0, os: String::new() }
    }

    #[test]
    fn tiers() {
        // your laptop: i5 with 4 cores, 8 GB (Windows shows 7.9)
        let p = recommend(&pc(7.9, 4, true));
        assert_eq!((p.model.key, p.threads, p.context, p.whisper), (GEMMA, 4, 2048, "small"));
        assert_eq!(choose(&pc(7.9, 4, true), false).model.key, "3b");
        assert_eq!(recommend(&pc(6.0, 4, true)).model.key, "3b");
        assert_eq!(recommend(&pc(4.0, 2, true)).model.key, "1.5b");
        assert_eq!(recommend(&pc(4.0, 2, true)).whisper, "base");
        assert_eq!(recommend(&pc(16.0, 6, true)).model.key, "7b");
        assert_eq!(recommend(&pc(16.0, 6, true)).context, 4096);
        assert_eq!(recommend(&pc(32.0, 16, true)).threads, 8);
        assert_eq!(recommend(&pc(32.0, 8, false)).model.key, "1.5b");
        // lots of memory but only 2 cores (GitHub's machine): the 7B would be too slow
        let p = recommend(&pc(16.0, 2, true));
        assert_eq!((p.model.key, p.whisper), (GEMMA, "base"));
        assert!(p.why.contains("Qwen2.5 7B would need 6 cores"), "{}", p.why);
        assert_eq!(recommend(&pc(8.0, 1, true)).model.key, "1.5b");
    }

    #[test]
    fn picks_what_is_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let plan = recommend(&pc(7.9, 4, true));
        // nothing downloaded: the configured name (its "not found" message names it)
        assert_eq!(pick_model(d, "mine.gguf", &plan).0, "mine.gguf");
        std::fs::write(d.join("qwen2.5-1.5b-instruct-q4_k_m.gguf"), "x").unwrap();
        let (f, note) = pick_model(d, "qwen2.5-3b-instruct-q4_k_m.gguf", &plan);
        assert_eq!(f, "qwen2.5-1.5b-instruct-q4_k_m.gguf");
        assert!(note.unwrap().contains("Gemma 4 E2B would suit"));
        std::fs::write(d.join("qwen2.5-3b-instruct-q4_k_m.gguf"), "x").unwrap();
        assert_eq!(pick_model(d, "x", &choose(&pc(7.9, 4, true), false)), ("qwen2.5-3b-instruct-q4_k_m.gguf".into(), None));
        assert_eq!(pick_model(d, "x", &plan).0, "qwen2.5-3b-instruct-q4_k_m.gguf");
        // Gemma counts with her helper, unless she is turned off
        let g = MODELS.iter().find(|m| m.key == GEMMA).unwrap();
        std::fs::write(d.join(g.file), "x").unwrap();
        assert_eq!(pick_model(d, "x", &plan).0, "qwen2.5-3b-instruct-q4_k_m.gguf");
        std::fs::write(d.join(g.extra[0].1), "x").unwrap();
        assert_eq!(pick_model(d, "x", &plan), (g.file.into(), None));
        assert_eq!(pick_model(d, "x", &choose(&pc(7.9, 4, true), false)).0, "qwen2.5-3b-instruct-q4_k_m.gguf");
        std::fs::remove_file(d.join(g.file)).unwrap();
        // the 7B is there but too big for 8 GB: still the 3B
        std::fs::write(d.join(MODELS[3].parts[0]), "x").unwrap();
        std::fs::write(d.join(MODELS[3].parts[1]), "x").unwrap();
        assert_eq!(pick_model(d, "x", &plan).0, "qwen2.5-3b-instruct-q4_k_m.gguf");
        assert_eq!(pick_model(d, "x", &recommend(&pc(16.0, 6, true))).0, MODELS[3].file);
        // a 4 GB PC with only the 3B: it still runs, with a warning
        std::fs::remove_file(d.join("qwen2.5-1.5b-instruct-q4_k_m.gguf")).unwrap();
        let (f, note) = pick_model(d, "x", &recommend(&pc(4.0, 2, true)));
        assert_eq!(f, "qwen2.5-3b-instruct-q4_k_m.gguf");
        assert!(note.unwrap().contains("may be slow"));
        // a model of your own named in settings always wins
        std::fs::write(d.join("mine.gguf"), "x").unwrap();
        assert_eq!(pick_model(d, "mine.gguf", &recommend(&pc(4.0, 2, true))), ("mine.gguf".into(), None));
        assert_eq!(pick_model(d, "mine.gguf", &plan), ("mine.gguf".into(), None));
    }

    #[test]
    fn detects_this_machine() {
        let s = Specs::detect();
        assert!(s.physical_cores >= 1 && s.logical_cores >= s.physical_cores && s.ram_gb > 0.5, "{s:?}");
        assert_eq!(report(&s, &recommend(&s), Path::new(".")).len(), 7 + MODELS.len());
    }
}
