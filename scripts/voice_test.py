r"""Listen to Ultron's voice and tune it, without starting Ultron.

Examples (from C:\Ultron):
  .venv\Scripts\python scripts\voice_test.py
  .venv\Scripts\python scripts\voice_test.py --pitch 0.78 --metal 0.5
  .venv\Scripts\python scripts\voice_test.py --lang fr --text "Bonsoir, monsieur."
  .venv\Scripts\python scripts\voice_test.py --compare        (plays every downloaded voice)

Samples are also saved in data\voice_samples\ so you can replay them.
When you like a setting, copy the printed values into config\settings.yaml (section voice:).
"""
import argparse
import sys
import wave
from pathlib import Path

import numpy as np
import yaml

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))
from voice import DEFAULTS, OUT_SR, PiperEngine, clean_text, ultronize  # noqa: E402

LINES = {
    "en": "Good evening, sir. All systems are online. Your twenty-five minute timer is running.",
    "fr": "Bonsoir, monsieur. Tous les systèmes sont opérationnels. Votre minuteur est lancé.",
}


def save(path: Path, audio: np.ndarray) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(OUT_SR)
        w.writeframes((np.clip(audio, -1, 1) * 32767).astype(np.int16).tobytes())


def render(engine, text, lang, s) -> np.ndarray:
    ls = (1.0 / s["speed"]) * s["pitch"]
    parts = [ultronize(a, sr, s["pitch"], s["bass"], s["metal"], s["reverb"], s["volume"])
             for a, sr in engine.synth(clean_text(text, lang), lang, ls)]
    return np.concatenate(parts) if parts else np.zeros(1, np.float32)


def main() -> int:
    cfg = (yaml.safe_load((ROOT / "config" / "settings.yaml").read_text(encoding="utf-8")) or {}).get("voice", {})
    ap = argparse.ArgumentParser()
    for k, v in DEFAULTS.items():
        ap.add_argument(f"--{k}", type=float, default=float(cfg.get(k, v)))
    ap.add_argument("--lang", choices=["en", "fr", "both"], default="both")
    ap.add_argument("--text")
    ap.add_argument("--clean", action="store_true", help="also play the original voice without effects")
    ap.add_argument("--compare", action="store_true", help="play every voice in models/voices")
    ap.add_argument("--no-play", action="store_true")
    a = ap.parse_args()
    s = {k: getattr(a, k) for k in DEFAULTS}

    vdir = ROOT / "models" / "voices"
    if a.compare:
        voices = {p.stem: p for p in sorted(vdir.glob("*.onnx"))}
    else:
        voices = {cfg.get(l, d).removesuffix(".onnx"): vdir / cfg.get(l, d)
                  for l, d in (("en", "en_GB-alan-medium.onnx"), ("fr", "fr_FR-tom-medium.onnx"))}
    voices = {k: v for k, v in voices.items() if v.exists()}
    if not voices:
        print("No voices found. Run:  .venv\\Scripts\\python scripts\\download_voices.py")
        return 1

    play = None
    if not a.no_play:
        import sounddevice as sd
        play = lambda x: (sd.play(x, OUT_SR), sd.wait())  # noqa: E731

    print("Settings:", "  ".join(f"{k}: {v:g}" for k, v in s.items()))
    for name, path in voices.items():
        lang = "fr" if name.startswith("fr") else "en"
        if a.lang != "both" and lang != a.lang:
            continue
        engine = PiperEngine({lang: path})
        text = a.text or LINES[lang]
        if a.clean:
            clean = {**s, "pitch": 1.0, "bass": 0, "metal": 0, "reverb": 0}
            x = render(engine, text, lang, clean)
            save(ROOT / "data" / "voice_samples" / f"{name}-clean.wav", x)
            print(f"▶ {name} (original)")
            if play: play(x)
        x = render(engine, text, lang, s)
        out = ROOT / "data" / "voice_samples" / f"{name}-ultron.wav"
        save(out, x)
        print(f"▶ {name} (Ultron)  → saved {out.relative_to(ROOT)}")
        if play: play(x)
    print("\nLike it? Put these values in config\\settings.yaml under voice:")
    for k, v in s.items():
        print(f"  {k}: {v:g}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
