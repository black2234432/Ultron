r"""What piper-tts (Python) gives for a few sentences with real voices, for the Rust voice to match
(voice/tests/piper.rs, real_voices_sound_like_python_piper). GitHub's Windows build runs it.

    python ultron-rs/voice/tests/golden/piper_reference.py <folder with the .onnx voices>   (piper-tts needed)
"""
import json
import sys
from pathlib import Path

import numpy as np
from piper_tts import PiperVoice, SynthesisConfig

CASES = [
    ("en_GB-alan-medium.onnx", "Good evening, sir. All systems are online."),
    ("fr_FR-tom-medium.onnx", "Bonjour monsieur, tous les systèmes sont prêts."),
]

folder = Path(sys.argv[1])
out = []
for file, text in CASES:
    voice = PiperVoice.load(str(folder / file))
    sentences = voice.phonemize(text)
    ids = [voice.phonemes_to_ids(p) for p in sentences]
    # the first sentence without random variation: deterministic, so Rust must get the same sound
    audio = voice.phoneme_ids_to_audio(ids[0], SynthesisConfig(length_scale=1.0, noise_scale=0.0, noise_w_scale=0.0))
    out.append({"voice": file, "text": text, "espeak": voice.config.espeak_voice, "ids": ids,
                "audio": [round(float(v), 6) for v in np.asarray(audio, dtype=np.float32)]})
    print(f"{file}: espeak voice {voice.config.espeak_voice}, {len(sentences)} sentences, {len(audio)} samples")
(folder / "reference.json").write_text(json.dumps(out), encoding="utf-8")
