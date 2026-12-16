r"""Download Ultron's ears (Whisper speech-to-text, offline) into models\whisper\.

Usage:  python scripts\download_whisper.py           ("small": recommended)
        python scripts\download_whisper.py base      (faster, a bit less accurate)
        python scripts\download_whisper.py --rust    (for Ultron.exe, the Rust version: the same Whisper as ONNX files)
        python scripts\download_whisper.py base --rust

The Python version uses faster-whisper (models\whisper\<size>\model.bin). The Rust version reads sherpa-onnx's
export of the same model (Apache-2.0): models\whisper\<size>-encoder.int8.onnx, <size>-decoder.int8.onnx and
<size>-tokens.txt. Both can sit side by side.
"""
import shutil
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ONNX_URL = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-{size}.tar.bz2"
ONNX_MB = {"tiny": 116, "base": 208, "small": 640, "medium": 1900}


def python_version(size: str, out_dir: Path) -> int:
    out = out_dir / size
    if (out / "model.bin").exists():
        print(f"Already downloaded: {out}")
        return 0
    from faster_whisper.utils import download_model
    print(f"Downloading Whisper '{size}' (about {'480' if size == 'small' else '150'} MB)…")
    download_model(size, output_dir=str(out))
    print(f"Done: {out}")
    return 0


def rust_version(size: str, out_dir: Path) -> int:
    keep = [f"{size}-encoder.int8.onnx", f"{size}-decoder.int8.onnx", f"{size}-tokens.txt"]
    if all((out_dir / k).exists() for k in keep):
        print(f"Already downloaded: {out_dir / keep[0]}")
        return 0
    out_dir.mkdir(parents=True, exist_ok=True)
    url = ONNX_URL.format(size=size)
    print(f"Downloading Whisper '{size}' for the Rust version (about {ONNX_MB.get(size, '?')} MB, "
          f"of which only the int8 model is kept)…", flush=True)
    with tempfile.TemporaryDirectory() as td:
        arc = Path(td) / "whisper.tar.bz2"
        with urllib.request.urlopen(url, timeout=60) as r, open(arc, "wb") as f:
            shutil.copyfileobj(r, f, 1 << 20)
        with tarfile.open(arc, "r:bz2") as tar:
            for m in tar.getmembers():
                name = Path(m.name).name
                if m.isfile() and name in keep:   # flat, no paths from the archive
                    m.name = name
                    tar.extract(m, out_dir)
    missing = [k for k in keep if not (out_dir / k).exists()]
    if missing:
        print(f"The download did not contain {', '.join(missing)}")
        return 1
    print(f"Done: {out_dir}")
    return 0


def main() -> int:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    size = args[0] if args else "small"
    out_dir = Path(args[1]) if len(args) > 1 else ROOT / "models" / "whisper"
    return rust_version(size, out_dir) if "--rust" in sys.argv else python_version(size, out_dir)


if __name__ == "__main__":
    sys.exit(main())
