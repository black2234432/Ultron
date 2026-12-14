r"""Download Ultron's voices (Piper, offline) into models\voices\.

Usage:  python scripts\download_voices.py            (default English + French voices)
        python scripts\download_voices.py --extra    (also other voices to compare with voice_test.py)
"""
import argparse
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "models" / "voices"
REPO = "rhasspy/piper-voices"

DEFAULT = {
    # first available name in each list is used
    "en": ["en_GB-alan-medium", "en_US-ryan-high", "en_GB-northern_english_male-medium"],
    "fr": ["fr_FR-tom-medium", "fr_FR-gilles-low", "fr_FR-upmc-medium"],
}
EXTRA = ["en_US-ryan-high", "en_GB-northern_english_male-medium", "en_US-joe-medium", "fr_FR-gilles-low"]


def repo_path(name: str, ext: str) -> str:
    m = re.match(r"^(?P<fam>[^_]+)_(?P<reg>[^-]+)-(?P<voice>[^-]+)-(?P<q>.+)$", name)
    fam, code = m["fam"], f"{m['fam']}_{m['reg']}"
    return f"{fam}/{code}/{m['voice']}/{m['q']}/{name}{ext}"


def download(name: str) -> bool:
    from huggingface_hub import hf_hub_download
    try:
        from huggingface_hub.errors import EntryNotFoundError
    except ImportError:
        from huggingface_hub.utils import EntryNotFoundError
    OUT.mkdir(parents=True, exist_ok=True)
    if (OUT / f"{name}.onnx").exists() and (OUT / f"{name}.onnx.json").exists():
        print(f"  ✓ {name} (already here)")
        return True
    try:
        for ext in (".onnx", ".onnx.json"):
            p = hf_hub_download(REPO, repo_path(name, ext), local_dir=str(OUT / ".cache"))
            shutil.copy(p, OUT / f"{name}{ext}")
        print(f"  ✓ {name}")
        return True
    except EntryNotFoundError:
        print(f"  ✗ {name} not found, trying the next one")
        return False


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--extra", action="store_true", help="also download alternative voices to compare")
    args = ap.parse_args()
    print("Downloading Ultron's voices (about 60 MB each)…")
    chosen = {}
    for lang, names in DEFAULT.items():
        chosen[lang] = next((n for n in names if download(n)), None)
        if not chosen[lang]:
            print(f"Could not download a {lang} voice.")
            return 1
    if args.extra:
        for n in EXTRA:
            download(n)
    shutil.rmtree(OUT / ".cache", ignore_errors=True)
    if chosen != {"en": DEFAULT["en"][0], "fr": DEFAULT["fr"][0]}:
        print(f"NOTE: in config/settings.yaml set  en: \"{chosen['en']}.onnx\"  and  fr: \"{chosen['fr']}.onnx\"")
    print("Voices ready.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
