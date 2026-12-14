"""Spotify control (step 6) through the Spotify Web API, for your Premium account.

One-time connection: create a free app on developer.spotify.com (it gives a Client ID),
paste the Client ID in the dashboard and approve in your browser. Ultron uses the PKCE
flow, so no client secret is needed. The login token stays on this PC in secrets/.

If Spotify is not connected (or the internet is down), Ultron still controls music with
the keyboard media keys and can open a search in the Spotify app.
"""
from __future__ import annotations

import difflib
import json
import re
import secrets as _secrets
import socket
import threading
import time
import unicodedata
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

SCOPES = " ".join([
    "user-read-playback-state", "user-modify-playback-state", "user-read-currently-playing",
    "playlist-read-private", "playlist-read-collaborative", "user-library-read", "user-library-modify",
])
DEFAULT_REDIRECT = "http://127.0.0.1:8765/callback"
CLIENT_ID_RE = re.compile(r"^[0-9a-fA-F]{32}$")
SEARCH_LIMIT = 5          # Development Mode apps get small search pages: ask for few results
CONNECT_TIMEOUT = 240     # seconds to approve in the browser
LIKED = {"liked", "liked songs", "my liked songs", "favorites", "favourites", "my favorites", "my favourites",
         "titres likés", "titres likes", "mes titres likés", "mes titres likes", "mes favoris", "favoris",
         "coups de coeur", "mes coups de coeur", "coups de cœur", "mes coups de cœur"}


def norm(s: str) -> str:
    """lowercase, no accents, no punctuation: "Café Chill!" -> "cafe chill"."""
    s = unicodedata.normalize("NFKD", s or "").encode("ascii", "ignore").decode()
    return re.sub(r"[^a-z0-9]+", " ", s.lower()).strip()


def _similar(a: str, b: str) -> float:
    a, b = norm(a), norm(b)
    if not a or not b:
        return 0.0
    if a == b:
        return 1.0
    if b.startswith(a + " ") or a.startswith(b + " "):
        return 0.9
    return difflib.SequenceMatcher(None, a, b).ratio()


class SpotifyError(Exception):
    """code: not_connected | no_device | premium | auth | offline | refused | not_found"""

    def __init__(self, code: str, detail: str = ""):
        super().__init__(detail or code)
        self.code = code


class Spotify:
    def __init__(self, secrets_dir: Path, cfg: dict | None = None, *, open_url=None, launch_app=None,
                 client=None):
        cfg = cfg or {}
        self._dir = Path(secrets_dir)
        self._cfg_file = self._dir / "spotify.json"
        self._token_file = self._dir / "spotify_token.json"
        self._redirect = cfg.get("redirect_uri") or DEFAULT_REDIRECT
        self._device_name = (cfg.get("device") or "").strip()
        self._enabled = cfg.get("enabled", True)
        self._open_url = open_url or (lambda url: None)
        self._launch_app = launch_app or (lambda: None)
        self._client = client               # a spotipy.Spotify (or a fake in tests)
        self._lock = threading.Lock()
        self._connect = {"stage": "idle"}   # idle | waiting | done | error
        self._connect_cancel = threading.Event()
        self._now: dict = {}
        self._now_at = 0.0
        self._refreshing = False
        self.device_wait = 12.0             # seconds to wait for the Spotify app to appear after launching it
        saved = self._read_cfg()
        self.client_id = (cfg.get("client_id") or saved.get("client_id") or "").strip()

    # ------------------------------------------------------------------ setup
    def _read_cfg(self) -> dict:
        try:
            return json.loads(self._cfg_file.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}

    def _make_auth(self, client_id: str, state: str | None = None):
        from spotipy.cache_handler import CacheFileHandler  # noqa: PLC0415
        from spotipy.oauth2 import SpotifyPKCE  # noqa: PLC0415
        return SpotifyPKCE(client_id=client_id, redirect_uri=self._redirect, scope=SCOPES, state=state,
                           cache_handler=CacheFileHandler(cache_path=str(self._token_file)),
                           open_browser=False)

    def _api(self):
        if self._client is not None:
            return self._client
        if not self.client_id or not self._token_file.exists():
            raise SpotifyError("not_connected")
        try:
            import spotipy  # noqa: PLC0415
        except ImportError as exc:
            raise SpotifyError("not_connected", "spotipy is not installed") from exc
        self._client = spotipy.Spotify(auth_manager=self._make_auth(self.client_id), requests_timeout=6,
                                       retries=1, status_retries=1)
        return self._client

    @property
    def connected(self) -> bool:
        if not self._enabled:
            return False
        return self._client is not None or (bool(self.client_id) and self._token_file.exists())

    def status(self) -> dict:
        return {"enabled": bool(self._enabled), "connected": self.connected, "client_id": bool(self.client_id),
                "redirect_uri": self._redirect, "connect": dict(self._connect)}

    def begin_connect(self, client_id: str | None = None) -> dict:
        """Save the Client ID, open Spotify's approval page and wait for it in the background."""
        cid = (client_id or self.client_id or "").strip()
        if not CLIENT_ID_RE.match(cid):
            return {"ok": False, "error": "bad_client_id"}
        try:
            import spotipy  # noqa: F401, PLC0415
        except ImportError:
            return {"ok": False, "error": "missing_spotipy"}
        self._dir.mkdir(parents=True, exist_ok=True)
        self._cfg_file.write_text(json.dumps({"client_id": cid}), encoding="utf-8")
        self.client_id = cid
        state = _secrets.token_urlsafe(16)
        auth = self._make_auth(cid, state)
        url = auth.get_authorize_url()
        u = urlparse(self._redirect)
        try:
            server = HTTPServer((u.hostname or "127.0.0.1", u.port or 80), _CallbackHandler)
        except OSError:
            return {"ok": False, "error": "port_busy"}
        server.timeout = 0.5
        server.result = {}  # type: ignore[attr-defined]
        server.path_wanted = u.path or "/"  # type: ignore[attr-defined]
        self._connect_cancel.clear()
        self._connect = {"stage": "waiting", "url": url}
        threading.Thread(target=self._wait_callback, args=(server, auth, state), daemon=True).start()
        self._open_url(url)
        return {"ok": True, "url": url}

    def _wait_callback(self, server, auth, state) -> None:
        end = time.time() + CONNECT_TIMEOUT
        try:
            while time.time() < end and not server.result and not self._connect_cancel.is_set():
                server.handle_request()
        finally:
            server.server_close()
        res = server.result
        if self._connect_cancel.is_set():
            self._connect = {"stage": "idle"}
            return
        if not res:
            self._connect = {"stage": "error", "error": "timeout"}
            return
        if res.get("error") or res.get("state") != state or not res.get("code"):
            self._connect = {"stage": "error", "error": res.get("error") or "denied"}
            return
        try:
            auth.get_access_token(res["code"], check_cache=False)
        except Exception as exc:  # noqa: BLE001
            self._connect = {"stage": "error", "error": "token", "detail": str(exc)[:200]}
            return
        self._client = None  # rebuilt from the new token
        self._connect = {"stage": "done"}

    def connect_status(self) -> dict:
        return {**self._connect, "connected": self.connected}

    def cancel_connect(self) -> None:
        self._connect_cancel.set()

    def disconnect(self) -> None:
        self._client = None
        self._now = {}
        for f in (self._token_file,):
            try:
                f.unlink()
            except OSError:
                pass
        self._connect = {"stage": "idle"}

    # ------------------------------------------------------------------ calls
    def _call(self, fn):
        """Run a Web API call and turn its failures into SpotifyError codes."""
        api = self._api()
        try:
            return fn(api)
        except SpotifyError:
            raise
        except Exception as exc:  # noqa: BLE001
            status = getattr(exc, "http_status", None)
            reason = str(getattr(exc, "reason", "") or "")
            msg = str(exc)
            if status == 404 and ("NO_ACTIVE_DEVICE" in reason or "device" in msg.lower()):
                raise SpotifyError("no_device", msg) from exc
            if status == 403 and "PREMIUM" in (reason + msg).upper():
                raise SpotifyError("premium", msg) from exc
            if status == 401 or "invalid_grant" in msg or "refresh token" in msg.lower():
                raise SpotifyError("auth", msg) from exc
            if status in (403, 400):
                raise SpotifyError("refused", msg) from exc
            if status is None and any(k in msg for k in ("Max retries", "ConnectionError", "timed out",
                                                         "NameResolution", "Failed to establish")):
                raise SpotifyError("offline", msg) from exc
            raise SpotifyError("refused", msg) from exc

    # ------------------------------------------------------------------ devices
    def _pick_device(self, devices: list[dict]) -> dict | None:
        if not devices:
            return None
        usable = [d for d in devices if not d.get("is_restricted")] or devices
        if self._device_name:
            for d in usable:
                if norm(d.get("name", "")) == norm(self._device_name):
                    return d
        for d in usable:
            if d.get("is_active"):
                return d
        host = norm(socket.gethostname())
        for d in usable:
            if norm(d.get("name", "")) == host:
                return d
        for d in usable:
            if (d.get("type") or "").lower() == "computer":
                return d
        return usable[0]

    def _device(self, wake: bool = True) -> dict | None:
        devs = self._call(lambda a: a.devices()).get("devices") or []
        dev = self._pick_device(devs)
        if dev or not wake:
            return dev
        # nothing is running Spotify: open the app on this PC and wait for it to appear
        self._launch_app()
        end = time.time() + self.device_wait
        while time.time() < end:
            time.sleep(min(1.0, self.device_wait / 4))
            devs = self._call(lambda a: a.devices()).get("devices") or []
            dev = self._pick_device(devs)
            if dev:
                return dev
        return None

    def _start(self, **body) -> dict:
        """start_playback on the active device; if there is none, wake one up first."""
        dev = self._device(wake=True)
        if not dev:
            raise SpotifyError("no_device")
        dev_id = None if dev.get("is_active") else dev.get("id")
        try:
            self._call(lambda a: a.start_playback(device_id=dev_id, **body))
        except SpotifyError as e:
            if e.code != "no_device" or not dev.get("id"):
                raise
            self._call(lambda a: a.transfer_playback(dev["id"], force_play=False))
            time.sleep(0.6)
            self._call(lambda a: a.start_playback(device_id=dev["id"], **body))
        self._now_at = 0
        return dev

    # ------------------------------------------------------------------ search
    def _items(self, res: dict, kind: str) -> list[dict]:
        return [i for i in ((res.get(kind + "s") or {}).get("items") or []) if i]

    def _my_playlist(self, name: str, min_score: float = 0.75) -> dict | None:
        best, best_score = None, 0.0
        offset = 0
        for _ in range(4):  # up to 200 playlists
            page = self._call(lambda a: a.current_user_playlists(limit=50, offset=offset)) or {}
            for p in page.get("items") or []:
                if not p:
                    continue
                score = _similar(name, p.get("name", ""))
                if score > best_score:
                    best, best_score = p, score
            if best_score == 1.0 or not page.get("next"):
                break
            offset += 50
        return best if best_score >= min_score else None

    def find(self, query: str, kind: str | None = None, by: str | None = None, mine: bool = False) -> dict | None:
        """-> {"uri", "name", "by", "kind"} or None."""
        q = query.strip()
        if kind in (None, "playlist"):
            # "play Focus": only one of your playlists with exactly that name; "my Focus playlist": closest
            p = self._my_playlist(q, 0.75 if (mine or kind == "playlist") else 0.99)
            if p:
                return {"uri": p["uri"], "name": p["name"], "by": "", "kind": "playlist", "mine": True}
            if kind == "playlist":
                found = self._items(self._call(lambda a: a.search(q=q, type="playlist", limit=SEARCH_LIMIT)),
                                    "playlist")
                if found:
                    p = found[0]
                    return {"uri": p["uri"], "name": p["name"],
                            "by": (p.get("owner") or {}).get("display_name", ""), "kind": "playlist"}
                return None
        if kind == "album":
            sq = f"album:{q} artist:{by}" if by else q
            found = self._items(self._call(lambda a: a.search(q=sq, type="album", limit=SEARCH_LIMIT)), "album")
            if found:
                a = found[0]
                return {"uri": a["uri"], "name": a["name"], "by": _artists(a), "kind": "album"}
            return None
        if kind == "artist":
            found = self._items(self._call(lambda a: a.search(q=q, type="artist", limit=SEARCH_LIMIT)), "artist")
            if found:
                return {"uri": found[0]["uri"], "name": found[0]["name"], "by": "", "kind": "artist"}
            return None
        if kind == "track" or by:
            sq = f"track:{q} artist:{by}" if by else q
            found = self._items(self._call(lambda a: a.search(q=sq, type="track", limit=SEARCH_LIMIT)), "track")
            if not found and by:
                found = self._items(self._call(lambda a: a.search(q=f"{q} {by}", type="track",
                                                                  limit=SEARCH_LIMIT)), "track")
            if found:
                t = found[0]
                return {"uri": t["uri"], "name": t["name"], "by": _artists(t), "kind": "track"}
            return None
        # no kind given ("play Daft Punk"): an artist if the name matches, else the best song
        res = self._call(lambda a: a.search(q=q, type="artist,track", limit=SEARCH_LIMIT)) or {}
        artists, tracks = self._items(res, "artist"), self._items(res, "track")
        if artists and _similar(q, artists[0]["name"]) >= 0.85:
            return {"uri": artists[0]["uri"], "name": artists[0]["name"], "by": "", "kind": "artist"}
        if tracks:
            t = tracks[0]
            return {"uri": t["uri"], "name": t["name"], "by": _artists(t), "kind": "track"}
        if artists:
            return {"uri": artists[0]["uri"], "name": artists[0]["name"], "by": "", "kind": "artist"}
        return None

    # ------------------------------------------------------------------ commands
    def play(self, query: str = "", kind: str | None = None, by: str | None = None, mine: bool = False) -> dict:
        """Play something. Returns {"ok", "name", "by", "kind", "device"}; raises SpotifyError."""
        with self._lock:
            if not query.strip():
                dev = self._start()
                return {"ok": True, "kind": "resume", "device": dev.get("name", "")}
            if norm(query) in {norm(x) for x in LIKED}:
                saved = self._call(lambda a: a.current_user_saved_tracks(limit=50)) or {}
                uris = [i["track"]["uri"] for i in saved.get("items") or [] if i and i.get("track")]
                if not uris:
                    raise SpotifyError("not_found")
                dev = self._start(uris=uris)
                return {"ok": True, "name": "Liked Songs", "by": "", "kind": "liked", "device": dev.get("name", "")}
            item = self.find(query, kind, by, mine)
            if not item:
                raise SpotifyError("not_found")
            body = {"uris": [item["uri"]]} if item["kind"] == "track" else {"context_uri": item["uri"]}
            dev = self._start(**body)
            return {"ok": True, **item, "device": dev.get("name", "")}

    def control(self, cmd: str, value=None) -> dict:
        """pause | resume | next | prev | volume (0-100) | shuffle (bool) | like"""
        with self._lock:
            if cmd == "resume":
                dev = self._start()
                return {"ok": True, "device": dev.get("name", "")}
            if cmd == "pause":
                self._call(lambda a: a.pause_playback())
            elif cmd == "next":
                self._call(lambda a: a.next_track())
            elif cmd == "prev":
                self._call(lambda a: a.previous_track())
            elif cmd == "volume":
                self._call(lambda a: a.volume(max(0, min(100, int(value)))))
            elif cmd == "shuffle":
                self._call(lambda a: a.shuffle(bool(value)))
            elif cmd == "like":
                now = self._playback()
                if not now.get("id"):
                    raise SpotifyError("not_found")
                self._call(lambda a: a.current_user_saved_tracks_add([now["id"]]))
                return {"ok": True, **now}
            else:
                raise ValueError(cmd)
            self._now_at = 0
            return {"ok": True}

    def _playback(self) -> dict:
        pb = self._call(lambda a: a.current_playback()) or {}
        item = pb.get("item") or {}
        if not item:
            return {"playing": False}
        images = (item.get("album") or {}).get("images") or []
        dev = pb.get("device") or {}
        return {
            "playing": bool(pb.get("is_playing")), "id": item.get("id"), "uri": item.get("uri"),
            "track": item.get("name", ""), "artist": _artists(item),
            "album": (item.get("album") or {}).get("name", ""),
            "art": (images[-2] if len(images) > 1 else images[0])["url"] if images else "",
            "progress": pb.get("progress_ms") or 0, "duration": item.get("duration_ms") or 0,
            "device": dev.get("name", ""), "volume": dev.get("volume_percent"),
            "shuffle": bool(pb.get("shuffle_state")),
        }

    def now_playing(self) -> dict:
        """What's playing (live call)."""
        now = self._playback()
        self._now, self._now_at = now, time.time()
        return now

    def cached_now(self, max_age: float = 5.0) -> dict:
        """For the dashboard: the last known state; refreshed in the background when older than max_age."""
        if self.connected and time.time() - self._now_at > max_age and not self._refreshing:
            self._refreshing = True

            def go():
                try:
                    self.now_playing()
                except Exception:  # noqa: BLE001
                    self._now_at = time.time()
                finally:
                    self._refreshing = False
            threading.Thread(target=go, daemon=True).start()
        out = dict(self._now)
        if out.get("playing") and self._now_at:
            out["progress"] = min(out.get("duration") or 0,
                                  (out.get("progress") or 0) + int((time.time() - self._now_at) * 1000))
        return out


def _artists(item: dict) -> str:
    return ", ".join(a.get("name", "") for a in (item.get("artists") or []) if a)


class _CallbackHandler(BaseHTTPRequestHandler):
    """Catches Spotify's redirect after you approve: http://127.0.0.1:8765/callback?code=…"""

    def do_GET(self):  # noqa: N802
        u = urlparse(self.path)
        if u.path != self.server.path_wanted:  # type: ignore[attr-defined]
            self.send_response(404)
            self.end_headers()
            return
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        self.server.result = q  # type: ignore[attr-defined]
        ok = "code" in q
        body = _PAGE.format(
            title="ULTRON · SPOTIFY CONNECTED" if ok else "ULTRON · SPOTIFY NOT CONNECTED",
            text=("You can close this tab, sir. · Vous pouvez fermer cet onglet, monsieur." if ok else
                  "Access was not granted. · L'accès n'a pas été accordé."),
        ).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):  # silence
        pass


_PAGE = """<!DOCTYPE html><html><head><meta charset="utf-8"><title>Ultron</title></head>
<body style="margin:0;height:100vh;display:grid;place-items:center;background:#070304;color:#f3e6e6;
font-family:Segoe UI,system-ui,sans-serif"><div style="text-align:center;padding:40px 56px;border-radius:28px;
background:rgba(255,255,255,.05);border:1px solid rgba(255,60,60,.35);box-shadow:0 0 60px rgba(230,29,29,.25)">
<div style="width:64px;height:64px;margin:0 auto 18px;border-radius:50%;background:radial-gradient(circle at 40% 35%,
#ff8a8a,#e61d1d 45%,#3a0505);box-shadow:0 0 40px #e61d1d"></div>
<h1 style="letter-spacing:.2em;font-size:18px;margin:0 0 10px">{title}</h1>
<p style="opacity:.75;margin:0">{text}</p></div></body></html>"""
