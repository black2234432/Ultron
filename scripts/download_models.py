r"""Download Ultron's AI brain from Hugging Face into the models/ folder.

Usage:  python scripts\download_models.py            (3B model, recommended for 8 GB)
        python scripts\download_models.py --auto     (the best one for this PC's memory, as ultron.exe picks)
        python scripts\download_models.py --small    (1.5B model, faster, a bit less smart)
        python scripts\download_models.py --7b       (7B model, smarter, needs 16 GB)
"""
import argparse
import ctypes
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODELS = ROOT / "models"

# key: (repo, files, size in GB, total memory needed in GB) - the same list as ultron-rs/core/src/specs.rs
CHOICES = {
    "1.5b": ("Qwen/Qwen2.5-1.5B-Instruct-GGUF", ["qwen2.5-1.5b-instruct-q4_k_m.gguf"], 1.1, 0),
    "3b": ("Qwen/Qwen2.5-3B-Instruct-GGUF", ["qwen2.5-3b-instruct-q4_k_m.gguf"], 2.1, 6),
    "7b": ("Qwen/Qwen2.5-7B-Instruct-GGUF", ["qwen2.5-7b-instruct-q4_k_m-00001-of-00002.gguf",
                                             "qwen2.5-7b-instruct-q4_k_m-00002-of-00002.gguf"], 4.7, 14),
}


def total_ram_gb() -> float:
    """This PC's memory, without extra packages."""
    if sys.platform == "win32":
        class MemStatus(ctypes.Structure):
            _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                        ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                        ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                        ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                        ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
        st = MemStatus()
        st.dwLength = ctypes.sizeof(MemStatus)
        if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(st)):
            return st.ullTotalPhys / 1024 ** 3
        return 8.0
    try:
        return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 1024 ** 3
    except (ValueError, OSError, AttributeError):
        return 8.0


def best_for(ram_gb: float) -> str:
    ram = round(ram_gb)          # "7.9 GB" in Windows is an 8 GB laptop
    return max((k for k, c in CHOICES.items() if ram >= c[3]), key=lambda k: CHOICES[k][3])


def main() -> int:
    ap = argparse.ArgumentParser()
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--small", action="store_true", help="download the 1.5B model")
    g.add_argument("--7b", dest="big", action="store_true", help="download the 7B model (16 GB of memory)")
    g.add_argument("--auto", action="store_true", help="the best model for this PC's memory")
    args = ap.parse_args()
    if args.auto:
        ram = total_ram_gb()
        key = best_for(ram)
        print(f"This PC has {ram:.1f} GB of memory: Qwen2.5 {key.upper()} fits best.")
    else:
        key = "1.5b" if args.small else "7b" if args.big else "3b"
    repo, files, size, _ = CHOICES[key]

    from huggingface_hub import hf_hub_download

    MODELS.mkdir(exist_ok=True)
    for filename in files:
        target = MODELS / filename
        if target.exists() and target.stat().st_size > 500_000_000:
            print(f"Already downloaded: {target}")
            continue
        print(f"Downloading {repo}/{filename} (part of about {size:.1f} GB, please wait)…")
        path = hf_hub_download(repo_id=repo, filename=filename, local_dir=str(MODELS))
        print(f"Done: {path}")
    if key != "3b":
        print(f"The Rust version (brain.auto) picks it by itself. For the Python version, set brain.model_file to "
              f"\"{files[0]}\" in config/settings.yaml")
    return 0


if __name__ == "__main__":
    sys.exit(main())
