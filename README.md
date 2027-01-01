# ULTRON

A private voice assistant for Windows, Mac and Linux, in red and black liquid glass. It speaks French and English and runs on your own computer.

![Ultron dashboard](docs/screenshots/dashboard.png)

## Install (once)

| Your computer | On GitHub, **Actions** | Download |
|---|---|---|
| Windows 10 or 11 | *Windows build and tests* | **Ultron-Setup** |
| Mac with an Apple chip (M1 and later) | *Mac and Linux builds and tests* | **ultron-mac-apple** |
| Mac with an Intel chip | *Mac and Linux builds and tests* | **ultron-mac-intel** |
| Linux (Intel or AMD) | *Mac and Linux builds and tests* | **ultron-linux-x64** |
| Linux (ARM) | *Mac and Linux builds and tests* | **ultron-linux-arm64** |

The dashboard, the brain, the voices and everything he can do are the same on the three systems; what differs is in [On a Mac](#on-a-mac) and [On Linux](#on-linux). The rest of this page says "Windows" where it talks of the first one.

### On Windows

1. On GitHub, open **Actions** → *Windows build and tests* → the latest green run → download **Ultron-Setup** and unzip it: there is one file, **`Ultron-Setup.exe`**.
2. **Double-click it** and say Yes. Windows may show a blue "Windows protected your PC" window, because the file has no paid signature: click **More info**, then **Run anyway**.
   - *First time:* Ultron goes into `C:\Ultron`, with an icon on the desktop and in the Start menu, and starts.
   - *Update:* the same double-click. It finds the Ultron you have, closes him, replaces only his program and starts him again. Your conversations, memories, settings, keys and models stay. If something goes wrong, the old version is put back.
   - *Remove him:* Windows Settings → Apps → Ultron → Uninstall. It asks before touching anything that is yours.

   Ultron downloads what he needs by himself (the AI brain that fits your PC, his voices, speech recognition, the wake word, voice ID and Face ID, about 3.5 GB) and tells you in the chat how far he is. You can talk to him meanwhile. Prefer no installer? **ultron-windows**, on the same page, has the files alone: put them in a folder of their own and start `ultron.exe`.
3. *(Optional)* To start Ultron with Windows, click the **⚙** gear at the top of the dashboard and turn on **Start with Windows**.

A double-click opens the whole dashboard. When Ultron starts with Windows, he is a small bar at the top of the screen: click it. If he can't start, a message window says why.

On the first start, Ultron asks you to **create a PIN** (4–8 digits).

**Something missing or not working?** Run **`ultron.exe --check`** (from a command prompt in that folder). It writes `data\check.txt`: this PC, what is installed, what is missing and what to do (no passwords or tokens in it), handy to paste when asking for help. `ultron.exe --check-speed` times the AI brain on your laptop. `ultron.exe --setup` downloads everything missing right away.

Ultron runs only once: if it already started with Windows, double-clicking `ultron.exe` just opens its dashboard.

### On a Mac

Needs macOS 13.4 or later.

1. Unzip the download, open the **`.dmg`** and drag **Ultron** into **Applications**.
2. Open him. macOS says it can't check him, because he has no paid Apple signature: click **Done**, then **System Settings → Privacy & Security**, and at the bottom **Open Anyway**. Once is enough.
3. macOS asks before he may use the **microphone** (to hear you) and the **camera** (Face ID). **Use my PC** and the media keys need **Accessibility**, and screenshots need **Screen Recording**: macOS opens the right page the first time. After an update, macOS may want these switched off and on again.

- His files (memories, settings, keys, models) are in **`~/Library/Application Support/Ultron`**. To update, drag the new Ultron over the old one: they stay. To remove him, throw Ultron and that folder away.
- Ask him from anywhere with **Option + Space**.
- On an Apple chip the brain runs on its graphics part (Metal) when that is quicker.
- From a terminal: `/Applications/Ultron.app/Contents/MacOS/ultron --check` (or `--setup`, `--check-speed`).

### On Linux

Needs Ubuntu 24.04, Mint 22, Debian 13, Fedora 40 or anything as recent (glibc 2.39).

- **Ubuntu, Mint, Debian:** `sudo apt install ./Ultron_*.deb`, then open Ultron from your apps.
- **Fedora, openSUSE:** `sudo dnf install ./Ultron-*.rpm`
- **Any other:** the **`.AppImage`**: allow it to run (right click → Properties, or `chmod +x`) and double-click it.

- His files are in **`~/.local/share/Ultron`**: updating or removing the program doesn't touch them.
- With a graphics card and its Vulkan driver, the brain runs on it when that is quicker.
- **Wayland** (the usual on Ubuntu and Fedora) lets no program listen to keys everywhere or press them for you without asking. For the shortcut from anywhere, add one in your system's keyboard settings that runs `ultron`. For **Use my PC** and screenshots, your system asks you to allow it. On X11 nothing has to be done.
- From a terminal: `ultron --check` (or `--setup`, `--check-speed`).

## Use it

| Do this | What happens |
|---|---|
| Click the red bar at the top of the screen | The full dashboard opens: "Hello, sir." |
| `Ctrl + Space` (anywhere) | Opens Ultron and puts the cursor in the chat box |
| `Ctrl + Shift + Space` (anywhere) or the 🎙 button | **Talk to Ultron.** Speak, then pause: he answers out loud |
| The arrow in the chat, or `Enter` (`Shift + Enter`: a new line) | Sends what you wrote. While Ultron thinks, the arrow is a square: click it and he stops |
| `Esc` or the **⌃** button | Back to the small bar |
| 🔒 button or type "lock" | Locks Ultron; your PIN unlocks it |
| `Esc` while Ultron talks, click the orb, or type "stop" / "tais-toi" | Ultron stops talking |

**The chat bar.** Under your text:

- **+** or `@` says where to look: `@web`, `@youtube`, `@spotify`. `/` lists what he can do: `/picture`, `/video`, `/3d`, `/code`, `/timer`, `/remind`, `/pc`, `/design`. Type the rest after it ("/timer 10 minutes"), in English or French.
- **Which AI answers.** *Automatic* follows the usual order. Choose ChatGPT, Claude or Grok to ask that one first (if it can't answer, the next one does), or *This PC* so that nothing leaves it. With *Local only* on, the internet ones are greyed out.
- **How much effort**, from *Low* (one short sentence, the fastest) to *Max* (the most detail, the slowest). With the brain on this PC it sets how long the answer may be, so *Max* can take minutes on a small laptop. With an online AI it can cost more.

While he thinks, nine small lights turn in the chat with a stopwatch, then: "Done in 1.2s", "Stopped after" or "Failed after".

**His avatar.** With the dashboard closed, the small bar shows Ultron as a soft little thing with two eyes, and another one for each thing he does. One melts into the next, in the colour of your dashboard:

| He is | |
|---|---|
| waiting / nothing for two minutes / locked | a ghost / a sleeping cat / a sleeping shield |
| listening / thinking / talking | a bunny / a brain / a speech bubble that moves its mouth |
| searching the web / using your PC / needs your yes | a magnifier / a controller / a question mark |
| making a video / a picture / a 3D model | a camera / a palette / an egg |
| in his 3D library / in Blender / changing the dashboard | a book / a rocket / a paint brush |
| downloading / learning / finished | a cloud / a sprout / a happy star |
| playing music / writing your code / telling you the day's news | headphones / a wizard's hat / a mug |
| ringing for a timer or a reminder / answering your phone / in your calendar | a bell / a phone / a calendar |
| telling you the weather / at work in your home | an umbrella / a light bulb |
| waking his brain up / stopped by a problem | a barbell / a cross little bull |

During a long job the bar also says what it is and for how long. With "reduce motion" on in Windows, the avatar stays still. The shapes and movements come from [Open Bot Avatar](https://github.com/dominikscholz/open-bot-avatar) by Dominik Scholz ([MIT](docs/licenses/open-bot-avatar.txt)); the headphones, bell, phone, calendar and umbrella are Ultron's own, and so is the Rust that draws them all.

### Things you can type (French or English)

| English | Français |
|---|---|
| set a 25 minute timer | mets un minuteur de 25 minutes |
| set a 10 min timer and remind me to drink water | minuteur 10 minutes et rappelle-moi de boire de l'eau |
| remind me at 18:30 to call mom | rappelle-moi à 18h30 d'appeler maman |
| remind me in 20 minutes to stretch | rappelle-moi dans 20 minutes de m'étirer |
| add objective read 30 pages | ajoute l'objectif lire 30 pages |
| open spotify / chrome / youtube | ouvre spotify / chrome / youtube |
| **wake up Ultron, daddy's home, open Spotify, Steam and Discord** | **réveille-toi Ultron, papa est là, ouvre Spotify, Steam et Discord** |
| play my Focus playlist | mets ma playlist Focus |
| pause · next · previous | pause · suivant · chanson précédente |
| volume 40 · louder · mute | volume à 40 · monte le son · coupe le son |
| close Chrome · lock the computer · take a screenshot | ferme Chrome · verrouille l'ordinateur · fais une capture d'écran |
| search best restaurants in Rabat | cherche meilleurs restaurants à Rabat |
| who won the Raja match yesterday? | qui a gagné le match du Raja hier ? |
| what's the news? · latest news about Morocco | les actualités · les dernières nouvelles du Raja |
| what's the weather in Paris tomorrow? | quel temps fait-il à Marrakech demain ? |
| what's on my calendar tomorrow? | qu'est-ce que j'ai demain ? |
| add dentist tomorrow at 15:00 to my calendar | ajoute dentiste demain à 15h à mon agenda |
| send that to my phone · find my phone | envoie ça sur mon téléphone · fais sonner mon téléphone |
| search youtube tajine recipe | cherche sur youtube recette tajine |
| remember that my mom's birthday is 3 January | souviens-toi que l'anniversaire de maman est le 3 janvier |
| **use my PC to** write a note in Notepad | **utilise mon PC pour** écrire une note dans le Bloc-notes |
| **make the dashboard blue** · hide the weather card | **mets le tableau de bord en bleu** · cache la carte météo |
| **add a widget** that shows my CPU · redesign the dashboard | **ajoute un widget** horloge · modifie le tableau de bord… |
| undo · reset the dashboard | annule · réinitialise le tableau de bord |
| lock | verrouille |
| *anything else* | the AI answers (ChatGPT, Claude or Grok if you added a key, otherwise the brain on this laptop) |

To add apps or websites Ultron can open, edit **`config\apps.yaml`** in Notepad. Other settings (cities, model, PIN rules) are in **`config\settings.yaml`**.

## Only your face: Face ID

Your face opens Ultron. A small window slides down at the top of the screen and shows you in a circle; look at the camera, then turn your head the two ways he asks (left, right or up, others each time). The ring fills, a check mark appears, and the dashboard opens.

**Set it up once** (20 seconds, in good light): click **Face ID** at the top of the dashboard, type your PIN, then look ahead, left, right and up. No picture is kept: only numbers, in `data\faceid.json`, on this PC. Nothing goes to the internet.

**Both eyes open, mouth closed.** An eye closed or the mouth open: he says "Open both eyes" or "Close your mouth", and doesn't open until you do. A normal blink is no trouble. It is the same when he learns your face, so the first scan is a clean one. If you set up Face ID with an older Ultron, it goes on working; scan your face once more and he also learns how open your own eyes usually are.

**Why a photo doesn't open it.** An iPhone has a depth sensor; an ordinary webcam doesn't. So Ultron measures depth from movement: when a head turns, the nose moves in front of the cheeks, which a photo or a screen never does, however it is held. Four things must all be right: your face from the front *and* from the side, real depth, the moves he asked for (a film of you doesn't know them), and a model that spots screens. Three faces refused: only the PIN opens then, even after a restart.

**What it can't stop:** a realistic mask made to look like you, or a program that replaces the camera with a computer-made face that moves live. It is not as strong as Apple's sensor. An identical twin may pass too.

**Then your voice.** Once open, voice ID (below) says who is talking: another voice is ignored, and Ultron closes; he wants your face again. With Face ID on, your voice alone no longer opens him. Say "Ultron, what time is it?" while he is closed, and he looks at your face first, then answers. Your own phone (Telegram) still gets answers while he waits for your face.

In **Settings**: which camera (the first one by default), and when to ask again (every time, after 5 or 15 minutes without using him, or only at the start). `ultron.exe --check-face` tests the camera and writes `data\face-check.txt`.

The four small models (45 MB, downloaded once from Hugging Face, `models\faceid`): [YuNet](https://huggingface.co/opencv/face_detection_yunet) finds the face, [MediaPipe's face mesh](https://huggingface.co/t9749/mediapipe-face-landmarker-onnx) its points, [MiniFASNet](https://huggingface.co/garciafido/minifasnet-v2-anti-spoofing-onnx) spots photos and screens, [SFace](https://huggingface.co/opencv/face_recognition_sface) tells whose face it is.

## Only your voice: wake word and voice ID

**Set it up once** (about 1 minute): click **Voice ID** at the top of the dashboard, type your PIN, then:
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
- **Not sure it's you** (a cold, a noisy room, one short word)? He asks you to say it again, and does nothing meanwhile. The third time in a row counts as an unknown voice.
- **Tested with bad sound:** quiet, too loud, echo, a cheap microphone, a fan, hiss, a keyboard, music, sound that cuts out, someone far away. Loud music is still the hardest: turn it down, or use the 🎙 button.
- **Voice ID can't tell a good recording of you from you.** Your PIN or Face ID protects against that.
- Did you record your voice with an older Ultron? Click **Voice ID** and record it once more: he then hears "Ultron" much better in a noisy room.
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

## Online AIs: ChatGPT, Claude, Grok (optional)

Without any key, the AI brain on this laptop answers: free, offline, private. To get smarter answers, click the
**AI** chip at the top of the dashboard and paste one or more keys:

| AI | Where to get the key |
|---|---|
| ChatGPT | platform.openai.com → API keys |
| Claude | console.anthropic.com → API keys |
| Grok | console.x.ai → API keys (starts with `xai-`) |

Ultron asks them in this order: ChatGPT, then Claude, then Grok, then this laptop. When one has no credit left,
refuses its key or is busy, the same question goes to the next one at once, and Ultron tells you ("ChatGPT has no
credit left, sir. Claude answers from now on."). The **Test** button checks a key. Change the order or the models
in `config\settings.yaml` (`ai.order`). The keys stay in `secrets\ai.json` on this laptop; with a key saved, your
messages go to that company to get the answer.

**"Local only" is on when you install Ultron** (Settings, first line): no online AI is asked anything, even with a key saved. Turn it off to use
your keys. Questions about your own files are always answered on this laptop, whatever this setting says.

### Tools for the AIs (MCP)

MCP is the common way to give an AI tools: your notes, a folder, a calendar, a database… Many programs and websites offer such a
"tool box". Click the **AI** chip, then **Tools for the AIs · MCP**:

1. Choose a ready-made one (table below), press **Get a key**, paste the key and press **Add**. Or choose **Something else** and paste
   what the page of the tool box tells you: a command (`npx -y @modelcontextprotocol/server-filesystem C:\Notes`), an address
   (`https://…/mcp`), or its settings (`{ "mcpServers": … }`). Add its key if it needs one, and press **Add**.
2. Ask Ultron in your own words: "read karim.txt in C:\Notes and tell me when I meet Karim".
3. He says which tool he wants and with what, and waits: **yes**, **no**, or **always**. The window shows every tool and lets you switch it
   between *Asks first* and *Allowed*. When a tool changes its description, he asks again.

| Ready-made | What it gives the AIs | What you need |
|---|---|---|
| Firecrawl | search the web, read whole pages | a Firecrawl key |
| Perplexity | answers from the web of today | a Perplexity key, with credit |
| Composio | Gmail, Slack, GitHub and many more with one key | a Composio key; connect each app on its website |
| Instagram | through Composio | the same, and a Business or Creator account |
| Discord | read and write in your servers | the token of your own bot; Node.js |
| HeyGen | videos with a talking avatar | a HeyGen key, with credit; uv |
| Notion | your Notion pages | a Notion key; Node.js |
| Files, Memory | one folder; a notebook of facts. Both on this PC | Node.js |
| Excel | makes and changes Excel files in one folder, on this PC | uv |
| Documents | reads PDF, Word, PowerPoint and Excel files, and web pages | uv |
| Browser | opens websites in its own window, clicks and fills in | Node.js, and Edge (Windows) or Chrome |
| GitHub | your code, issues and pull requests | a GitHub key; tick only what he may do |
| Hugging Face | finds AI models, data and papers | nothing; a free key also shows your own |
| Exa, Tavily | search the web | Exa: nothing, or a key; Tavily: a key |
| Context7 | the newest manuals of programming tools | nothing, or a free key |
| DeepWiki, Microsoft Learn | explain public GitHub projects; Microsoft's own help | nothing |
| Airtable | your tables | an Airtable key; tick only what he may do |
| ElevenLabs | voices, sounds and music, saved on your desktop | an ElevenLabs key, with credit; uv |

ChatGPT, Claude, Grok and the brain on this laptop can all use them. Good to know:

- Only Files, Memory and Excel stay on your PC. All the others can go online, so they aren't used while "Local only" is on.
- With Browser and Documents the AI reads pages and files that others wrote. Keep **Asks first** there: a page may try to give him orders.
- Keep **Asks first** for what posts, sends or deletes. With Composio one tool runs all the others: *Allowed* there covers all your apps.

- A command starts a program on your PC **with your rights**: add only what you trust. Many need Node.js (`npx`) or uv (`uvx`) installed first.
- The AI that answers reads what the tool found. With "Local only" on, that is the brain on this laptop, and tool boxes on the internet
  aren't used. A program on your PC can still go online by itself: Ultron can't prevent that.
- The brain on this laptop is small: ask for one thing at a time, and name the tool box or the file.
- Tool boxes that want you to sign in with a browser window don't work yet, only those with a key or without one.
- Your list and its keys stay in `secrets\mcp.json` on this laptop.

## The brain on this PC

With 8 GB of memory or more, Ultron thinks with **Gemma 4 E2B**, in the version Google trained to be small (2.6 GB, downloaded once from Hugging Face). A second, tiny brain guesses the next words and Gemma only checks them: the answers are the same, sooner. A smaller PC gets Qwen2.5.
If you had the Qwen brain, it keeps answering until the new one is there. Both run only on this laptop: nothing you say leaves it.

| Measured on the same 4 processor cores | Before (Qwen2.5 3B) | Now (Gemma 4 E2B with its helper) |
|---|---|---|
| Ultron's own exam (136 questions) | about 86% | about 94% |
| Words written per second | 8.4 | about 10 |
| Memory while awake | about 3.6 GB | about 4.3 GB |

**A graphics card with memory of its own** (an NVIDIA GeForce, an AMD Radeon, 4 GB or more for Gemma) can run the brain several times quicker. Ultron looks for one by himself. The first time, he tries it apart from himself for a minute or two, so a bad driver can't close him, and uses it only if it is clearly quicker. `ultron.exe --check` says what he found. The graphics inside an Intel processor (UHD 620) borrow the PC's own memory: the processor stays quicker, so they aren't used. To never use the card: `card: false` under `brain:` in `config\settings.yaml`.

If the PC gets slow, close the browser, or turn off Settings → **Gemma brain**: the lighter one is back in a few seconds (downloaded first if you never had it).
An older `models\gemma-4-E2B-it-Q4_K_M.gguf` (3.1 GB) isn't used any more: you can delete it.

## Games and work: he stays out of the way

**A game starts: Ultron closes.** All of him: the dashboard, the top bar, the brain, the voice, the ears and the tool programs he started. Nothing stays behind, so the game has the whole processor, memory and graphics card. It takes about 2 seconds.

- He knows games by where they are (Steam, Epic, Riot, GOG, Ubisoft, EA, Xbox, Rockstar, Battle.net), by their name (Minecraft, Roblox, Valorant, GTA, Fortnite, emulators...), by Windows' own list of games, and when a program takes the whole screen as only games do. Steam or the Epic launcher alone don't close him.
- **He doesn't come back by himself after the game**: open him again. He then says when he closed and for which game. While he is closed, reminders and your phone can't reach him.
- He is wrong about one? Say *"Paint is not a game"* / *"Paint n'est pas un jeu"*. He missed one? *"Heroes 3 is a game"* / *"Heroes 3 est un jeu"* (the name of its program).
- A game that was already open when you start Ultron doesn't close him: you opened him on purpose.
- *Settings → Close for games* turns it off.

**Two PCs: play on the strong one, let the other one work.** If a linked PC lends its power, Ultron doesn't close: he stays on the gaming PC, tiny, and the two share the work.

1. Put Ultron on both PCs and link them: [Home](#home-several-pcs-and-the-devices-around-them).
2. On the **weaker** PC, open Home and choose *This PC lends the others: a little power* (or *all its power*). Leave it on while you play.
3. That's all. Start your game on the strong PC. *Settings → Share while I play* turns it off.

| | The other PC | The gaming PC |
|---|---|---|
| Thinks (answers, code, translations) | yes: half of its processor with *a little power*, a quarter while somebody works on it, all of it with *all its power* | only if the other one can't, and only if the game leaves enough memory and processor |
| Turns your voice into words | yes | only if the other one can't |
| Hears "Ultron", speaks, opens apps, timers | | yes: the microphone, the speakers and your apps are there |
| Graphics card | | never: it is the game's |
| Memory for the brain | yes | given back when the game starts |

- **The balance** is looked at every 2 seconds: a quarter of the gaming PC's cores at most, an eighth when its processor is 60 % busy, one core from 85 %, plus one for his voice and ears. It is always less than the other PC gives (one core when that one gives one or two). On Windows and Linux the game never meets him on the other cores, and on Windows it also goes first everywhere.
- The bar goes behind the game and draws 2 pictures a second. Training, pictures, videos and 3D models wait until you have finished.
- Home shows who does how much. The other PC never asks the gaming one for anything.
- After the game everything comes back by itself, the graphics card too.
- **If the other PC goes off during the game**, Ultron closes after about 45 seconds, as if there had never been one (with *Close for games* off, he stays, tiny).
- One answer is written by one PC. Cutting it in two over Wi-Fi would make it slower.
- In my test (a pretend game of 60 pictures a second, two halves of one computer as the two PCs, the 3 GB brain): the game fell to 36 pictures a second while the same PC wrote an answer, and stayed at 60 while the other one did. On the gaming side Ultron went from 3.4 GB of memory to 0.13.
- An old PC thinks slowly: that is the price for a game that stays smooth. What you say and ask goes to it encrypted, over your home network only, and isn't saved there.

**You work in another program** (coding, a browser, Blender): Ultron goes easy on the PC. *Settings → Go easy on this PC*, on by default:

- His brain uses half of the processor's cores, and on Windows your programs always go first. His answers are slower meanwhile (about 1.7 times in my test); in his own dashboard he is at full speed.
- On a graphics card he makes pauses between the words, longer ones from 75 °C, and from 83 °C he works at most a fifth of the time until it has cooled down. (The temperature is read from NVIDIA cards, and from AMD ones on Linux.)
- The dashboard draws 8 pictures a second instead of 24. Training waits.
- **The brain sleeps after 10 minutes without a question** (3 when an online AI answers first) and gives its memory back: 4 GB in my test with Gemma. It wakes when you say "Ultron", open the dashboard or ask something, and remembers what it had read, so only loading the file takes time: 2 seconds in my test, longer from a hard disk (then it also sleeps later).
- **His ears sleep too** after 10 minutes without a word (half a GB). They wake up while you are still saying "Ultron, …". The small part that listens for his name never sleeps.
- **He reads ahead.** When he has finished an answer, the brain here reads it with the rest of the conversation, so your next question starts at once. The same ten questions took 2.2 s each on average instead of 3.8 s (Gemma, 4 cores, no graphics card).
- **He remembers his instructions.** He no longer reads them again at every start: they are kept beside the brain (`models\*.read`, 7 MB, only his own instructions, never your conversations): 1.4 s instead of 6.4 s. After an update he reads them once more.
- **The dashboard draws less.** Everything moves at the same 24 pictures a second; before, small things made the whole window be drawn 60 times a second. Blurring is only used where it can be seen. One picture costs a sixth of what it did, and the small bar half.

**He adapts to what is around him.** *Settings → Adapt to what’s around*, on by default. He looks every 20 seconds, asks only Windows (or macOS, Linux), and everything comes back by itself. The bottom bar says what he is adapting to.

| Around him | What he does |
|---|---|
| The laptop is on its battery | half of the processor for his brain, 12 pictures a second instead of 24 |
| The battery is at 20 % or less | he tells you once, 8 pictures a second, and his brain sleeps after 3 minutes without a question |
| Less than 0.7 GB of memory is free | his brain sleeps after 1 minute without a question, until 1.4 GB is free again |
| No Wi-Fi and no cable | the online AIs aren't tried: the brain of this PC wakes up and answers at once. When the network is back, so are they |
| A loud room | he speaks louder. He compares the noise between your words with the days before, so he first has to hear you a few times. Only that number is kept, on this PC |
| From 22:00 to 7:00 | he speaks more softly, unless the room is loud |
| Any screen | the whole dashboard fits from about 700x400 points up to 4K and beyond, and an upright screen has its own layout. Another monitor or resolution: he takes its size in about 3 seconds. (This one is always on) |

## Coding

Ask in your own words, by voice, typing or phone: "Write a Rust function that...", "Corrige ce code : ...", "make me a web page with...". Then go on: "make it faster", "ajoute des commentaires", "continue".
The code appears in a box with a **Copy** button; he says the explanation aloud, never the code.

- **Coding brain** (Settings → **Coding brain**, on by default): Gemma 4 E2B, the best at code of the small brains I tried, better than one made only for code. On an 8 GB PC it is also his main brain, so he starts at once. If you turned **Gemma brain** off, he downloads it at your first coding question (2.6 GB) and uses it only for code; changing places takes some seconds, because 8 GB of memory has no room for both.
- **He learns your code**: add your files in the **Training** panel (`.rs`, `.py`, `.js`, `.html`...). Then "in my project, what does `load_all` do?" is answered from them, and only by the brain on this PC.
- **He checks before he shows you**: if Rust, Python or Node.js is installed on the PC, its compiler reads the code (without running it), and Ultron corrects what it refuses.
- With **Local only** on (the default), it all stays on this laptop. Try the code yourself before you trust it: it can still be wrong, above all long programs.

The coding exam: 65 tasks in Rust, Python, JavaScript, C, C++, SQL and HTML, where the code is really run against tests. 24 of them were kept apart and never used to improve his instructions.

| Who writes the code | First 41 tasks | 24 kept apart | All 65 |
|---|---|---|---|
| Ultron before (usual brain, chat instructions) | 16 | 10 | 26 |
| Usual brain, new coding instructions | 20 | 14 | 34 |
| Qwen2.5-Coder 3B, a brain made only for code | 26 | 18 | 44 |
| Gemma 4 E2B, the older 3.1 GB file | 32 | 20 | 52 |
| **Coding brain now (Gemma 4 E2B, 2.6 GB, with its helper)** | **31** | **17** | **48** |

The new file does a few tasks fewer than the older one (4 of 65, which can also be luck); it was chosen because it is lighter, quicker, and the same brain does everything, with no waiting while two brains change places. This is a brain that already knows how to code, with better instructions and a compiler to correct him; its weights were not trained further. He uses about 4.3 GB of memory while he codes, so close heavy programs on an 8 GB PC.

## Training: Ultron learns from your files and your habits

Click the **graduation cap** at the top of the dashboard.

- **Add files / Folder:** PDF, Word, PowerPoint, Excel, OpenDocument, e-books, web pages, text and code (60 MB each at most). Ultron can answer from them at once
  ("What is the budget in my Atlas file?"). Videos, scanned PDFs and `.blend` files have no text to read. Photos are kept for 3D models (below).
- **What to study:** Design, 3D modelling, Coding, Blender, VS Code, and any subject you add. With *Read public guides on the internet* on, he reads about
  55 pages (the Blender manual, Wikipedia, MDN, the VS Code, Rust and Python guides). For your own subjects he searches the web for the name you typed.
- **When:** *Start training now*, or every day at a time you choose, for 30 minutes to 8 hours. Leave the PC on and plugged in: Ultron can't wake it, and
  he stops under 40 % of battery. You can still talk to him: he pauses at once and goes on later.
- **Your habits:** what you ask on this PC three days at about the same time (or at the start of your day) becomes a habit, and he does it by himself, for
  example your morning timer. Say **"stop doing that"** and he never does it again. For an app you open every day, he asks first: switch it on in the list.
- **Undo the last training**, remove one file, or **Forget everything**.

In the chat: "start training mode", "train every night at 2 am", "learn about lighting in Blender", "what have you learned?", "forget your last training"
(and in French: « lance le mode entraînement », « entraîne-toi chaque nuit à 2 h »…).

**What training really is.** The AI's model file doesn't change: that needs a big graphics card. Ultron reads, writes his own notes, and looks them up when you ask
something. He knows more, but he doesn't become a cleverer AI. Knowing Blender's manual also doesn't make him a modeller: how he works in Blender is just below.

**What stays here.** Your files, his notes and your habits are only in `data\learn.db` on this laptop. For habits he notes what you ask and which program is in front: never
what you type, what is on the screen or window titles. Turn it off with *Notice what I do every day*. The internet is only used to download public pages, and to
search the names of subjects you add. If you ask from your phone, the answer goes through Telegram, like every message there.

## Ultron uses your PC when you ask

Say or type **"use my PC to…"** ("utilise mon PC pour…"). Ultron shrinks to the bar and then, one step at a time, looks at the window in
front, opens apps and pages, clicks and types. The bar shows each step. He tells you when it's done (on your phone if you asked from there).

- **It needs an online AI** and *Local only* turned off (ChatGPT, Claude or Grok, see above): the brain on this laptop is too small for it. Each step is one question to that AI, so
  a task costs more than a chat answer. At most 30 steps or 8 minutes.
- **What the AI sees:** the names of buttons and fields and the text of the window in front, as Windows gives them to screen readers. No pictures, and
  never what is in a password field. Close what is private first.
- **The first time he asks your permission.** Turn it off again in Settings: *Use this PC when I ask*.
- **He asks yes or no first** before he sends, buys, deletes, installs, opens a site you didn't name or runs a command. Answer in the box, by voice, in the chat or
  from your phone. No answer in 2 minutes: he stops. He recognises these by the words on screen, so watch him with anything important.
- He never types passwords, codes or bank cards.
- **To stop him:** `Esc`, "stop", or lock Ultron.

Windows that run as administrator, and some games and apps that tell screen readers nothing, can't be used.

### Show him how, and he goes on

Click the **eye** at the top of the dashboard (or say **"watch me"**, "regarde-moi faire").

1. **Explain** what to do, exactly, in the box. You can also only explain, without showing.
2. Click **Let him watch my PC**. The dashboard shrinks to the bar. Do the work once, as usual. What you say to him meanwhile is noted as
   an explanation. Open him again and click **I'm done** (or say "done", "c'est fini").
3. Look at the steps he noted. Leave one out, or correct what is written.
4. Choose:
   * **Continue from here** ("continue", "à toi"): he goes on in the same way with what is left. This needs an online AI, which gets your
     explanation, the steps and the names on the screen. The rules above hold: he asks before anything risky, and stops with "stop" or Esc.
   * **Do exactly the same**, up to 50 times ("do it again 3 times", "refais-le"): the same steps, without any AI. Nothing leaves this PC. If a button
     isn't there any more, he stops and says at which step.

What he notes: the name of what you click, what a field says once you have written in it, and shortcuts like Ctrl+S. **He takes no picture,
and never records which letters you press.** Password, code and bank card fields are left out. The lessons stay in `data/shown.json`;
the ✕ next to a lesson forgets it. On Linux this needs an X11 session: Wayland hides your clicks from every program.

## Several apps at once, without freezing the PC

**"Wake up Ultron, daddy's home, open Spotify, Steam and Discord."** He opens them **one by one**: the next one starts when the one before is
open and the PC is calm again, and he says so ("Spotify is ready. Next, Steam.").

- **He looks at the memory first.** If an app wouldn't fit beside Windows, himself and what is already open, he doesn't open it and tells you aloud: "Steam would be too
  much for your PC, sir…", which program takes the most, and "Shall I open it anyway?". Say **yes**, or **open it anyway**, and he does.
- He begins with an idea of what each app takes, then **measures it on your PC** and remembers (`data/apps.json`), so his warnings get better with use. A game that grows
  a lot after it has started can still fill the memory.
- If an online AI can answer meanwhile, he puts his own brain to sleep to make room, and wakes it up later.
- An order may follow: "open Spotify and Discord **and play some jazz**". **"Stop"** ends the list; what is open stays open.

## Ultron works in Blender

Say what you want. Ultron opens Blender himself, connected to him, and works in it through Blender's own scripting: nothing to install in Blender.
He can also do it **in front of you, with your mouse and Blender's shortcuts**: see [Live, with your mouse](#live-with-your-mouse).

| Say | What happens |
|---|---|
| "Open Blender" | opens it, connected to Ultron |
| "Add a red cube in Blender", "Dans Blender, ajoute trois petites sphères bleues" | done at once, without any AI |
| "Make a small house with a blue roof in Blender" | a ready-made model: table, chair, stool, bench, bed, sofa, shelf, lamp, house, castle, tree, pine, snowman, car, rocket, robot, sword, mug, stairs |
| "Put a gold sphere on the table", "make it bigger", "move it left 2", "make the roof green", "rotate it 45 degrees", "delete it" | you needn't say "Blender" again for 5 minutes |
| "Make a village with three houses and trees in Blender" | an AI plans it, then Ultron builds it |
| "Render", "save it", "export it as STL", "what's in my scene?", "undo" | pictures, scenes and exports go to `data\blender`; a file you opened yourself is saved in its own place |

- **With *Local only* on** (as it is from the start), the brain on this PC does the planning. It is small: good at choosing and placing the ready-made models, poor at inventing
  complicated shapes. A bigger AI on the internet does those much better, if you turn *Local only* off; it then gets your sentence and the names, places and sizes of the objects.
- **One request is one step** (except live): "undo" (or Ctrl+Z in Blender) takes all of it back. If something goes wrong halfway, Ultron puts everything back.
- **Open Blender through Ultron.** If you started it yourself, he can't work in it: save, close it, and ask him to open it. You can open your files in it as usual.
- An AI can only choose from Ultron's list of actions, each one checked. It can't run code, delete files or choose where files go, and it saves or exports only if you said so.
- If Ultron doesn't find Blender, add this to `config/apps.yaml` with your own path: `blender: {name: "Blender", aliases: [blender], open: 'D:\Blender\blender.exe'}`

### Live, with your mouse

**"Open Blender and create me a real dragon."** Ultron takes the mouse and the keyboard and builds it in front of you in about a minute. Each shortcut is written
on the screen while he uses it: Shift+A, G, Tab, M, E to pull out the neck, legs, tail and wings, Ctrl+A for how thick they are, Ctrl+3 for smooth skin. At the end the dragon turns so that you see
all of it.

| Say | What happens |
|---|---|
| "Open Blender and create me a real dragon", "a blue dragon", "a dragon that flies" | the dragon, live |
| "Make a house in Blender, **live**" (or *step by step, by hand, in front of me, with my mouse, using shortcuts, show me how*; *en direct, devant moi, étape par étape, avec ma souris, avec les raccourcis*) | the same for the ready-made models, and for what an AI plans |

- **Esc or "stop" ends it at any moment**, and what is made so far stays. Don't use the mouse meanwhile. If another window comes in front, he types nothing into it:
  he finishes through his link, without the mouse.
- **He checks every step in Blender** and puts right what went wrong, so the model comes out the same when a key is missed.
- **Not everything is done by hand.** The skeleton, the body, the eyes and the simple shapes are; the colours, scales, wing skins, horns, spikes, claws, texts and lights go through his link.
- The dragon is a model he knows by heart, always the same one in the colour you choose. When it "flies" it glides as a whole: its wings don't flap. For other creatures he uses [the sculptor](#3d-models-from-words-and-photos), without the mouse.
- "Delete it" removes the whole model. "Undo" goes back one step at a time here, because his shortcuts count as yours.
- On Linux with Wayland, and from your phone, he works through his link only.

## 3D models from words and photos

| Say | What happens |
|---|---|
| "Make a 3D model of a red dragon", "sculpt an old lighthouse", "fais un modèle 3D de chevalier" | Ultron draws it, works out its shape and puts the coloured 3D model in Blender |
| "Turn a photo into 3D" | you choose a photo, and the thing in it becomes a 3D model |
| "Make a dragon in Blender" | the same, for things Blender has no ready-made model for (without the sculptor, a dragon is made [live](#live-with-your-mouse)) |
| "Stop" | cancels it |

- **Once, 1.4 GB to download** from Hugging Face (0.6 GB for photos only). Ultron asks first. After that everything happens on your PC: your words and photos never leave it.
- **It should take half a minute to a minute** on an 8th generation i5, on the processor alone (an estimate from tests with that kind of processor imitated). With less than 12 GB of memory the brain sleeps meanwhile and wakes up afterwards; ready orders (timers, music, apps) still work.
- **Every model is also saved** in `data\blender\models` as a `.glb`, which Windows' 3D Viewer, game engines and other 3D programs open. Without Blender, that file opens by itself.
  For a 3D printer, say "export it as STL".
- **What works well:** one solid thing (animals, creatures, statues, shoes, furniture, vehicles). Thin or tangled things (a ship's ropes, a bicycle, hair) come out lumpy, and the back is a guess.
  Words are more reliable than photos. In a photo the thing must be whole, seen a little from the side, with nothing in front of it: a coffee cup came out well, a cat cut off by the edge
  of the picture came out as a flat slab, and a tall thin rocket got a part it doesn't have.

**They can move too.** One sentence is enough: "make a red dragon that flies", "make a dancing robot in 3D", "fais un modèle 3D de dragon qui vole". Or afterwards: "make it dance slowly", "animate the
robot", "stop the animation". The motions are fly, swim, walk, dance, sway, breathe, bounce, spin, float, shake and grow. "Make a video of it" films the loop into a small .mp4.
The motion is worked out from the shape in Blender (no extra model to download): wings flap, legs step, a fish bends. It is a simple loop, not a character with bones: one that stands on a base can't walk
well, and the .glb file that is saved doesn't move (the .blend file does). Moving needs Blender.
- **Who does what:** simple rules and the brain on this PC decide who gets a request. In a test of 38 requests that brain chose better than the smaller models made for speed,
  so there is no extra model just for choosing. It also translates French names for the painter.

| Model | Job | Licence |
|---|---|---|
| [SDXS-512 DreamShaper](https://huggingface.co/skillsafeai/sdxs-512-dreamshaper-onnx-webgpu) | draws the thing from words | OpenRAIL++ (forbids harmful uses) |
| [U2-Net small](https://huggingface.co/nfa04/u2netp-onnx) | cuts it out of its background | Apache 2.0 |
| [TripoSR](https://huggingface.co/fernandotonon/QtMeshEditor-triposr-onnx) | works out the 3D shape and colours | MIT |
| [CLIP ViT-B/32](https://huggingface.co/Xenova/clip-vit-base-patch32) | says how well a picture shows some words: judges the practice, finds your photos | MIT |

### 45,000 ready-made models: the 3D library

Ask him to *find* a model instead of making one: he knows 45,000 models made by artists, 8,400 of them animated.

| Say | What happens |
|---|---|
| "Find me a 3D model of a dragon", "trouve-moi un modèle 3D de dragon" | the best match comes into Blender, with its real colours and textures |
| "Find a walking horse in the library", "import a castle in Blender" | animated models come first when you ask for one that moves, and they play at once |
| "Another one" | the next match (up to 12) |
| "Make a video of it" | films it, as with his own models |

- **What leaves this PC:** the catalogue is inside Ultron and is searched here, without the internet. Only the file of the chosen model is downloaded, 1 to 15 MB, from Hugging Face: they see which
  file is taken, never what you said. He asks once before the first one; *Settings > 3D library* turns it off. A file that is already here isn't downloaded again (`data\blender\library`).
- **The artists:** the models belong to them. Nearly all are under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/): you may use and change them, also in something you sell, if you name the artist. Ultron says
  the name each time and keeps it in `data\blender\library\credits.txt`. Models that can't be used freely (non-commercial, share-alike) are not in the catalogue.
- **Where it comes from:** the catalogue was made from [Objaverse](https://huggingface.co/datasets/allenai/objaverse) and the descriptions of [Cap3D](https://huggingface.co/datasets/tiange/Cap3D), both under
  [ODC-By 1.0](https://opendatacommons.org/licenses/by/1-0/).

### He remembers what he makes, and learns from it

Every model with the words you used, and every photo you give him (for a model, or with *Add files* in the Training window), is kept on this PC in `data\studio` and `data\studio.db`.

- **Your taste.** After a model, say "I like it", "I don't like it" or "another one" (or use the thumbs in the Training window). He has five looks (render, figurine, clay, sculpture, low poly),
  and the one you like most is used for the next things you ask.
- **Practice.** In training mode, for up to a third of the time, he draws what you asked for before again, about 15 pictures for each, and keeps the one that shows it best.
  The next time you ask for the same thing he starts from that picture. "Forget your last training" takes the practice back.
- **Memory.** "Make the same dragon again that flies" brings the same model back without making it again. "Make a 3D model of my cat" finds the photo of a cat among yours, whatever the file is called.
- **What it is not:** the AI models themselves aren't retrained (that needs a big graphics card). In a test of 10 things the practised pictures were a little better, mostly by fixing things cut off
  by the edge; your "I like it" matters more. *Forget everything* erases all of it, except the saved `.glb` files.

## Pictures and videos from words

| Say | What happens |
|---|---|
| "Make a picture of a castle at sunset", "draw me a fox", "fais-moi une image d'un chat noir" | a 1024x1024 picture, saved in `data\pictures` and opened |
| "Make a video of a horse running on a beach", "fais une vidéo d'un robot qui danse" | a 3-second video, 1024x640, 24 frames a second, saved in `data\videos` and opened |
| "Make a **10 second** video of a river", "make a **long** video of a river" (10 seconds) | as long as you say, up to 30 seconds |
| "Make a **vertical** video of a waterfall" (or "for TikTok"), "a **square** video" | 640x1024 for a phone, or 768x768 |
| "Make a video of the sea **with sound**", "**without sound**" | he also makes the sound of what you describe |
| "Make a **GIF** of a dancing robot" | a small moving picture that plays by itself anywhere (no sound) |
| After a video: "make it longer", "10 seconds", "in vertical", "add sound", "make it a GIF" (« plus longue », « en vertical », « ajoute du son ») | the same video again, changed |
| "Make it move", after a picture | that picture comes to life: gentle movement, and the camera comes closer |
| "Another one", "stop" | the same words again, a different result; cancel |

- **Once, 3.0 GB to download** from Hugging Face, for pictures and videos together. Ultron asks first. He then makes the models ready for this PC, which leaves 2.6 GB on the disk (keep 6 GB free for that moment).
  After that everything happens on your PC: your words and pictures never leave it.
- **Sound: 1.8 GB more**, once, only if you ask for sound. It leaves 0.7 GB on the disk. From then on videos have sound unless you say "without sound".
- **How long:** about half a minute to a minute for a picture, about 6 minutes for a 3-second video, about 15 for 10 seconds. These are estimates for an 8th generation i5, not measured on one: a faster computer needed 2 min 20 s for 3 seconds, and 6 min 15 s for 10 seconds with sound.
- **Memory:** 1.5 GB for a picture, 2 GB for a video. With less than 12 GB in the PC the brain sleeps meanwhile and wakes up afterwards.
- **What works well:** animals, landscapes, portraits, objects. Text in a picture, hands and several people together often come out wrong. In a video fast movement can bend the shapes, and a thing you asked for is sometimes missing: say "another one".
- **Long videos:** he makes 2 seconds, then goes on from the last frames, again and again. The subject stays the same, but the movement gets calmer with time, and small things (the light, a mountain behind) slowly change.
- **Sound:** good for noises, nature, animals, engines, crowds. It fits the words, not the exact moment something happens in the picture. It can't say words. For more than 10 seconds, sounds are blended one into the next.
- **What he refuses:** naked or sexual pictures, and gore.

| Model | Job | Licence |
|---|---|---|
| [DreamShaper 8](https://huggingface.co/Lykon/dreamshaper-8) | draws | CreativeML OpenRAIL-M (forbids harmful uses) |
| [Hyper-SD](https://huggingface.co/ByteDance/Hyper-SD) (ByteDance) | makes it draw in 4 steps instead of 25 | see its page |
| [AnimateDiff-Lightning](https://huggingface.co/ByteDance/AnimateDiff-Lightning) (ByteDance) | the movement, in 1 or 2 steps | CreativeML OpenRAIL-M |
| [SDXS-512 DreamShaper](https://huggingface.co/skillsafeai/sdxs-512-dreamshaper-onnx-webgpu) | its reader of words and its decoder, shared with the 3D sculptor | OpenRAIL++ |
| [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) (animevideov3) | makes pictures and videos twice as large and sharp | BSD-3-Clause |
| [RIFE](https://huggingface.co/TensorForger/RIFE-safetensors) | 24 frames a second instead of 8 | MIT |
| [MeanAudio-S](https://huggingface.co/AndreasXi/MeanAudio) | the sound, in one step (with its decoder and BigVGAN, MIT) | MIT |
| [FLAN-T5 Large](https://huggingface.co/Felladrin/gguf-flan-t5-large) (Google) | reads the words for the sound | Apache-2.0 |
| [rusty_h264](https://crates.io/crates/rusty_h264), [oxideav-aac](https://crates.io/crates/oxideav-aac), [gif](https://crates.io/crates/gif) | write the MP4 and GIF files (Rust) | BSD-2-Clause, MIT, MIT/Apache-2.0 |

**What was trained.** The picture model was trained for 150 steps on requests from
[open-image-preferences](https://huggingface.co/datasets/data-is-better-together/open-image-preferences-v1) (Apache-2.0),
with [HPS v2.1](https://huggingface.co/xswu/HPSv2) (Apache-2.0) as the judge. A second judge that took no part in the training,
[PickScore](https://huggingface.co/yuvalkirstain/PickScore_v1), then compared before and after on requests the model had never seen:

| Test | Before | After | The trained picture wins |
|---|---|---|---|
| All 150 steps, full strength (48 requests) | 21.57 | 21.51 | 42 %: not used |
| Step 50 at a quarter of its strength (152 other requests) | 21.53 | 21.67 (+0.14 +- 0.05) | **65 %: this one is in Ultron** |

At full strength it had learned to please its own judge, with loud colours and too many details. The gain that is left is small but real.

The video model was trained the same way, for 40 steps, on descriptions from [OpenVid-1M](https://huggingface.co/datasets/nkp37/OpenVid-1M) (CC-BY-4.0; only its words, not its
videos) and some of the picture requests, with a penalty when the video moves less. PickScore, which took no part in the training, compared before and after, with the same starting noise:

| Test | Before | After | The trained video wins |
|---|---|---|---|
| Step 20 at full strength (48 requests) | 20.69 | 20.53 | 46 %: not used |
| Step 40 at 40 % of its strength (the same 48 requests) | 20.69 | 21.05 (+0.36 +- 0.23) | 75 % |
| The same, on 72 other requests | 20.16 | 20.59 (+0.43 +- 0.18) | 76 % |
| The same 72, in the 8-bit numbers your PC uses | 20.16 | 20.57 (+0.42 +- 0.17) | **78 %: this one is in Ultron** |

It moves as much as before (0.200 against 0.197). The judges look at three frames of each video, not at the movement itself.
In 24 videos of 10 seconds it was also better at the start (+0.40 +- 0.29) and in the middle (+0.37 +- 0.31); at the end the difference is within the margin of error (+0.22 +- 0.39).
Some videos still come out wrong, trained or not: a dragon can get a wing too many. Ask again and you get another one.

**The sound maker** normally needs a 2.4 GB model only to sum up the words. Ultron has a 1 MB replacement for it, trained on 4,000 descriptions from
[AudioCaps](https://github.com/cdjkim/audiocaps) (MIT). On 24 other descriptions, a judge ([LAION CLAP](https://huggingface.co/laion/larger_clap_music_and_speech)) found the sounds fit the words as well as with
the original (0.515 against 0.504, a difference within the margin of error; without any summary 0.451). Made smaller for your PC (0.7 GB instead of 1.8 GB), it still gets 0.503.

## Change the dashboard by asking

- **Without any AI:** colours (red, blue, green, purple, pink, orange, yellow, gold, cyan, white, or `#12ab9f`), hiding and showing cards ("hide the calendar card"), "undo" and "reset the dashboard".
- **With an online AI** (*Local only* turned off): anything else, for example "make the dashboard look like a spaceship" or "add a widget with rings for CPU and RAM". It takes a minute or two.
- **You can paste a component** (React Bits for example): "change the dashboard with this component:" and the code. Ultron never runs that code; the AI
  rebuilds its look with CSS, so some effects won't be exactly the same.
- After each change: **Keep** or **Undo**. The last 20 designs can be undone. If a design hides the chat, the old one comes back by itself. *Settings → Reset the dashboard design* always works.
- A design can't load anything from the internet, and never touches the lock screen or the settings. It is saved in `data\skin.json`.

## Ultron's voice

Ultron speaks with a deep voice that runs offline:
- **English:** British male voice (Piper `en_GB-alan-medium`)
- **French:** male voice (Piper `fr_FR-tom-medium`)

A filter lowers the pitch and adds a light metallic ring and a little echo.

**Tune it** (Ultron doesn't need to be running):

```
ultron.exe --voice-test                          # hear the current voice
ultron.exe --voice-test --pitch 0.78 --metal 0.5 # deeper and more robotic
ultron.exe --voice-test --clean                  # before and after the filter
ultron.exe --setup --extra-voices                # get other voices…
ultron.exe --voice-test --compare                # …and compare them all
```

`--lang fr` (or `en`) tries one language, `--text "Bonsoir, monsieur."` your own sentence, `--no-play` only saves. The samples are saved in `data\voice_samples\`. When you like a sound, copy the printed values into `config\settings.yaml` (section `voice:`) and restart Ultron.

| Setting | Range | Effect |
|---|---|---|
| `pitch` | 0.75 – 1.0 | lower = deeper (0.84 default) |
| `speed` | 0.8 – 1.3 | speaking speed (1.3 default: brisk; 1.0 = slower) |
| `bass` | 0 – 1 | low-end weight |
| `metal` | 0 – 1 | 0 = human, 1 = full robot |
| `reverb` | 0 – 1 | room echo |

The French voice has its own deeper sound (`pitch 0.76`, `bass 0.55`) under `voice:` → `french:`; anything you leave out there uses the main values, so `speed` is shared by both languages.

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
- The **music bar** under the orb shows the song, play / pause / next buttons and the Windows volume: drag the red bars (a wave rises behind your finger, higher when you go fast), or click them and use the arrow keys.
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

## Home: several PCs and the devices around them

The button with the house opens **Home**. It is off until you switch it on, and then only your home network is used: nothing goes to the internet. If Windows asks, allow Ultron on **private networks**.

**Link your PCs** (as many as you like)
1. Put Ultron on each PC and switch Home on. They find each other. If not (some Wi-Fi boxes block it), type the other PC's address, like `192.168.1.20`.
2. On one PC click *Show a code*. On the other click *Link* and type the 6 digits. The code lasts 5 minutes and 5 tries. After that everything between the two is encrypted, and a PC that isn't linked gets no answer.

**Thinking power.** Each PC chooses what it lends to the others:
- *Nothing* (as it is from the start).
- *A little power:* a quarter of its processor (half while you [play on another PC](#games-and-work-he-stays-out-of-the-way)), used only when the PC that asks has no brain ready, and giving way when you ask this PC something. It also helps with training.
- *All its power:* this PC does the thinking and the other one answers you. If the other has less than 12 GB of memory, its own brain leaves the memory after a minute and comes back when the strong PC goes off.
- One answer is always written by one PC. Cutting it in pieces over Wi-Fi would be slower, not faster. Training is different: every PC that lends power studies its own pages at the same time.
- Only the brain is lent. A linked PC can't open apps, read files or press buttons on another one.

**Shared:** memories, objectives, reminders and allowed devices. **Not shared:** conversations, timers and studied files. A PC with *Local only* on doesn't share with one that uses an online AI. A reminder rings on the PC where you made it, or on another one if that PC is off.

**Like in a house with several speakers:** when several PCs hear "Ultron", the one that heard it loudest answers. "Announce that dinner is ready" is said on the others.

**Devices.** Ultron shows what he sees on the network and touches nothing before you click *Allow*. He controls **Philips Hue** (press the round button on the bridge first), **Shelly**, **WLED**, **Tasmota**, and through **Home Assistant** its lights, plugs, fans and blinds, whatever their brand. Speakers, TVs and printers are only shown. Locks, garage doors and gates are left out on purpose: a misheard word must not open your house.
- "turn on the living room light" · "éteins toutes les lumières" · "set the desk lamp to 40%" · "mets la lampe en bleu" · "ferme les volets" · "is the heater plug on?" · "what devices are connected?"
- It also works from your phone.
- The keys these devices give are kept in `secrets\home.json`, and shared only with your linked PCs.

## Your phone (Telegram)

Ultron talks to your phone through **your own Telegram bot**: free, and only your chat can use it.

**Connect it once** (about 2 minutes):
1. Click **Phone · connect** at the top of the dashboard.
2. In Telegram on your phone, open **@BotFather**, send `/newbot`, choose a name (e.g. *Ultron*) and a username ending in `bot` (e.g. *UltronYassineBot*).
3. BotFather answers with a **token** (like `123456789:AAH…`). Copy it, paste it in Ultron and click **Connect**.
4. Ultron shows a 6-digit code. In Telegram, open your new bot and press **Start** (or send it the code). The bot says hello: done.

![Connecting your phone](docs/screenshots/phone-connect.png)

| Say or type | What happens |
|---|---|
| "send that to my phone" / "envoie ça sur mon téléphone" | Ultron's last answer (a search result, an address…) arrives on your phone |
| "send to my phone: buy milk" / "envoie sur mon portable : acheter du pain" | That text arrives on your phone |
| "find my phone" / "fais sonner mon téléphone" | Three alerts so the phone rings. Ultron can't place real phone calls: "call my phone" does the same |
| "remind me at 18:30 to call mom" | At 18:30 Ultron says it **and** your phone gets it |

**Write to your bot from anywhere** ("remind me at 18:00 to buy bread", "what's on my calendar tomorrow?", "search pharmacie de garde Rabat", "close Chrome"…): Ultron does it on the laptop and answers in the chat. A search started from the phone is answered on the phone, not read aloud at home.

- The laptop must be on with Ultron running. Messages you send while it's off are ignored if they are more than 10 minutes old, so old commands never run hours later.
- Anyone else who writes to your bot is ignored (you see it in **Comms**). While Ultron is locked, the bot only answers "locked".
- What goes to your phone is set by `notify:` under `telegram:` in `config\settings.yaml` (reminders and calendar alerts by default; add `timers` for every timer). Timers you start from the phone always come back to the phone.

## Your watch: Apple Watch, Galaxy Watch and any other

Ultron answers on your wrist in three ways. There is nothing to add to Ultron, and nothing passes through an outside server (except Telegram, if you use it).

| Your watch | How | Where it works |
|---|---|---|
| **Apple Watch** | A shortcut: say "Hey Siri, Ultron", speak, and Ultron's answer is read aloud or shown | At home, on your Wi-Fi |
| **Galaxy Watch, Pixel Watch and other Wear OS watches** | Ultron's watch page, in the watch's browser (Samsung Internet is free in the Play Store) | At home, on your Wi-Fi |
| **Any watch that shows your phone's messages** (Apple, Garmin, Fitbit, Huawei, Amazfit…) | Your Ultron bot in [Telegram](#your-phone-telegram): reminders and answers arrive on the watch. Where the watch lets you reply to messages, your reply is an order | Anywhere |

**Add a watch** (once):
1. In the dashboard open **Home**, switch it on, and click **Add a watch**. A square to scan, an address and 6 digits appear for 5 minutes.
2. **Wear OS:** open that address in the watch's browser and type the digits. Keep the page in the browser's bookmarks.
   **Apple Watch:** scan the square with the **iPhone**'s camera, then tap **Continue**. The page shows the six steps to make the shortcut, with your own address ready to copy. If the iPhone asks whether Shortcuts may use the local network, allow it.
3. That's all. The watch is in the list under **My watches**; the ✕ removes it at once.

The page fits round and square watches. It has a box to speak or type in, and buttons for today's calendar, the weather, a 5 minute timer, the music, your lights and finding your phone. It follows the watch's language (English or French).

- **Safe by default:** the page exists only while **Home** is on and there is a watch (or a code) for it, and only answers addresses of your own network. Each watch has its own secret key; Ultron keeps only its fingerprint. Five wrong codes and the code is over. While Ultron is locked with your PIN, it only says "locked".
- **Not encrypted:** watches refuse home-made certificates, so the words travel in the clear on your Wi-Fi. Use it only on a Wi-Fi with a password that you trust. For that reason a watch can't make Ultron use the mouse and keyboard or your connected tools: ask those on the PC or from Telegram.
- **The PC's address can change** when your router restarts. If the watch stops finding Ultron, compare it with the address shown by **Add a watch** and correct it in the shortcut or bookmark, or have your router always give this PC the same address.
- There is no Ultron app in the App Store: an app for the Apple Watch needs Apple's own language and a paid Apple developer account.

## Your coach: steps, calories and meals

Ultron counts your steps and calories, keeps a diary of what you eat, and proposes meals that fit the rest of your day. Open the window with the **heart** at the top, and fill in **About you** first (age, height, weight, goal, what you never eat).

| Say or type (PC, phone or watch) | What happens |
|---|---|
| "I ate 2 eggs and a slice of bread" / "j'ai mangé un tajine de poulet et du pain" | Noted, with its calories and what is left today |
| "what should I eat?" / "qu'est-ce que je peux manger ce soir ?" · "something else" · "I ate it" | A meal for this hour, in the right amounts |
| "plan my meals" / "fais-moi un menu" | Breakfast, lunch, snack and dinner |
| "how many steps have I done?" · "how is my day going?" / "mon bilan" · "how was my week?" | Steps, calories burned and eaten, protein, water |
| "I walked 6,000 steps" · "I ran for 30 minutes" · "I weigh 77 kg" · "I drank a glass of water" | Noted |
| "a quiche is 410 calories" | He remembers a food he didn't know |
| "give me a workout" / "propose-moi une séance de sport" | 20 minutes without equipment, another one each day |
| "my step goal is 9000" · "undo my last meal" | Changes the goal; takes back the last meal |
| "am I eating enough protein?" | Answered by the AI on this PC, from your own numbers |

![The Coach window, with sample numbers](docs/screenshots/coach.png)

**Steps and calories from your watch**
- **Apple Watch:** on the iPhone, open the page you got when you [added the watch](#your-watch-apple-watch-galaxy-watch-and-any-other) (or add it again). Under **Your steps and calories** it shows a second shortcut, **My health**, which reads the Health app and sends today's numbers to your PC. An automation can run it each time you open an app. An iPhone that is locked doesn't give Health data, and both must be on your Wi-Fi.
- **Galaxy Watch, other Wear OS and the rest:** there is no automatic way yet. Say or type your steps ("I walked 6,000 steps"), on the watch page too. An app that can send a web request can post `steps` and `active` to `http://<address>/health/<key>`.

**How he counts.** Calories at rest: the Mifflin-St Jeor formula. Moving: what your watch measured, or else your steps and sports. Foods: a list of about 120 usual ones, Moroccan dishes included, with rounded values: a home dish can differ by a third. To lose weight he takes at most 15% (500 calories) off, and never goes under what your body needs at rest. Under 18, if you are light for your height, or if you tick the box for pregnancy, illness or trouble with eating, he makes no diet.

**These are estimates, not medical advice.** With an allergy, always read the label: he only knows the usual ingredients.

**Private:** everything is in `data\coach.db` on your PC, and **Forget everything** empties it. His answers about you are kept from ChatGPT, Claude and Grok, and only the AI on your PC (or your own linked PC) reads your numbers. Two things leave the PC only if you choose: what you write to him in Telegram passes through Telegram, and so do his reminders if you switch on **On my phone too**. What the watch sends at home isn't encrypted. A message he doesn't recognise as food or health is ordinary chat, answered by the AI you chose.

## Google Calendar

**Connect it once** (about 10 minutes, free). Click **Google · connect** on the Calendar card: the window has an **Open** button for each step.
1. Create a Google Cloud project (name it *Ultron*).
2. Turn on the **Google Calendar API**: click **Enable**.
3. **Google Auth Platform → Get started**: app name *Ultron*, your Gmail address, audience **External**, your address again as contact, then **Create**. Then open **Audience** and click **Publish app → Confirm**. Skip this and Google signs Ultron out every 7 days. (If *Publish app* is greyed out, fill in **Branding** first.)
4. **Clients → Create client → Desktop app → Create → Download JSON**. Leave the file in your **Downloads** folder: Ultron finds it by itself.
5. Click **Connect** in Ultron and sign in. Google warns *"Google hasn't verified this app"*: that's expected, the app is yours. Click **Advanced → Go to Ultron → Continue**.

![Connecting Google Calendar](docs/screenshots/google-calendar.png)

| Say or type | What happens |
|---|---|
| "what's on my calendar today?" / "qu'est-ce que j'ai aujourd'hui ?" | Reads what's left of today |
| "what do I have tomorrow?" / "j'ai quoi demain ?" · "am I free on Friday?" | That day's events |
| "my schedule this week" / "mon agenda de la semaine" | The next 7 days |
| "add dentist tomorrow at 15:00 to my calendar" / "ajoute dentiste demain à 15h à mon agenda" | A 1-hour event with a phone reminder 10 minutes before |
| "schedule a meeting with Karim on Friday from 10 to 11:30" / "planifie une réunion vendredi de 10h à 11h30" | An event with that start and end |
| "add Mom's birthday on 3 January to my calendar" / "ajoute au calendrier anniversaire de maman le 3 janvier" | An all-day event |

- The **Calendar** card shows your next 7 days: Google events have a red dot, Ultron's reminders don't.
- **10 minutes before an event** Ultron tells you (and your phone, if it's connected). Events you add also get a Google pop-up reminder, so the Google Calendar app on your phone rings **even when the laptop is off**.
- **Before you connect Google:** "add … to my calendar" becomes an Ultron reminder, and "what do I have tomorrow?" reads your reminders.

## Daily briefing and settings

The first time you open the dashboard each day, Ultron greets you by the time of day and gives you a short briefing: the weather in Rabat, what is left in your calendar today and your open objectives. It is also written in the chat. Ask for it again at any time:

| Say or type | |
|---|---|
| "brief me" / "how does my day look?" / "good morning" | the briefing |
| "fais-moi le point" / "résumé de ma journée" / "bonjour" | the briefing, in French |

The **⚙** gear at the top right opens the settings. Changes apply at once and are saved in `data\prefs.json`:

![Settings](docs/screenshots/settings.png)

| Setting | |
|---|---|
| **Start with Windows** | Ultron waits in the top bar after you log in  |
| **Daily briefing** | the briefing when you first open the dashboard each day |
| **Briefing on your phone** | the briefing sent to Telegram every morning at the time you pick. If the laptop was off, it is sent when it starts, up to 3 hours late; after that it waits for the next day |
| **Speak replies** | answers read aloud, or only written |
| **Sounds** | the chimes and beeps |
| **Start locked** | your voice or PIN after every start (needs a PIN) |

**Brief me now** reads the briefing, and **Open my data folder** shows where everything is kept.

## Where your data lives

Everything stays on your laptop:

- `data\ultron.db`: chat, objectives, reminders, memory and your PIN (stored as a secure hash, never in plain text)
- `data\voiceprint.npz`: your voice ID (numbers describing your voice, not a recording)
- `data\faceid.json`: your Face ID (numbers describing your face, not a picture)
- `data\prefs.json`: the settings you change with the ⚙ gear
- `data\ultron.log`: what Ultron did and any error, for troubleshooting (the previous one is kept as `ultron.old.log`)
- `secrets\`: the Spotify, Telegram and Google login tokens (delete the folder to disconnect them all)
- `models\`: the AI brain, the voices, speech recognition and the wake word

Only the weather (Open-Meteo), Spotify, the searches you ask for, your Telegram bot and Google Calendar use the internet. Telegram carries the messages between Ultron and your phone; Google keeps your calendar, as it already does.

## Ultron in Rust

Ultron is written in Rust: one `ultron.exe`, no Python to install. The dashboard's code is Rust too (compiled to WebAssembly); only the page's HTML and CSS and the orb's GPU programs are in the languages a window and a graphics chip need. One file is Python, the connector that runs inside Blender (`core/src/blender_link.py`), because Blender understands nothing else. The old Python version is gone from the project (it is still in the Git history); your chat, objectives, PIN, voice ID and sign-ins carry over, as they use the same files. How it is built, tested and checked: [ultron-rs/README.md](ultron-rs/README.md).

## Build progress

| Step | Status |
|---|---|
| 1. One-click install | ✅ |
| 2. Dashboard (liquid glass), top bar, PIN lock, typed chat, timers, reminders, objectives, weather, app opening, local AI brain | ✅ |
| 3. Deep voice (Piper, FR + EN, offline) | ✅ |
| 4. Voice input (Whisper, FR + EN, offline) | ✅ |
| 5. Wake word "Ultron" + voice ID + 3-strike lock | ✅ |
| 6. Spotify Premium control, volume, media keys, close apps, lock PC, screenshots | ✅ |
| 7. Background web search read aloud, news, weather for any city | ✅ |
| 8. Your phone (Telegram, both ways) + Google Calendar | ✅ |
| 9. Polish: daily briefing (dashboard and phone), settings window, start with Windows from the dashboard | ✅ |
| 10. Hardening before first use: `ultron.exe --check` health check, one Ultron at a time, log file, safer shortcuts | ✅ |
| 11. Your ideas and fixes after using it | ⏳ next |

## Troubleshooting

- **Start with `ultron.exe --check`:** it names the missing piece and the fix (in `data\check.txt`).
- **Nothing happens, or Windows says `VCRUNTIME140.dll`, `VCOMP140.dll` or `MSVCP140.dll` is missing:** the `.dll` files from the download must be in the same folder as `ultron.exe`. Or install Microsoft's free Visual C++ runtime, <https://aka.ms/vs/17/release/vc_redist.x64.exe>, then start Ultron again.
- **"Windows protected your PC":** click *More info*, then *Run anyway* (Ultron isn't signed by a company).
- **Ultron closes by himself or doesn't open:** open `data\ultron.log` and look at the last `[crash` lines.
- **The dashboard stays blank or white:** install the Evergreen **WebView2 Runtime** from Microsoft (`--check` tells you if it's missing).
- **"Brain not installed"** in the footer: run `ultron.exe --setup` (it picks up where a download stopped).
- **Answers feel slow:** run `ultron.exe --check-specs` to see the brain picked for your PC. To force the small one, set `auto: false` and `model_file: "qwen2.5-1.5b-instruct-q4_k_m.gguf"` under `brain:` in `config\settings.yaml`, then `ultron.exe --setup`.
- **Ultron doesn't hear you** (microphone error): Windows **Settings → Privacy → Microphone** → turn on *Allow desktop apps to access your microphone*. Check the right microphone is the default one in Windows sound settings.
- **"Voice input not installed"** in the footer: run `ultron.exe --setup` (it downloads Whisper, about 360 MB).
- **Understanding is slow:** set `model: base` under `listen:` and run `ultron.exe --setup`.
- **Face ID doesn't see you:** close other programs that use the camera, allow it in Windows (Settings > Privacy > Camera > desktop apps), and put light in front of you rather than behind. The PIN always works. New glasses or beard: click **Face ID** and learn again.
- **"Ultron" isn't heard:** click **Voice ID** and record again, saying "Ultron" exactly as you do normally. Speak from where you usually sit. "Your microphone gives no sound": it is muted, or Windows uses another one (Settings → Sound → Input).
- **It doesn't recognise you** (you get locked out): record your voice ID again in the same room you use it in; or set `voice_id: threshold: 0.35` (more tolerant).
- **"Voice ID · not installed"** at the top: run `ultron.exe --setup` (about 45 MB).
- **Spotify: "INVALID_CLIENT: Invalid redirect URI"** in the browser: in your Spotify app settings the redirect URI must be exactly `http://127.0.0.1:8765/callback` (not `localhost`).
- **Spotify: "port 8765 is busy":** another program uses that port. In `config\settings.yaml` change `redirect_uri` to e.g. `http://127.0.0.1:8777/callback`, and add the same address in your Spotify app.
- **Spotify: "needs Premium"** or **"refused":** Spotify only lets Premium accounts control playback, and since February 2026 the developer app's owner must have Premium too. Log in to the developer page with your Premium account.
- **"Spotify isn't open on any device":** open Spotify once and log in; Ultron can then wake it up by himself.
- **Volume doesn't change:** Ultron then uses the volume keys, in steps of 2 %; `data\ultron.log` says why Windows refused.
- **Search says "I can't reach the internet right now":** check the Wi-Fi. If it keeps happening, a search engine may be refusing for a while: wait a minute and retry, or say "open the results".
- **Search answers are slow** (more than 30 seconds): set `results: 3` under `search:` in `config\settings.yaml`, or use the smaller brain (see "Answers feel slow").
- **Telegram: "That token was refused":** copy the whole token from BotFather (digits, a colon, then letters). Lost it? Send `/token` to BotFather.
- **The bot doesn't answer:** Ultron must be running on the laptop. **Phone · check** at the top means another program uses the same bot token: only one can.
- **Google: "Access blocked" or "access denied":** in Google Auth Platform → **Audience**, click **Publish app** (or add your Gmail under **Test users**), then connect again.
- **"Google · sign in again"** on the Calendar card: the login expired (it does every 7 days while the app isn't published). Publish it (step 3) and click **Connect** again.
- **"Google · API off":** the Calendar API isn't turned on in your project: do step 2.
- **"No client file in Downloads":** do step 4 again and choose **Desktop app** (not *Web application*), or open **No file?** and paste the Client ID and secret.
- **Something looks wrong:** `data\ultron.log` has every error.
- **Run the tests:** in `ultron-rs`, `cargo test --workspace` (GitHub runs them on Windows, Mac and Linux on every push)

See [`PLAN.md`](PLAN.md) for the full design.

## Licence

Ultron's own code is under the [MIT licence](LICENSE): anyone may use, change, share and sell it, as long as the licence text stays with it.

Other people's work keeps its own licence:

- **eSpeak NG**, which turns text into sounds for his voice, is built into the program and is under the [GPL 3.0 or later](https://github.com/espeak-ng/espeak-ng/blob/master/COPYING). Whoever shares the finished program (`ultron.exe`, the installer, the Mac and Linux packages) must follow the GPL for it, which includes offering the source code.
- **The AI models, voices and 3D models** he downloads belong to their makers. Those with a licence table above say which one they use.
- **The avatars' shapes** come from Open Bot Avatar: [its licence](docs/licenses/open-bot-avatar.txt).
