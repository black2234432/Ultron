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
| `core/` | all the logic, no window: storage, PIN, timers, reminders, objectives, weather, briefing, settings, the command router, the brain's prompts | `api.py`, `storage.py`, `prefs.py`, `briefing.py`, `weather.py`, `autostart.py`, `router.py`, `brain.py` |
| `brain/` | runs the model file with llama.cpp (built into `ultron.exe`, no DLL) | `llama-cpp-python` |
| `app/` | the window (Tauri, WebView2 like before), top bar ↔ dashboard, Ctrl+Space, one Ultron at a time | `main.py`, `instance.py` |

## Stages

| Stage | What | Status |
|---|---|---|
| R1 | Window and dashboard, top bar, PIN lock, timers, objectives, reminders, weather, daily briefing ("brief me"), ⚙ settings, start with Windows, one Ultron at a time, Ctrl+Space, crash log | ✅ |
| R2 | Every typed command (FR + EN: timers, reminders, objectives, memory, open apps…) and the local brain (llama.cpp from Rust, same `.gguf` file) | ✅ |
| R3 | Deep voice (same Piper voices, ONNX Runtime) | ⏳ next |
| R4 | Ears (Whisper), wake word "Ultron" and voice ID, 3 strikes | |
| R5 | Spotify, volume and media keys, PC control, web search, phone (Telegram), Google Calendar | |
| R6 | Health check, one-click installer, switch your start-with-Windows to Rust | |

Until R6, keep using the Python version day to day: the Rust one says so politely for the parts above that aren't rebuilt.

### What R2 does

- **Every typed command, in French and English**, with the same words and the same answers as the Python version:
  timers ("mets un minuteur de 10 minutes", "a 25 minute timer and remind me to drink water"), reminders ("remind me
  at 18:30 to call mom", "rappelle-moi dans 2 heures…"), objectives, "remember that…", "brief me", lock, show/hide,
  "open Chrome" / "ouvre Spotify et mets ma playlist Focus" (from `config\apps.yaml`), YouTube searches, the weather
  for any town, "what's on my calendar tomorrow?" (your reminders until Google Calendar returns in R5).
- **The brain**: anything else goes to the same model file (`models\qwen2.5-3b-instruct-q4_k_m.gguf`), run by
  llama.cpp inside `ultron.exe`, with the same butler prompt, your memories and the last messages. It loads in the
  background; the footer shows when it is ready.
- Until R5: music opens Spotify's own search (as the Python version does when Spotify isn't connected), "search …"
  opens the results in your browser, and volume, PC control and the phone answer that they come back in a later stage.
- **Checked against the Python version**: `core/tests/golden/router.json` holds what the Python router answers and does
  for 465 phrases; the Rust router must give the same answer, word for word, and make the same calls. A check on
  GitHub keeps that file in step with `app/router.py`.
- The Windows build needs a processor with AVX2 (Intel from 2013, AMD from 2015: your i5 has it); that is what makes the
  brain fast.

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
The first build takes a few minutes longer than R1: it compiles llama.cpp.

**Is the brain fast enough?** `ultron.exe --check-brain` loads your model, times a short answer and writes the
result to `data\brain-check.txt` (also `ultron.exe --check-brain D:\other-model.gguf`). GitHub runs this on every push
with the small Qwen2.5-0.5B model (on GitHub's 4-core Windows machine: prompt read in 2.7 s, 34 tokens/s).
On Windows llama.cpp runs its threads with OpenMP (`vcomp140.dll`, part of the Visual C++ runtime the program
already needs): its own thread pool was ten times slower there.

To test the brain from the tests on a real model: `set ULTRON_TEST_MODEL=C:\Ultron\models\qwen2.5-3b-instruct-q4_k_m.gguf`
before `cargo test --workspace --release -- --nocapture`.

## Differences to know

- **Ctrl+Space is now reserved by Ultron** while it runs (Windows gives the shortcut to one program). The Python version let other apps see it too. If an app of yours needs Ctrl+Space, tell me and I'll make the shortcut configurable.
- Crashes are written to `data\ultron.log`.
