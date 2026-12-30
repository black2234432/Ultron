//! A graphics card with memory of its own can run the brain several times quicker than the processor, or crash it (an old
//! driver). So the first time, another Ultron tries it (`ultron.exe --try-card`): if that one crashes, hangs, answers wrongly
//! or isn't clearly quicker, the brain stays on the processor. What was found is kept next to the model (`<name>.card`).
//! Windows and Linux: llama.cpp's Vulkan part (the feature "card"). Mac: its Metal part, always there.
use crate::Llama;
use anyhow::Context as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use ultron_core::brain::{Brain, Engine, Gen, CHAT};
use ultron_core::specs;

const BUILT: bool = cfg!(any(feature = "card", target_os = "macos"));
/// `brain: {card: false}` in settings.yaml: never.
pub static ALLOWED: AtomicBool = AtomicBool::new(true);
/// In the Ultron that tries the card.
static TRYING: AtomicBool = AtomicBool::new(false);
/// How much quicker than the processor it must be.
const WORTH: f64 = 0.8;
/// Stopped this many times in a row in the middle of an answer: not on this card any more.
const STRIKES: u64 = 2;

fn read(notes: &Path) -> Value {
    std::fs::read_to_string(notes).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}
fn write(notes: &Path, v: &Value) {
    let _ = std::fs::write(notes, v.to_string());
}

/// What the notes say for this card: Some(use it?), None: not tried yet.
fn known(v: &Value, card: &str) -> Option<bool> {
    (v["card"] == card).then(|| v["use"] == true && v["strikes"].as_u64().unwrap_or(0) < STRIKES)
}

/// The result of a try, in seconds: (on the card, on the processor), None: it crashed, hung or answered wrongly.
fn verdict(card: &str, tried: Option<(f64, f64)>) -> Value {
    match tried {
        Some((there, here)) => json!({"card": card, "use": there < here * WORTH, "card_seconds": there, "processor_seconds": here}),
        None => json!({"card": card, "use": false}),
    }
}

/// Must this model run on the card? Tries it if nobody knows (a minute or two, once).
pub fn wanted(model: &Path, threads: usize, ctx: u32) -> Option<PathBuf> {
    if !BUILT || !ALLOWED.load(Ordering::Relaxed) || TRYING.load(Ordering::Relaxed) { return None }
    let card = specs::card().filter(|c| specs::vulkan() && fits(model, c.gb))?;
    let notes = specs::card_notes(model);
    let good = known(&read(&notes), &card.name).unwrap_or_else(|| {
        eprintln!("[brain] trying the graphics card {}", card.name);
        let v = verdict(&card.name, try_apart(model, threads, ctx));
        eprintln!("[brain] graphics card: {v}");
        write(&notes, &v);
        v["use"] == true
    });
    good.then_some(notes)
}

/// The model, and some room for the conversation and the screen.
fn fits(model: &Path, gb: f64) -> bool {
    std::fs::metadata(model).is_ok_and(|m| m.len() as f64 / 1024f64.powi(3) + 0.6 <= gb)
}

fn try_apart(model: &Path, threads: usize, ctx: u32) -> Option<(f64, f64)> {
    let out = model.with_extension("trying");
    let _ = std::fs::remove_file(&out);
    let mut child = std::process::Command::new(std::env::current_exe().ok()?).env_remove("GGML_DISABLE_VULKAN").arg("--try-card").arg(model).arg(threads.to_string()).arg(ctx.to_string()).spawn().ok()?;
    ultron_core::platform::helper(child.id());
    let start = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if start.elapsed() < Duration::from_secs(180) => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let v = read(&out);
    let _ = std::fs::remove_file(&out);
    done.then(|| Some((v["card"].as_f64()?, v["processor"].as_f64()?))).flatten()
}

/// `ultron.exe --try-card <model> <threads> <context>`: times both and writes `<model>.trying`.
pub fn try_here(model: &Path, threads: usize, ctx: u32) -> anyhow::Result<()> {
    TRYING.store(true, Ordering::Relaxed);
    switch(true);
    let time = |on_card: bool| -> anyhow::Result<f64> {
        let mut b = crate::load_on(model, threads, ctx, on_card)?;
        let ask = |b: &mut Llama, q: &str, n: u32| b.chat(&Brain::messages(q, "en", &[], &[], &chrono::Local::now()), &Gen { max_tokens: n, temperature: 0.01, ..CHAT });
        // the first answer also prepares the card
        let a = ask(&mut b, "What is the capital of France?", 24)?;
        anyhow::ensure!(a.to_lowercase().contains("paris"), "a wrong answer: {a}");
        b.forget();
        let t = Instant::now();
        ask(&mut b, "Explain in a few sentences why the sky is blue.", 48)?;
        Ok(t.elapsed().as_secs_f64())
    };
    let v = json!({"card": time(true)?, "processor": time(false)?});
    std::fs::write(model.with_extension("trying"), v.to_string()).context("writing the result")
}

/// Before llama.cpp starts: with its graphics part or not. Off, it never looks for a card (nor for Vulkan, which a PC may not have).
pub fn switch(on: bool) {
    if cfg!(feature = "card") && !on {
        #[cfg(windows)]
        {
            // std::env::set_var isn't seen by C's getenv on Windows
            extern "C" { fn _putenv_s(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> i32; }
            // SAFETY: two C strings that live for ever; it copies them
            unsafe { _putenv_s(c"GGML_DISABLE_VULKAN".as_ptr(), c"1".as_ptr()) };
        }
        #[cfg(not(windows))]
        match PLACE.load(Ordering::Acquire) {
            p if p.is_null() => std::env::set_var("GGML_DISABLE_VULKAN", "1"),
            // SAFETY: `reserve`'s string, which lives for ever; whoever reads it meanwhile sees the old name or the new one
            p => unsafe { std::sync::atomic::AtomicU8::from_ptr(p).store(b'G', Ordering::Release) },
        }
    }
}

#[cfg(not(windows))]
static PLACE: std::sync::atomic::AtomicPtr<u8> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// The first thing the program does: a place for the variable that `switch` may need later. To add one while other threads run makes the
/// C library move the whole list and give the old one back, and whoever reads a variable at that moment crashes. (With another first
/// letter it says nothing to anybody.)
pub fn reserve() {
    #[cfg(not(windows))]
    if cfg!(feature = "card") && std::env::var_os("GGML_DISABLE_VULKAN").is_none() {
        extern "C" { fn putenv(line: *mut std::ffi::c_char) -> i32; }
        let line = Box::leak(Box::new(*b"-GML_DISABLE_VULKAN=1\0")).as_mut_ptr();
        // SAFETY: a C string that lives for ever and stays the list's own; nothing else runs yet
        if unsafe { putenv(line.cast()) } == 0 { PLACE.store(line, Ordering::Release) }
    }
}

/// The card, as llama.cpp numbers it: the one with the most memory, never the processor's own graphics.
pub fn device() -> Option<usize> {
    use llama_cpp_2::LlamaBackendDeviceType::Gpu;
    llama_cpp_2::list_llama_ggml_backend_devices().into_iter().filter(|d| d.device_type == Gpu).max_by_key(|d| d.memory_total).map(|d| d.index)
}

/// Written down before each answer and taken back after: a driver that crashes Ultron twice in a row isn't used a third time.
pub fn answering(notes: &Path, now: bool) {
    let mut v = read(notes);
    if v.is_object() {
        v["strikes"] = json!(if now { v["strikes"].as_u64().unwrap_or(0) + 1 } else { 0 });
        write(notes, &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(all(unix, feature = "card"))]
    fn vulkan_is_switched_off_without_moving_the_list_of_variables() {
        extern "C" { static environ: *const *const std::ffi::c_char; }
        if std::env::var_os("GGML_DISABLE_VULKAN").is_some() { return }
        reserve();
        assert!(std::env::var_os("GGML_DISABLE_VULKAN").is_none());
        // SAFETY: only the address is looked at
        let before = unsafe { environ };
        switch(false);
        assert_eq!(std::env::var("GGML_DISABLE_VULKAN").as_deref(), Ok("1"));
        assert_eq!(before, unsafe { environ });
    }

    #[test]
    fn only_a_card_that_is_quicker_and_works() {
        let v = verdict("GTX", Some((4.0, 12.0)));
        assert_eq!((known(&v, "GTX"), known(&v, "another"), known(&Value::Null, "GTX")), (Some(true), None, None));
        assert_eq!(known(&verdict("GTX", Some((9.9, 12.0))), "GTX"), Some(false));
        assert_eq!(known(&verdict("GTX", None), "GTX"), Some(false));
        // two answers in a row that never ended
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("m.card");
        write(&f, &v);
        answering(&f, true);
        assert_eq!(known(&read(&f), "GTX"), Some(true));
        answering(&f, true);
        assert_eq!(known(&read(&f), "GTX"), Some(false));
        answering(&f, false);
        assert_eq!(known(&read(&f), "GTX"), Some(true));
        std::fs::write(d.path().join("m.gguf"), "x").unwrap();
        assert!(fits(&d.path().join("m.gguf"), 2.0) && !fits(&d.path().join("m.gguf"), 0.5) && !fits(&d.path().join("no"), 9.0));
    }
}
