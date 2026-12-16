r"""What the Python voice does to text and sound, for the Rust voice to match (core/tests/voice.rs).

    python ultron-rs/core/tests/golden/make_voice_golden.py           (writes voice.json; numpy needed)
    python ultron-rs/core/tests/golden/make_voice_golden.py --check   (is voice.json still what app/voice.py does?)
"""
import json
import math
import sys
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "app"))
from voice import DEFAULTS, clean_text, ultronize  # noqa: E402

TEXTS = [
    ("Hello sir, **all systems** are ready. 🙂", "en"),
    ("Your meeting is at 14:30 · don't be late", "fr"),
    ("Rendez-vous à 9:00 → bureau", "fr"),
    ("It is 9:05 now", "en"),
    ("See https://example.com/page?x=1 for « details »", "en"),
    ("# Title\n\n> quote | table ~ strike `code`", "en"),
    ("Il est 07:45, monsieur ☀️ et il fait beau", "fr"),
    ("  lots   of\tspaces\n\nhere  ", "en"),
    ("Réunion à 23:59 et à 0:00", "fr"),
    ("", "en"),
]


def signal(sr: int, n: int) -> np.ndarray:
    """The same test signal the Rust test builds: two tones and a short click."""
    i = np.arange(n, dtype=np.float64)
    x = 0.5 * np.sin(2 * math.pi * 220 * i / sr) + 0.2 * np.sin(2 * math.pi * 1375 * i / sr)
    x[n // 3] += 0.6
    return x.astype(np.float32)


CASES = [
    ("defaults 22050", 22050, 2205, dict(DEFAULTS)),
    ("defaults 16000", 16000, 1600, dict(DEFAULTS)),
    ("dry", 22050, 1000, dict(DEFAULTS, bass=0.0, metal=0.0, reverb=0.0)),
    ("very deep loud", 22050, 3000, dict(DEFAULTS, pitch=0.78, bass=0.8, metal=1.0, reverb=0.6, volume=1.0)),
    ("light", 24000, 1200, dict(DEFAULTS, pitch=0.92, metal=0.1)),
    ("tiny", 22050, 3, dict(DEFAULTS)),
]
EVERY = 7

out = {"texts": [{"text": t, "lang": l, "clean": clean_text(t, l)} for t, l in TEXTS], "sound": []}
for name, sr, n, s in CASES:
    y = ultronize(signal(sr, n), sr, s["pitch"], s["bass"], s["metal"], s["reverb"], s["volume"])
    out["sound"].append({
        "name": name, "sr": sr, "n": n, "settings": {k: s[k] for k in ("pitch", "speed", "bass", "metal", "reverb", "volume")},
        "len": int(y.size), "every": EVERY, "samples": [round(float(v), 6) for v in y[::EVERY]],
        "abs_sum": float(np.abs(y.astype(np.float64)).sum()),
    })
dst = Path(__file__).with_name("voice.json")
if "--check" in sys.argv:
    # numbers may differ in the last digit between machines: compare with a tolerance
    old = json.loads(dst.read_text(encoding="utf-8"))
    bad = [t["text"] for t, o in zip(out["texts"], old["texts"]) if t != o] + (["texts"] if len(out["texts"]) != len(old["texts"]) else [])
    for new, o in zip(out["sound"], old["sound"]):
        if new["len"] != o["len"] or max(abs(a - b) for a, b in zip(new["samples"], o["samples"])) > 1e-5:
            bad.append(new["name"])
    if len(out["sound"]) != len(old["sound"]):
        bad.append("sounds")
    print("voice.json is up to date" if not bad else f"voice.json is out of date: {bad} (run this script without --check)")
    sys.exit(1 if bad else 0)
with open(dst, "w", encoding="utf-8", newline="\n") as f:
    json.dump(out, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(f"{len(TEXTS)} texts, {len(CASES)} sounds -> {dst}")
