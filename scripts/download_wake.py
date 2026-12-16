r"""Download the wake word and voice ID models (step 5) into models\wake\ and models\voiceid\.

Both come from the sherpa-onnx project (Apache-2.0), about 45 MB in total:
- keyword spotter "zipformer gigaspeech 3.3M" (hears "Ultron"),
- speaker model CAM++ trained on VoxCeleb (recognises your voice).

Usage:  python scripts\download_wake.py
        python scripts\download_wake.py <folder>   (into <folder>\wake and <folder>\voiceid instead of models\)
"""
import shutil
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASE = "https://github.com/k2-fsa/sherpa-onnx/releases/download"
KWS_NAME = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"
KWS_URL = f"{BASE}/kws-models/{KWS_NAME}.tar.bz2"
SPK_NAME = "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"
SPK_URL = f"{BASE}/speaker-recongition-models/{SPK_NAME}"   # (sic: the release tag is spelled like this)
KEEP = ("tokens.txt", "bpe.model", ".int8.onnx", "README.md")


def fetch(url: str, dest: Path) -> None:
    print(f"  {url.rsplit('/', 1)[-1]} …", flush=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    with urllib.request.urlopen(url, timeout=60) as r, open(tmp, "wb") as f:
        shutil.copyfileobj(r, f, 1 << 20)
    tmp.replace(dest)


def main() -> int:
    base = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "models"
    wake_dir = base / "wake" / KWS_NAME
    spk = base / "voiceid" / SPK_NAME
    if not (wake_dir / "tokens.txt").exists():
        print("Downloading the wake word model (about 18 MB)…")
        with tempfile.TemporaryDirectory() as td:
            arc = Path(td) / "kws.tar.bz2"
            fetch(KWS_URL, arc)
            with tarfile.open(arc, "r:bz2") as tar:
                members = [m for m in tar.getmembers() if m.isfile() and m.name.endswith(KEEP)
                           and not m.name.startswith("/") and ".." not in Path(m.name).parts]
                for m in members:
                    m.name = Path(m.name).name          # flatten, no paths from the archive
                    tar.extract(m, wake_dir)
    else:
        print(f"Already downloaded: {wake_dir}")
    if not spk.exists():
        print("Downloading the voice ID model (about 28 MB)…")
        spk.parent.mkdir(parents=True, exist_ok=True)
        fetch(SPK_URL, spk)
    else:
        print(f"Already downloaded: {spk}")
    print("Done. Open Ultron and click “Voice ID” at the top to record your voice.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
