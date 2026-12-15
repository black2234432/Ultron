"""The bridge between the dashboard (HTML/JS) and Ultron's Python side.

Every public method of `Api` can be called from JavaScript as
`await window.pywebview.api.method_name(...)`.
Attributes start with "_" so pywebview does not try to expose them.
"""
from __future__ import annotations

import itertools
import json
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
from listen import Listener, SR
from guard import Gatekeeper
from pc import PC
from spotify import Spotify, SpotifyError
from weather import Weather
from websearch import SearchError, WebSearch, fallback_answer, tidy_answer
from telegram import Telegram
from gcal import CalendarError, GoogleCalendar
from prefs import Prefs
import autostart
import briefing
from datetime import date, datetime, timedelta
from urllib.parse import quote_plus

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
        # step 9: what you change with the gear button (data/prefs.json) wins over settings.yaml
        self._prefs = Prefs(self._root / "data" / "prefs.json", {
            "speak": bool(self._settings.get("ui", {}).get("speak_replies", True)),
            "sounds": True, "briefing": True, "phone_briefing": False, "brief_time": "07:30",
            "lock_on_start": bool(sec.get("lock_on_start")),
        })
        self._locked = bool(self._prefs.get("lock_on_start")) and self.has_pin()
        # why it is locked: manual | start | voice (unknown voice, your voice unlocks) | strikes (PIN only)
        self._lock_reason: str | None = "start" if self._locked else None
        self._strikes = 0
        self._pending_wake: tuple[float, object] | None = None   # "Ultron" heard, waiting for the command
        self._vetted: dict | None = None
        self._wake_busy = False
        self._last_spoke = 0.0

        b = self._settings.get("brain", {})
        self._brain = Brain(
            self._root / "models" / b.get("model_file", "qwen2.5-3b-instruct-q4_k_m.gguf"),
            threads=b.get("threads"), ctx=b.get("context", 2048),
        )
        self._voice = Voice(self._root / "models" / "voices", self._settings.get("voice", {}))
        self._listener = Listener(self._root / "models" / "whisper", self._settings.get("listen", {}))
        self._gate = Gatekeeper(self._root, self._settings.get("wake", {}), self._settings.get("voice_id", {}),
                                device=self._settings.get("listen", {}).get("device"))
        w = self._settings.get("weather", {})
        self._weather = Weather(w.get("cities", []), w.get("refresh_minutes", 15))
        # step 6: music and PC control
        self._pc = PC()
        self._spotify = Spotify(self._root / "secrets", self._settings.get("spotify", {}),
                                open_url=lambda url: self.open_url(url),
                                launch_app=lambda: self._launch("spotify:"))
        self._vol_cache: tuple[float, dict] = (0.0, {"level": None, "muted": None})
        # step 7: web search read aloud
        self._web = WebSearch(self._settings.get("search", {}))
        self._last_search: str | None = None
        # step 8: your phone (Telegram) and Google Calendar
        tg = self._settings.get("telegram", {}) or {}
        self._phone = Telegram(self._root / "secrets", tg)
        self._phone.on_message = self._from_phone
        self._phone.on_stranger = lambda name: self.log("security", f"Telegram: {name} ignored (not you)")
        self._notify = set(tg.get("notify", ["reminders", "calendar"]) or [])
        self._cal = GoogleCalendar(self._root / "secrets", self._settings.get("calendar", {}) or {},
                                   open_url=lambda url: self.open_url(url))
        self._alerted: set[str] = set()
        self._due_lock = threading.Lock()
        self._tl = threading.local()          # where the current request came from (phone or not)

        if psutil:
            psutil.cpu_percent(None)  # prime the CPU counter

    # ------------------------------------------------------------------ lifecycle
    def _start_background(self) -> None:
        self._brain.load_async()
        self._voice.start()
        self._listener.load_async()
        self._gate.start(on_wake=self._on_wake, paused=self._wake_paused)
        self._weather.start()
        self._phone.start()
        threading.Thread(target=self._due_loop, daemon=True, name="due").start()
        if not self._store.messages_after(0, 1):
            self._store.add_message(
                "ultron",
                briefing.salute("en", datetime.now())[:-1] + ". Ultron is online. Type below or press Ctrl+Space.",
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
        self._gate.stop()
        self._phone.stop()
        if self._window:
            self._window.destroy()

    def greeting(self) -> dict:
        """What Ultron says when the dashboard opens (in the owner's last language).

        The first time each day it is the briefing: weather, today's agenda and open objectives.
        """
        last = self._store.recent_dialogue(1)
        lang = detect_lang(last[0]["text"]) if last and last[0]["role"] == "user" else "en"
        hello = t(lang, "Hello, sir.", "Bonjour, monsieur.")
        today = date.today().isoformat()
        if self._locked or not self._prefs.get("briefing") or self._prefs.get("last_brief") == today:
            return {"lang": lang, "text": hello, "brief": None}
        self._prefs.mark("last_brief", today)
        text = self.briefing(lang)
        self._store.add_message("ultron", text, source="system", action="briefing", lang=lang)
        return {"lang": lang, "text": briefing.salute(lang, datetime.now()), "brief": text}

    def briefing(self, lang: str = "en", now: datetime | None = None) -> str:
        """Weather, the rest of today's agenda and open objectives, in a few sentences."""
        now = now or datetime.now()
        end = now.replace(hour=0, minute=0, second=0, microsecond=0) + timedelta(days=1)
        try:
            cal = self.calendar_events(now, end)
        except Exception:  # noqa: BLE001 - a briefing never fails because one part is missing
            cal = {"ok": False}
        return briefing.compose(lang, now, self.weather(None, lang), cal, self._store.objectives_today())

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
            "lock_reason": self._lock_reason if self._locked else None,
            "strikes": self._strikes,
            "max_strikes": self._max_strikes,
            "voice_unlock": self._voice_can_unlock(),
            "guard": self._gate.snapshot(),
            "has_pin": self.has_pin(),
            "pin_blocked_for": max(0, round(self._pin_block_until - now)),
            "timers": timers,
            "objectives": objectives,
            "reminders": self._store.upcoming_reminders(),
            "messages": self._store.messages_after(int(after_msg_id or 0)) if not self._locked else [],
            "events": events if not self._locked else [],
            "weather": self._weather.snapshot(),
            "searches": self._store.recent_searches(4),
            "activity": self._store.recent_activity(("app", "system", "phone", "security", "music", "pc",
                                                     "calendar"), 5),
            "calendar": {"connected": self._cal.connected, "problem": self._cal.problem,
                         "events": self._cal.cached() if not self._locked else []},
            "phone": {"connected": self._phone.connected, "problem": self._phone.status()["problem"]},
            "music": {**self._spotify.cached_now(), "connected": self._spotify.connected} if not self._locked else {},
            "volume": self._volume_snapshot(),
            "brain": {"status": self._brain.status, "model": self._brain.model_name},
            "voice": self._voice.snapshot(),
            "listen": self._listener.snapshot(),
            "memory_count": self._store.memory_count(),
            "system": system,
            "speak": bool(self._prefs.get("speak")),
            "sounds": bool(self._prefs.get("sounds")),
        }

    def _push_event(self, ev: dict) -> None:
        with self._events_lock:
            self._events.append(ev)

    def _due_loop(self) -> None:
        """Timers, reminders and calendar alerts fire even if the window is hidden or Windows is locked."""
        while True:
            time.sleep(2)
            try:
                self._check_due()
            except Exception as exc:  # noqa: BLE001
                print(f"[due] {exc}")

    def _check_due(self) -> None:
        if not self._due_lock.acquire(blocking=False):
            return                      # the other caller is already on it
        try:
            self._fire_due()
        finally:
            self._due_lock.release()

    def _fire_due(self) -> None:
        now = time.time()
        for tid in [k for k, v in list(self._timers.items()) if v["end"] <= now]:
            tm = self._timers.pop(tid, None)
            if not tm:
                continue
            lang = tm.get("lang", "en")
            msg = t(lang, f"Sir, your {tm['label'].lower()} is done.",
                    f"Monsieur, votre {tm['label'].lower()} est terminé.")
            self._store.add_message("ultron", msg, source="system", action="timer finished", lang=lang)
            self._push_event({"type": "timer_done", "text": msg, "lang": lang})
            if tm.get("phone") or "timers" in self._notify:
                self._phone.notify("⏱ " + msg)
        for r in self._store.pop_due_reminders():
            lang = r.get("lang", "en")
            msg = t(lang, f"Reminder, sir: {r['text']}.", f"Rappel, monsieur : {r['text']}.")
            self._store.add_message("ultron", msg, source="system", action="reminder", lang=lang)
            self._push_event({"type": "reminder", "text": msg, "lang": lang})
            if "reminders" in self._notify:
                self._phone.notify("⏰ " + msg)
        self._calendar_alerts(now)
        self._phone_briefing(datetime.fromtimestamp(now))

    def _calendar_alerts(self, now: float) -> None:
        """"Sir, the dentist starts in 10 minutes."""
        lead = self._cal.alert_minutes * 60
        for e in self._cal.cached():
            key = f"{e['id']}@{e['start']}"
            if e["all_day"] or key in self._alerted or not (now <= e["start"] <= now + lead):
                continue
            self._alerted.add(key)
            mins = max(1, round((e["start"] - now) / 60))
            lang = self._last_lang()
            msg = t(lang, f"Sir, {e['title']} starts in {mins} minute{'s' if mins > 1 else ''}, at "
                          f"{time.strftime('%H:%M', time.localtime(e['start']))}.",
                    f"Monsieur, {e['title']} commence dans {mins} minute{'s' if mins > 1 else ''}, à "
                    f"{time.strftime('%H:%M', time.localtime(e['start']))}.")
            self._store.add_message("ultron", msg, source="system", action="calendar", lang=lang)
            self._push_event({"type": "calendar", "text": msg, "lang": lang})
            if "calendar" in self._notify:
                self._phone.notify("📅 " + msg)

    def _phone_briefing(self, now: datetime) -> None:
        """The morning briefing on your phone, once a day at brief_time (up to 3 hours late if the PC was off)."""
        if not self._prefs.get("phone_briefing") or not self._phone.connected:
            return
        today = now.date().isoformat()
        if self._prefs.get("last_phone_brief") == today:
            return
        hh, mm = (int(x) for x in str(self._prefs.get("brief_time", "07:30")).split(":"))
        at = now.replace(hour=hh, minute=mm, second=0, microsecond=0)
        if not (at <= now <= at + timedelta(hours=3)):
            return
        self._prefs.mark("last_phone_brief", today)
        self._phone.notify("☀️ " + self.briefing(self._last_lang(), now))

    def _last_lang(self) -> str:
        last = self._store.recent_dialogue(1)
        return detect_lang(last[0]["text"]) if last else "en"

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
        """Start recording your voice. Ultron stops talking first so it doesn't hear itself.
        While locked by an unknown voice, this is how you prove it's you."""
        if self._locked and not self._voice_can_unlock():
            return {"ok": False, "error": "locked"}
        self._voice.stop()
        return self._listener.start()

    def stop_listening(self) -> None:
        self._listener.stop()

    def cancel_listening(self) -> None:
        self._listener.cancel()

    def listen_status(self) -> dict:
        st = self._listener.poll()
        res = st.get("result")
        if res and res.get("reason") == "ok":
            if not self._vetted or self._vetted.get("seq") != res.get("seq"):
                self._vetted = self._vet_listen(dict(res))
            st["result"] = self._vetted
        elif res and self._locked:
            st["result"] = {k: v for k, v in res.items() if k != "text"}
        return st

    def _vet_listen(self, res: dict) -> dict:
        """Push-to-talk / after "Ultron": is it really you?"""
        audio = self._listener.last_audio
        pend, self._pending_wake = self._pending_wake, None
        if pend and time.time() - pend[0] < 20 and audio is not None:
            import numpy as np
            audio = np.concatenate([pend[1], audio])
        verdict, score = self._gate.verify(audio) if audio is not None else (None, None)
        res["voice_score"] = score
        if verdict is False:
            self._strike("listen", score)
            return {**res, "text": "", "reason": "unknown_voice", "strikes": self._strikes,
                    "final": self._lock_reason == "strikes"}
        if verdict is True:
            res["unlocked"] = self._owner_heard()
        if self._locked:                      # no voice ID: only the PIN unlocks
            return {**res, "text": "", "reason": "locked"}
        return res

    def voice_level(self) -> dict:
        return {"speaking": self._voice.speaking, "level": round(self._voice.level, 3)}

    # ------------------------------------------------------------------ router context
    def add_timer(self, seconds: float, label: str, lang: str | None = None) -> int:
        tid = next(self._timer_ids)
        self._timers[tid] = {"label": label, "total": seconds, "end": time.time() + seconds,
                             "lang": lang or "en", "phone": self._from_phone_now()}
        return tid

    def add_reminder(self, text: str, due: float, lang: str = "en") -> None:
        self._store.add_reminder(text, due, lang)

    def remember(self, fact: str) -> None:
        self._store.remember(fact)

    def log(self, kind: str, text: str) -> None:
        self._store.log(kind, text)

    def lock(self) -> None:
        if self.has_pin():
            self._locked, self._lock_reason = True, "manual"

    def open_url(self, url: str) -> None:
        threading.Thread(target=webbrowser.open, args=(url,), daemon=True).start()

    def _find_app(self, name: str) -> tuple[dict, str] | None:
        """An app/site from config/apps.yaml by name or alias -> (its settings, display name)."""
        wanted = (name or "").lower().strip(" .!?")
        for art in ("the ", "le ", "la ", "l'", "l’", "my ", "mon ", "ma "):
            wanted = wanted.removeprefix(art)
        for key, app in self._apps.items():
            names = [key.lower()] + [a.lower() for a in app.get("aliases", [])]
            if wanted in names or any(wanted.startswith(n + " ") for n in names):
                return app, app.get("name") or (key.title() if key.islower() else key)
        return None

    def open_target(self, name: str) -> str | None:
        """Open an app/site from config/apps.yaml. Returns its display name, or None."""
        found = self._find_app(name)
        if not found:
            return None
        app, display = found
        if app.get("url"):
            self.open_url(app["url"])
        else:
            self._launch(app["open"])
        return display

    @staticmethod
    def _launch(target: str) -> None:
        if sys.platform == "win32":
            os.startfile(target)  # type: ignore[attr-defined]  # works for "spotify:", "chrome", "calc"…
        elif sys.platform == "darwin":
            subprocess.Popen(["open", target])
        else:
            subprocess.Popen(["xdg-open", target])

    # ------------------------------------------------------------------ music + PC (step 6)
    _KEYS = {"pause": "play_pause", "resume": "play_pause", "toggle": "play_pause", "next": "next", "prev": "prev"}

    def play_music(self, query: str, kind: str | None = None, by: str | None = None, mine: bool = False) -> dict:
        """Play on Spotify. Not connected: open Spotify's own search for it instead."""
        if self._spotify.connected:
            try:
                res = self._spotify.play(query, kind, by, mine)
                self.log("music", f"♫ {res.get('name') or 'Spotify'}" + (f" · {res['by']}" if res.get("by") else ""))
                return {**res, "via": "spotify"}
            except SpotifyError as e:
                if e.code != "not_connected":
                    return {"ok": False, "error": e.code}
        if kind == "liked":
            self._launch("spotify:collection:tracks")
        else:
            self._launch("spotify:search:" + quote_plus(" ".join(x for x in (query, by) if x)))
        self.log("music", f"Spotify search: {query}")
        return {"ok": True, "via": "search"}

    def music(self, cmd: str, value=None) -> dict:
        """pause | resume | toggle | next | prev | like | shuffle | now. Spotify first, media keys as backup."""
        if cmd == "toggle" and self._spotify.connected:
            cmd = "pause" if self._spotify.cached_now(60).get("playing") else "resume"
        if self._spotify.connected:
            try:
                if cmd == "now":
                    return {"ok": True, **self._spotify.now_playing(), "via": "spotify"}
                res = self._spotify.control(cmd, value)
                return {**res, "via": "spotify"}
            except SpotifyError as e:
                if cmd == "pause" and e.code == "refused":       # already paused
                    return {"ok": True, "via": "spotify"}
                if not (cmd in self._KEYS and e.code in ("offline", "no_device", "not_connected", "auth")):
                    return {"ok": False, "error": e.code}
        if cmd in self._KEYS:
            ok = self._pc.key(self._KEYS[cmd])
            return {"ok": ok, "via": "keys", **({} if ok else {"error": "no_keys"})}
        return {"ok": False, "error": "not_connected"}

    def set_volume(self, level: int | None = None, delta: int | None = None, mute: bool | None = None) -> dict:
        """Windows master volume."""
        if mute is not None:
            ok = self._pc.mute(mute)
            out = {"ok": ok, "level": None}
        elif level is not None:
            lv = self._pc.set_volume(level)
            out = {"ok": lv is not None, "level": lv}
        else:
            before = self._pc.volume()["level"]
            lv = self._pc.change_volume(int(delta or 0))
            out = {"ok": lv is not None or before is None and sys.platform == "win32", "level": lv}
        self._vol_cache = (0.0, self._vol_cache[1])
        return out

    def _volume_snapshot(self) -> dict:
        at, snap = self._vol_cache
        if time.time() - at > 2:
            try:
                snap = self._pc.volume()
            except Exception:  # noqa: BLE001
                snap = {"level": None, "muted": None}
            self._vol_cache = (time.time(), snap)
        return snap

    def pc_command(self, cmd: str, target: str | None = None) -> dict:
        if cmd == "lock":
            ok = self._pc.lock()
            if ok:
                self.log("pc", "Locked the PC")
            return {"ok": ok}
        if cmd == "screenshot":
            path = self._screenshot()
            if path:
                self.log("pc", f"Screenshot · {Path(path).name}")
            return {"ok": bool(path), "path": str(path) if path else None}
        if cmd == "close":
            found = self._find_app(target or "")
            if not found:
                return {"ok": False, "error": "unknown"}
            app, display = found
            if app.get("protected"):
                return {"ok": False, "error": "protected", "name": display}
            procs = app.get("process")
            procs = [procs] if isinstance(procs, str) else list(procs or [])
            if not procs:
                return {"ok": False, "error": "website" if app.get("url") else "unknown", "name": display}
            if not self._pc.close_process(procs):
                return {"ok": False, "error": "not_running", "name": display}
            self.log("pc", f"Closed {display}")
            return {"ok": True, "name": display}
        raise ValueError(cmd)

    def _screenshot(self):
        """Hide Ultron for a moment so the picture shows what's behind it."""
        hidden = False
        if self._window is not None:
            try:
                self._window.hide()
                hidden = True
                time.sleep(0.35)
            except Exception:  # noqa: BLE001
                pass
        try:
            return self._pc.screenshot()
        finally:
            if hidden:
                self._window.show()

    # ------------------------------------------------------------------ web search + weather (step 7)
    def web_search(self, query: str, lang: str = "en") -> dict:
        """Start a search in the background. The answer arrives later as a chat message, read aloud."""
        if not self._web.enabled:
            return {"ok": False, "error": "disabled"}
        sid = self._store.add_search(query, lang)
        self._last_search = query
        threading.Thread(target=self._run_search, args=(sid, query, lang, self._from_phone_now()), daemon=True,
                         name="web-search").start()
        return {"ok": True, "id": sid}

    def _run_search(self, sid: int, query: str, lang: str, phone: bool = False) -> None:
        t0 = time.time()
        sources: list[dict] = []
        try:
            found = self._web.search(query, lang)
            sources = [{k: r[k] for k in ("title", "url", "source", "date")} for r in found["results"]]
            self._store.update_search(sid, "reading", sources=sources)
            answer = None
            try:
                answer = self._brain.summarize(query, self._web.context(found["results"]), lang)
            except Exception as exc:  # noqa: BLE001
                print(f"[search] brain failed: {exc}")
            answer = tidy_answer(answer) if answer else fallback_answer(query, found["results"], lang)
            status = "done"
        except SearchError as e:
            status = "error"
            answer = {
                "no_results": t(lang, f"I found nothing about {query}, sir.",
                                f"Je n'ai rien trouvé sur « {query} », monsieur."),
                "missing": t(lang, "Web search isn't installed yet, sir. Please run setup.bat again.",
                             "La recherche web n'est pas encore installée, monsieur. Relancez setup.bat."),
            }.get(e.code, t(lang, "I can't reach the internet right now, sir.",
                            "Je n'arrive pas à joindre Internet pour le moment, monsieur."))
        n = len(sources)
        action = f"web · {n} sources" if status == "done" else "web search"
        self._store.add_message("ultron", answer, source="system", action=action, lang=lang)
        self.log("search", query)
        if phone:          # asked from the phone: the answer goes back there, the laptop stays quiet
            self._phone.notify(answer)
        else:
            self._push_event({"type": "search_done", "text": answer, "lang": lang, "id": sid,
                              "ok": status == "done", "seconds": round(time.time() - t0, 1)})
        self._store.update_search(sid, status, answer=answer, sources=sources)   # last: marks it finished

    def open_last_search(self) -> str | None:
        rows = self._store.recent_searches(1)
        if not rows:
            return None
        url = "https://duckduckgo.com/?q=" + quote_plus(rows[0]["query"])
        self.open_url(url)
        return url

    def open_source(self, url: str) -> None:
        """Dashboard: a source link under a search answer."""
        if isinstance(url, str) and url.startswith(("https://", "http://")):
            self.open_url(url)

    def weather(self, place: str | None = None, lang: str = "en") -> dict:
        if not place:
            cities = self._weather.snapshot().get("cities") or []
            return {"ok": bool(cities), "cities": cities, **({} if cities else {"error": "offline"})}
        try:
            c = self._weather.lookup(place, lang)
        except Exception:  # noqa: BLE001
            return {"ok": False, "error": "offline"}
        if not c:
            return {"ok": False, "error": "not_found"}
        return {"ok": True, "cities": [c]}

    # dashboard: the music strip and the Spotify set-up window
    def media_button(self, cmd: str) -> dict:
        if cmd not in ("toggle", "next", "prev", "like"):
            return {"ok": False}
        return self.music(cmd)

    def volume_set(self, level: int) -> dict:
        return self.set_volume(level=int(level))

    def volume_mute(self, on: bool) -> dict:
        return self.set_volume(mute=bool(on))

    def spotify_status(self) -> dict:
        return self._spotify.status()

    def spotify_connect(self, client_id: str = "") -> dict:
        if self._locked:
            return {"ok": False, "error": "locked"}
        return self._spotify.begin_connect(client_id)

    def spotify_connect_status(self) -> dict:
        st = self._spotify.connect_status()
        if st.get("stage") == "done" and not getattr(self, "_spotify_logged", False):
            self._spotify_logged = True
            self.log("music", "Spotify connected")
        return st

    def spotify_cancel(self) -> None:
        self._spotify.cancel_connect()

    def spotify_disconnect(self) -> dict:
        self._spotify.disconnect()
        self._spotify_logged = False
        self.log("music", "Spotify disconnected")
        return {"ok": True}

    def open_spotify_dashboard(self) -> None:
        self.open_url("https://developer.spotify.com/dashboard")

    # ------------------------------------------------------------------ phone + calendar (step 8)
    def _from_phone_now(self) -> bool:
        return getattr(self._tl, "origin", None) == "phone"

    def _from_phone(self, text: str) -> str | None:
        """A message you wrote to your Telegram bot: handled like a typed command, answered in the chat."""
        lang = detect_lang(strip_wake(text) or text)
        if self._locked:
            return t(lang, "Ultron is locked, sir. Unlock it on the laptop with your PIN.",
                     "Ultron est verrouillé, monsieur. Déverrouillez-le sur l'ordinateur avec votre code PIN.")
        self._tl.origin = "phone"
        try:
            res = self.send_message(text, source="phone")
        finally:
            self._tl.origin = None
        self.log("phone", f"From your phone: {text[:48]}")
        return res.get("reply") if res.get("ok") else None

    # router context
    def phone_send(self, text: str) -> dict:
        if not self._phone.connected:
            return {"ok": False, "error": "not_connected"}
        if not (text or "").strip():
            return {"ok": False, "error": "empty"}
        if not self._phone.send(text):
            return {"ok": False, "error": "offline"}
        self.log("phone", "Sent to your phone")
        return {"ok": True}

    def phone_ring(self) -> dict:
        if not self._phone.connected:
            return {"ok": False, "error": "not_connected"}
        alert = "🔔 Sir, you asked me to find your phone. · Monsieur, vous cherchez votre téléphone."
        if not self._phone.send(alert):
            return {"ok": False, "error": "offline"}

        def more():
            for _ in range(2):
                time.sleep(2.5)
                self._phone.send("🔔")
        threading.Thread(target=more, daemon=True).start()
        self.log("phone", "Phone alert")
        return {"ok": True}

    def last_reply(self) -> str | None:
        return self._store.last_reply()

    def calendar_events(self, start, end) -> dict:
        if not self._cal.connected:
            rows = self._store.reminders_between(start.timestamp(), end.timestamp())
            return {"ok": True, "source": "local",
                    "events": [{"title": r["text"], "start": r["due"], "end": r["due"], "all_day": False}
                               for r in rows]}
        try:
            return {"ok": True, "source": "google", "events": self._cal.between(start, end)}
        except CalendarError as e:
            return {"ok": False, "error": e.code}

    def calendar_add(self, title: str, start, end=None, all_day: bool = False, lang: str = "en") -> dict:
        if not self._cal.connected:
            due = start.replace(hour=9, minute=0) if all_day else start
            if due.timestamp() > time.time():
                self.add_reminder(title, due.timestamp(), lang)
                return {"ok": False, "error": "not_connected", "reminder": True}
            return {"ok": False, "error": "not_connected"}
        try:
            ev = self._cal.add_event(title, start, end, all_day)
        except CalendarError as e:
            return {"ok": False, "error": e.code}
        self.log("calendar", f"Added: {title}")
        return {"ok": True, "event": ev}

    # dashboard: the phone set-up window
    def phone_status(self) -> dict:
        return self._phone.status()

    def phone_connect(self, token: str = "") -> dict:
        if self._locked:
            return {"ok": False, "error": "locked"}
        return self._phone.begin_pair(token)

    def phone_pair_status(self) -> dict:
        st = self._phone.pair_status()
        if st.get("stage") == "done" and not getattr(self, "_phone_logged", False):
            self._phone_logged = True
            self.log("phone", "Phone connected (Telegram)")
        return st

    def phone_cancel(self) -> None:
        self._phone.cancel_pair()

    def phone_disconnect(self) -> dict:
        self._phone.disconnect()
        self._phone_logged = False
        self.log("phone", "Phone disconnected")
        return {"ok": True}

    def phone_test(self) -> dict:
        ok = self._phone.send("Ultron here, sir. This is a test. · Ultron, monsieur. Ceci est un test.")
        return {"ok": ok}

    def open_link(self, which: str) -> None:
        """Set-up windows: the pages to open (fixed list, nothing else)."""
        links = {
            "botfather": "https://t.me/BotFather",
            "bot": self._phone.status().get("pair", {}).get("link") or (
                f"https://t.me/{self._phone.bot}" if self._phone.bot else ""),
            "g_project": "https://console.cloud.google.com/projectcreate",
            "g_api": "https://console.cloud.google.com/apis/library/calendar-json.googleapis.com",
            "g_auth": "https://console.cloud.google.com/auth/overview",
            "g_clients": "https://console.cloud.google.com/auth/clients",
            "g_calendar": "https://calendar.google.com/",
        }
        url = links.get(which)
        if url:
            self.open_url(url)

    # dashboard: the Google Calendar set-up window
    def calendar_status(self) -> dict:
        return self._cal.status()

    def calendar_connect(self, client_id: str = "", client_secret: str = "") -> dict:
        if self._locked:
            return {"ok": False, "error": "locked"}
        return self._cal.begin_connect(client_id, client_secret)

    def calendar_connect_status(self) -> dict:
        st = self._cal.connect_status()
        if st.get("stage") == "done" and not getattr(self, "_cal_logged", False):
            self._cal_logged = True
            self.log("calendar", "Google Calendar connected")
        return st

    def calendar_cancel(self) -> None:
        self._cal.cancel_connect()

    def calendar_disconnect(self) -> dict:
        self._cal.disconnect()
        self._cal_logged = False
        self.log("calendar", "Google Calendar disconnected")
        return {"ok": True}

    # ------------------------------------------------------------------ dashboard buttons
    # ------------------------------------------------------------------ step 9: settings (gear button)
    def settings_get(self) -> dict:
        return {**self._prefs.all(),
                "autostart": autostart.is_on(), "autostart_available": autostart.available(),
                "has_pin": self.has_pin(), "phone": self._phone.connected,
                "data_dir": str(self._root / "data")}

    def settings_set(self, key: str, value) -> dict:
        if self._locked:
            return {"ok": False, "error": "locked"}
        if key == "autostart":
            if not autostart.available():
                return {"ok": False, "error": "windows_only"}
            ok = autostart.enable(self._root) if value else autostart.disable()
            if ok:
                self.log("system", "Starts with Windows" if value else "No longer starts with Windows")
            return {"ok": ok, **({} if ok else {"error": "failed"}), "settings": self.settings_get()}
        if key == "lock_on_start" and value is True and not self.has_pin():
            return {"ok": False, "error": "no_pin", "settings": self.settings_get()}
        if key == "phone_briefing" and value is True and not self._phone.connected:
            return {"ok": False, "error": "no_phone", "settings": self.settings_get()}
        if not self._prefs.set(key, value):
            return {"ok": False, "error": "bad_value", "settings": self.settings_get()}
        if key in ("phone_briefing", "brief_time") and self._prefs.get("phone_briefing"):
            # set up after today's time: start tomorrow rather than right now
            now = datetime.now()
            hh, mm = (int(x) for x in self._prefs.get("brief_time").split(":"))
            if now >= now.replace(hour=hh, minute=mm, second=0, microsecond=0):
                self._prefs.mark("last_phone_brief", now.date().isoformat())
        return {"ok": True, "settings": self.settings_get()}

    def open_data_folder(self) -> None:
        folder = self._root / "data"
        folder.mkdir(exist_ok=True)
        self._launch(str(folder))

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

    # ------------------------------------------------------------------ wake word, voice ID, strikes (step 5)
    @property
    def _max_strikes(self) -> int:
        return int(self._gate.id_cfg.get("max_strikes", 3))

    def _voice_can_unlock(self) -> bool:
        return self._locked and self._lock_reason != "strikes" and self._gate.id_active

    def _wake_paused(self) -> bool:
        """The always-on ear rests while Ultron talks (so it can't hear itself) or is busy."""
        now = time.time()
        if self._voice.speaking:
            self._last_spoke = now
        return (now - self._last_spoke < 0.8 or self._listener.state != "idle" or self._wake_busy
                or self._gate.enrolling or (self._locked and self._lock_reason == "strikes"))

    def _push_js(self, name: str, payload: dict) -> None:
        """Tell the dashboard something right away (no need to wait for the next poll)."""
        if self._window:
            try:
                self._window.evaluate_js(f"window.ultron && window.ultron.{name}({json.dumps(payload)})")
            except Exception as exc:  # noqa: BLE001
                print(f"[ui] {name}: {exc}")

    def _strike(self, source: str, score=None) -> None:
        self._strikes += 1
        mx = self._max_strikes
        self._store.log("security", f"Unknown voice ({self._strikes}/{mx})")
        print(f"[guard] unknown voice via {source}, score {score}, strike {self._strikes}/{mx}")
        if not self.has_pin():
            return
        if self._strikes >= mx:
            self._locked, self._lock_reason = True, "strikes"
            self._store.log("security", "Voice locked: PIN required")
            self._push_js("intruder", {"final": True, "strikes": self._strikes, "max": mx})
        else:
            if not (self._locked and self._lock_reason == "strikes"):
                self._locked, self._lock_reason = True, "voice"
            self._push_js("intruder", {"final": False, "strikes": self._strikes, "max": mx})

    def _owner_heard(self) -> bool:
        """Your voice was recognised: reset the strikes; unlock unless the PIN is required."""
        self._strikes = 0
        if self._locked and self._lock_reason != "strikes":
            self._locked, self._lock_reason = False, None
            self._store.log("security", "Unlocked by voice")
            return True
        return False

    def _on_wake(self, audio, info: dict) -> None:
        """Called by the always-on ear when a sentence starts with "Ultron"."""
        if self._locked and self._lock_reason == "strikes":
            return
        self._wake_busy = True
        try:
            seconds = len(audio) / SR
            wake_len = self._gate.print.wake_seconds if self._gate.print else 0.8
            if seconds < wake_len + 0.7:
                # just "Ultron": too short to judge the voice; ask for the command, judge both together
                if self._locked and not self._voice_can_unlock():
                    return
                self._pending_wake = (time.time(), audio)
                self._push_js("wake", {"mode": "listen", "locked": self._locked})
                return
            verdict, score = self._gate.verify(audio)
            if verdict is False:
                # a stranger: count it only if they clearly said "Ultron" (keyword spotter)
                if info.get("kws"):
                    self._strike("wake", score)
                return
            unlocked = self._owner_heard() if verdict else False
            if self._locked:
                return
            text, lang = self._listener.transcribe(audio)
            command = strip_wake(text) if text else ""
            print(f"[guard] wake ({'kws' if info.get('kws') else 'match'}), voice {score}: {text!r}")
            self._push_js("wake", {"mode": "command" if command else "listen", "text": text, "lang": lang,
                                   "unlocked": unlocked})
        finally:
            self._wake_busy = False

    def voiceid_begin(self, pin: str = "") -> dict:
        """Voice set-up needs the PIN, so nobody else can register their voice."""
        if self.has_pin():
            if self._locked:
                return {"ok": False, "error": "locked"}
            try:
                self._hasher.verify(self._store.get_setting("pin_hash"), pin or "")
            except Exception:  # noqa: BLE001
                return {"ok": False, "error": "wrong_pin"}
        self._voice.stop()
        return self._gate.enroll_begin()

    def voiceid_record(self, index: int) -> dict:
        self._voice.stop()
        return self._gate.enroll_record(int(index))

    def voiceid_status(self) -> dict:
        return self._gate.enroll_status()

    def voiceid_finish(self) -> dict:
        r = self._gate.enroll_finish()
        if r.get("ok"):
            self._strikes = 0
            self._store.log("security", "Voice ID set up")
        return r

    def voiceid_cancel(self) -> None:
        self._gate.enroll_cancel()

    def voiceid_forget(self, pin: str = "") -> dict:
        if self.has_pin():
            try:
                self._hasher.verify(self._store.get_setting("pin_hash"), pin or "")
            except Exception:  # noqa: BLE001
                return {"ok": False, "error": "wrong_pin"}
        self._gate.forget()
        self._store.log("security", "Voice ID deleted")
        return {"ok": True}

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
            self._locked, self._lock_reason, self._strikes = False, None, 0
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
        self._locked, self._lock_reason, self._strikes = False, None, 0
        self._store.log("security", "Unlocked with PIN")
        return {"ok": True}
