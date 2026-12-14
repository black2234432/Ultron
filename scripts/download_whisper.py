r"""Download Ultron's ears (Whisper speech-to-text, offline) into models\whisper\.

Usage:  python scripts\download_whisper.py           ("small": recommended)
        python scripts\download_whisper.py base      (faster, a bit less accurate)
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    size = sys.argv[1] if len(sys.argv) > 1 else "small"
    out = ROOT / "models" / "whisper" / size
    if (out / "model.bin").exists():
        print(f"Already downloaded: {out}")
        return 0
    from faster_whisper.utils import download_model
    print(f"Downloading Whisper '{size}' (about {'480' if size == 'small' else '150'} MB)…")
    download_model(size, output_dir=str(out))
    print(f"Done: {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
