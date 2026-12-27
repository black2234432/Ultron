# Ultron in Rust

The same Ultron, rebuilt in Rust: one `ultron.exe`, no Python to install, faster to start and lighter on your 8 GB.
The AI model (Qwen2.5 from Hugging Face) and the voice files stay the same.

It is the only version now: the Python one was removed from the project (it is still in the Git history). It kept
the same files, so nothing is lost when you move over:

- `config\settings.yaml` and `config\apps.yaml`
- `data\ultron.db` (chat, objectives, reminders, memory, **your PIN**), `data\prefs.json` (the ⚙ settings) and
  `data\voiceprint.npz` (your voice ID)
- `secrets\` (Spotify, Telegram, Google, the AI keys) and `models\` (brain, voices, ears, wake word)

## How it is built

| Folder | What | Was in Python |
|---|---|---|
| `core/` | all the logic, no window: storage, PIN, timers, reminders, objectives, weather, briefing, settings, the command router, the brain's prompts, the deep voice filter and its queue, the ears (when you start and stop talking, the wake word watcher, voice set-up, the voiceprint, the 3 strikes), PC control and volume, web search, Spotify, the phone (Telegram) and Google Calendar, using the PC for you (`hands.rs`: the steps and the safety rules; `hands_win.rs`, `hands_mac.rs`, `hands_linux.rs`: reading the window, mouse, keyboard), watching what you show him (`show.rs`) and the dashboard's own design (`skin.rs`) | `api.py`, `storage.py`, `prefs.py`, `briefing.py`, `weather.py`, `autostart.py`, `router.py`, `brain.py`, `voice.py`, `listen.py`, `guard.py`, `pc.py`, `websearch.py`, `spotify.py`, `telegram.py`, `gcal.py`, `net.py`, `oauth.py`; tool boxes for the AIs through MCP (`mcp.rs` talks to them with rmcp, the official Rust SDK; `tooling.rs` asks the owner and lets the AI use them) |
| `brain/` | runs the model file with llama.cpp (built into `ultron.exe`, no DLL) | `llama-cpp-python` |
| `voice/` | the Piper voices: espeak-ng (phonemes) and ONNX Runtime (the voice model), both built into `ultron.exe`, and the speakers; the ears' models on the same ONNX Runtime: Whisper, the "Ultron" keyword spotter and voice ID; the microphone | `piper-tts`, `sounddevice`, `faster-whisper`, `sherpa-onnx` |
| `app/` | the window (Tauri, WebView2 like before), top bar ↔ dashboard, Ctrl+Space, one Ultron at a time | `main.py`, `instance.py` |
| `ui/` | the dashboard's code, compiled to WebAssembly: the refresh every second, chat, voice, PIN pad, the set-up windows, the AI list, settings, the HUD ring (2D canvas) and the crystal orb (WebGL2, its GPU programs in `ui/src/shaders/`). `app/build.rs` builds it into `app/ui/pkg/` before `ultron.exe`, and `ultron.exe` carries it inside | `app.js`, `hud.js`, `crystal.js`, the `bridge.js` that joined them to Rust |

## Stages

| Stage | What | Status |
|---|---|---|
| R1 | Window and dashboard, top bar, PIN lock, timers, objectives, reminders, weather, daily briefing ("brief me"), ⚙ settings, start with Windows, one Ultron at a time, Ctrl+Space, crash log | ✅ |
| R2 | Every typed command (FR + EN: timers, reminders, objectives, memory, open apps…) and the local brain (llama.cpp from Rust, same `.gguf` file) | ✅ |
| R3 | Deep voice (same Piper voices, ONNX Runtime) | ✅ |
| R4 | Ears (Whisper), wake word "Ultron" and voice ID, 3 strikes | ✅ |
| R5 | Spotify, volume and media keys, PC control, web search, phone (Telegram), Google Calendar | ✅ |
| R6 | Health check, one-click install (ultron.exe downloads what it needs), start with Windows switched to Rust | ✅ |

Every stage is done: `ultron.exe` alone is enough. Afterwards the Python version, its scripts (`setup.bat`, `check.bat`,
`run.bat`, `scripts\*.py`) and its tests were removed; what they did is in `ultron.exe` (`--setup`, `--check`,
`--voice-test`, `--setup --extra-voices`).

### The checks against the Python version stay

The Rust code was checked line by line against the Python version while both existed. Those answers are kept as test
files, so the checks keep running on every push without any Python:

- `core/tests/golden/router.json` (465 phrases), `voice.json` (the deep filter), `guard.json` and `voiceprint.npz`
  (voice ID maths): what the Python version answered, made by scripts that are now in the Git history.
- `voice/tests/golden/python/`: what Python's piper-tts said with the real voices (`piper.json`) and what Python's
  sherpa-onnx heard in 8 clips (`ears.json`, `clips/`), recorded once on GitHub's Windows machine. GitHub's build
  compares the Rust voice and ears with them on every push.

### What R2 does

- **Every typed command, in French and English**, with the same words and the same answers as the Python version:
  timers ("mets un minuteur de 10 minutes", "a 25 minute timer and remind me to drink water"), reminders ("remind me
  at 18:30 to call mom", "rappelle-moi dans 2 heures…"), objectives, "remember that…", "brief me", lock, show/hide,
  "open Chrome" / "ouvre Spotify et mets ma playlist Focus" (from `config\apps.yaml`), YouTube searches, the weather
  for any town, "what's on my calendar tomorrow?".
- **The brain**: anything else goes to the same model file (`models\qwen2.5-3b-instruct-q4_k_m.gguf`), run by
  llama.cpp inside `ultron.exe`, with the same butler prompt, your memories and the last messages. It loads in the
  background; the footer shows when it is ready.
- **Checked against the Python version**: `core/tests/golden/router.json` holds what the Python router answers and does
  for 465 phrases; the Rust router must give the same answer, word for word, and make the same calls.
- The Windows build needs a processor with AVX2 (Intel from 2013, AMD from 2015: your i5 has it); that is what makes the
  brain fast.

### What R3 does

- **Ultron speaks again**, with the same voices (`models\voices\en_GB-alan-medium.onnx`, `fr_FR-tom-medium.onnx`)
  and the same deep, metallic sound: Piper speaks a little fast, then the sound is slowed down (deeper pitch and a
  bigger chest together), with bass, a metallic ring and a short room echo. `voice:` in `config\settings.yaml`
  (pitch, speed, bass, metal, reverb, volume) works as before.
- Sentence by sentence, so Ultron starts talking before the whole answer is ready; a new answer, or the stop button,
  cuts the old one. The orb follows the loudness of the voice: while Ultron talks it glows, swells, crackles
  and throws sparks with each word (`--lvl` on `#orb`). With the Windows voice (before the deep voice is
  installed) there is no loudness to read, so the orb follows the rhythm of speech and a kick per word.
- Everything is inside `ultron.exe`: espeak-ng (it turns text into phonemes, as in Piper; its English and French data
  is unpacked into `models\voices\espeak-ng-data` on first use) and ONNX Runtime (it runs the voice model). No Python,
  no DLL.
- **Checked against the Python version**: the deep filter gives the same sound as `app/voice.py` (to a ten-thousandth),
  the text is cleaned the same way (emojis, links, "14:30" read as "14 heures 30"), the phonemes are Piper's for 37
  French and English sentences, and on GitHub the real Alan and Tom voices give the same sound as Python's Piper
  (similarity 1.0000 for both).
- **Speed** (GitHub's Windows machine): a voice loads in about 4.5 s the first time; then 7 s of speech is made in
  0.6 s, and the first sentence is ready after 0.2 s.
- **Hear it**: `ultron.exe --check-voice` says one sentence with each voice, times it and saves
  `data\voice-en.wav` and `data\voice-fr.wav`. GitHub does the same on every push: download
  **ultron-voice-samples** from the run to listen.

### What R4 does

- **Ultron hears you again**: the mic button and Ctrl+Shift+Space record you until you stop talking, then Whisper
  writes what you said, in French or English (it picks between the two), offline. `listen:` in `config\settings.yaml`
  (model, silence, wait, max, languages, threads, device) works as before.
- **"Ultron, …"**: always listening for the wake word, with the same two detectors as before: the English keyword
  spotter, and a match with your own "Ultron" recordings (so your pronunciation works). Only the start of a sentence
  counts; the ear rests while Ultron talks.
- **Only your voice**: voice set-up (click **Voice ID**, PIN, 7 short sentences) and the 3-strike rule work exactly as
  in the Python version: an unknown voice locks the dashboard until you speak, after 3 in a row only the PIN unlocks it.
  **Your voiceprint carries over**: `data\voiceprint.npz` is the same file, both versions read and write it.
- Everything runs inside `ultron.exe` on the same ONNX Runtime as the voice: no Python, no DLL.
- **Whisper as ONNX**: the Python version's Whisper (faster-whisper) isn't readable from Rust, so the Rust version uses
  sherpa-onnx's export of the same Whisper model: `models\whisper\small-encoder.int8.onnx`, `small-decoder.int8.onnx`
  and `small-tokens.txt` (about 360 MB, downloaded by `ultron.exe` itself). `model: base` under `listen:` for the
  faster one.
- **Checked against the Python version**: the sound features match kaldi-native-fbank (what sherpa-onnx uses) and
  Whisper's own; voice ID gives the same voiceprint as sherpa-onnx (similarity 1.0000); the keyword spotter fires on
  exactly the same sound samples; Whisper writes the same text as Python's sherpa-onnx (with "small": 8 of 8 clips
  word for word on my test machine, 7 of 8 on GitHub, the 8th a near-tie on which Python's own answer changes between
  runs); the "Ultron" match, the
  set-up calibration and the voiceprint file match `app/guard.py`; and the strikes, lock and unlock follow `app/api.py`.
- **Speed** (GitHub's 4-core Windows machine, Whisper "small"): the three models load in about 3 s; "Ultron, what time
  is it?" (2.8 s of speech) is written out in 1.0 to 1.3 s; voice ID takes 0.03 s.
- **Try your microphone**: `ultron.exe --check-ears` loads the three models, times them on a sentence said by Ultron's
  voice, then records you for 5 seconds (say "Ultron, what time is it?") and writes what it understood to
  `data\ears-check.txt` (your recording: `data\ears-mic.wav`). `--check-ears 10` records 10 seconds.
- Not the same as Python: faster-whisper's extra noise filter (VAD) and hint words ("Spotify", "Rabat"…) have no
  equivalent in this Whisper; the endpointing already cuts the silence around what you say. Tell me if a word you use
  often comes out wrong.

### What R5 does

- **Spotify Premium**: "play Daft Punk", "mets ma playlist Focus", "next", "pause", "what's playing?", the music card
  and its buttons. Same sign-in window as before (your Client ID, then Spotify's page opens once). If Spotify isn't
  connected, isn't reachable or has no device, the media keys take over, as in the Python version.
- **Volume and media keys**: "volume 40", "turn it up", "mute", the volume slider, play/pause/next/previous. The
  volume is read and set directly (Windows Core Audio), the keys are real media keys.
- **PC control**: "lock the PC", "take a screenshot" (Ultron hides itself for a moment, the picture goes to
  `Pictures\Ultron`), "close Chrome" (process names and the never-close list from `config\apps.yaml`).
- **Web search**: "search …", "cherche …", news first, then the web, then Wikipedia; the brain reads the snippets and
  answers in a few sentences with the sources under the message, as before.
- **Your phone (Telegram)**: the same set-up window (BotFather token, then the 6-digit code, only your chat is ever
  answered). Write to your bot like you type in the dashboard; "send that to my phone", "find my phone" (three
  alerts); reminders, calendar alerts and, if you turn it on in ⚙, the morning briefing reach the phone. A timer or a
  search asked from the phone answers on the phone.
- **Google Calendar**: the same set-up window (the `client_secret_….json` from your Downloads, then Google's page
  opens once). "What's on my calendar tomorrow?", "add dentist tomorrow at 15:00 to my calendar" (with a pop-up
  reminder on your phone), the agenda card, and "Sir, the dentist starts in 10 minutes".
- **Your sign-ins carry over**: Rust uses the same files in `secrets\` as the Python version (`spotify.json`,
  `spotify_token.json`, `telegram.json`, `google_client.json`, `google_token.json`), with the same fields.
- **Checked against the Python version**: `core/tests/pc_web.rs`, `spotify.rs` and `phone_calendar.rs` are the cases
  of `tests/test_music.py`, `test_search.py` and `test_phone_calendar.py`, with fake Spotify, Telegram, Google and
  search servers answering like the real ones; song matching uses the same scoring as Python's `difflib` (checked
  number for number).
- **Not tried yet on real accounts**: the tests never touch the real Spotify, Telegram or Google, and the real
  volume, keys and screenshot need your laptop. GitHub tries the real DuckDuckGo and Wikipedia on every push (step
  *Live web search*; they sometimes refuse cloud machines, so that step never fails the build). Please try each one
  once and tell me what doesn't work.

### The spec detector (picks the best brain for your PC)

- At start, Ultron reads this PC's memory, processor cores and AVX2, then loads the smartest brain that runs
  comfortably with everything else open:

  | Memory | Brain | Context |
  |---|---|---|
  | under 6 GB, or no AVX2 | Qwen2.5 1.5B (1.1 GB) | 2048 |
  | 6 to 13 GB (your 8 GB laptop) | Qwen2.5 3B (2.1 GB) | 2048 |
  | 14 GB and more, with 6 cores or more | Qwen2.5 7B (4.7 GB, two files) | 4096 |

  With fewer cores the 7B would answer too slowly, so it stays on the 3B (GitHub's 2-core, 16 GB machine does).

  Threads = the real cores (up to 8). If the best one isn't downloaded, it takes the best one you have and says so
  under the brain's status.
- `ultron.exe --check-specs` writes what it found and what it picked to `data\specs-check.txt`.
- A model of your own named in `brain.model_file` is always kept. `auto: false` under `brain:` in
  `config\settings.yaml` turns it off (then `model_file`, `threads` and `context` are used exactly as written).
- The graphics chip isn't used: this build runs the brain on the processor (your UHD 620 wouldn't be faster).

### What R6 does (ultron.exe sets itself up)

- **One-click install:** put `ultron.exe` in an empty folder (for example `C:\Ultron`) and double-click it. It
  writes `config\settings.yaml` and `config\apps.yaml`, opens, and downloads what is missing by itself in the
  background: the brain that fits this PC (the spec detector), both voices, Whisper, the wake word and voice ID
  (about 3 GB with the 3B brain). It says in the chat what it downloads and when it's done; ask it anything
  meanwhile and it tells you how far the brain is ("I'm downloading my brain, sir: 42% done."). Once the brain
  is there it wakes up without a restart; the voice and ears need one restart.
- Sources: Hugging Face (Qwen2.5, the Piper voices) and sherpa-onnx's GitHub releases
  (Whisper, wake word, voice ID). A cut-off download picks up where it stopped (next start, or `--setup`).
- `ultron.exe --setup` downloads everything now, without opening the window (progress in `data\setup.txt`).
  `setup: auto: false` in `config\settings.yaml` stops the automatic downloads.
- **Health check:** `ultron.exe --check` writes `data\check.txt`: this PC and AVX2, settings,
  the data folder, the brain in use and the best one for this PC, each voice and ear file, what is still missing,
  start with Windows, Spotify (no Client ID / not approved yet / connected), phone, Google Calendar, and how many
  crashes `data\ultron.log` holds.
- **Start with Windows switched over:** if Windows still starts the Python version at log-in, ultron.exe switches
  that launcher to itself the first time it runs and says so (never two Ultrons at log-in). ⚙ settings turns it
  off and on as before.
- Also fixed after your first tries: the window comes back on top of other windows when you open it again (Ctrl+Space,
  the tray, or a message), and a long conversation no longer stops the brain (it forgets the oldest messages first).

### Checks and fixes after the first tries on the laptop

- **Telegram:** pressing *Start* in the bot (found by search) sent no code, so your chat was never saved and Ultron
  had nobody to write to. Now the bot answers "send me the 6-digit code shown on Ultron's screen", accepts it typed
  with a space ("123 456"), stops a chat after 5 wrong codes, and removes a webhook that would block it.
  `ultron.exe --check` says which step is missing (no token / not paired / connected to …).
- **Reminders:** "remind me tomorrow at 9 to call mom" saved "morrow to call mom" (the "to" of "tomorrow"; in
  French the "de" of "demain"). Fixed.
- **Security:**
  - while locked, the dashboard can only unlock (PIN or your voice), see the orb, and use media and volume. Nothing
    can be changed (recording a new voice ID included), and objectives, reminders, searches and activity aren't
    sent;
  - the dashboard has a strict Content Security Policy (injected scripts are refused);
  - network errors no longer carry the Telegram token into logs;
  - `cargo audit`: no known vulnerabilities in the 575 libraries.
- **Speed:** `ultron.exe --check-speed` times Ultron set up as your laptop (4 threads, the brain the spec
  detector picks for 8 GB): start, typed commands, and real answers from the brain (data\speed-check.txt). Run it on
  your PC for your exact numbers; GitHub runs it on every push. What its first run found, and fixed:
  - an English question got a French answer: the language to reply in is now said just before each question;
  - every answer re-read the whole system prompt (it held the time, so it changed every minute): the model now
    keeps what it has read between answers and only reads what is new; the time is in the note before the question;
  - the brain, the voice and the ears now start once the dashboard has loaded (5 s at most), and the brain reads
    its instructions right after loading, so the first question only reads its own words.

  On GitHub's machine (2 cores, set up as the laptop), before → after: first answer 8.3 s → 1.9 s, average answer
  7.8 s → 5.0 s, answers in the right language 2/3 → 3/3. The dashboard is ready in 0.7 s once WebView2 has run
  once on the PC; the very first start of WebView2 on a new Windows takes about 7.5 s before the page even loads
  (`--check-window` shows where the time goes). Keeping the model's memory between answers costs about 0.65 GB
  (Ultron uses 3.2 GB of the laptop's 8).
- **Animations (24 fps):** a HUD ring around the orb (tick ring, counter-rotating arcs, a radar sweep while
  listening or thinking, bars that follow your voice and Ultron's) that draws itself in when the dashboard opens,
  and panels that slide in one after another. The 3D orb is capped at 24 fps (instead of 60: less work for the
  UHD 620), and slows to 12 while the brain writes, so the answer gets the processor. Everything stops in the top
  bar, in a hidden window, and with Windows' "reduce animations" setting.

- **The dashboard in Rust:** what was JavaScript (`app.js`, `hud.js`, `crystal.js`, `bridge.js`) is now the `ui`
  crate, compiled to WebAssembly; it calls `ultron.exe` straight through Tauri, with no bridge script. What is
  left that isn't Rust: the page and its look (`index.html`, `style.css`: WebView2 only reads HTML and CSS), the
  orb's two GPU programs (GLSL, the only language graphics chips take), a 3-line `boot.js` that starts the
  WebAssembly, and the loader `wasm-bindgen` writes next to it when building (generated, never edited).
  Opened in a normal browser (`app/ui/index.html` served by any local web server), the page runs a demo with
  made-up data, as before: `?mode=bar`, `?mode=lock`, and `?speak=1` to hear it talk and see the orb react.

### Who answers: ChatGPT, then Claude, then Grok, then this PC

Ultron asks the AIs in the order of `ai.order` in settings.yaml (default: ChatGPT, Claude, Grok, the brain on this PC).
An AI you leave out of the list is added just before this PC, so a new one is never lost.
Click the **AI** chip at the top of the dashboard to paste the keys (platform.openai.com → API keys,
console.anthropic.com → API keys, console.x.ai → API keys for Grok, it starts with `xai-`). They stay in
`secrets\ai.json`; `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `XAI_API_KEY` work too. An AI without a key is skipped.

When an AI can't answer, the same question goes to the next one at once, and the AI is skipped for a while:

| What happened | Skipped for | Ultron tells you |
|---|---|---|
| no credit left (OpenAI `insufficient_quota`, Anthropic "credit balance is too low" or a spend limit, xAI 402 or "spending limit") | 1 hour, then tried again (and after a restart too) | "ChatGPT has no credit left, sir. Claude answers from now on." |
| the key is refused | until you save a new key | "… refused my key, sir. Check it in the AI settings." |
| the monthly token limit you set (`monthly_tokens`) | until the 1st of next month | "… reached the monthly limit set in my settings, sir." |
| busy (rate limit, overloaded) | as long as it asks (1 min otherwise) | — |
| no internet | 30 s | — |
| it declined this one question | only this question | — |

When none of ChatGPT, Claude and Grok can answer, the brain on this PC does: no internet, no key, no cost. Web search
summaries follow the same order. The dashboard's AI window shows each AI's state, tokens used this month, a
**Test** button, and which one answers now (also in the chip and the footer). `ultron.exe --check` lists the order.

- Models: `chat-latest` for ChatGPT (the model ChatGPT itself uses; `gpt-6.3-astra` is OpenAI's model for
  production apps) `claude-opus-5-5` for Claude, with little thinking so it answers quickly, and `grok-4.7` for Grok (xAI's list:
  docs.x.ai/docs/models; if xAI renames it, Ultron says the key or model is refused: change `grok.model`). Change them in
  settings.yaml. If Claude declines a question for safety reasons, Anthropic's server asks the fallback model it
  picks for that kind of question.
- Privacy: with a key saved, your messages, the conversation so far and your memories go to that company to get
  the answer (OpenAI, Anthropic or xAI; OpenAI is asked not to store it: `store: false`). Remove the keys to keep everything on this PC.
- The optional brain (`core/src/gemma.rs`, `gemma` in `data\prefs.json`, off by default): Gemma 4 E2B, Apache 2.0. A fixed file whose SHA-256 is checked;
  if it doesn't start, or Ultron stops while it wakes up, the usual brain is used again.
- Coding (`core/src/coder.rs`, `core/src/coding.rs`, `coder` in `data\prefs.json`, on by default): a question about programs gets its own instructions, 4096 tokens of memory
  and the coding brain (Gemma, the file of the optional brain), which takes the place of the usual one until something else is asked (or 10 minutes pass). `coder::check` has rustc, python or node read the code without running it.
  Its exam runs what the brain writes, so only in a container: `ULTRON_CODE=<model.gguf> cargo test --release -p ultron-brain --test code -- --nocapture`.
- "Local only" (`local_only`, on by default): no cloud is asked anything, whatever keys are saved.
- Not tested live: the real OpenAI, Anthropic and xAI servers (unreachable from where this was built). The requests and
  every error are tested against copies of their replies (`core/tests/ai_chain.rs`); the first real answer on your
  PC is the live test (**Test** button).

### Blender (`core/src/blender.rs`, `blender_things.rs`, `modeler.rs`, `blender_link.py`)

- `blender_link.py` is the only Python in Ultron: Blender understands nothing else. It is inside ultron.exe, written to `data\blender\connector.py` and given to Blender when
  Ultron opens it (`blender.exe --python connector.py -- data\blender`). It does a fixed list of actions; it has no `exec`, `eval` or network.
- They talk through files: `job-N.json` (a list of actions), `done-N.json` (the answer and the scene), `alive.json` every second. No port is opened.
- `blender.rs` understands everyday requests (`parse`), checks every action and field of an AI's answer (`check`), and writes the question for an AI: a full one for the internet,
  a short one with relations instead of coordinates ("on", "by", "side") for the brain on this PC. `blender_things.rs` has the ready-made models. `modeler.rs` is the chat side.
- Tests with the real Blender (Linux, `apt install blender xvfb`): `xvfb-run -a env ULTRON_TEST_BLENDER=1 cargo test -p ultron-core --test blender`. Tried with Blender 4.0 and 5.3.

### Training (`core/src/docs.rs`, `learn.rs`, `teacher.rs`, `ui/src/learn.rs`)

- `docs.rs` turns files into text (PDF, Office, OpenDocument, EPUB, HTML, code). `learn.rs` is the store, `data\learn.db`: pieces of 850 characters found with
  SQLite's full-text search, the notes, the subjects, the habits. `teacher.rs` is what Ultron does with it: the training thread, the clock, the habits, the phrases.
- The model file is not fine-tuned. The local model writes a short note with English and French keywords for each piece; the 2 best pieces go before a question.
- Notes are written in the background: the engine reads 64 tokens at a time and gives way as soon as a question waits (`brain::WAITING`).
- Pieces of the owner's files are only ever given to the local model. Those answers, and their questions, are taken out of the history sent to a cloud.
- A habit is one action (timer, music, app, weather…) seen 3 days within a narrow window, counted from the first activity of the day or by the clock.
- `cargo test -p ultron-core --test learn` runs it all with a pretend model and internet; add `-- --ignored` to read the real guides.

## Windows, Mac and Linux

Everything that asks the system for something goes through one place; the rest of the code is the same on the three.

| What | Windows | Mac | Linux |
|---|---|---|---|
| where his files are, message windows, opening things (`platform.rs`) | next to `ultron.exe` | `~/Library/Application Support/Ultron`, `osascript` | `~/.local/share/Ultron`, `zenity` or `kdialog` |
| volume, media keys, lock, screenshots, closing apps (`pc.rs`) | Core Audio, `SendInput` | `mac.rs`: Core Audio, `CGEvent`, `screencapture` | `linux.rs`: `wpctl` or `pactl`, MPRIS, `loginctl`, X11 or the desktop's portal (`portal.rs`) |
| using the PC (`hands.rs`) | `hands_win.rs`: UI Automation | `hands_mac.rs`: Accessibility | `hands_linux.rs`: AT-SPI, then XTest (X11) or the portal (Wayland) |
| camera (`camera.rs`) | Media Foundation | `camera_mac.rs`: AVFoundation | Video4Linux |
| start with the computer (`autostart.rs`) | Startup folder | LaunchAgent | `~/.config/autostart` |
| crashes and freezes (`failsafe.rs`) | exception filter, hung-window test | signals, a heartbeat file | the same as the Mac |
| the brain on the graphics card | Vulkan | Metal (always built in) | Vulkan |
| the window | WebView2 | WebKit | WebKitGTK |
| the app list | `config/apps.yaml` | `config/apps-mac.yaml` | `config/apps-linux.yaml` |

`ultron --check-hands <program>` writes in a text program that is open in front (it saves nothing) to see that using the PC works.
The packages (`.dmg`, `.deb`, `.rpm`, `.AppImage`) are made by Tauri's packager from `app/tauri.macos.conf.json`, `app/tauri.linux.conf.json` and
`app/Info.plist`; `.github/workflows/mac-linux.yml` builds them, installs them on real machines and tries the installed Ultron.

## Try it

**Without building anything:** every push builds `ultron.exe` on GitHub's Windows machines. Open the repository's
**Actions** tab → *Windows build and tests* → the latest run → download **ultron-windows**. Put `ultron.exe` in
your Ultron folder (next to `config\`, to keep your chat, PIN and models) or in an empty folder (a fresh install),
and double-click it. GitHub also tries the fresh install on every push: `ultron.exe --setup` in an empty folder,
then `--check`, then the brain it downloaded.

**Build it yourself:** install Rust from <https://rustup.rs> (it also offers the Visual Studio Build Tools it needs), then:

```
rustup target add wasm32-unknown-unknown
cd ultron-rs
cargo test --workspace
cargo build --release -p ultron
```

On Linux, first: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libasound2-dev cmake clang glslc libvulkan-dev spirv-headers`, and add `--features card`
to the last line for the graphics card. On an Intel Mac, ONNX Runtime has to be given (see `mac-linux.yml`).

The first line is needed once: the dashboard is built for WebAssembly (the browser engine inside the window).

The program is `ultron-rs\target\release\ultron.exe`. `ultron.exe --full` opens straight on the dashboard.
The first build takes a few minutes longer than R1: it compiles llama.cpp.

**The brain's exam** (`brain/tests/exam.jsonl`): questions of Ultron's real jobs, marked by rules, to compare brains or instructions.
`ULTRON_EXAM=<model.gguf> cargo test --release -p ultron-brain --test exam -- --nocapture` (add `ULTRON_EXAM_PROMPT=<file>`
to try other instructions, written like `SYSTEM_PROMPT` in `core/src/brain.rs`). Never train a model on these questions: it would only learn the answers by heart.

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
- **Closing the window** (Alt+F4, or "Close window" on the taskbar) shrinks the dashboard to the small bar at the
  top of the screen, like the − button and Esc; Ultron keeps listening. Closing the bar quits Ultron.
  `ultron.exe --check-window` tries both and writes what happened to `data\window-check.txt`.
