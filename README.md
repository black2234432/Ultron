# ULTRON

A private voice assistant for Windows, in red and black liquid glass. It speaks French and English and runs on your own laptop.

![Ultron dashboard](docs/screenshots/dashboard.png)

## Install (once)

1. Install **Python 3.11** from <https://www.python.org/downloads/>. During install, tick **"Add python.exe to PATH"**.
2. Download this project (green **Code** button, then **Download ZIP**) and unzip it to **`C:\Ultron`**.
3. Double-click **`setup.bat`**. It installs everything and downloads the AI brain (about 2 GB, 10–30 min).
4. Double-click **`run.bat`**.
5. *(Optional)* Double-click **`install_autostart.bat`** so Ultron starts with Windows.

On the first start, Ultron asks you to **create a PIN** (4–8 digits).

## Use it

| Do this | What happens |
|---|---|
| Click the red bar at the top of the screen | The full dashboard opens: "Hello, sir." |
| `Ctrl + Space` (anywhere) | Opens Ultron and puts the cursor in the chat box |
| `Ctrl + Shift + Space` (anywhere) or the 🎙 button | **Talk to Ultron.** Speak, then pause: he answers out loud |
| `Esc` or the **⌃** button | Back to the small bar |
| 🔒 button or type "lock" | Locks Ultron; your PIN unlocks it |
| `Esc` while Ultron talks, click the orb, or type "stop" / "tais-toi" | Ultron stops talking |

### Things you can type (French or English)

| English | Français |
|---|---|
| set a 25 minute timer | mets un minuteur de 25 minutes |
| set a 10 min timer and remind me to drink water | minuteur 10 minutes et rappelle-moi de boire de l'eau |
| remind me at 18:30 to call mom | rappelle-moi à 18h30 d'appeler maman |
| remind me in 20 minutes to stretch | rappelle-moi dans 20 minutes de m'étirer |
| add objective read 30 pages | ajoute l'objectif lire 30 pages |
| open spotify / chrome / youtube | ouvre spotify / chrome / youtube |
| search best restaurants in Rabat | cherche meilleurs restaurants à Rabat |
| search youtube tajine recipe | cherche sur youtube recette tajine |
| remember that my mom's birthday is 3 January | souviens-toi que l'anniversaire de maman est le 3 janvier |
| lock | verrouille |
| *anything else* | the local AI brain answers |

To add apps or websites Ultron can open, edit **`config\apps.yaml`** in Notepad. Other settings (cities, model, PIN rules) are in **`config\settings.yaml`**.

## Talking to Ultron

1. Press **`Ctrl + Shift + Space`** (works even when the dashboard is closed) or click the **🎙** button in the chat.
2. You hear a short beep and the orb says **LISTENING**. Speak normally, in French or English.
3. Stop talking: after about one second of silence Ultron writes what you said in the chat (**UNDERSTANDING**) and answers by voice.

To finish early, press the shortcut or the 🎙 button again. `Esc` cancels. If you start talking while Ultron speaks, he goes quiet and listens.

Speech recognition (Whisper) runs **offline** on your laptop. Nothing you say leaves the computer.

| Setting (`listen:` in `config\settings.yaml`) | Effect |
|---|---|
| `model: small` | good French + English (default). `base` = faster but makes more mistakes |
| `silence_seconds: 0.9` | how long a pause ends your sentence |
| `max_seconds: 15` | longest sentence |
| `hotkey: ctrl+shift+space` | the talk shortcut |
| `device: null` | which microphone (`null` = Windows default) |

## Ultron's voice

Ultron speaks with a deep voice that runs offline:
- **English:** British male voice (Piper `en_GB-alan-medium`)
- **French:** male voice (Piper `fr_FR-tom-medium`)

A filter lowers the pitch and adds a light metallic ring and a little echo.

**Tune it** (Ultron doesn't need to be running):

```
.venv\Scripts\python scripts\voice_test.py                         # hear the current voice
.venv\Scripts\python scripts\voice_test.py --pitch 0.78 --metal 0.5 # deeper and more robotic
.venv\Scripts\python scripts\voice_test.py --clean                 # before and after the filter
.venv\Scripts\python scripts\download_voices.py --extra            # get other voices…
.venv\Scripts\python scripts\voice_test.py --compare               # …and compare them all
```

When you like a sound, copy the printed values into `config\settings.yaml` (section `voice:`) and restart Ultron.

| Setting | Range | Effect |
|---|---|---|
| `pitch` | 0.75 – 1.0 | lower = deeper (0.84 default) |
| `speed` | 0.8 – 1.3 | speaking speed |
| `bass` | 0 – 1 | low-end weight |
| `metal` | 0 – 1 | 0 = human, 1 = full robot |
| `reverb` | 0 – 1 | room echo |

If the voice files are missing, a normal Windows voice reads the answers instead.

## Where your data lives

Everything stays on your laptop:

- `data\ultron.db`: chat, objectives, reminders, memory and your PIN (stored as a secure hash, never in plain text)
- `models\`: the AI brain, the voices and the speech recognition

Only the weather (Open-Meteo), and searches you ask for, use the internet.

## Build progress

| Step | Status |
|---|---|
| 1. Setup scripts | ✅ |
| 2. Dashboard (liquid glass), top bar, PIN lock, typed chat, timers, reminders, objectives, weather, app opening, local AI brain | ✅ |
| 3. Deep voice (Piper, FR + EN, offline) | ✅ |
| 4. Voice input (Whisper, FR + EN, offline) | ✅ |
| 5. Wake word "Ultron" + voice ID + 3-strike lock | ⏳ next |
| 6. Spotify Premium control, volume, media keys | ⏳ |
| 7. Background web search read aloud | ⏳ |
| 8. Google Calendar + Telegram to your phone | ⏳ |

## Troubleshooting

- **"Brain not installed"** in the footer: run `setup.bat` again. If the AI engine fails to install, install Python **3.11** (not a newer version) and retry.
- **Answers feel slow:** in `config\settings.yaml`, set `model_file: "qwen2.5-1.5b-instruct-q4_k_m.gguf"` and run `.venv\Scripts\python scripts\download_models.py --small`.
- **Ultron doesn't hear you** (microphone error): Windows **Settings → Privacy → Microphone** → turn on *Allow desktop apps to access your microphone*. Check the right microphone is the default one in Windows sound settings.
- **"Voice input not installed"** in the footer: run `setup.bat` again (it downloads Whisper, about 480 MB).
- **Understanding is slow:** set `model: base` under `listen:` and run `.venv\Scripts\python scripts\download_whisper.py base`.
- **Something looks wrong:** run `run_debug.bat` to see error messages.
- **Run the tests:** `.venv\Scripts\python -m pytest tests`

See [`PLAN.md`](PLAN.md) for the full design.
