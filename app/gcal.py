"""Google Calendar (step 8): your agenda on the dashboard, read aloud, and new events by voice.

One-time set-up (about 10 minutes, see the README): a free Google Cloud project with the
Calendar API and a "Desktop app" OAuth client. Download its JSON file: Ultron finds it in
your Downloads folder, opens Google's consent page, and keeps the login token in
secrets/google_token.json. Events you add get a Google pop-up reminder, so they reach
your phone even when the laptop is off.

Standard library only: plain HTTPS calls to Google's REST endpoints (net.request_json).
"""
from __future__ import annotations

import json
import secrets as _secrets
import threading
import time
from datetime import datetime, timedelta
from pathlib import Path
from urllib.parse import quote, urlencode

from net import Offline, request_json
from oauth import callback_server, pkce_pair

AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN_URL = "https://oauth2.googleapis.com/token"
REVOKE_URL = "https://oauth2.googleapis.com/revoke"
API = "https://www.googleapis.com/calendar/v3"
SCOPE = "https://www.googleapis.com/auth/calendar.events"
CLIENT_SUFFIX = ".apps.googleusercontent.com"
CONNECT_TIMEOUT = 300     # seconds to approve in the browser


class CalendarError(Exception):
    """code: not_connected | auth | offline | api_disabled | refused"""

    def __init__(self, code: str, detail: str = ""):
        super().__init__(detail or code)
        self.code = code


def rfc3339(dt: datetime) -> str:
    return dt.astimezone().isoformat(timespec="seconds")


def _event_ts(part: dict) -> tuple[float, bool]:
    """Google start/end -> (timestamp, all_day)."""
    if part.get("dateTime"):
        return datetime.fromisoformat(part["dateTime"].replace("Z", "+00:00")).timestamp(), False
    return datetime.fromisoformat(part["date"]).timestamp(), True


class GoogleCalendar:
    def __init__(self, secrets_dir: Path, cfg: dict | None = None, *, open_url=None, http=None,
                 downloads: Path | None = None):
        cfg = cfg or {}
        self._dir = Path(secrets_dir)
        self._client_file = self._dir / "google_client.json"
        self._token_file = self._dir / "google_token.json"
        self._enabled = cfg.get("enabled", True)
        self.calendar_id = cfg.get("calendar") or "primary"
        self.days = int(cfg.get("days", 7))
        self.alert_minutes = int(cfg.get("alert_minutes", 10))
        self.refresh_seconds = 60 * float(cfg.get("refresh_minutes", 5))
        self._open_url = open_url or (lambda url: None)
        self._http = http or request_json
        self._downloads = Path(downloads) if downloads else Path.home() / "Downloads"
        self._lock = threading.Lock()
        self._connect: dict = {"stage": "idle"}
        self._cancel = threading.Event()
        self._events: list[dict] = []
        self._fetched = 0.0
        self._refreshing = False
        self.problem: str | None = None          # auth (sign in again) | offline | api_disabled

    # ------------------------------------------------------------------ files
    def _read(self, f: Path) -> dict:
        try:
            return json.loads(f.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}

    def _write(self, f: Path, data: dict) -> None:
        self._dir.mkdir(parents=True, exist_ok=True)
        f.write_text(json.dumps(data), encoding="utf-8")

    @property
    def enabled(self) -> bool:
        return bool(self._enabled)

    @property
    def connected(self) -> bool:
        return self.enabled and bool(self._read(self._token_file).get("refresh_token"))

    def find_download(self) -> tuple[Path | None, str | None]:
        """The newest client_secret*.json in Downloads -> (path, problem). problem: web_client | bad_file"""
        try:
            files = sorted(self._downloads.glob("client_secret*.json"), key=lambda p: p.stat().st_mtime,
                           reverse=True)
        except OSError:
            files = []
        for f in files:
            data = self._read(f)
            if "installed" in data:
                return f, None
            return f, "web_client" if "web" in data else "bad_file"
        return None, None

    def _client(self, client_id: str = "", client_secret: str = "") -> tuple[dict | None, str | None]:
        client_id, client_secret = (client_id or "").strip(), (client_secret or "").strip()
        if client_id or client_secret:
            if not client_id.endswith(CLIENT_SUFFIX) or not client_secret:
                return None, "bad_client"
            client = {"client_id": client_id, "client_secret": client_secret}
        else:
            f, problem = self.find_download()
            if f and not problem:
                inst = self._read(f)["installed"]
                client = {"client_id": inst.get("client_id", ""), "client_secret": inst.get("client_secret", "")}
            elif problem:
                return None, problem
            else:
                client = self._read(self._client_file)
                if not client.get("client_id"):
                    return None, "no_client"
        if not client["client_id"].endswith(CLIENT_SUFFIX) or not client.get("client_secret"):
            return None, "bad_client"
        return client, None

    def status(self) -> dict:
        f, problem = self.find_download()
        return {"enabled": self.enabled, "connected": self.connected, "problem": self.problem,
                "saved_client": bool(self._read(self._client_file).get("client_id")),
                "download": f.name if f and not problem else "", "connect": dict(self._connect)}

    # ------------------------------------------------------------------ connect
    def begin_connect(self, client_id: str = "", client_secret: str = "") -> dict:
        client, err = self._client(client_id, client_secret)
        if err:
            return {"ok": False, "error": err}
        try:
            server = callback_server("google calendar")
        except OSError:
            return {"ok": False, "error": "port_busy"}
        self._write(self._client_file, client)
        redirect = f"http://127.0.0.1:{server.server_port}/"
        verifier, challenge = pkce_pair()
        state = _secrets.token_urlsafe(16)
        url = AUTH_URL + "?" + urlencode({
            "client_id": client["client_id"], "redirect_uri": redirect, "response_type": "code", "scope": SCOPE,
            "access_type": "offline", "prompt": "consent", "state": state,
            "code_challenge": challenge, "code_challenge_method": "S256",
        })
        self._cancel.clear()
        self._connect = {"stage": "waiting", "url": url}
        threading.Thread(target=self._wait, args=(server, client, redirect, verifier, state), daemon=True,
                         name="gcal-connect").start()
        self._open_url(url)
        return {"ok": True, "url": url}

    def _wait(self, server, client, redirect, verifier, state) -> None:
        end = time.time() + CONNECT_TIMEOUT
        try:
            while time.time() < end and not server.result and not self._cancel.is_set():
                server.handle_request()
        finally:
            server.server_close()
        res = server.result
        if self._cancel.is_set():
            self._connect = {"stage": "idle"}
            return
        if not res:
            self._connect = {"stage": "error", "error": "timeout"}
            return
        if res.get("error") or res.get("state") != state or not res.get("code"):
            self._connect = {"stage": "error", "error": res.get("error") or "denied"}
            return
        self._connect = self._exchange(client, res["code"], redirect, verifier)

    def _exchange(self, client: dict, code: str, redirect: str, verifier: str) -> dict:
        try:
            status, body = self._http("POST", TOKEN_URL, form={
                "code": code, "client_id": client["client_id"], "client_secret": client["client_secret"],
                "redirect_uri": redirect, "grant_type": "authorization_code", "code_verifier": verifier})
        except Offline:
            return {"stage": "error", "error": "offline"}
        if status != 200 or not body.get("refresh_token"):
            return {"stage": "error", "error": "token", "detail": str(body.get("error_description")
                                                                         or body.get("error") or status)[:200]}
        self._save_token(body, body["refresh_token"])
        self.problem, self._fetched = None, 0.0
        return {"stage": "done"}

    def _save_token(self, body: dict, refresh_token: str) -> dict:
        tok = {"access_token": body["access_token"], "refresh_token": refresh_token,
               "expires_at": time.time() + int(body.get("expires_in", 3600))}
        self._write(self._token_file, tok)
        return tok

    def connect_status(self) -> dict:
        return {**self._connect, "connected": self.connected}

    def cancel_connect(self) -> None:
        self._cancel.set()

    def disconnect(self) -> None:
        tok = self._read(self._token_file)
        if tok.get("refresh_token"):
            try:
                self._http("POST", REVOKE_URL, form={"token": tok["refresh_token"]}, timeout=5)
            except Offline:
                pass
        try:
            self._token_file.unlink()
        except OSError:
            pass
        with self._lock:
            self._events, self._fetched = [], 0.0
        self.problem = None
        self._connect = {"stage": "idle"}

    # ------------------------------------------------------------------ API calls
    def _access_token(self, force: bool = False) -> str:
        tok = self._read(self._token_file)
        if not tok.get("refresh_token"):
            raise CalendarError("not_connected")
        if not force and tok.get("access_token") and tok.get("expires_at", 0) - 60 > time.time():
            return tok["access_token"]
        client = self._read(self._client_file)
        try:
            status, body = self._http("POST", TOKEN_URL, form={
                "client_id": client.get("client_id", ""), "client_secret": client.get("client_secret", ""),
                "refresh_token": tok["refresh_token"], "grant_type": "refresh_token"})
        except Offline as exc:
            raise CalendarError("offline", str(exc)) from exc
        if status != 200 or not body.get("access_token"):
            # invalid_grant: the login expired (7 days while the Google app is in "Testing") or was revoked
            self.problem = "auth"
            raise CalendarError("auth", str(body.get("error") or status))
        return self._save_token(body, body.get("refresh_token") or tok["refresh_token"])["access_token"]

    def _api(self, method: str, path: str, params: dict | None = None, body: dict | None = None) -> dict:
        url = f"{API}/calendars/{quote(self.calendar_id, safe='@.')}{path}"
        for attempt in (0, 1):
            headers = {"Authorization": f"Bearer {self._access_token(force=attempt == 1)}"}
            try:
                status, out = self._http(method, url, params=params, body=body, headers=headers)
            except Offline as exc:
                self.problem = "offline"
                raise CalendarError("offline", str(exc)) from exc
            if status == 401 and attempt == 0:
                continue
            if status in (200, 201, 204):
                self.problem = None
                return out
            msg = str((out.get("error") or {}).get("message", "")) if isinstance(out.get("error"), dict) else ""
            if status == 403 and ("has not been used" in msg or "disabled" in msg):
                self.problem = "api_disabled"
                raise CalendarError("api_disabled", msg)
            if status == 401:
                self.problem = "auth"
                raise CalendarError("auth", msg)
            raise CalendarError("refused", msg or f"HTTP {status}")
        raise CalendarError("auth")

    def events(self, start: datetime, end: datetime) -> list[dict]:
        out = self._api("GET", "/events", params={
            "timeMin": rfc3339(start), "timeMax": rfc3339(end), "singleEvents": "true",
            "orderBy": "startTime", "maxResults": 60})
        events = []
        for e in out.get("items") or []:
            if e.get("status") == "cancelled" or not e.get("start"):
                continue
            try:
                ts, all_day = _event_ts(e["start"])
                end_ts, _ = _event_ts(e.get("end") or e["start"])
            except (KeyError, ValueError):
                continue
            events.append({"id": e.get("id", ""), "title": (e.get("summary") or "(no title)").strip(),
                           "start": ts, "end": end_ts, "all_day": all_day, "where": e.get("location", "")})
        return events

    def add_event(self, title: str, start: datetime, end: datetime | None = None, all_day: bool = False) -> dict:
        if all_day:
            day = start.date()
            body = {"summary": title, "start": {"date": day.isoformat()},
                    "end": {"date": (day + timedelta(days=1)).isoformat()}}
        else:
            end = end or start + timedelta(hours=1)
            body = {"summary": title, "start": {"dateTime": rfc3339(start)}, "end": {"dateTime": rfc3339(end)},
                    "reminders": {"useDefault": False,
                                  "overrides": [{"method": "popup", "minutes": self.alert_minutes}]}}
        out = self._api("POST", "/events", body=body)
        ts, ad = _event_ts(out.get("start") or body["start"])
        end_ts, _ = _event_ts(out.get("end") or body["end"])
        ev = {"id": out.get("id", ""), "title": title, "start": ts, "end": end_ts, "all_day": ad, "where": ""}
        with self._lock:
            self._events = sorted([*self._events, ev], key=lambda e: e["start"])
        return ev

    # ------------------------------------------------------------------ dashboard cache
    def refresh(self) -> list[dict]:
        today = datetime.now().replace(hour=0, minute=0, second=0, microsecond=0)
        events = self.events(today, today + timedelta(days=self.days))
        with self._lock:
            self._events, self._fetched = events, time.time()
        return events

    def cached(self) -> list[dict]:
        """Events for the next days; refreshes in the background every few minutes."""
        if not self.connected:
            return []
        stale = time.time() - self._fetched > (self.refresh_seconds if self.problem is None else 120)
        if stale and not self._refreshing:
            self._refreshing = True

            def go():
                try:
                    self.refresh()
                except CalendarError:
                    self._fetched = time.time()
                except Exception as exc:  # noqa: BLE001
                    print(f"[calendar] {exc}")
                    self._fetched = time.time()
                finally:
                    self._refreshing = False
            threading.Thread(target=go, daemon=True, name="gcal-refresh").start()
        with self._lock:
            now = time.time()
            return [e for e in self._events if e["end"] > now or (e["all_day"] and e["end"] > now - 1)]

    def between(self, start: datetime, end: datetime) -> list[dict]:
        """Events in a window, from Google directly (falls back to the cache when offline)."""
        try:
            return self.events(start, end)
        except CalendarError as e:
            if e.code != "offline" or not self._fetched:
                raise
        a, b = start.timestamp(), end.timestamp()
        with self._lock:
            return [e for e in self._events if e["start"] < b and e["end"] > a]
