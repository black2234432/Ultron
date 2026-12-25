//! One ONNX Runtime for the whole program (the voices, the wake word, voice ID and Whisper share it).
use anyhow::anyhow;
use ort::session::Session;
use std::path::Path;
use std::sync::OnceLock;

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

fn env() -> anyhow::Result<&'static ort::environment::Environment> {
    ENV.get_or_init(|| ort::init().with_name("ultron").build().map_err(|e| e.to_string()))
        .as_ref().map_err(|e| anyhow!("ONNX Runtime didn't start: {e}"))
}

/// Loads a model to run on `threads` processor threads.
pub fn session(path: &Path, threads: usize) -> anyhow::Result<Session> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Session::builder(env()?).map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(threads.max(1)).map_err(|e| anyhow!("{e}"))?
        .commit_from_file(path).map_err(|e| anyhow!("couldn't read {name}: {e}"))
}

/// The same, for a large model: gives memory back as soon as it can, instead of keeping it to go a little faster.
pub fn lean(path: &Path, threads: usize) -> anyhow::Result<Session> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Session::builder(env()?).map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(threads.max(1)).map_err(|e| anyhow!("{e}"))?
        .with_memory_pattern(false).map_err(|e| anyhow!("{e}"))?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()]).map_err(|e| anyhow!("{e}"))?
        .commit_from_file(path).map_err(|e| anyhow!("couldn't read {name}: {e}"))
}
