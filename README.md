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
| play my Focus playlist | mets ma playlist Focus |
| pause · next · previous | pause · suivant · chanson précédente |
| volume 40 · louder · mute | volume à 40 · monte le son · coupe le son |
| close Chrome · lock the computer · take a screenshot | ferme Chrome · verrouille l'ordinateur · fais une capture d'écran |
| search best restaurants in Rabat | cherche meilleurs restaurants à Rabat |
| who won the Raja match yesterday? | qui a gagné le match du Raja hier ? |
| what's the news? · latest news about Morocco | les actualités · les dernières nouvelles du Raja |
| what's the weather in Paris tomorrow? | quel temps fait-il à Marrakech demain ? |
| search youtube tajine recipe | cherche sur youtube recette tajine |
| remember that my mom's birthday is 3 January | souviens-toi que l'anniversaire de maman est le 3 janvier |
| lock | verrouille |
| *anything else* | the local AI brain answers |

To add apps or websites Ultron can open, edit **`config\apps.yaml`** in Notepad. Other settings (cities, model, PIN rules) are in **`config\settings.yaml`**.

## Only your voice: wake word and voice ID

**Set it up once** (about 1 minute, in a quiet room): click **Voice ID** at the top of the dashboard, type your PIN, then:
1. say **"Ultron"** 3 times, the way you'll call him;
2. read 4 short sentences (French and English) aloud.

After that:

| You do this | What happens |
|---|---|
| Say **"Ultron, ouvre Spotify"** (no key needed) | He checks it's your voice, then does it |
| Say **"Ultron"**, wait for the beep, then speak | Same, in two steps |
| Say **"Ultron, montre-toi"** / "show yourself" | Opens the dashboard |
| Someone else says "Ultron…" | Ignored. The dashboard closes and locks; your voice ("Ultron") opens it again |
| 3 unknown voices in a row | Voice unlocking stops. The dashboard opens **locked**: only your **PIN** unlocks it |

- He only reacts when a sentence **starts** with "Ultron". He doesn't listen while he's talking.
- The push-to-talk shortcut and the 🎙 button also check your voice.
- Your voiceprint stays on your laptop (`data\voiceprint.npz`). To record it again or delete it: click **Voice ID** and type your PIN.

| Setting (`config\settings.yaml`) | Effect |
|---|---|
| `wake: enabled: false` | turn off the "Ultron" wake word (keys and mic button still work) |
| `voice_id: threshold: 0.5` | stricter voice check (default `auto`, tuned when you record your voice) |
| `voice_id: max_strikes: 3` | unknown voices before only the PIN works |
| `security: lock_on_start: true` | start locked: say "Ultron" or type the PIN |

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

## Music and PC control

**Connect Spotify once** (about 3 minutes, needs your Premium account):
1. Click **Spotify · connect** at the top of the dashboard (or the music bar under the orb).
2. Click **Open**: the Spotify developer page opens. Log in and click **Create app** (any name and description).
3. In **Redirect URIs** paste `http://127.0.0.1:8765/callback` (the **Copy** button copies it), tick **Web API**, save.
4. Open the app's **Settings**, copy the **Client ID**, paste it in Ultron and click **Connect**.
5. A Spotify page asks you to agree: click **Agree**. Done. Ultron says "Spotify is connected, sir."

![Connecting Spotify](docs/screenshots/spotify-connect.png)

No password or secret is stored: only a login token in `secrets\` on your laptop. To disconnect, click **Spotify · on**.

| Say or type | What happens |
|---|---|
| "Ultron, play my Focus playlist" / "mets ma playlist Focus" | Your own playlist (Ultron finds the closest name) |
| "play Daft Punk" / "joue Get Lucky de Daft Punk" | The artist, or the song |
| "play the album Discovery" / "mets l'album Discovery" | The album |
| "play some jazz" / "mets du rap" | A matching playlist |
| "play my liked songs" / "mets mes titres likés" | Your Liked Songs |
| "pause", "resume", "next", "previous" / "pause", "reprends", "suivant", "précédent" | Controls the music |
| "what's playing?" / "c'est quoi cette chanson ?" | He tells you the song and artist |
| "like this song" / "j'aime cette chanson" | Adds it to your Liked Songs |
| "shuffle on" / "mode aléatoire" | Shuffle |
| "ouvre Spotify et mets ma playlist Focus" | Both at once |
| "volume 40", "louder", "a bit quieter", "mute" / "volume à 40", "monte le son", "baisse un peu le son", "coupe le son" | Windows volume |
| "close Chrome" / "ferme Spotify" | Closes the app (like clicking its ✕) |
| "lock the computer" / "verrouille l'ordinateur" | Locks Windows (`Win + L`) |
| "take a screenshot" / "fais une capture d'écran" | Saved in **Pictures › Ultron** |
| "hide" / "ferme-toi" | Back to the small bar |

- If Spotify isn't open anywhere, Ultron starts it on your laptop and plays there. If it's playing on your phone, he controls the phone.
- **Before you connect Spotify** (or with no internet): pause / next / previous still work with the keyboard media keys, and "play …" opens the search inside the Spotify app.
- The **music bar** under the orb shows the song, play / pause / next buttons and a Windows volume slider.
- Apps Ultron can close are in `config\apps.yaml` (`process:` line). He won't close File Explorer: Windows needs it.

## Web search, read aloud

Ask anything that needs today's information. Ultron says "One moment, sir. I'm looking it up.", searches in the background (DuckDuckGo, Bing, Brave, Wikipedia… no account, no API key), reads the top results with the local AI brain and **tells you the answer in one or two sentences**, with the sources it used. You can keep talking to him meanwhile.

| Say or type | What happens |
|---|---|
| "search best restaurants in Rabat" / "cherche meilleurs restaurants à Rabat" | Searches and reads the answer aloud |
| "who won the Raja match yesterday?" / "qui a gagné le match du Raja hier ?" | Questions about results, prices, news or "today" go to the web by themselves |
| "what's the news?" / "les actualités" | Today's top news (in French when you ask in French) |
| "latest news about Morocco" / "les dernières nouvelles du Raja" | News from the past week first |
| "open the results" / "ouvre les résultats" | Opens the full results page in your browser |
| "what's the weather in Paris tomorrow?" / "météo à Marrakech" | Weather for any city, not only Rabat and Salé |

![The web search card](docs/screenshots/web-search.png)

- The **Web search** card shows each search: *Searching… → Reading 5 sources… → the answer*. Click an answer to see it all; click a source (e.g. `hespress.com`) to open that page.
- Ordinary questions ("tell me a joke", "what's 5 plus 3?") stay with the offline brain: only the search goes online.
- Only the words of your search leave the laptop. Answers and the search history are stored in `data\ultron.db`.
- To turn web search off, set `enabled: false` under `search:` in `config\settings.yaml`: "search …" then just opens DuckDuckGo in your browser.

## Where your data lives

Everything stays on your laptop:

- `data\ultron.db`: chat, objectives, reminders, memory and your PIN (stored as a secure hash, never in plain text)
- `data\voiceprint.npz`: your voice ID (numbers describing your voice, not a recording)
- `secrets\`: your Spotify Client ID and login token (delete the folder to disconnect)
- `models\`: the AI brain, the voices, speech recognition and the wake word

Only the weather (Open-Meteo), Spotify, and searches you ask for, use the internet.

## Build progress

| Step | Status |
|---|---|
| 1. Setup scripts | ✅ |
| 2. Dashboard (liquid glass), top bar, PIN lock, typed chat, timers, reminders, objectives, weather, app opening, local AI brain | ✅ |
| 3. Deep voice (Piper, FR + EN, offline) | ✅ |
| 4. Voice input (Whisper, FR + EN, offline) | ✅ |
| 5. Wake word "Ultron" + voice ID + 3-strike lock | ✅ |
| 6. Spotify Premium control, volume, media keys, close apps, lock PC, screenshots | ✅ |
| 7. Background web search read aloud, news, weather for any city | ✅ |
| 8. Google Calendar + Telegram to your phone | ⏳ next |

## Troubleshooting

- **"Brain not installed"** in the footer: run `setup.bat` again. If the AI engine fails to install, install Python **3.11** (not a newer version) and retry.
- **Answers feel slow:** in `config\settings.yaml`, set `model_file: "qwen2.5-1.5b-instruct-q4_k_m.gguf"` and run `.venv\Scripts\python scripts\download_models.py --small`.
- **Ultron doesn't hear you** (microphone error): Windows **Settings → Privacy → Microphone** → turn on *Allow desktop apps to access your microphone*. Check the right microphone is the default one in Windows sound settings.
- **"Voice input not installed"** in the footer: run `setup.bat` again (it downloads Whisper, about 480 MB).
- **Understanding is slow:** set `model: base` under `listen:` and run `.venv\Scripts\python scripts\download_whisper.py base`.
- **"Ultron" isn't heard:** click **Voice ID** and record again, saying "Ultron" exactly as you do normally. Speak from where you usually sit.
- **It doesn't recognise you** (you get locked out): record your voice ID again in the same room you use it in; or set `voice_id: threshold: 0.35` (more tolerant).
- **"Voice ID · not installed"** at the top: run `setup.bat` again (step 7 downloads about 45 MB).
- **Spotify: "INVALID_CLIENT: Invalid redirect URI"** in the browser: in your Spotify app settings the redirect URI must be exactly `http://127.0.0.1:8765/callback` (not `localhost`).
- **Spotify: "port 8765 is busy":** another program uses that port. In `config\settings.yaml` change `redirect_uri` to e.g. `http://127.0.0.1:8777/callback`, and add the same address in your Spotify app.
- **Spotify: "needs Premium"** or **"refused":** Spotify only lets Premium accounts control playback, and since February 2026 the developer app's owner must have Premium too. Log in to the developer page with your Premium account.
- **"Spotify isn't open on any device":** open Spotify once and log in; Ultron can then wake it up by himself.
- **Volume doesn't change:** run `setup.bat` again (it installs `pycaw`); without it Ultron uses the volume keys, in steps of 2 %.
- **Search says "I can't reach the internet right now":** check the Wi-Fi. If it keeps happening, a search engine may be refusing for a while: wait a minute and retry, or say "open the results".
- **Search answers are slow** (more than 30 seconds): set `results: 3` under `search:` in `config\settings.yaml`, or use the smaller brain (see "Answers feel slow").
- **"Web search isn't installed":** run `setup.bat` again (it installs `ddgs`).
- **Something looks wrong:** run `run_debug.bat` to see error messages.
- **Run the tests:** `.venv\Scripts\python -m pytest tests`

See [`PLAN.md`](PLAN.md) for the full design.
