r"""What Piper's own phonemizer (piper-tts, espeak-ng) gives for Ultron's kind of sentences, for the Rust voice
to match (voice/tests/phonemes.rs).

    python ultron-rs/voice/tests/golden/make_phonemes.py      (piper-tts needed)
"""
import json
from pathlib import Path

from piper_tts.phonemize_espeak import EspeakPhonemizer

EN = [
    "Good morning, sir.",
    "Timer set for 5 minutes, sir.",
    "Hello! It's a pleasure to meet you, sir. How can I assist you today?",
    "Your meeting with Dr. Smith is at 3:30 pm; don't be late.",
    "I've added that to your objectives: finish the report",
    "The weather in London: 12 degrees, light rain, wind 20 km/h.",
    "Right away, sir. Opening Spotify and playing your Focus playlist.",
    "Something went wrong in my brain, sir: the model file is missing",
    "Shall I remind you at 18:30 to call mom?",
    "It's 7 o'clock... time to wake up!",
    "Lock engaged. Enter your PIN to continue.",
    "Version 2.5 is ready (the new one), sir",
    "Ultron online",
]
FR = [
    "Bonjour, monsieur.",
    "Minuteur réglé sur 5 minutes, monsieur.",
    "Il est 14 heures 30 : votre réunion commence bientôt !",
    "Je vous le rappelle dans deux heures, d'accord ?",
    "Ouverture de Spotify ; je lance votre playlist Focus.",
    "La météo à Paris : 18 degrés, ciel dégagé, vent faible.",
    "Un problème est survenu dans mon cerveau, monsieur : le fichier du modèle est introuvable",
    "C'est noté. J'ai ajouté « finir le rapport » à vos objectifs",
    "Désolé monsieur, je n'ai pas compris... pouvez-vous répéter ?",
    "Ultron en ligne",
    "Ça fait 3,5 kilomètres, à peu près.",
]
VOICES = {"en-gb-x-rp": EN, "en-us": EN, "fr": FR}

ph = EspeakPhonemizer()
out = []
for voice, texts in VOICES.items():
    for text in texts:
        out.append({"voice": voice, "text": text, "sentences": ph.phonemize(voice, text)})
dst = Path(__file__).with_name("phonemes.json")
with open(dst, "w", encoding="utf-8", newline="\n") as f:
    json.dump(out, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(f"{len(out)} cases -> {dst}")
