# ULTRON — Build Plan (v1.0)

Personal voice assistant with a red & black dashboard, running locally on a Windows laptop.

> This is the original plan, written for the first (Python) version. Ultron is now built in Rust only: see
> [`ultron-rs/README.md`](ultron-rs/README.md). The features are the same.

Concept images: `docs/concepts/`. Screenshots of the real app: `docs/screenshots/`.

**Status:** steps 1–2 built (setup, liquid-glass dashboard, top bar, PIN lock, typed chat, timers, reminders, objectives, weather, app opening, local AI brain). Step 3 (deep Piper voice, FR + EN, deep & metallic filter, streaming, orb follows the voice) built. Step 4 (voice input: offline Whisper small, FR + EN, push-to-talk with Ctrl+Shift+Space or the mic button, silence endpointing) built. Step 5 (wake word "Ultron": English keyword spotter + match against your own recorded "Ultron" so French pronunciation works; CAM++ voice ID; unknown voice → dashboard closes and locks; 3 strikes → PIN only; voice set-up screen) built. Step 6 (Spotify Web API with PKCE, no secret: play playlist / song / artist / album / liked songs, pause, next, previous, like, shuffle, now playing; music bar with Windows volume slider; volume, mute and media keys by voice; close apps, lock the PC, screenshots; media keys and Spotify's own search when Spotify isn't connected) built. Step 7 (background web search with ddgs, no API key: results read by the local brain and answered aloud in one or two sentences with sources; news questions search the past week; questions about results, prices and today go online by themselves; Web search card with live status and clickable sources; weather for any city with Open-Meteo geocoding) built. Step 8 (your phone through your own Telegram bot, both ways: reminders, calendar alerts and "send that to my phone" go out, and messages you write to the bot run like typed commands, answered in the chat, owner's chat only; Google Calendar with a Desktop OAuth client and PKCE, no extra library: agenda card, "what's on my calendar tomorrow?", "add dentist tomorrow at 15:00 to my calendar" with a pop-up reminder on the phone, alerts 10 minutes before) built. Step 9 (daily briefing on the first dashboard open of the day and on demand, FR + EN; optional morning briefing on the phone at a chosen time; greeting by time of day; settings window behind a gear button: start with Windows, briefing, speak replies, sounds, start locked, saved in data/prefs.json) built. Step 10 (hardening before first use: check.bat health check of Python, packages, models, PIN, voice ID, microphone, speakers, WebView2, memory, disk, internet and connections, with a fix for each line and an optional brain speed test; only one Ultron at a time, a second start opens the running dashboard; data/ultron.log with crash traces when started without a console; shortcuts no longer block the keyboard listener; pywebview kept below 7) built. Rust rewrite started (ultron-rs/, see its README): stage R1 built (Tauri window with the unchanged dashboard through a bridge script, Rust core for storage on the same ultron.db, argon2 PIN compatible with the Python hashes, timers, reminders, objectives, weather, briefing, settings, start with Windows, single instance, shortcuts; Windows build and tests on GitHub Actions). Stage R2 built (the whole FR + EN command router ported phrase for phrase and checked against the Python answers for 465 phrases; the local brain run by llama.cpp inside ultron.exe with the same model file, prompts and settings; apps from apps.yaml opened the Windows way; Spotify search, browser search and local-reminder calendar until R5). Stage R3 built (the deep voice: same Piper voices and deep & metallic filter, espeak-ng and ONNX Runtime built into ultron.exe, cpal speakers, sentence streaming, orb level; filter, text clean-up and phonemes checked against the Python version, real voices compared with Python Piper on GitHub; `ultron.exe --check-voice` saves WAV samples). Stage R4 built (the ears: Whisper, the "Ultron" wake word and voice ID in Rust). Stage R5 built (Spotify, phone, Google Calendar, web search and PC control in Rust). Stage R6 built (the Python version is gone; `ultron.exe` installs, checks and runs everything). The dashboard's code is Rust too (WebAssembly); only the HTML, the CSS, the orb's GPU programs and a tiny loader are not. Online AIs added: ChatGPT, then Claude, then Grok, then the brain on this PC. **Next: your ideas and fixes after using it.** The sections below are the original plan, written for the Python version; the READMEs describe Ultron as it is now.

---

## 1. Target machine

| Part | Value | Consequence |
|---|---|---|
| CPU | Intel Core i5 (laptop) | All AI runs on the CPU |
| GPU | Intel UHD 620 (integrated) | Not used for AI |
| RAM | 8 GB | Small models only, ~3.5 GB budget for Ultron |
| OS | Windows 10 (Windows 11 recommended, both supported) | |
| Phone | Android | Telegram + Google Calendar notifications |

## 2. What Ultron does

| Feature | How |
|---|---|
| Talk FR / EN | Auto-detects language. Says "monsieur" in French and "sir" in English. Polite butler personality. |
| Wake word "Ultron" | Always listening, on-device |
| Owner-only voice | Other voices are ignored |
| Lock | 3 failed voice checks → dashboard opens **locked** → unlock with typed PIN |
| Keyboard backup | `Ctrl + Space` opens a text box |
| Timer | Spoken and on the dashboard |
| Reminders | Spoken on the laptop **and** sent to your phone (Telegram); calendar events you add get a Google pop-up on the phone, even with the laptop off |
| Objectives | Daily to-do list with a progress bar |
| Memory | Remembers facts you tell it (stored locally) |
| Web search | Searches in the background and reads a short answer aloud, or opens Chrome |
| Weather | Rabat + Salé |
| Messages to phone | **Telegram bot**, both ways: Ultron writes to you, you write commands to it (only your chat can use it) |
| Open apps / sites | "Open Spotify / Chrome / YouTube / …" (the list is in an editable file) |
| Spotify (Premium) | Play a playlist, song or artist; pause, next, volume |
| YouTube (free) | Opens YouTube, or a search for what you asked, in Chrome |
| PC control | Volume, media keys, close window, lock PC, screenshot |
| Startup | Starts with Windows and shows the small top bar |
| UI | Small top bar → click or say "Ultron" → full dashboard + "Hello, sir." |

## 3. Technology choices

| Part | Choice | Why |
|---|---|---|
| Language | Python 3.11 | Every AI library is available |
| Dashboard window | **pywebview** (uses Edge WebView2, built into Windows) + HTML/CSS/JS | Much lighter than Electron (~80 MB vs ~300 MB) |
| Brain (LLM) | **Qwen2.5-3B-Instruct**, GGUF Q4_K_M, run with **llama-cpp-python** | ~2.2 GB RAM, good French and English, can call tools |
| Fallback brain | Qwen2.5-1.5B-Instruct Q4 | If the 3B model feels slow |
| Speech → text | **faster-whisper** `small` (int8), with `base` as fallback | Multilingual, runs on the CPU |
| Wake word | **sherpa-onnx keyword spotter** (English) + DTW match with your own recorded "Ultron" | Tiny, always on, no training needed |
| Voice ID | CAM++ speaker-embedding model (ONNX, via sherpa-onnx) | Recognises your voice from 7 short recordings |
| Voice output | **Piper** TTS: a deep male English voice and a male French voice, pitch lowered with a light "metal" filter | Fast on the CPU, sounds the same in both languages |
| Memory | **SQLite** in `C:\Ultron\data` | Simple, local, one file |
| PIN | Stored as an argon2 hash, never in plain text | |
| Weather | Open-Meteo API | Free, no account |
| Search | DuckDuckGo search + page reader | Free, no account |
| Calendar | Google Calendar API (OAuth, token stored locally) | Reminders reach the phone |
| Phone messages | Telegram Bot API | Free and official |
| Spotify | Spotify Web API (spotipy, PKCE: Client ID only, no secret) | Needs Premium (you have it) |
| PC control | Windows commands + pycaw (volume) + media keys | |

## 4. How a request flows

```
 mic ─► wake word "Ultron" ─► voice ID check ──✗ (3x) ─► LOCK + PIN
                                   │✓
                                   ▼
                         speech → text (whisper)
                                   │
                                   ▼
               ┌──── fast router (simple commands) ────┐
               │  "open spotify", "timer 10 min"…      │  → instant
               └─────────────── else ──────────────────┘
                                   ▼
                    LLM (Qwen 3B) + tools + memory
                                   │
                ┌──────────┬───────┴───────┬──────────────┐
             timer    calendar/telegram   search/weather   apps/spotify
                                   │
                                   ▼
                  answer → Piper deep voice + dashboard chat
```

The **fast router** handles common commands without the LLM, so they take about 1–2 seconds. Only questions and complex requests use the LLM.

## 5. Speed and memory budget

| Step | Expected time |
|---|---|
| Wake word + voice ID | < 0.5 s |
| Speech → text (short sentence) | 1–3 s |
| Fast-router command | < 0.5 s |
| LLM answer (short) | 3–10 s |
| Web search + summary | 8–20 s |
| Voice output starts | < 1 s |
| **Typical total** | **~5–15 s (always under 1 minute)** |

| Component | RAM |
|---|---|
| Qwen 3B Q4 | ~2.2 GB |
| Whisper small int8 | ~0.5 GB |
| Wake word + voice ID + Piper | ~0.3 GB |
| Dashboard + Python | ~0.3 GB |
| **Total** | **~3.3 GB**, which leaves room for Windows and Chrome |

## 6. Folder layout (on the laptop)

```
C:\Ultron\
  app\            program code
  models\         AI models (~3 GB download)
  data\
    ultron.db     memory, objectives, chat history
    voiceprint    your voice ID
    secrets\      Google/Spotify/Telegram tokens (local only)
  config\
    apps.yaml     apps & websites Ultron can open
    settings.yaml city, language, PIN rules, voice
  logs\
```

## 7. Build phases

Each phase ends with something you can test on your laptop.

| # | Phase | You can test |
|---|---|---|
| 0 | Setup: Python, folders, model downloads script | `setup.bat` installs everything |
| 1 | **Dashboard UI**: top bar, full dashboard, lock screen (static data) | The look matches the images |
| 2 | **Brain + typed chat**: LLM, butler personality, FR/EN, memory | Type to Ultron (Ctrl+Space) and get answers |
| 3 | **Voice out**: deep Piper voice, "Hello, sir." on open | Ultron speaks |
| 4 | **Voice in**: Whisper, push-to-talk first | Talk instead of typing |
| 5 | **Wake word + voice ID + lock**: enrolment, 3-strike rule, PIN | Only you can wake it |
| 6 | **Local tools**: timer, objectives, open apps, volume/media, Spotify | "Ultron, play my Focus playlist" |
| 7 | **Online tools**: weather (Rabat/Salé), web search, YouTube search | "Ultron, météo demain ?" |
| 8 | **Phone**: Google Calendar reminders and Telegram messages | Reminder arrives on your phone |
| 9 | **Autostart + polish**: starts with Windows, sounds, animations, settings | Reboot and Ultron is there |

## 8. What you will need to prepare (I'll guide you step by step)

1. About **6 GB free disk space** and a working microphone.
2. **Telegram:** create a bot with @BotFather and keep the bot token.
3. **Google Cloud:** a free project with the Calendar API enabled and an OAuth "desktop app" credential.
4. **Spotify Developer:** a free app (only its Client ID is needed). Your Premium account is used for playback.
5. A **PIN** of your choice, which you type during setup and which is never stored in plain text.
6. About 2 minutes reading short sentences to record your voice ID.

## 9. Honest limits

- **Using the mouse and keyboard ("use my PC to…") needs an online AI.** The local model is too small for it. It reads what Windows tells screen readers, not pictures, so some apps can't be used, and it can make mistakes: it asks before risky steps.
- **Search, weather, Calendar, Telegram and Spotify need internet.** The AI, your voice and your memory stay offline.
- **TV or YouTube voices** may count as "unknown voice" attempts.
- **The laptop must be on** for Ultron to act. Calendar reminders still reach the phone even when the laptop is off.
- Risky actions (deleting files, shutting down) always ask for confirmation.

- **Training doesn't change the AI model itself.** This laptop can't retrain it (8 GB of memory, no graphics card). Ultron reads files and guides, writes notes and looks them up.
- **Ultron can't recompile himself on the laptop.** The designs he makes are HTML and CSS, with undo; his Rust code changes only with a new `ultron.exe`.

## 10. Open items

- Apps list: Spotify, Chrome and YouTube to start; more can be added in `apps.yaml` at any time.
