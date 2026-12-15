"""Start Ultron with Windows: a tiny hidden launcher in the Startup folder (same as install_autostart.bat)."""
from __future__ import annotations

import os
import sys
from pathlib import Path

NAME = "Ultron.vbs"


def startup_dir() -> Path | None:
    appdata = os.environ.get("APPDATA")
    if not appdata:
        return None
    return Path(appdata) / "Microsoft" / "Windows" / "Start Menu" / "Programs" / "Startup"


def available() -> bool:
    return sys.platform == "win32" and startup_dir() is not None


def is_on() -> bool:
    d = startup_dir()
    return bool(d and (d / NAME).exists())


def script(root: Path) -> str:
    root = str(Path(root).resolve()).rstrip("\\/") + "\\"
    pyw = f"{root}.venv\\Scripts\\pythonw.exe"
    main = f"{root}app\\main.py"
    return ('Set sh = CreateObject("WScript.Shell")\r\n'
            f'sh.CurrentDirectory = "{root}"\r\n'
            f'sh.Run """{pyw}"" ""{main}""", 0, False\r\n')


def enable(root: Path) -> bool:
    d = startup_dir()
    if not d:
        return False
    d.mkdir(parents=True, exist_ok=True)
    # UTF-16 with a BOM: Windows Script Host reads accented folder names correctly
    (d / NAME).write_text(script(root), encoding="utf-16")
    return True


def disable() -> bool:
    d = startup_dir()
    if not d:
        return False
    try:
        (d / NAME).unlink()
    except FileNotFoundError:
        pass
    return True
