r"""Download Ultron's AI brain from Hugging Face into the models/ folder.

Usage:  python scripts\download_models.py            (3B model, recommended)
        python scripts\download_models.py --small    (1.5B model, faster, a bit less smart)
"""
import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODELS = ROOT / "models"

CHOICES = {
    "3b": ("Qwen/Qwen2.5-3B-Instruct-GGUF", "qwen2.5-3b-instruct-q4_k_m.gguf"),
    "1.5b": ("Qwen/Qwen2.5-1.5B-Instruct-GGUF", "qwen2.5-1.5b-instruct-q4_k_m.gguf"),
}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--small", action="store_true", help="download the 1.5B model instead")
    args = ap.parse_args()
    repo, filename = CHOICES["1.5b" if args.small else "3b"]

    from huggingface_hub import hf_hub_download, list_repo_files

    MODELS.mkdir(exist_ok=True)
    target = MODELS / filename
    if target.exists() and target.stat().st_size > 500_000_000:
        print(f"Already downloaded: {target}")
        return 0

    files = list_repo_files(repo)
    if filename not in files:
        # Single-file Q4_K_M build, in case the name changed upstream
        alts = [f for f in files if "q4_k_m" in f.lower() and f.endswith(".gguf") and "-of-" not in f]
        if not alts:
            print(f"Could not find a Q4_K_M model in {repo}. Files: {files}")
            return 1
        filename = alts[0]
    print(f"Downloading {repo}/{filename} (about 2 GB, please wait)…")
    path = hf_hub_download(repo_id=repo, filename=filename, local_dir=str(MODELS))
    print(f"Done: {path}")
    if Path(path).name != CHOICES["3b"][1] and not args.small:
        print(f"NOTE: set brain.model_file to \"{Path(path).name}\" in config/settings.yaml")
    return 0


if __name__ == "__main__":
    sys.exit(main())
