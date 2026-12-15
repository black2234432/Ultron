r"""Ultron health check: what is installed, what is missing, and how to fix it.

Usage:  check.bat                (or: .venv\Scripts\python scripts\check.py)
        check.bat --speed        also loads the AI brain and times a short answer (about 1 minute)

The report is also saved to data\check.txt. It contains no passwords or tokens.
"""
from __future__ import annotations

import argparse
import importlib
import json
import os
import platform
import shutil
import sqlite3
import sys
import time
import urllib.request
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OK, WARN, FAIL, INFO = "OK", "!!", "XX", "--"
SETUP = "run setup.bat again"
WEBVIEW2_ID = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"


@dataclass
class Check:
    level: str
    name: str
    detail: str = ""
    fix: str = ""


# (import name, what it does, required?)
PACKAGES = [
    ("webview", "the dashboard window", True),
    ("yaml", "settings", True),
    ("argon2", "PIN protection", True),
    ("psutil", "CPU and RAM in the footer", False),
    ("llama_cpp", "the AI brain", True),
    ("piper_tts|piper", "the deep voice", False),       # new name first, then the old one
    ("sounddevice", "microphone and speakers", False),
    ("numpy", "audio", False),
    ("faster_whisper", "speech recognition", False),
    ("sherpa_onnx", "wake word and voice ID", False),
    ("keyboard", "Ctrl+Space shortcuts", False),
    ("spotipy", "Spotify", False),
    ("ddgs", "web search", False),
    ("PIL", "screenshots", False),
]
if sys.platform == "win32":
    PACKAGES += [("pycaw", "exact volume control", False), ("comtypes", "exact volume control", False)]


def load_settings(root: Path) -> tuple[dict, list[Check]]:
    out = []
    try:
        import yaml
        s = yaml.safe_load((root / "config" / "settings.yaml").read_text(encoding="utf-8")) or {}
        yaml.safe_load((root / "config" / "apps.yaml").read_text(encoding="utf-8"))
        out.append(Check(OK, "Settings files", "config\\settings.yaml and apps.yaml read fine"))
        return s, out
    except ImportError:
        return {}, out
    except Exception as e:  # noqa: BLE001
        msg = str(e).splitlines()[0][:160]
        out.append(Check(FAIL, "Settings files", msg,
                         "a typo in config\\settings.yaml or apps.yaml (check the line above; keep the spaces at the "
                         "start of lines). Or download the original file again"))
        return {}, out


def check_python() -> list[Check]:
    v = sys.version_info
    ver = f"{v.major}.{v.minor}.{v.micro}"
    venv = ".venv" in sys.prefix
    out = []
    if (v.major, v.minor) == (3, 11):
        out.append(Check(OK, "Python", ver))
    elif (v.major, v.minor) >= (3, 10):
        out.append(Check(WARN, "Python", f"{ver} (3.11 recommended)",
                         "if the AI engine fails to install, install Python 3.11 and " + SETUP))
    else:
        out.append(Check(FAIL, "Python", f"{ver} is too old", "install Python 3.11, then " + SETUP))
    if not venv:
        out.append(Check(WARN, "Virtual environment", "not running from .venv",
                         "start this with check.bat (it uses .venv), or run setup.bat first"))
    return out


def check_packages() -> list[Check]:
    out = []
    for names, what, required in PACKAGES:
        mod = names.split("|")[0]
        try:
            for i, name in enumerate(names.split("|")):
                try:
                    importlib.import_module(name)
                    break
                except ImportError:
                    if i == names.count("|"):
                        raise
            out.append(Check(OK, f"Package {mod}", what))
        except Exception as e:  # noqa: BLE001 - ImportError or a broken DLL
            out.append(Check(FAIL if required else WARN, f"Package {mod}", f"missing: {what} ({type(e).__name__})",
                             SETUP if mod != "llama_cpp" else
                             "run setup.bat again; if it still fails, install Python 3.11 (see README, Troubleshooting)"))
    return out


def check_models(root: Path, s: dict) -> list[Check]:
    m = root / "models"
    out = []
    brain = m / (s.get("brain", {}) or {}).get("model_file", "qwen2.5-3b-instruct-q4_k_m.gguf")
    if brain.exists() and brain.stat().st_size > 500 * 1024**2:
        out.append(Check(OK, "AI brain", f"{brain.name} ({brain.stat().st_size / 1024**3:.1f} GB)"))
    elif brain.exists():
        out.append(Check(FAIL, "AI brain", f"{brain.name} is incomplete", "delete it and " + SETUP))
    else:
        out.append(Check(FAIL, "AI brain", f"models\\{brain.name} not found",
                         SETUP + " (or fix brain.model_file in settings.yaml)"))

    v = s.get("voice", {}) or {}
    for lang, default in (("en", "en_GB-alan-medium.onnx"), ("fr", "fr_FR-tom-medium.onnx")):
        f = m / "voices" / v.get(lang, default)
        cfg = f.with_name(f.name + ".json")
        if f.exists() and cfg.exists():
            out.append(Check(OK, f"Deep voice ({lang.upper()})", f.stem))
        else:
            out.append(Check(WARN, f"Deep voice ({lang.upper()})", "not installed: a Windows voice is used instead",
                             SETUP))

    size = (s.get("listen", {}) or {}).get("model", "small")
    if (m / "whisper" / size / "model.bin").exists():
        out.append(Check(OK, "Speech recognition", f"Whisper {size}"))
    else:
        out.append(Check(WARN, "Speech recognition", f"Whisper {size} not downloaded",
                         f".venv\\Scripts\\python scripts\\download_whisper.py {size}"))

    kws = any((m / "wake").rglob("tokens.txt")) if (m / "wake").exists() else False
    spk = (m / "voiceid" / "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx").exists()
    if kws and spk:
        out.append(Check(OK, "Wake word + voice ID models", "installed"))
    else:
        out.append(Check(WARN, "Wake word + voice ID models", "missing: say \"Ultron\" won't work",
                         ".venv\\Scripts\\python scripts\\download_wake.py"))
    return out


def check_you(root: Path) -> list[Check]:
    out = []
    pin = False
    db = root / "data" / "ultron.db"
    if db.exists():
        try:
            con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
            pin = bool(con.execute("SELECT value FROM settings WHERE key='pin_hash'").fetchone())
            con.close()
        except sqlite3.Error:
            pass
    out.append(Check(OK, "PIN", "set") if pin else
               Check(WARN, "PIN", "not set yet", "start Ultron: it asks you to create one"))
    if (root / "data" / "voiceprint.npz").exists():
        out.append(Check(OK, "Your voice ID", "recorded"))
    else:
        out.append(Check(WARN, "Your voice ID", "not recorded: anyone's voice is obeyed",
                         "click \"Voice ID\" at the top of the dashboard"))
    return out


def check_audio(s: dict) -> list[Check]:
    try:
        import sounddevice as sd
    except Exception:  # noqa: BLE001 - reported with the packages
        return []
    out = []
    dev = (s.get("listen", {}) or {}).get("device")
    try:
        info = sd.query_devices(dev, kind="input")
        out.append(Check(OK, "Microphone", str(info["name"])))
    except Exception as e:  # noqa: BLE001
        out.append(Check(FAIL, "Microphone", f"none found ({str(e)[:80]})",
                         "plug in or enable a microphone; Windows Settings > Privacy > Microphone > allow desktop apps"
                         + ("; or set listen.device: null in settings.yaml" if dev is not None else "")))
    try:
        out.append(Check(OK, "Speakers", str(sd.query_devices(None, kind="output")["name"])))
    except Exception:  # noqa: BLE001
        out.append(Check(WARN, "Speakers", "no output device", "plug in headphones or speakers"))
    return out


def webview2_version() -> str | None:
    """The Edge WebView2 runtime that draws the dashboard (preinstalled on Windows 11, usually on 10)."""
    if sys.platform != "win32":
        return None
    import winreg
    keys = [(winreg.HKEY_LOCAL_MACHINE, rf"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_ID}"),
            (winreg.HKEY_LOCAL_MACHINE, rf"SOFTWARE\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_ID}"),
            (winreg.HKEY_CURRENT_USER, rf"Software\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_ID}")]
    for hive, path in keys:
        try:
            with winreg.OpenKey(hive, path) as k:
                v = winreg.QueryValueEx(k, "pv")[0]
                if v and v != "0.0.0.0":
                    return v
        except OSError:
            continue
    return None


def check_system(root: Path) -> list[Check]:
    out = [Check(INFO, "System", f"{platform.system()} {platform.release()} · {platform.machine()} · "
                                 f"{os.cpu_count()} threads")]
    if sys.platform == "win32":
        v = webview2_version()
        out.append(Check(OK, "WebView2 (draws the dashboard)", v) if v else
                   Check(FAIL, "WebView2 (draws the dashboard)", "not found",
                         "install the Evergreen WebView2 Runtime from "
                         "https://developer.microsoft.com/microsoft-edge/webview2/"))
    try:
        import psutil
        vm = psutil.virtual_memory()
        ram = f"{vm.total / 1024**3:.1f} GB, {vm.available / 1024**3:.1f} GB free now"
        out.append(Check(OK if vm.available > 3 * 1024**3 else WARN, "Memory", ram,
                         "" if vm.available > 3 * 1024**3 else
                         "the brain needs about 2.5 GB: close Chrome tabs or big apps before starting Ultron"))
    except Exception:  # noqa: BLE001
        pass
    free = shutil.disk_usage(root).free / 1024**3
    out.append(Check(OK if free > 2 else WARN, "Disk space", f"{free:.1f} GB free",
                     "" if free > 2 else "free some space: setup downloads about 3 GB"))
    return out


def check_internet() -> list[Check]:
    try:
        with urllib.request.urlopen("https://api.open-meteo.com/v1/forecast?latitude=34&longitude=-6.8"
                                    "&current=temperature_2m", timeout=6) as r:
            json.load(r)
        return [Check(OK, "Internet", "weather service reachable")]
    except Exception:  # noqa: BLE001
        return [Check(WARN, "Internet", "offline: weather, search, Spotify, phone and calendar wait for it",
                      "check the Wi-Fi; everything else works offline")]


def check_links(root: Path) -> list[Check]:
    sec = root / "secrets"
    out = []
    for name, f, where in (("Spotify", "spotify_token.json", "the Spotify chip"),
                           ("Phone (Telegram)", "telegram.json", "the Phone chip"),
                           ("Google Calendar", "google_token.json", "Google on the Calendar card")):
        ok = (sec / f).exists()
        if f == "telegram.json" and ok:
            try:
                ok = bool(json.loads((sec / f).read_text(encoding="utf-8")).get("chat_id"))
            except (OSError, ValueError):
                ok = False
        out.append(Check(OK, name, "connected") if ok else Check(INFO, name, "not connected", f"click {where}"))
    sys.path.insert(0, str(root / "app"))
    try:
        import autostart
        if autostart.available():
            out.append(Check(OK, "Start with Windows", "on") if autostart.is_on() else
                       Check(INFO, "Start with Windows", "off", "the gear button on the dashboard"))
    except Exception:  # noqa: BLE001
        pass
    return out


def check_speed(root: Path, s: dict) -> list[Check]:
    sys.path.insert(0, str(root / "app"))
    from brain import Brain
    b = s.get("brain", {}) or {}
    brain = Brain(root / "models" / b.get("model_file", "qwen2.5-3b-instruct-q4_k_m.gguf"),
                  threads=b.get("threads"), ctx=b.get("context", 2048))
    if brain.status == "not_installed":
        return []
    t0 = time.time()
    brain._load()
    if brain.status != "ready":
        return [Check(FAIL, "Brain start", brain.error or "failed",
                      "run setup.bat again; if it still fails, install Python 3.11")]
    load = time.time() - t0
    t0 = time.time()
    brain.reply("In one sentence: why is the sky blue?", "en", [], [])
    answer = time.time() - t0
    slow = answer > 25
    return [Check(OK, "Brain start", f"{load:.0f} s"),
            Check(WARN if slow else OK, "Brain answer", f"{answer:.0f} s for a short answer",
                  "use the 1.5B brain: see README, Troubleshooting, \"Answers feel slow\"" if slow else "")]


def run(root: Path = ROOT, speed: bool = False, internet: bool = True) -> list[tuple[str, list[Check]]]:
    s, settings_checks = load_settings(root)
    sections = [
        ("Python and packages", check_python() + check_packages()),
        ("Files", settings_checks + check_models(root, s)),
        ("You", check_you(root)),
        ("This PC", check_system(root) + check_audio(s) + (check_internet() if internet else [])),
        ("Connections", check_links(root)),
    ]
    if speed:
        print("Loading the brain to time an answer (up to a minute)...", flush=True)
        sections.append(("Speed", check_speed(root, s)))
    return sections


def report(sections) -> str:
    lines = ["ULTRON HEALTH CHECK  ·  " + time.strftime("%Y-%m-%d %H:%M"), ""]
    fails = warns = 0
    for title, checks in sections:
        lines.append(f"== {title}")
        for c in checks:
            lines.append(f" [{c.level}] {c.name}: {c.detail}")
            if c.fix and c.level in (FAIL, WARN, INFO):
                lines.append(f"        -> {c.fix}")
            fails += c.level == FAIL
            warns += c.level == WARN
        lines.append("")
    if fails:
        lines.append(f"{fails} problem(s) stop Ultron from working fully: fix the [XX] lines first.")
    elif warns:
        lines.append(f"Ultron works. {warns} thing(s) to look at: the [!!] lines.")
    else:
        lines.append("Everything is ready, sir.")
    return "\n".join(lines)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--speed", action="store_true", help="also time the AI brain")
    args = ap.parse_args()
    text = report(run(speed=args.speed))
    try:
        print(text)
    except UnicodeEncodeError:            # an old console code page
        print(text.encode("ascii", "replace").decode())
    out = ROOT / "data" / "check.txt"
    out.parent.mkdir(exist_ok=True)
    out.write_text(text + "\n", encoding="utf-8")
    print(f"\n(saved to {out})")
    return 1 if "[XX]" in text else 0


if __name__ == "__main__":
    sys.exit(main())
