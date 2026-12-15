"""Your phone, through your own Telegram bot (step 8).

One-time set-up: create a bot with @BotFather in Telegram (it gives a token), paste the token
in the dashboard, then press Start in the bot (or send it the 6-digit code Ultron shows).
From then on the bot belongs to you: Ultron only ever talks to that one chat and ignores
everyone else.

- Ultron sends you reminders, calendar alerts and anything you ask ("send that to my phone").
- You can write to the bot from anywhere: Ultron handles the message like a typed command
  and answers in the chat (the laptop must be on).

Only the standard library is used (net.request_json); the token stays in secrets/telegram.json.
"""
from __future__ import annotations

import json
import re
import secrets as _secrets
import threading
import time
from pathlib import Path

from net import Offline, request_json

API = "https://api.telegram.org/bot{token}/{method}"
TOKEN_RE = re.compile(r"^\d{5,12}:[A-Za-z0-9_-]{30,50}$")
PAIR_MINUTES = 15          # the pairing code works this long
MAX_AGE = 600              # ignore phone messages older than this (sent while the laptop was off)
POLL_SECONDS = 25          # long polling: Telegram holds the request until a message arrives
MAX_TEXT = 4000            # Telegram's limit is 4096 characters


class TelegramError(Exception):
    """code: bad_token | offline | refused | not_connected"""

    def __init__(self, code: str, detail: str = ""):
        super().__init__(detail or code)
        self.code = code


class Telegram:
    def __init__(self, secrets_dir: Path, cfg: dict | None = None, *, http=None):
        cfg = cfg or {}
        self._file = Path(secrets_dir) / "telegram.json"
        self._enabled = cfg.get("enabled", True)
        self._http = http or request_json
        saved = self._read()
        self.token: str = saved.get("token", "")
        self.bot: str = saved.get("bot", "")
        self.chat_id: int | None = saved.get("chat_id")
        self.owner: str = saved.get("owner", "")
        self.offset = 0
        self.problem: str | None = None            # last polling problem: offline | bad_token | conflict
        self._pair: dict = {"stage": "idle"}       # idle | waiting | done | error
        self._strangers: set[int] = set()
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        # set by the app: on_message(text) -> reply text or None; on_stranger(name) -> None
        self.on_message = lambda text: None
        self.on_stranger = lambda name: None

    # ------------------------------------------------------------------ saved data
    def _read(self) -> dict:
        try:
            return json.loads(self._file.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}

    def _save(self) -> None:
        self._file.parent.mkdir(parents=True, exist_ok=True)
        self._file.write_text(json.dumps({"token": self.token, "bot": self.bot, "chat_id": self.chat_id,
                                          "owner": self.owner}), encoding="utf-8")

    @property
    def enabled(self) -> bool:
        return bool(self._enabled)

    @property
    def connected(self) -> bool:
        return self.enabled and bool(self.token) and self.chat_id is not None

    def status(self) -> dict:
        pair = {k: v for k, v in self._pair.items() if k != "expires"}
        return {"enabled": self.enabled, "connected": self.connected, "bot": self.bot, "owner": self.owner,
                "problem": self.problem if self.connected else None, "pair": pair}

    # ------------------------------------------------------------------ Bot API
    def _call(self, method: str, http_timeout: float = 10, **payload) -> dict:
        if not self.token:
            raise TelegramError("not_connected")
        try:
            status, body = self._http("POST", API.format(token=self.token, method=method), body=payload,
                                      timeout=http_timeout)
        except Offline as exc:
            raise TelegramError("offline", str(exc)) from exc
        if status == 401 or status == 404:
            raise TelegramError("bad_token", body.get("description", ""))
        if status == 409:
            raise TelegramError("conflict", body.get("description", ""))
        if not body.get("ok"):
            raise TelegramError("refused", body.get("description", f"HTTP {status}"))
        return body.get("result") if isinstance(body.get("result"), (dict, list)) else body

    # ------------------------------------------------------------------ pairing
    def begin_pair(self, token: str) -> dict:
        token = (token or "").strip() or self.token
        if not TOKEN_RE.match(token):
            return {"ok": False, "error": "bad_token"}
        old = (self.token, self.bot)
        self.token = token
        try:
            me = self._call("getMe")
        except TelegramError as e:
            self.token, self.bot = old
            return {"ok": False, "error": e.code}
        self.bot = me.get("username", "")
        if token != old[0]:
            self.chat_id, self.owner, self.offset = None, "", 0
        self._save()
        code = f"{_secrets.randbelow(10**6):06d}"
        self._pair = {"stage": "waiting", "code": code, "bot": self.bot,
                      "link": f"https://t.me/{self.bot}?start={code}", "expires": time.time() + PAIR_MINUTES * 60}
        self.problem = None
        self.start()
        return {"ok": True, **{k: v for k, v in self._pair.items() if k != "expires"}}

    def pair_status(self) -> dict:
        if self._pair.get("stage") == "waiting" and time.time() > self._pair.get("expires", 0):
            self._pair = {"stage": "error", "error": "timeout"}
        return {**{k: v for k, v in self._pair.items() if k != "expires"}, "connected": self.connected}

    def cancel_pair(self) -> None:
        if self._pair.get("stage") == "waiting":
            self._pair = {"stage": "idle"}

    def disconnect(self) -> None:
        if self.connected:
            self.send("Ultron is disconnected from this chat, sir. · Ultron est déconnecté de ce chat, monsieur.")
        self.token, self.bot, self.chat_id, self.owner, self.offset = "", "", None, "", 0
        self._pair = {"stage": "idle"}
        self.problem = None
        try:
            self._file.unlink()
        except OSError:
            pass

    # ------------------------------------------------------------------ sending
    def send(self, text: str) -> bool:
        """Send a message to your phone now. False if not connected or offline."""
        if not self.connected or not text:
            return False
        try:
            for i in range(0, min(len(text), MAX_TEXT * 3), MAX_TEXT):
                self._call("sendMessage", chat_id=self.chat_id, text=text[i:i + MAX_TEXT])
            return True
        except TelegramError as e:
            print(f"[telegram] send failed: {e.code} {e}")
            return False

    def notify(self, text: str) -> None:
        """Send in the background (never blocks the dashboard)."""
        if self.connected and text:
            threading.Thread(target=self.send, args=(text,), daemon=True, name="telegram-send").start()

    def typing(self) -> None:
        try:
            self._call("sendChatAction", chat_id=self.chat_id, action="typing")
        except TelegramError:
            pass

    # ------------------------------------------------------------------ receiving
    def start(self) -> None:
        if not self.enabled or (self._thread and self._thread.is_alive()):
            return
        self._stop.clear()
        self._thread = threading.Thread(target=self._loop, daemon=True, name="telegram")
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()

    def _loop(self) -> None:
        wait = 5.0
        while not self._stop.is_set():
            if not self.token:
                self._stop.wait(2)
                continue
            try:
                self.poll_once(timeout=POLL_SECONDS)
                self.problem, wait = None, 5.0
            except TelegramError as e:
                self.problem = e.code
                self._stop.wait(60 if e.code == "bad_token" else wait)
                wait = min(wait * 2, 60.0)
            except Exception as exc:  # noqa: BLE001 - never let the phone link die
                print(f"[telegram] {exc}")
                self._stop.wait(wait)

    def poll_once(self, timeout: float = 0) -> int:
        """Fetch new messages and handle them. Returns how many were handled."""
        updates = self._call("getUpdates", http_timeout=timeout + 10, offset=self.offset,
                             timeout=int(timeout), allowed_updates=["message"])
        n = 0
        for u in updates if isinstance(updates, list) else []:
            self.offset = max(self.offset, int(u.get("update_id", 0)) + 1)
            msg = u.get("message") or {}
            if self._handle(msg):
                n += 1
        return n

    def _handle(self, msg: dict) -> bool:
        chat = msg.get("chat") or {}
        text = (msg.get("text") or "").strip()
        if chat.get("type") != "private" or not text:
            return False
        sender = (msg.get("from") or {}).get("first_name") or chat.get("first_name") or "someone"
        if self._pair.get("stage") == "waiting" and time.time() < self._pair.get("expires", 0):
            code = self._pair["code"]
            if re.fullmatch(rf"(?:/start\s+)?{code}", text):
                self.chat_id, self.owner = chat.get("id"), sender
                self._save()
                self._pair = {"stage": "done", "owner": sender}
                self.send(f"Hello, {sender}. I'm connected to your phone, sir. Write to me here anytime.\n"
                          "Bonjour. Je suis connecté à votre téléphone, monsieur. Écrivez-moi ici quand vous voulez.")
                return True
        if self.chat_id is None or chat.get("id") != self.chat_id:
            if chat.get("id") not in self._strangers:
                self._strangers.add(chat.get("id"))
                self.on_stranger(sender)
            return False
        if time.time() - float(msg.get("date") or time.time()) > MAX_AGE:
            return False                     # sent while the laptop was off: too old to act on
        if text == "/start":
            self.send("At your service, sir. Ask me anything, as you would on the laptop.\n"
                      "À votre service, monsieur. Demandez-moi ce que vous voulez, comme sur l'ordinateur.")
            return True
        self.typing()
        reply = self.on_message(text)
        if reply:
            self.send(reply)
        return True
