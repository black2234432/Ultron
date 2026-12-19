//! What this PC can run: memory, processor cores, AVX2, then the brain (and ears) that fit it best.
//!
//! The tiers keep a safe margin for Windows, the dashboard and the voice: a model needs about three
//! times its file size in total memory to stay fast with everything else open.
use serde_json::{json, Value};
use std::path::Path;

/// One brain Ultron knows how to download (scripts\download_models.py has the same list).
#[derive(Debug, PartialEq)]
pub struct Model {
    pub key: &'static str,
    pub label: &'static str,
    /// the file to load (for a model in parts: its first part; llama.cpp finds the others next to it)
    pub file: &'static str,
    pub repo: &'static str,
    /// every file to download
    pub parts: &'static [&'static str],
    /// file size on disk, in GB
    pub size_gb: f64,
    /// total memory it needs to run comfortably, in GB
    pub min_ram_gb: f64,
    /// real processor cores it needs to answer at a talking pace
    pub min_cores: usize,
}

/// From the lightest to the smartest.
pub const MODELS: &[Model] = &[
    Model { key: "1.5b", label: "Qwen2.5 1.5B", file: "qwen2.5-1.5b-instruct-q4_k_m.gguf", repo: "Qwen/Qwen2.5-1.5B-Instruct-GGUF",
            parts: &["qwen2.5-1.5b-instruct-q4_k_m.gguf"], size_gb: 1.1, min_ram_gb: 0.0, min_cores: 0 },
    Model { key: "3b", label: "Qwen2.5 3B", file: "qwen2.5-3b-instruct-q4_k_m.gguf", repo: "Qwen/Qwen2.5-3B-Instruct-GGUF",
            parts: &["qwen2.5-3b-instruct-q4_k_m.gguf"], size_gb: 2.1, min_ram_gb: 6.0, min_cores: 2 },
    Model { key: "7b", label: "Qwen2.5 7B", file: "qwen2.5-7b-instruct-q4_k_m-00001-of-00002.gguf", repo: "Qwen/Qwen2.5-7B-Instruct-GGUF",
            parts: &["qwen2.5-7b-instruct-q4_k_m-00001-of-00002.gguf", "qwen2.5-7b-instruct-q4_k_m-00002-of-00002.gguf"],
            size_gb: 4.7, min_ram_gb: 14.0, min_cores: 6 },
];

#[derive(Clone, Debug, PartialEq)]
pub struct Specs {
    pub cpu: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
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

fn has_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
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
    let ram = s.ram_gb.round(); // "7.9 GB" in Windows is an 8 GB laptop
    let model = if !s.avx2 {
        &MODELS[0]
    } else {
        MODELS.iter().rev().find(|m| ram >= m.min_ram_gb && s.physical_cores >= m.min_cores).unwrap_or(&MODELS[0])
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
            Some(b) if ram >= b.min_ram_gb => format!(" ({} would need {} cores to answer quickly)", b.label, b.min_cores),
            _ => String::new(),
        };
        format!("{ram:.0} GB of memory and {} cores: {} fits with room for everything else{limit}", s.physical_cores, model.label)
    };
    Plan { model, threads, context, whisper, why }
}

fn downloaded(models_dir: &Path, m: &Model) -> bool {
    m.parts.iter().all(|p| models_dir.join(p).is_file())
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
        let note = (m.key != plan.model.key).then(|| format!(
            "{} would suit this PC better: python scripts\\download_models.py --auto", plan.model.label));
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

/// The report of `ultron.exe --check-specs`.
pub fn report(s: &Specs, plan: &Plan, models_dir: &Path) -> Vec<String> {
    let mut out = vec![
        format!("processor: {} ({} cores, {} threads, AVX2 {})", s.cpu, s.physical_cores, s.logical_cores, if s.avx2 { "yes" } else { "no" }),
        format!("memory: {:.1} GB ({:.1} GB free now)", s.ram_gb, s.free_ram_gb),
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
        assert_eq!((p.model.key, p.threads, p.context, p.whisper), ("3b", 4, 2048, "small"));
        assert_eq!(recommend(&pc(4.0, 2, true)).model.key, "1.5b");
        assert_eq!(recommend(&pc(4.0, 2, true)).whisper, "base");
        assert_eq!(recommend(&pc(16.0, 6, true)).model.key, "7b");
        assert_eq!(recommend(&pc(16.0, 6, true)).context, 4096);
        assert_eq!(recommend(&pc(32.0, 16, true)).threads, 8);
        assert_eq!(recommend(&pc(32.0, 8, false)).model.key, "1.5b");
        // lots of memory but only 2 cores (GitHub's machine): the 7B would be too slow
        let p = recommend(&pc(16.0, 2, true));
        assert_eq!((p.model.key, p.whisper), ("3b", "base"));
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
        assert!(note.unwrap().contains("Qwen2.5 3B would suit"));
        std::fs::write(d.join("qwen2.5-3b-instruct-q4_k_m.gguf"), "x").unwrap();
        assert_eq!(pick_model(d, "x", &plan), ("qwen2.5-3b-instruct-q4_k_m.gguf".into(), None));
        // the 7B is there but too big for 8 GB: still the 3B
        std::fs::write(d.join(MODELS[2].parts[0]), "x").unwrap();
        std::fs::write(d.join(MODELS[2].parts[1]), "x").unwrap();
        assert_eq!(pick_model(d, "x", &plan).0, "qwen2.5-3b-instruct-q4_k_m.gguf");
        assert_eq!(pick_model(d, "x", &recommend(&pc(16.0, 6, true))).0, MODELS[2].file);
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
        assert_eq!(report(&s, &recommend(&s), Path::new(".")).len(), 6 + MODELS.len());
    }
}
