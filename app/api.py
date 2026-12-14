"""The bridge between the dashboard (HTML/JS) and Ultron's Python side.

Every public method of `Api` can be called from JavaScript as
`await window.pywebview.api.method_name(...)`.
Attributes start with "_" so pywebview does not try to expose them.
"""
from __future__ import annotations

import itertools
import os
import subprocess
import sys
import threading
import time
import webbrowser
from pathlib import Path

import yaml

from brain import Brain
from i18n import detect_lang, t
from router import route, strip_wake
from storage import Storage
from voice import Voice
from listen import Listener
from weather import Weather

try:
    import psutil
except ImportError:  # dashboard still works without it
    psutil = None

try:
    from argon2 import PasswordHasher
    from argon2.exceptions import VerifyMismatchError
except ImportError:
    PasswordHasher = None
    VerifyMismatchError = Exception


class Api:
    def __init__(self, root: Path):
        self._root = Path(root)
        self._settings = yaml.safe_load((self._root / "config" / "settings.yaml").read_text(encoding="utf-8"))
        self._apps = yaml.safe_load((self._root / "config" / "apps.yaml").read_text(encoding="utf-8")) or {}
        self._store = Storage(self._root / "data" / "ultron.db")
        self._window = None  # set by main.py
        self._mode = "bar"
        self._timers: dict[int, dict] = {}
        self._timer_ids = itertools.count(1)
        self._events: list[dict] = []
        self._events_lock = threading.Lock()
        self._pin_fail = 0
        self._pin_block_until = 0.0
        self._hasher = PasswordHasher() if PasswordHasher else None

        sec = self._settings.get("security", {})
        self._locked = bool(sec.get("lock_on_start")) and self.has_pin()

        b = self._settings.get("brain", {})
        self._brain = Brain(
            self._root / "models" / b.get("model_file", "qwen2.5-3b-instruct-q4_k_m.gguf"),
            threads=b.get("threads"), ctx=b.get("context", 2048),
        )
        self._voice = Voice(self._root / "models" / "voices", self._settings.get("voice", {}))
        self._listener = Listener(self._root / "models" / "whisper", self._settings.get("listen", {}))
        w = self._settings.get("weather", {})
        self._weather = Weather(w.get("cities", []), w.get("refresh_minutes", 15))

        if psutil:
            psutil.cpu_percent(None)  # prime the CPU counter

    # ------------------------------------------------------------------ lifecycle
    def _start_background(self) -> None:
        self._brain.load_async()
        self._voice.start()
        self._listener.load_async()
        self._weather.start()
        if not self._store.messages_after(0, 1):
            self._store.add_message(
                "ultron",
                "Good evening, sir. Ultron is online. Type below or press Ctrl+Space.",
                source="system", lang="en",
            )

    # ------------------------------------------------------------------ window
    def expand(self) -> None:
        """Small top bar -> full dashboard."""
        if not self._window:
            return
        import webview
        screen = webview.screens[0]
        self._mode = "full"
        self._window.on_top = False
        self._window.move(screen.x if hasattr(screen, "x") else 0, screen.y if hasattr(screen, "y") else 0)
        self._window.resize(screen.width, screen.height)

    def collapse(self) -> None:
        """Full dashboard -> small top bar, centred at the top of the screen."""
        if not self._window:
            return
        import webview
        screen = webview.screens[0]
        ui = self._settings.get("ui", {})
        w, h = ui.get("bar_width", 360), ui.get("bar_height", 56)
        self._mode = "bar"
        self._window.resize(w, h)
        self._window.move((screen.width - w) // 2, 8)
        self._window.on_top = True

    def quit(self) -> None:
        if self._window:
            self._window.destroy()

    def greeting(self) -> dict:
        """What Ultron says when the dashboard opens (in the owner's last language)."""
        last = self._store.recent_dialogue(1)
        lang = detect_lang(last[0]["text"]) if last and last[0]["role"] == "user" else "en"
        return {"lang": lang, "text": t(lang, "Hello, sir.", "Bonjour, monsieur.")}

    # ------------------------------------------------------------------ state
    def get_state(self, after_msg_id: int = 0) -> dict:
        self._check_due()
        now = time.time()
        timers = [
            {"id": tid, "label": tm["label"], "total": tm["total"], "remaining": max(0, tm["end"] - now)}
            for tid, tm in sorted(self._timers.items(), key=lambda kv: kv[1]["end"])
        ]
        objectives = self._store.objectives_today()
        with self._events_lock:
            events, self._events = self._events, []
        system = {}
        if psutil:
            vm = psutil.virtual_memory()
            system = {
                "cpu": psutil.cpu_percent(None),
                "ram_used": round(vm.used / 1024**3, 1),
                "ram_total": round(vm.total / 1024**3, 1),
            }
        return {
            "now": now,
            "mode": self._mode,
            "locked": self._locked,
            "has_pin": self.has_pin(),
            "pin_blocked_for": max(0, round(self._pin_block_until - now)),
            "timers": timers,
            "objectives": objectives,
            "reminders": self._store.upcoming_reminders(),
            "messages": self._store.messages_after(int(after_msg_id or 0)) if not self._locked else [],
            "events": events if not self._locked else [],
            "weather": self._weather.snapshot(),
            "searches": self._store.recent_activity(("search",), 4),
            "activity": self._store.recent_activity(("app", "system", "phone", "security"), 5),
            "brain": {"status": self._brain.status, "model": self._brain.model_name},
            "voice": self._voice.snapshot(),
            "listen": self._listener.snapshot(),
            "memory_count": self._store.memory_count(),
            "system": system,
            "speak": bool(self._settings.get("ui", {}).get("speak_replies", True)),
        }

    def _push_event(self, ev: dict) -> None:
        with self._events_lock:
            self._events.append(ev)

    def _check_due(self) -> None:
        now = time.time()
        for tid in [k for k, v in self._timers.items() if v["end"] <= now]:
            tm = self._timers.pop(tid)
            lang = tm.get("lang", "en")
            msg = t(lang, f"Sir, your {tm['label'].lower()} is done.",
                    f"Monsieur, votre {tm['label'].lower()} est terminé.")
            self._store.add_message("ultron", msg, source="system", action="timer finished", lang=lang)
            self._push_event({"type": "timer_done", "text": msg, "lang": lang})
        for r in self._store.pop_due_reminders():
            lang = r.get("lang", "en")
            msg = t(lang, f"Reminder, sir: {r['text']}.", f"Rappel, monsieur : {r['text']}.")
            self._store.add_message("ultron", msg, source="system", action="reminder", lang=lang)
            self._push_event({"type": "reminder", "text": msg, "lang": lang})

    # ------------------------------------------------------------------ chat
    def send_message(self, text: str, source: str = "typed") -> dict:
        text = (text or "").strip()
        if self._locked:
            return {"ok": False, "error": "locked"}
        if not text:
            return {"ok": False}
        lang = detect_lang(strip_wake(text) or text)
        self._store.add_message("user", text, source=source, lang=lang)

        result = route(text, self)
        silent = False
        if result:
            reply, action, lang, silent = result.reply, result.action, result.lang, result.silent
        else:
            try:
                reply = self._brain.reply(
                    strip_wake(text), lang,
                    self._store.recent_dialogue(6),
                    self._store.memories(),
                )
            except Exception as exc:  # noqa: BLE001
                reply = t(lang, f"Something went wrong in my brain, sir: {exc}",
                          f"Un problème est survenu dans mon cerveau, monsieur : {exc}")
            action = None
        msg_id = self._store.add_message("ultron", reply, source="typed", action=action, lang=lang)
        return {"ok": True, "id": msg_id, "reply": reply, "lang": lang, "action": action, "silent": silent}

    # ------------------------------------------------------------------ voice
    def say(self, text: str, lang: str = "en") -> bool:
        """Speak with the deep Piper voice. Returns False if it isn't available (JS then falls back)."""
        return self._voice.say(text, lang)

    def stop_speaking(self) -> None:
        self._voice.stop()

    # ------------------------------------------------------------------ ears (step 4)
    def start_listening(self) -> dict:
        """Start recording your voice. Ultron stops talking first so it doesn't hear itself."""
        if self._locked:
            return {"ok": False, "error": "locked"}
        self._voice.stop()
        return self._listener.start()

    def stop_listening(self) -> None:
        self._listener.stop()

    def cancel_listening(self) -> None:
        self._listener.cancel()

    def listen_status(self) -> dict:
        return self._listener.poll()

    def voice_level(self) -> dict:
        return {"speaking": self._voice.speaking, "level": round(self._voice.level, 3)}

    # ------------------------------------------------------------------ router context
    def add_timer(self, seconds: float, label: str, lang: str | None = None) -> int:
        tid = next(self._timer_ids)
        self._timers[tid] = {"label": label, "total": seconds, "end": time.time() + seconds,
                             "lang": lang or "en"}
        return tid

    def add_reminder(self, text: str, due: float, lang: str = "en") -> None:
        self._store.add_reminder(text, due, lang)

    def remember(self, fact: str) -> None:
        self._store.remember(fact)

    def log(self, kind: str, text: str) -> None:
        self._store.log(kind, text)

    def lock(self) -> None:
        if self.has_pin():
            self._locked = True

    def open_url(self, url: str) -> None:
        threading.Thread(target=webbrowser.open, args=(url,), daemon=True).start()

    def open_target(self, name: str) -> str | None:
        """Open an app/site from config/apps.yaml. Returns its display name, or None."""
        wanted = name.lower().strip(" .!?")
        wanted = wanted.removeprefix("the ").removeprefix("le ").removeprefix("la ").removeprefix("l'")
        for key, app in self._apps.items():
            names = [key.lower()] + [a.lower() for a in app.get("aliases", [])]
            if wanted in names or any(wanted.startswith(n + " ") for n in names):
                display = app.get("name") or (key.title() if key.islower() else key)
                if app.get("url"):
                    self.open_url(app["url"])
                else:
                    self._launch(app["open"])
                return display
        return None

    @staticmethod
    def _launch(target: str) -> None:
        if sys.platform == "win32":
            os.startfile(target)  # type: ignore[attr-defined]  # works for "spotify:", "chrome", "calc"…
        elif sys.platform == "darwin":
            subprocess.Popen(["open", target])
        else:
            subprocess.Popen(["xdg-open", target])

    # ------------------------------------------------------------------ dashboard buttons
    def quick_timer(self, minutes: float) -> None:
        secs = float(minutes) * 60
        self.add_timer(secs, f"{int(minutes)} min timer")

    def cancel_timer(self, tid: int) -> None:
        self._timers.pop(int(tid), None)

    def add_objective(self, text: str) -> None:
        if text and text.strip():
            self._store.add_objective(text)

    def toggle_objective(self, obj_id: int) -> None:
        self._store.toggle_objective(int(obj_id))

    def delete_objective(self, obj_id: int) -> None:
        self._store.delete_objective(int(obj_id))

    def delete_reminder(self, rem_id: int) -> None:
        self._store.delete_reminder(int(rem_id))

    # ------------------------------------------------------------------ PIN / lock
    def has_pin(self) -> bool:
        return bool(self._store.get_setting("pin_hash"))

    def set_pin(self, pin: str) -> dict:
        sec = self._settings.get("security", {})
        lo, hi = sec.get("pin_min_length", 4), sec.get("pin_max_length", 8)
        if self.has_pin() and self._locked:
            return {"ok": False, "error": "locked"}
        if not (pin and pin.isdigit() and lo <= len(pin) <= hi):
            return {"ok": False, "error": f"PIN must be {lo}-{hi} digits"}
        if not self._hasher:
            return {"ok": False, "error": "argon2-cffi is not installed"}
        self._store.set_setting("pin_hash", self._hasher.hash(pin))
        self._store.log("security", "PIN created")
        return {"ok": True}

    def unlock(self, pin: str) -> dict:
        now = time.time()
        if now < self._pin_block_until:
            return {"ok": False, "error": "blocked", "wait": round(self._pin_block_until - now)}
        stored = self._store.get_setting("pin_hash")
        if not stored or not self._hasher:
            self._locked = False
            return {"ok": True}
        try:
            self._hasher.verify(stored, pin or "")
        except VerifyMismatchError:
            self._pin_fail += 1
            sec = self._settings.get("security", {})
            left = sec.get("max_pin_attempts", 5) - self._pin_fail
            if left <= 0:
                self._pin_fail = 0
                self._pin_block_until = now + 60
                self._store.log("security", "Too many wrong PINs, blocked 60 s")
                return {"ok": False, "error": "blocked", "wait": 60}
            return {"ok": False, "error": "wrong", "left": left}
        except Exception:  # noqa: BLE001 - corrupted hash etc.
            return {"ok": False, "error": "wrong", "left": 0}
        self._pin_fail = 0
        self._locked = False
        self._store.log("security", "Unlocked with PIN")
        return {"ok": True}
