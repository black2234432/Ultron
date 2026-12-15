# Ultron in Rust

The same Ultron, rebuilt in Rust: one `ultron.exe`, no Python to install, faster to start and lighter on your 8 GB.
The AI model (Qwen2.5 from Hugging Face) and the voice files stay the same.

It shares everything with the Python version, so you can switch back and forth:

- the dashboard itself (`app/ui`, unchanged: a small bridge script connects it to Rust)
- `config\settings.yaml` and `config\apps.yaml`
- `data\ultron.db` (chat, objectives, reminders, memory, **your PIN**) and `data\prefs.json` (the ⚙ settings)
- `models\` (brain, voices, ears, wake word)

## How it is built

| Folder | What | Python equivalent |
|---|---|---|
| `core/` | all the logic, no window: storage, PIN, timers, reminders, objectives, weather, briefing, settings | `api.py`, `storage.py`, `prefs.py`, `briefing.py`, `weather.py`, `autostart.py` |
| `app/` | the window (Tauri, WebView2 like before), top bar ↔ dashboard, Ctrl+Space, one Ultron at a time | `main.py`, `instance.py` |

## Stages

| Stage | What | Status |
|---|---|---|
| R1 | Window and dashboard, top bar, PIN lock, timers, objectives, reminders, weather, daily briefing ("brief me"), ⚙ settings, start with Windows, one Ultron at a time, Ctrl+Space, crash log | ✅ |
| R2 | Every typed command (FR + EN: timers, reminders, objectives, memory, open apps…) and the local brain (llama.cpp from Rust, same `.gguf` file) | ⏳ next |
| R3 | Deep voice (same Piper voices, ONNX Runtime) | |
| R4 | Ears (Whisper), wake word "Ultron" and voice ID, 3 strikes | |
| R5 | Spotify, volume and media keys, PC control, web search, phone (Telegram), Google Calendar | |
| R6 | Health check, one-click installer, switch your start-with-Windows to Rust | |

Until R6, keep using the Python version day to day: the Rust one answers "not in the Rust version yet" for the parts above that aren't rebuilt.

## Try it

**Without building anything:** every push builds `ultron.exe` on GitHub's Windows machines. Open the repository's
**Actions** tab → *Windows build and tests* → the latest run → download **ultron-windows**. Put `ultron.exe` in
your Ultron folder (next to `config\`) and double-click it.

**Build it yourself:** install Rust from <https://rustup.rs> (it also offers the Visual Studio Build Tools it needs), then:

```
cd ultron-rs
cargo test --workspace
cargo build --release -p ultron
```

The program is `ultron-rs\target\release\ultron.exe`. `ultron.exe --full` opens straight on the dashboard.

## Differences to know

- **Ctrl+Space is now reserved by Ultron** while it runs (Windows gives the shortcut to one program). The Python version let other apps see it too. If an app of yours needs Ctrl+Space, tell me and I'll make the shortcut configurable.
- Crashes are written to `data\ultron.log`.
