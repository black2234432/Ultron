//! Ultron's window, in Rust (Tauri + WebView2): the small top bar and the full dashboard.
//! All the logic lives in `ultron-core`; this file only handles the window, shortcuts and start-up.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use ultron_core::Ultron;

const BRIDGE: &str = include_str!("bridge.js");
const DEFAULT_SETTINGS: &str = include_str!("../../../config/settings.yaml");
const DEFAULT_APPS: &str = include_str!("../../../config/apps.yaml");
const BAR: (f64, f64) = (360.0, 56.0);

struct State(Arc<Ultron>);

/// Ultron's folder: the one with config\settings.yaml, next to Ultron.exe or above it (development builds).
/// A lone Ultron.exe gets its own config folder with the default settings.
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
    let root = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let cfg = root.join("config");
    let _ = std::fs::create_dir_all(&cfg);
    let _ = std::fs::write(cfg.join("settings.yaml"), DEFAULT_SETTINGS);
    let _ = std::fs::write(cfg.join("apps.yaml"), DEFAULT_APPS);
    root
}

/// Without a console (normal start), crashes are written to data\ultron.log.
fn log_panics(root: &Path) {
    let log = root.join("data").join("ultron.log");
    let _ = std::fs::create_dir_all(log.parent().unwrap());
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = writeln!(f, "[crash] {info}\n{}", std::backtrace::Backtrace::force_capture());
        }
        eprintln!("[crash] {info}");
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

/// Full dashboard (whole screen) or the small bar centred at the top.
fn set_mode(app: &AppHandle, core: &Ultron, full: bool) {
    let Some(w) = window(app) else { return };
    let Some(m) = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten()) else { return };
    let (pos, size, scale) = (*m.position(), *m.size(), m.scale_factor());
    if full {
        let _ = w.set_always_on_top(false);
        let _ = w.set_position(pos);
        let _ = w.set_size(size);
    } else {
        let (bw, bh) = ((BAR.0 * scale) as u32, (BAR.1 * scale) as u32);
        let _ = w.set_size(PhysicalSize::new(bw, bh));
        let x = pos.x + (size.width as i32 - bw as i32) / 2;
        let _ = w.set_position(PhysicalPosition::new(x, pos.y + (8.0 * scale) as i32));
        let _ = w.set_always_on_top(true);
    }
    core.set_mode(if full { "full" } else { "bar" });
    bring_to_front(app, core);
}

/// Closing the window (Alt+F4, the taskbar's "Close window"): the full dashboard shrinks to the small bar at the
/// top of the screen (Ultron keeps listening); closing the bar quits Ultron.
fn on_close(app: &AppHandle, api: &tauri::CloseRequestApi) {
    let Some(state) = app.try_state::<State>() else { return };
    let core = state.0.clone();
    if core.mode() != "full" {
        return; // the bar: let it close, Ultron quits
    }
    api.prevent_close();
    set_mode(app, &core, false);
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
    say(format!("dashboard: {}", describe(&app, &core)));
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
        "expand" => set_mode(&app, &core, true),
        "collapse" => set_mode(&app, &core, false),
        "quit" => app.exit(0),
        _ => {}
    }
    tauri::async_runtime::spawn_blocking(move || core.call(&method, &args)).await.map_err(|e| e.to_string())?
}

fn main() {
    let root = find_root();
    log_panics(&root);
    let args: Vec<String> = std::env::args().collect();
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
        if let Err(e) = ultron_core::setup::download_now(&root, &mut say) {
            say(&format!("The download stopped: {e}. Run it again to pick up where it stopped."));
            std::process::exit(1);
        }
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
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
        if let Err(e) = ultron_voice::check(&voice.models(), &voice.settings, &root.join("data"), &mut say) {
            say(&format!("the voice didn't work: {e:#}"));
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
    // the deep voice (models\voices\*.onnx: Piper, espeak-ng and ONNX Runtime inside the program)
    core.voice().set_loader(Box::new(ultron_voice::load));
    // the ears: the microphone (listen.device), Whisper (models\whisper), "Ultron" (models\wake), voice ID (models\voiceid)
    let mic: Arc<dyn ultron_core::listen::Mic> = Arc::new(ultron_voice::mic::Microphone { device: core.listener().device.clone() });
    core.listener().set_parts(mic.clone(), ultron_voice::ears::whisper_loader());
    let wake_threads = core.gate().wake_cfg["threads"].as_u64().unwrap_or(1).max(1) as usize;
    core.gate().set_parts(ultron_voice::ears::guard_parts(&root, mic, wake_threads));
    let talk = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    let open = Shortcut::new(Some(Modifiers::CONTROL), Code::Space);

    tauri::Builder::default()
        // a second start (run while Ultron already runs with Windows) just opens the dashboard
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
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
            core.start_background();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Ultron")
                .inner_size(BAR.0, BAR.1)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .resizable(false)
                .visible(false)
                .initialization_script(BRIDGE)
                .build()?;
            let checking = std::env::args().any(|a| a == "--check-window");
            let full = checking || std::env::args().any(|a| a == "--full");
            set_mode(app.handle(), &core, full);
            if let Some(w) = window(app.handle()) {
                w.show()?;
            }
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
        .run(tauri::generate_context!())
        .expect("Ultron's window failed to start");
}
