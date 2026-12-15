"""Settings you change from the dashboard (the gear button), kept in data/prefs.json.

settings.yaml holds the defaults; anything set here wins, so the YAML (and its comments) is never rewritten.
"""
from __future__ import annotations

import json
import re
import threading
from pathlib import Path

TIME_RE = re.compile(r"^([01]?\d|2[0-3]):([0-5]\d)$")


class Prefs:
    # name -> type; anything else is refused
    KEYS = {"speak": bool, "sounds": bool, "briefing": bool, "phone_briefing": bool,
            "brief_time": str, "lock_on_start": bool}

    def __init__(self, path: Path, defaults: dict):
        self._path = Path(path)
        self._defaults = dict(defaults)
        self._lock = threading.Lock()
        try:
            self._data = json.loads(self._path.read_text(encoding="utf-8"))
            if not isinstance(self._data, dict):
                self._data = {}
        except (OSError, ValueError):
            self._data = {}

    def get(self, key: str, default=None):
        with self._lock:
            if key in self._data:
                return self._data[key]
        return self._defaults.get(key, default)

    def all(self) -> dict:
        return {k: self.get(k) for k in self.KEYS}

    def set(self, key: str, value) -> bool:
        """Change one setting from the dashboard. False if the name or value is not allowed."""
        kind = self.KEYS.get(key)
        if kind is None or not isinstance(value, kind):
            return False
        if key == "brief_time":
            m = TIME_RE.match(value.strip())
            if not m:
                return False
            value = f"{int(m.group(1)):02d}:{m.group(2)}"
        self._save(key, value)
        return True

    def mark(self, key: str, value) -> None:
        """Internal bookkeeping (e.g. the day of the last briefing)."""
        self._save(key, value)

    def _save(self, key: str, value) -> None:
        with self._lock:
            self._data[key] = value
            self._path.parent.mkdir(parents=True, exist_ok=True)
            tmp = self._path.with_suffix(".tmp")
            tmp.write_text(json.dumps(self._data, indent=2, ensure_ascii=False), encoding="utf-8")
            tmp.replace(self._path)
