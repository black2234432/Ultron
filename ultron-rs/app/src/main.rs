//! Ultron's window, in Rust (Tauri; the page is shown by WebView2 on Windows, WebKit on a Mac and on Linux): the small top bar and the full dashboard.
//! All the logic lives in `ultron-core`; this file only handles the window, shortcuts and start-up.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use ultron_core::{failsafe, platform, Ultron};

const DEFAULT_SETTINGS: &str = include_str!("../../../config/settings.yaml");
#[cfg(windows)]
const DEFAULT_APPS: &str = include_str!("../../../config/apps.yaml");
#[cfg(target_os = "macos")]
const DEFAULT_APPS: &str = include_str!("../../../config/apps-mac.yaml");
#[cfg(not(any(windows, target_os = "macos")))]
const DEFAULT_APPS: &str = include_str!("../../../config/apps-linux.yaml");
/// tauri.conf.json's identifier: how a running Ultron is found
const IDENTIFIER: &str = "com.ultron.assistant";
const BAR: (f64, f64) = (360.0, 56.0);
/// Face ID: the camera, at the top of the screen
const FACE: (f64, f64) = (300.0, 252.0);

struct State(Arc<Ultron>);

/// Ultron's folder: the one with config\settings.yaml, next to Ultron.exe or above it (development builds).
/// A lone Ultron.exe gets its own config folder with the default settings. On a Mac and on Linux, where programs can't
/// write next to themselves, that is ~/Library/Application Support/Ultron or ~/.local/share/Ultron.
fn find_root() -> PathBuf {
    if let Some(r) = std::env::var_os("ULTRON_ROOT") {
        return PathBuf::from(r);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    for dir in exe.ancestors().skip(1) {
        if dir.join("config").join("settings.yaml").exists() {
            return dir.to_path_buf();
        }
    }
    let root = platform::data_home(&exe);
    let cfg = root.join("config");
    if cfg.join("settings.yaml").exists() {
        return root;
    }
    let _ = std::fs::create_dir_all(&cfg);
    #[cfg(unix)]
    {
        // his memory and the keys of the owner's accounts: nobody else on this computer reads them
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
    }
    let _ = std::fs::write(cfg.join("settings.yaml"), DEFAULT_SETTINGS);
    let _ = std::fs::write(cfg.join("apps.yaml"), DEFAULT_APPS);
    root
}

/// The dashboard is up: what goes wrong from now on is said in the chat, not in a message window.
static STARTED: AtomicBool = AtomicBool::new(false);

/// How to end a program that hangs.
const END_HIM: &str = if cfg!(windows) { "Open the Task Manager (Ctrl + Shift + Esc), end every \"ultron.exe\"" }
    else if cfg!(target_os = "macos") { "Press Option + Command + Esc, force Ultron to quit" }
    else { "End every \"ultron\" in your System Monitor (or type: pkill -9 -x ultron)" };

/// A message window: when Ultron can't start, the owner must see why. (Never during the --check-... runs.)
fn alert(text: &str) {
    eprintln!("[start] {text}");
    if owner_started() {
        failsafe::message(text);
    }
}

/// Started by the owner (or with the computer), not one of the --check-... runs.
fn owner_started() -> bool {
    std::env::args().skip(1).all(|a| a == "--bar" || a == "--full" || a.starts_with("-psn_"))
}

/// An older Ultron that no longer answers keeps this one from opening: offer to end it. False: don't start.
fn clear_the_way(root: &Path) -> bool {
    let failsafe::Other::Frozen(pid) = failsafe::other(IDENTIFIER, 8000) else { return true };
    note(root, &format!("another Ultron (process {pid}) is running and doesn't answer"));
    if !failsafe::ask("Ultron is already running, but he doesn't answer any more.\n\nClose him and start again?") {
        return false;
    }
    if failsafe::end(IDENTIFIER, pid) {
        note(root, "it was closed");
        return true;
    }
    alert(&format!("I wasn't allowed to close him.\n\n{END_HIM}, then start Ultron again."));
    false
}

/// The dashboard is on the screen but its page has stopped (it asks for its data every second): load it again.
fn wake_page(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(6));
        let Some(state) = app.try_state::<State>() else { return };
        if state.0.ui_ready_ms().is_some() && state.0.ui_silent_ms() > 5000 {
            if let Some(w) = window(&app) {
                let _ = w.reload();
            }
        }
    });
}

fn note(root: &Path, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(root.join("data").join("ultron.log")) {
        let _ = writeln!(f, "[start] {} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Without a console (normal start), crashes are written to data\ultron.log; before the dashboard is up, they are shown too.
fn log_panics(root: &Path) {
    let log = root.join("data").join("ultron.log");
    let _ = std::fs::create_dir_all(log.parent().unwrap());
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "[crash] {info}\n{}", std::backtrace::Backtrace::force_capture());
        }
        eprintln!("[crash] {info}");
        if !STARTED.load(Ordering::SeqCst) && std::thread::current().name() == Some("main") {
            let why = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            alert(&format!("Ultron couldn't start.\n\n{why}\n\nThe details are in {}", log.display()));
        }
    }));
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

/// Bring Ultron in front of the other windows. Windows ignores a plain "show" for a window that is already
/// open behind others (or minimized): restore it, put it on top for a moment, give it the keyboard, and in
/// the full dashboard let other windows go on top again afterwards.
fn bring_to_front(app: &AppHandle, core: &Ultron) {
    let Some(w) = window(app) else { return };
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_always_on_top(true);
    let _ = w.set_focus();
    if core.mode() == "full" {
        let _ = w.set_always_on_top(false);
    }
}

/// Full dashboard (whole screen), or centred at the top: the small bar, or the camera of Face ID.
fn set_mode(app: &AppHandle, core: &Ultron, mode: &str) {
    if place(app, mode) {
        core.set_mode(mode);
        bring_to_front(app, core);
    }
}

/// The owner plays and another PC works for Ultron: the small bar, under the game's window and without taking the keyboard.
/// Afterwards the bar is on top again.
fn behind_a_game(app: &AppHandle, core: &Ultron, yes: bool) {
    let Some(w) = window(app) else { return };
    if yes {
        if core.mode() != "bar" {
            let _ = core.call("face_cancel", &[]);
            place(app, "bar");
            core.set_mode("bar");
            run_js(app, "typeof setMode === 'function' && setMode('bar')");
        }
        let _ = w.set_always_on_top(false);
        let _ = w.set_always_on_bottom(true);
    } else {
        let _ = w.set_always_on_bottom(false);
        let _ = w.set_always_on_top(core.mode() != "full");
    }
}

/// The window's size and place for this mode.
fn place(app: &AppHandle, mode: &str) -> bool {
    let Some(w) = window(app) else { return false };
    let Some(m) = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten())
        .or_else(|| w.available_monitors().ok().and_then(|m| m.into_iter().next())) else { return false };
    let _ = w.set_always_on_bottom(false); // (see behind_a_game)
    // Mac and Linux: under the menu bar or the panel, not behind it
    let (pos, size, scale) = if cfg!(windows) { (*m.position(), *m.size(), m.scale_factor()) } else { (m.work_area().position, m.work_area().size, m.scale_factor()) };
    let resize = |s: PhysicalSize<u32>| {
        // GTK never makes a window of a fixed size smaller than 200 points: on Linux it isn't fixed, but may only have this size
        if cfg!(target_os = "linux") {
            let _ = w.set_min_size(None::<PhysicalSize<u32>>);
            let _ = w.set_max_size(None::<PhysicalSize<u32>>);
        }
        let _ = w.set_size(s);
        if cfg!(target_os = "linux") {
            let _ = w.set_min_size(Some(s));
            let _ = w.set_max_size(Some(s));
        }
    };
    // any screen: the whole dashboard fits on a small one and stays readable on a huge one
    let zoom = if mode == "full" { ultron_core::ultron::around::zoom(size.width as f64 / scale, size.height as f64 / scale) } else { 1.0 };
    let _ = w.set_zoom(zoom);
    if mode == "full" {
        let _ = w.set_always_on_top(false);
        let _ = w.set_position(pos);
        resize(size);
    } else {
        let shape = if mode == "face" { FACE } else { BAR };
        let (bw, bh) = ((shape.0 * scale) as u32, (shape.1 * scale) as u32);
        resize(PhysicalSize::new(bw, bh));
        let x = pos.x + (size.width as i32 - bw as i32) / 2;
        let _ = w.set_position(PhysicalPosition::new(x, pos.y + (8.0 * scale) as i32));
        let _ = w.set_always_on_top(true);
    }
    true
}

/// The screen he is on, as `place` sees it.
fn screen(app: &AppHandle) -> Option<(i32, i32, u32, u32, u64)> {
    let m = window(app)?.current_monitor().ok()??;
    Some((m.position().x, m.position().y, m.size().width, m.size().height, (m.scale_factor() * 100.0) as u64))
}
/// Another screen is plugged in, the resolution changes, a tablet is turned: he takes its size. Looked at every 3 seconds.
fn follow_the_screen(app: &AppHandle, core: Arc<Ultron>) {
    let app = app.clone();
    let before = Arc::new(Mutex::new(None));
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let (a, core, before) = (app.clone(), core.clone(), before.clone());
        let look = move || {
            let now = screen(&a);
            let mut last = before.lock().unwrap_or_else(|e| e.into_inner());
            // (behind a game he stays where he is)
            if now.is_none() || *last == now || core.playing() { return }
            if last.is_some() { place(&a, &core.mode()); }
            *last = now;
        };
        if app.run_on_main_thread(look).is_err() { return }
    });
}

/// Closing the window (Alt+F4, the taskbar's "Close window"): the full dashboard shrinks to the small bar at the
/// top of the screen (Ultron keeps listening); closing the bar quits Ultron.
fn on_close(app: &AppHandle, api: &tauri::CloseRequestApi) {
    let Some(state) = app.try_state::<State>() else { return };
    let core = state.0.clone();
    if core.mode() == "bar" {
        return; // the bar: let it close, Ultron quits
    }
    api.prevent_close();
    let _ = core.call("face_cancel", &[]);
    set_mode(app, &core, "bar");
    if let Some(w) = window(app) {
        let _ = w.eval("typeof setMode === 'function' && setMode('bar')");
    }
}

/// Where the window is and how it looks, for `--check-window`.
fn describe(app: &AppHandle, core: &Ultron) -> String {
    let Some(w) = window(app) else { return "no window".into() };
    let pos = w.outer_position().map(|p| format!("{},{}", p.x, p.y)).unwrap_or_else(|e| e.to_string());
    let size = w.outer_size().map(|s| format!("{}x{}", s.width, s.height)).unwrap_or_else(|e| e.to_string());
    let screen = w.current_monitor().ok().flatten()
        .map(|m| format!("{}x{} at {:.2}x", m.size().width, m.size().height, m.scale_factor())).unwrap_or_default();
    format!("mode {}, at {pos}, size {size}, visible {}, minimized {}, on top {}, screen {screen}",
            core.mode(), w.is_visible().unwrap_or(false), w.is_minimized().unwrap_or(false), w.is_always_on_top().unwrap_or(false))
}

/// `Ultron.exe --check-window`: opens the dashboard, closes it (it should shrink to the bar), then closes the bar
/// (Ultron should quit). What happened at each step goes to data\window-check.txt.
fn check_window(app: AppHandle, core: Arc<Ultron>, file: PathBuf) {
    let say = |line: String| {
        println!("{line}");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(f, "{line}");
        }
    };
    let wait = |s: u64| std::thread::sleep(std::time::Duration::from_secs(s));
    wait(8);
    match core.ui_ready_ms() {
        Some(ms) => say(format!("dashboard loaded and talking to Ultron {ms:.0} ms after the start")),
        None => say("the dashboard never talked to Ultron (blocked?)".into()),
    }
    if let Some((page, read, ran)) = core.ui_timing_ms() {
        say(format!("  the web view started and began loading the page at {page:.0} ms, page read at {read:.0} ms, dashboard running at {ran:.0} ms"));
    }
    say(format!("dashboard: {}", describe(&app, &core)));
    wait(3); // (time for a picture of it)
    if let Some(w) = window(&app) {
        let _ = w.close();
    }
    wait(6);
    say(format!("after closing the dashboard: {}", describe(&app, &core)));
    wait(6);
    say("closing the bar (Ultron should quit)".into());
    if let Some(w) = window(&app) {
        let _ = w.close();
    }
    wait(10);
    say("still running 10 s after closing the bar".into());
    std::process::exit(2);
}

/// The laptop Ultron is made for: Intel Core i5 (8th gen), 4 cores / 8 threads, 8 GB, AVX2.
fn laptop() -> ultron_core::specs::Specs {
    ultron_core::specs::Specs { cpu: "Intel Core i5, 8th gen (the owner's laptop)".into(), physical_cores: 4, logical_cores: 8,
                                avx2: true, ram_gb: 7.9, free_ram_gb: 4.0, os: "Windows 10".into() }
}

/// `--sculpt`: one 3D model, timed.
fn sculpt(root: &Path, what: &str, threads: usize, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    use ultron_core::sculptor::{self, Stop, Want};
    let want = if Path::new(what).is_file() { Want::Photo(what.into()) } else { Want::Words(what.into()) };
    if sculptor::refused(what) {
        return Err("I won't make that".into());
    }
    let t = std::time::Instant::now();
    let todo = sculptor::missing(root, matches!(want, Want::Words(_)));
    ultron_core::setup::run(&todo, &Default::default())?;
    say(&format!("downloaded: {} files in {:.0} s", todo.len(), t.elapsed().as_secs_f32()));
    let t = std::time::Instant::now();
    let dir = root.join("data").join("blender").join("models");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mesh = ultron_voice::sculptor::make(&sculptor::dir(root), &want, &dir.join("sculpt.png"), threads, &Stop::default()).map_err(|e| format!("{e:#}"))?;
    std::fs::write(dir.join("sculpt.glb"), mesh.glb()).map_err(|e| e.to_string())?;
    say(&format!("model: {} points, {} faces in {:.0} s, {threads} threads", mesh.points.len(), mesh.faces.len(), t.elapsed().as_secs_f32()));
    say(&format!("saved: {}", dir.join("sculpt.glb").display()));
    Ok(())
}

/// `--picture`, `--video`: one picture or video, timed.
fn paint(root: &Path, words: &str, video: bool, threads: usize, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    use ultron_core::{picture, sculptor, sound};
    if picture::refused(words) {
        return Err("I won't make that".into());
    }
    let want = picture::ask(&format!("make a {} of {words}", if video { "video" } else { "picture" })).ok_or("I don't know what to make")?;
    let (words, heard) = (&want.words[..], video && want.style.sound == Some(true) && !want.style.is_gif());
    let t = std::time::Instant::now();
    let mut todo = picture::missing(root);
    if heard { todo.extend(sound::missing(root)) }
    ultron_core::setup::run(&todo, &Default::default())?;
    say(&format!("downloaded: {} files in {:.0} s", todo.len(), t.elapsed().as_secs_f32()));
    let (t, stop) = (std::time::Instant::now(), sculptor::Stop::default());
    picture::prepare(root, threads, &stop).map_err(|e| format!("{e:#}"))?;
    if heard { sound::prepare(root, threads, &stop).map_err(|e| format!("{e:#}"))? }
    say(&format!("ready: {:.0} s", t.elapsed().as_secs_f32()));
    let t = std::time::Instant::now();
    let out = root.join("data").join(if !video { "check.png" } else if want.style.is_gif() { "check.gif" } else { "check.mp4" });
    let job = picture::Job { dir: &picture::dir(root), sculptor: &sculptor::dir(root), words: &picture::told(words, video), video, seed: 7, start: None,
                             shape: want.style.shape.unwrap_or_default(), seconds: want.style.seconds(), sound: heard.then_some(words), out: &out, threads, stop: &stop };
    ultron_voice::picture::make(&job).map_err(|e| format!("{e:#}"))?;
    say(&format!("saved: {} in {:.0} s, {threads} threads", out.display(), t.elapsed().as_secs_f32()));
    Ok(())
}

fn speed_check(root: &Path, core: &Ultron, started: std::time::Instant, say: &mut dyn FnMut(&str)) {
    use ultron_core::specs;
    let here = specs::Specs::detect();
    say("Ultron speed check");
    say(&format!("this machine: {} ({} cores, {} threads), {:.1} GB", here.cpu, here.physical_cores, here.logical_cores, here.ram_gb));
    let plan = specs::recommend(&laptop());
    // the laptop's settings, never more than this machine has
    let threads = plan.threads.min(here.physical_cores.max(1));
    say(&format!("set up as the laptop: {} with {threads} threads (the laptop: {}), context {}",
                 plan.model.label, plan.threads, plan.context));
    say(&format!("start (settings, data, voice and ears set up): {:.2} s", started.elapsed().as_secs_f64()));
    // typed commands don't need the brain
    for cmd in ["set a timer for 5 minutes", "add objective drink water", "remind me tomorrow at 9 to call mom"] {
        let t = std::time::Instant::now();
        let r = core.call("send_message", &[serde_json::json!(cmd)]).unwrap_or_default();
        say(&format!("command {cmd:?}: {:.0} ms -> {}", t.elapsed().as_secs_f64() * 1000.0,
                     r["reply"].as_str().unwrap_or("").chars().take(60).collect::<String>()));
    }
    let path = root.join("models").join(plan.model.parts[0]);
    if !path.is_file() {
        say(&format!("brain: {} isn't downloaded ({} --setup)", path.display(), platform::COMMAND));
        return;
    }
    let mut sys = sysinfo::System::new().ok();
    let pid = sysinfo::get_current_pid().ok();
    let mut mem = || {
        let (Some(pid), Some(sys)) = (pid, sys.as_mut()) else { return 0.0 };
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        sys.process(pid).map(|p| p.memory() as f64 / 1024f64.powi(3)).unwrap_or(0.0)
    };
    let before = mem();
    let brain = ultron_core::brain::Brain::new(path, Some(threads), plan.context);
    let t = std::time::Instant::now();
    brain.load(Box::new(ultron_brain::load));
    if brain.status() != "ready" {
        say(&format!("brain: didn't load: {}", brain.error().unwrap_or_default()));
        return;
    }
    say(&format!("brain loaded in {:.1} s, memory used {:.2} GB (Ultron in all: {:.2} GB of the laptop's 8)",
                 t.elapsed().as_secs_f64(), mem() - before, mem()));
    let memories = core.store().memories(30);
    let mut total = 0.0;
    let mut wrong = 0;
    let questions = [("en", "Hello Ultron, how are you today?"),
                     ("fr", "Bonjour Ultron, peux-tu me donner une astuce pour mieux dormir ?"),
                     ("en", "Explain in a few sentences why the sky is blue.")];
    let mut history: Vec<Value> = Vec::new();
    for (lang, q) in questions {
        let t = std::time::Instant::now();
        let reply = brain.reply(q, lang, &history, &memories).unwrap_or_else(|e| format!("(error: {e})"));
        let secs = t.elapsed().as_secs_f64();
        total += secs;
        let words = reply.split_whitespace().count();
        let got = language_of(&reply);
        let verdict = if got == lang { "right language" } else { wrong += 1; "WRONG LANGUAGE" };
        say(&format!("answer ({lang}) in {secs:.1} s, {words} words ({:.1} words/s), {verdict}: {}", words as f64 / secs.max(0.01),
                     reply.chars().take(90).collect::<String>().replace('\n', " ")));
        // asked one after the other, as in a real conversation: what was already read is kept
        history.push(serde_json::json!({"role": "user", "text": q}));
        history.push(serde_json::json!({"role": "ultron", "text": reply}));
    }
    say(&format!("average answer: {:.1} s, {} of {} in the right language", total / questions.len() as f64,
                 questions.len() - wrong, questions.len()));
}

/// "fr" or "en" for a whole answer: whichever language's small words it uses more.
fn language_of(text: &str) -> &'static str {
    const FR: &[&str] = &["le", "la", "les", "un", "une", "des", "du", "de", "et", "est", "je", "vous", "pour", "que",
                          "qui", "dans", "pas", "bien", "monsieur", "très", "votre", "avec", "sur", "il", "ce"];
    const EN: &[&str] = &["the", "a", "an", "and", "is", "are", "i", "you", "for", "that", "which", "in", "not", "well",
                          "sir", "very", "your", "with", "on", "it", "this", "of", "to"];
    let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric() && c != '\'').map(|w| w.to_lowercase()).collect();
    let fr = words.iter().filter(|w| FR.contains(&w.as_str())).count();
    let en = words.iter().filter(|w| EN.contains(&w.as_str())).count();
    if fr > en { "fr" } else { "en" }
}

fn run_js(app: &AppHandle, js: &str) {
    if let Some(state) = app.try_state::<State>() {
        bring_to_front(app, &state.0);
    }
    if let Some(w) = window(app) {
        let _ = w.eval(js);
    }
}

/// The dashboard's single door into Rust: `api.method(args...)`.
#[tauri::command]
async fn call(app: AppHandle, state: tauri::State<'_, State>, method: String, args: Vec<Value>) -> Result<Value, String> {
    let core = state.0.clone();
    match method.as_str() {
        "expand" => set_mode(&app, &core, "full"),
        "collapse" => set_mode(&app, &core, "bar"),
        "quit" => app.exit(0),
        _ => {}
    }
    let check = method == "face_check";
    let me = core.clone();
    let r = tauri::async_runtime::spawn_blocking(move || core.call(&method, &args)).await.map_err(|e| e.to_string())?;
    if check && me.mode() != "face" && r.as_ref().is_ok_and(|v| v["ok"] == true) {
        set_mode(&app, &me, "face");
    }
    r
}

/// Linux: before any thread starts, and before the window's own libraries read these.
#[cfg(target_os = "linux")]
fn prepare_linux() {
    ultron_brain::card::reserve();
    let has = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    // SAFETY: the first lines of main: nothing else runs yet
    unsafe {
        // Wayland lets no window choose its place or stay on top: through X11 (every Wayland desktop has it) the small bar can
        if has("DISPLAY") && !has("GDK_BACKEND") { std::env::set_var("GDK_BACKEND", "x11") }
        // NVIDIA's driver shows WebKit's window empty with this way of drawing
        if Path::new("/proc/driver/nvidia").exists() && !has("WEBKIT_DISABLE_DMABUF_RENDERER") { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") }
        // no graphics chip: the web view imitates one, and the window stays black for seconds; drawing with the processor doesn't
        let chip = std::fs::read_dir("/dev/dri").is_ok_and(|d| d.flatten().any(|f| f.file_name().to_string_lossy().starts_with("renderD")));
        if !chip && !has("WEBKIT_SKIA_ENABLE_CPU_RENDERING") { std::env::set_var("WEBKIT_SKIA_ENABLE_CPU_RENDERING", "1") }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    prepare_linux();
    // `ultron --crashed <signal> <log>`: started by an Ultron that the system just stopped, to say so (failsafe.rs)
    if let Some(i) = std::env::args().position(|a| a == "--crashed") {
        let word = |k: usize| std::env::args().nth(i + k).unwrap_or_default();
        return failsafe::message(&format!("Ultron stopped because of an error (signal {}).\n\nStart him again. If it keeps happening, send the file {}", word(1), word(2)));
    }
    // `Ultron.exe --uninstall [--yes]`: Windows' Settings > Apps > Ultron > Uninstall (Ultron-Setup.exe puts him in that list)
    #[cfg(windows)]
    if std::env::args().any(|a| a == "--uninstall") {
        let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
        return ultron_setup::uninstall(&dir, std::env::args().any(|a| a == "--yes"));
    }
    let args: Vec<String> = std::env::args().collect();
    // `Ultron.exe --try-card <model> <threads> <context>`: another Ultron tries the brain on the graphics card (brain/src/card.rs)
    if let Some(i) = args.iter().position(|a| a == "--try-card") {
        let n = |k: usize, or: usize| args.get(i + k).and_then(|v| v.parse().ok()).unwrap_or(or);
        let done = ultron_brain::card::try_here(Path::new(args.get(i + 1).map(String::as_str).unwrap_or("")), n(2, 4), n(3, 2048) as u32);
        if let Err(e) = &done { eprintln!("the card: {e:#}") }
        std::process::exit(done.is_err() as i32);
    }
    let root = find_root();
    log_panics(&root);
    failsafe::watch_crashes(&root.join("data").join("ultron.log"), owner_started());
    if ultron_core::settings::Settings::load(&root).is_ok_and(|s| !s.bool("brain.card", true)) {
        ultron_brain::card::ALLOWED.store(false, Ordering::Relaxed);
    }
    // `Ultron.exe --check-crash`: a crash on purpose, which must end up in data\ultron.log
    if args.iter().any(|a| a == "--check-crash") {
        unsafe { std::ptr::write_volatile(std::hint::black_box(8 as *mut u8), 1) };
    }
    // `Ultron.exe --check`: the health check (this PC, what is installed and missing, what to do) -> data\check.txt
    if args.iter().any(|a| a == "--check") {
        let text = ultron_core::setup::check(&root);
        println!("{text}");
        let _ = std::fs::create_dir_all(root.join("data"));
        let _ = std::fs::write(root.join("data").join("check.txt"), text + "\n");
        return;
    }
    // `Ultron.exe --setup`: download everything missing now, without opening the window -> data\setup.txt
    // (a normal start downloads it too, in the background)
    if args.iter().any(|a| a == "--setup") {
        let file = root.join("data").join("setup.txt");
        let _ = std::fs::create_dir_all(root.join("data"));
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        if let Err(e) = ultron_core::setup::download_now(&root, args.iter().any(|a| a == "--extra-voices"), &mut say) {
            say(&format!("The download stopped: {e}. Run it again to pick up where it stopped."));
            std::process::exit(1);
        }
        return;
    }
    let exe = platform::me();
    let started = std::time::Instant::now();
    if owner_started() && !clear_the_way(&root) {
        return;
    }
    note(&root, &format!("{} {:?} in {}", platform::PROGRAM, &args[1..], root.display()));
    let core = match Ultron::new(&root, &exe) {
        Ok(c) => c,
        Err(e) => panic!("Ultron could not start from {}: {e}", root.display()),
    };
    // `Ultron.exe --check-brain [file.gguf] [threads]`: time the local model and write the result to data\brain-check.txt
    if let Some(i) = args.iter().position(|a| a == "--check-brain") {
        let brain = core.brain();
        let path = args.get(i + 1).map(PathBuf::from).unwrap_or_else(|| brain.path());
        let threads = args.get(i + 2).and_then(|n| n.parse().ok()).unwrap_or(brain.threads());
        let file = root.join("data").join("brain-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        if let Err(e) = ultron_brain::check(&path, threads, brain.context(), &mut say) {
            say(&format!("the brain didn't work: {e:#}"));
        }
        return;
    }
    // `Ultron.exe --check-hands <program>`: writes in a text program that is open in front (never saves it), to see if he can use this PC
    if let Some(i) = args.iter().position(|a| a == "--check-hands") {
        let done = ultron_core::hands::try_out(args.get(i + 1).map(String::as_str).unwrap_or(""), &mut |line| println!("{line}"))
            .and_then(|_| ultron_core::show::try_watch(&mut |line| println!("{line}")));
        if let Err(e) = &done { println!("it didn't work: {e}") }
        std::process::exit(done.is_err() as i32);
    }
    // `Ultron.exe --check-specs`: what this PC has, the brain that fits it best, and the one in use (data\specs-check.txt)
    if args.iter().any(|a| a == "--check-specs") {
        let s = ultron_core::specs::Specs::detect();
        let plan = ultron_core::specs::recommend(&s);
        let mut lines = ultron_core::specs::report(&s, &plan, &root.join("models"));
        lines.push(format!("in use: {}", core.specs()["using"].as_str().unwrap_or("")));
        if let Some(n) = core.specs()["note"].as_str() {
            lines.push(format!("note: {n}"));
        }
        let text = lines.join("\n");
        println!("{text}");
        let _ = std::fs::create_dir_all(root.join("data"));
        let _ = std::fs::write(root.join("data").join("specs-check.txt"), text + "\n");
        return;
    }
    // `Ultron.exe --check-speed`: how fast Ultron is, set up as on the owner's laptop (4 cores, 8 GB: the brain, threads
    // and context the spec detector picks for it) -> data\speed-check.txt
    if args.iter().any(|a| a == "--check-speed") {
        let file = root.join("data").join("speed-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        speed_check(&root, &core, started, &mut say);
        return;
    }
    // `Ultron.exe --check-voice`: say a sentence in each voice, time it, save data\voice-en.wav and voice-fr.wav
    if args.iter().any(|a| a == "--check-voice") {
        let file = root.join("data").join("voice-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        let voice = core.voice();
        if let Err(e) = ultron_voice::check(&voice.models(), &voice.settings, &voice.french, &root.join("data"), &mut say) {
            say(&format!("the voice didn't work: {e:#}"));
        }
        return;
    }
    // `Ultron.exe --sculpt "red dragon"` (or a photo): makes one 3D model without the dashboard, after downloading what is
    // missing -> data\blender\models, and data\sculpt-check.txt
    if let Some(i) = args.iter().position(|a| a == "--sculpt") {
        let what = args.get(i + 1).cloned().unwrap_or_else(|| "red dragon".into());
        let file = root.join("data").join("sculpt-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        if let Err(e) = sculpt(&root, &what, core.brain().threads(), &mut say) {
            say(&format!("no model: {e}"));
        }
        return;
    }
    // `Ultron.exe --picture "a red dragon"`, `--video "a horse running for 10 seconds with sound"`: the same for the painter ->
    // data\check.png, .mp4 or .gif, and data\picture-check.txt
    if let Some(i) = args.iter().position(|a| a == "--picture" || a == "--video") {
        let file = root.join("data").join("picture-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = std::io::Write::write_all(&mut f, format!("{line}\r\n").as_bytes());
            }
        };
        let words = args.get(i + 1).map_or("a red dragon", String::as_str);
        if let Err(e) = paint(&root, words, args[i] == "--video", core.brain().threads(), &mut say) {
            say(&format!("no picture: {e}"));
        }
        return;
    }
    // `Ultron.exe --voice-test [--pitch 0.78] [--metal 0.5] [--lang fr] [--text "..."] [--clean] [--compare] [--no-play]`:
    // hear the voice with other settings without starting Ultron (samples in data\voice_samples)
    if args.iter().any(|a| a == "--voice-test") {
        let voice = core.voice();
        let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
        let num = |flag: &str, d: f32| value(flag).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        // a value given here is tried on both voices; the rest come from settings.yaml (French has its own)
        let with_flags = |s: ultron_core::voice::Settings| ultron_core::voice::Settings {
            pitch: num("--pitch", s.pitch), speed: num("--speed", s.speed), bass: num("--bass", s.bass),
            metal: num("--metal", s.metal), reverb: num("--reverb", s.reverb), volume: num("--volume", s.volume),
        };
        let t = ultron_voice::Tune {
            settings: with_flags(voice.settings),
            french: with_flags(voice.french),
            lang: value("--lang").filter(|l| ["en", "fr", "both"].contains(&l.as_str())).unwrap_or_else(|| "both".into()),
            text: value("--text"),
            clean: args.iter().any(|a| a == "--clean"),
            compare: args.iter().any(|a| a == "--compare"),
            play: !args.iter().any(|a| a == "--no-play"),
        };
        // no console in the release .exe: what it says also goes to data\voice-test.txt
        let file = root.join("data").join("voice-test.txt");
        let _ = std::fs::create_dir_all(root.join("data"));
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        if let Err(e) = ultron_voice::tune(&root.join("models").join("voices"), &voice.models(), &t,
                                           &root.join("data").join("voice_samples"), &mut say) {
            say(&format!("the voice test didn't work: {e:#}"));
        }
        return;
    }
    // `Ultron.exe --check-face`: the cameras of this PC, one picture from the one in use, and how fast Face ID's models are
    // (data\face-check.txt; the picture isn't kept)
    if args.iter().any(|a| a == "--check-face") {
        let file = root.join("data").join("face-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        let camera = core.settings_get()["camera"].as_str().unwrap_or("").to_string();
        if let Err(e) = ultron_voice::face::check(&root, &camera, &mut say) {
            say(&format!("Face ID: {e:#}"));
        }
        return;
    }
    // `Ultron.exe --check-ears [seconds]`: load Whisper, the "Ultron" spotter and voice ID, time them on a sentence
    // said by Ultron's voice, then record you (5 s by default) and write what was understood to data\ears-check.txt
    if let Some(i) = args.iter().position(|a| a == "--check-ears") {
        let seconds = args.get(i + 1).and_then(|n| n.parse().ok()).unwrap_or(5.0);
        let file = root.join("data").join("ears-check.txt");
        let _ = std::fs::write(&file, "");
        let mut say = |line: &str| {
            println!("{line}");
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&file) {
                let _ = writeln!(f, "{line}");
            }
        };
        let listener = core.listener();
        if let Err(e) = ultron_voice::ears::check(&root, &listener.cfg, listener.device.clone(), &core.voice().models(), seconds, &mut say) {
            say(&format!("the ears didn't work: {e:#}"));
        }
        return;
    }
    // the local model (models\*.gguf), run by llama.cpp; it loads in the background once the window is up
    core.brain().set_loader(Box::new(ultron_brain::load));
    core.brain().set_waker(ultron_brain::load);
    // 3D models from words and photos (models\sculptor, downloaded the first time, when the owner says yes)
    core.set_sculptor(Arc::new(ultron_voice::sculptor::make));
    core.set_artist(Arc::new(ultron_voice::sculptor::Painter));
    // pictures and videos from words (models\pictures, downloaded the first time, when the owner says yes)
    core.set_easel(Arc::new(ultron_voice::picture::make));
    // the deep voice (models\voices\*.onnx: Piper, espeak-ng and ONNX Runtime inside the program)
    core.voice().set_loader(Box::new(ultron_voice::load));
    // the ears: the microphone (listen.device), Whisper (models\whisper), "Ultron" (models\wake), voice ID (models\voiceid)
    let mic: Arc<dyn ultron_core::listen::Mic> = Arc::new(ultron_voice::mic::Microphone { device: core.listener().device.clone() });
    core.listener().set_parts(mic.clone(), ultron_voice::ears::whisper_loader());
    let wake_threads = core.gate().wake_cfg["threads"].as_u64().unwrap_or(1).max(1) as usize;
    core.gate().set_parts(ultron_voice::ears::guard_parts(&root, mic, wake_threads));
    // Face ID: the camera and the models (models\faceid); what they see never leaves this PC, and no picture is kept
    core.set_face_parts(ultron_voice::face::parts(&root));
    // (on a Mac, Control + Space changes the keyboard's language: Option instead)
    let key = if cfg!(target_os = "macos") { Modifiers::ALT } else { Modifiers::CONTROL };
    let talk = Shortcut::new(Some(key | Modifiers::SHIFT), Code::Space);
    let open = Shortcut::new(Some(key), Code::Space);

    // a double-click opens the whole dashboard; the start with Windows (--bar) stays small, at the top of the screen
    let checking = args.iter().any(|a| a == "--check-window");
    let full = !args.iter().any(|a| a == "--bar");
    if cfg!(windows) && exe.to_string_lossy().to_lowercase().contains("\\appdata\\local\\temp\\") {
        alert("Ultron is running from inside the .zip file, so he would forget everything.\n\nClose him, unzip the download into a folder such as C:\\Ultron, and start ultron.exe there.");
    }
    if cfg!(target_os = "macos") && (exe.starts_with("/Volumes") || exe.to_string_lossy().contains("/AppTranslocation/")) {
        alert("Ultron isn't installed yet.\n\nClose him, drag Ultron into the Applications folder, and open him from there.");
    }
    if let Err(e) = tauri::webview_version() {
        note(&root, &format!("no WebView2: {e}"));
        if !cfg!(windows) {
            alert(&format!("Ultron can't show his dashboard: the system's web engine is missing ({e})."));
            return;
        }
        alert("Ultron needs Microsoft's WebView2 Runtime to show his dashboard, and this PC doesn't have it.\n\nInstall it (free) from the page that opens now, then start Ultron again.");
        core.open_page("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
        return;
    }
    // nothing on the screen after a long wait: say so (another Ultron that hangs, a blocked page...)
    {
        let (core, root) = (core.clone(), root.clone());
        std::thread::spawn(move || {
            let ready = |seconds: u64| (0..seconds).any(|_| {
                std::thread::sleep(std::time::Duration::from_secs(1));
                core.ui_ready_ms().is_some_and(|ms| {
                    STARTED.store(true, Ordering::SeqCst);
                    note(&root, &format!("dashboard ready after {ms:.0} ms"));
                    true
                })
            });
            if ready(60) {
                return;
            }
            note(&root, "no dashboard after 60 s");
            // the message stays open until it is read: keep looking meanwhile
            let text = format!("Ultron started, but his dashboard doesn't appear.\n\n{END_HIM}, and start him again. \
                If it happens again, send the file {}", root.join("data").join("ultron.log").display());
            std::thread::spawn(move || alert(&text));
            ready(3600);
        });
    }

    tauri::Builder::default()
        // a second start (run while Ultron already runs with Windows) just opens the dashboard
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(state) = app.try_state::<State>() {
                // Face ID on and closed: the page asks for the face first (hotkey, below)
                if !state.0.face_needed() {
                    set_mode(app, &state.0.clone(), "full");
                }
            }
            wake_page(app);
            run_js(app, "window.ultron && window.ultron.hotkey()");
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(move |app, sc, ev| {
            if ev.state() != ShortcutState::Pressed {
                return;
            }
            if *sc == open {
                run_js(app, "window.ultron && window.ultron.hotkey()");
            } else if *sc == talk {
                run_js(app, "window.ultron && window.ultron.listen()");
            }
        }).build())
        .manage(State(core.clone()))
        .invoke_handler(tauri::generate_handler![call])
        .on_window_event(|w, ev| if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
            on_close(w.app_handle(), api);
        })
        .setup(move |app| {
            // "Ultron" heard, or an unknown voice: tell the dashboard right away (window.ultron.wake / .intruder)
            let handle = app.handle().clone();
            core.set_notifier(Box::new(move |name, payload| {
                if let Some(w) = window(&handle) {
                    let _ = w.eval(format!("window.ultron && window.ultron.{name}({payload})"));
                }
            }));
            // a screenshot hides Ultron for a moment, so the picture shows what's behind it
            let handle = app.handle().clone();
            core.set_window_hider(Box::new(move |hide| {
                if let Some(w) = window(&handle) {
                    let _ = if hide { w.hide() } else { w.show() };
                }
            }));
            // a game starts: he leaves, at once, whatever is still running in him
            let handle = app.handle().clone();
            core.set_quitter(Box::new(move || {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    failsafe::vanish();
                });
                handle.exit(0);
            }));
            // a game starts and another PC can work for him: he stays, tiny and behind it
            let (handle, me) = (app.handle().clone(), Arc::downgrade(&core));
            core.set_small(Box::new(move |yes| if let Some(core) = me.upgrade() { behind_a_game(&handle, &core, yes) }));
            // the training window: the system's own dialog to choose files or a folder
            {
                let handle = app.handle().clone();
                core.set_picker(Box::new(move |folder| {
                    let d = rfd::FileDialog::new().set_title("What should Ultron learn from?");
                    let d = match window(&handle) { Some(w) => d.set_parent(&w), None => d };
                    if folder { d.pick_folder().into_iter().collect() } else { d.pick_files().unwrap_or_default() }
                }));
                let handle = app.handle().clone();
                core.set_photo_picker(Box::new(move || {
                    let d = rfd::FileDialog::new().set_title("Which photo shall I make in 3D?").add_filter("Photos", &["png", "jpg", "jpeg", "webp", "bmp"]);
                    let d = match window(&handle) { Some(w) => d.set_parent(&w), None => d };
                    d.pick_file()
                }));
            }
            core.start_background();
            // Mac and Linux: a sign of life from this thread, so a second start knows whether this Ultron still answers
            #[cfg(unix)]
            {
                failsafe::alive(IDENTIFIER);
                let handle = app.handle().clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(failsafe::BEAT);
                    if handle.run_on_main_thread(|| failsafe::alive(IDENTIFIER)).is_err() { return }
                });
            }
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Ultron")
                .inner_size(BAR.0, BAR.1)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .resizable(cfg!(target_os = "linux")) // (see set_mode)
                .visible(false)
                .build()?;
            set_mode(app.handle(), &core, if !full { "bar" } else if core.face_needed() { "face" } else { "full" });
            if let Some(w) = window(app.handle()) {
                w.show()?;
            }
            if !checking { follow_the_screen(app.handle(), core.clone()); }
            if checking {
                let file = root.join("data").join("window-check.txt");
                let _ = std::fs::write(&file, "");
                let (handle, core) = (app.handle().clone(), core.clone());
                std::thread::spawn(move || check_window(handle, core, file));
            }
            for sc in [open, talk] {
                if let Err(e) = app.global_shortcut().register(sc) {
                    eprintln!("[hotkey] {sc:?} not available: {e}");
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Ultron's window failed to start")
        .run(|_app, _event| {
            if let tauri::RunEvent::Exit = _event { failsafe::leave_quietly(); }
            // Mac: his icon in the Dock was clicked while he runs
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                if let Some(state) = _app.try_state::<State>().filter(|s| !s.0.face_needed()) {
                    set_mode(_app, &state.0.clone(), "full");
                }
                run_js(_app, "window.ultron && window.ultron.hotkey()");
            }
        });
}
