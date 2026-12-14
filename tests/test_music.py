"""Step 6: Spotify, volume, media keys and PC control (run: python -m pytest tests).

Nothing here talks to the real Spotify or to Windows: a fake Spotify Web API client
and a fake PC record what Ultron asks them to do.
"""
import shutil
import socket
import sys
import time
import urllib.request
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from router import parse_media, parse_play, parse_volume, route  # noqa: E402
from spotify import Spotify, SpotifyError  # noqa: E402

try:
    from spotipy.exceptions import SpotifyException
except ImportError:  # pragma: no cover
    class SpotifyException(Exception):
        def __init__(self, http_status, code, msg, reason=None, headers=None):
            super().__init__(msg)
            self.http_status, self.code, self.msg, self.reason = http_status, code, msg, reason


# --- fakes -------------------------------------------------------------------

def _track(name, artist, tid):
    return {"name": name, "uri": f"spotify:track:{tid}", "id": tid, "artists": [{"name": artist}],
            "album": {"name": "Random Access Memories", "images": [{"url": "big"}, {"url": "mid"}, {"url": "small"}]},
            "duration_ms": 240000}


class FakeClient:
    """Just enough of spotipy.Spotify."""

    def __init__(self):
        self.calls = []
        self.device_list = [{"id": "pc1", "name": "LAPTOP", "type": "Computer", "is_active": False}]
        self.playlists = [{"name": "Focus", "uri": "spotify:playlist:focus"},
                          {"name": "Chill Vibes", "uri": "spotify:playlist:chill"},
                          {"name": "Sport 2026", "uri": "spotify:playlist:sport"}]
        self.catalog = {
            "artist": [{"name": "Daft Punk", "uri": "spotify:artist:daft"}],
            "track": [None, _track("Get Lucky", "Daft Punk", "lucky")],
            "album": [{"name": "Discovery", "uri": "spotify:album:disco", "artists": [{"name": "Daft Punk"}]}],
            "playlist": [None, {"name": "Jazz Classics", "uri": "spotify:playlist:jazz",
                                "owner": {"display_name": "Spotify"}}],
        }
        self.playing = _track("Get Lucky", "Daft Punk", "lucky")
        self.is_playing = True
        self.fail_next: dict[str, Exception] = {}

    def _rec(self, name, *args, **kw):
        self.calls.append((name, args, kw))
        if name in self.fail_next:
            raise self.fail_next.pop(name)

    def devices(self):
        self._rec("devices")
        return {"devices": self.device_list}

    def current_user_playlists(self, limit=50, offset=0):
        self._rec("playlists")
        return {"items": self.playlists[offset:offset + limit], "next": None}

    def search(self, q, limit=10, offset=0, type="track", market=None):
        self._rec("search", q=q, type=type, limit=limit)
        return {k + "s": {"items": list(self.catalog.get(k, []))} for k in type.split(",")}

    def start_playback(self, device_id=None, context_uri=None, uris=None, offset=None, position_ms=None):
        self._rec("play", device_id=device_id, context_uri=context_uri, uris=uris)
        self.is_playing = True

    def transfer_playback(self, device_id, force_play=True):
        self._rec("transfer", device_id=device_id)

    def pause_playback(self, device_id=None):
        self._rec("pause")
        self.is_playing = False

    def next_track(self, device_id=None):
        self._rec("next")

    def previous_track(self, device_id=None):
        self._rec("prev")

    def volume(self, volume_percent, device_id=None):
        self._rec("volume", volume_percent)

    def shuffle(self, state, device_id=None):
        self._rec("shuffle", state)

    def current_playback(self, market=None, additional_types=None):
        self._rec("playback")
        if not self.playing:
            return None
        return {"is_playing": self.is_playing, "item": self.playing, "progress_ms": 1000,
                "device": {"name": "LAPTOP", "volume_percent": 60}, "shuffle_state": False}

    def current_user_saved_tracks(self, limit=20, offset=0, market=None):
        self._rec("saved")
        return {"items": [{"track": _track("One More Time", "Daft Punk", "omt")}]}

    def current_user_saved_tracks_add(self, tracks=None):
        self._rec("save", tracks)


class FakePC:
    def __init__(self):
        self.keys, self.closed = [], []
        self.level, self.muted = 40, False
        self.locked = False

    def key(self, name, presses=1):
        self.keys.append(name)
        return True

    def volume(self):
        return {"level": self.level, "muted": self.muted}

    def set_volume(self, level):
        self.level = max(0, min(100, int(level)))
        return self.level

    def change_volume(self, delta):
        return self.set_volume(self.level + delta)

    def mute(self, on=True):
        self.muted = on
        return True

    def lock(self):
        self.locked = True
        return True

    def screenshot(self):
        return Path("Screenshot.png")

    def close_process(self, names):
        self.closed.append(names)
        return "Spotify.exe" in names


@pytest.fixture
def api(tmp_path, monkeypatch):
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    a = Api(tmp_path)
    a._opened = []
    monkeypatch.setattr(a, "open_url", lambda url: a._opened.append(url))
    monkeypatch.setattr(a, "_launch", lambda target: a._opened.append(target))
    a._web._search = lambda *args, **kw: []   # never search the real web in tests
    a._pc = FakePC()
    return a


@pytest.fixture
def client():
    return FakeClient()


@pytest.fixture
def connected(api, client):
    api._spotify._client = client
    api._spotify.device_wait = 0.2
    return api


# --- parsing -----------------------------------------------------------------

@pytest.mark.parametrize("text,want", [
    ("play my Focus playlist", ("Focus", "playlist", None, True)),
    ("mets ma playlist focus", ("focus", "playlist", None, True)),
    ("Play the playlist Chill Vibes on Spotify", ("Chill Vibes", "playlist", None, False)),
    ("play Daft Punk", ("Daft Punk", None, None, False)),
    ("joue Get Lucky de Daft Punk", ("Get Lucky", "track", "Daft Punk", False)),
    ("play Get Lucky by Daft Punk please", ("Get Lucky", "track", "Daft Punk", False)),
    ("mets du rap", ("rap", "playlist", None, False)),
    ("play some jazz", ("jazz", "playlist", None, False)),
    ("mets l'album Discovery de Daft Punk", ("Discovery", "album", "Daft Punk", False)),
    ("mets mes titres likés", ("liked songs", "liked", None, True)),
    ("écoute la chanson Bohemian Rhapsody", ("Bohemian Rhapsody", "track", None, False)),
    ("lance ma playlist sport", ("sport", "playlist", None, True)),
    ("play songs by Coldplay", ("Coldplay", "artist", None, False)),
])
def test_parse_play(text, want):
    p = parse_play(text)
    assert (p["query"], p["kind"], p["by"], p["mine"]) == want


@pytest.mark.parametrize("text", ["lance chrome", "mets un minuteur de 5 minutes", "mets le volume à 30",
                                  "play", "open spotify"])
def test_parse_play_ignores_other_commands(text):
    assert parse_play(text) is None


@pytest.mark.parametrize("text,cmd", [
    ("pause", "pause"), ("mets en pause", "pause"), ("arrête la musique", "pause"), ("stop the music", "pause"),
    ("next song", "next"), ("suivant", "next"), ("chanson suivante", "next"), ("skip", "next"),
    ("previous", "prev"), ("chanson précédente", "prev"), ("resume", "resume"), ("reprends la musique", "resume"),
    ("play", "resume"), ("what's playing", "now"), ("c'est quoi cette chanson", "now"),
    ("like this song", "like"), ("j'aime cette chanson", "like"), ("mode aléatoire", "shuffle"),
])
def test_parse_media(text, cmd):
    assert parse_media(text)[0] == cmd


def test_parse_shuffle_on_off():
    assert parse_media("shuffle off") == ("shuffle", False)
    assert parse_media("désactive le mode aléatoire") == ("shuffle", False)
    assert parse_media("turn on shuffle") == ("shuffle", True)


@pytest.mark.parametrize("text,want", [
    ("volume 50", {"level": 50}), ("set the volume to 30%", {"level": 30}), ("mets le volume à 70", {"level": 70}),
    ("monte le son", {"delta": 10}), ("baisse un peu le son", {"delta": -5}), ("turn it up a lot", {"delta": 25}),
    ("volume up by 20", {"delta": 20}), ("son à fond", {"level": 100}), ("mute", {"mute": True}),
    ("coupe le son", {"mute": True}), ("remets le son", {"mute": False}), ("plus fort s'il te plaît", {"delta": 10}),
])
def test_parse_volume(text, want):
    assert parse_volume(text) == want


def test_parse_volume_leaves_other_sentences():
    assert parse_volume("what's the weather in Rabat") is None
    assert parse_volume("coupe la musique") is None   # that's a pause, not a mute
    assert parse_volume("qui est plus fort, Messi ou Ronaldo ?") is None
    assert parse_volume("can you make it louder") == {"delta": 10}


# --- Spotify through the router (connected) -----------------------------------

def test_play_my_playlist_en_fr(connected, client):
    r = route("Ultron, play my Focus playlist", connected)
    assert r.reply == "Playing your Focus playlist, sir." and r.lang == "en"
    assert ("play", (), {"device_id": "pc1", "context_uri": "spotify:playlist:focus", "uris": None}) in client.calls
    r = route("Ultron, mets ma playlist chill vibes", connected)
    assert r.reply == "Je lance votre playlist Chill Vibes, monsieur." and r.lang == "fr"


def test_play_artist_track_album(connected, client):
    r = route("play Daft Punk", connected)
    assert r.reply == "Playing Daft Punk, sir."
    assert client.calls[-1][2]["context_uri"] == "spotify:artist:daft"
    r = route("joue Get Lucky de Daft Punk", connected)
    assert r.reply == "Je lance Get Lucky de Daft Punk, monsieur."
    searches = [c[2] for c in client.calls if c[0] == "search"]
    assert searches[-1]["q"] == "track:Get Lucky artist:Daft Punk"
    assert all(s["limit"] <= 5 for s in searches)        # small pages for Development Mode apps
    assert client.calls[-1][2]["uris"] == ["spotify:track:lucky"]
    r = route("play the album Discovery", connected)
    assert "album Discovery by Daft Punk" in r.reply


def test_play_genre_finds_public_playlist(connected, client):
    r = route("play some jazz", connected)
    assert r.reply == "Playing the playlist Jazz Classics, sir."


def test_play_liked_songs(connected, client):
    r = route("mets mes titres likés", connected)
    assert r.reply == "Je lance vos titres likés, monsieur."
    assert client.calls[-1][2]["uris"] == ["spotify:track:omt"]


def test_open_spotify_and_play(connected, client):
    r = route("Ultron, ouvre Spotify et mets ma playlist focus", connected)
    assert connected._opened == ["spotify:"]
    assert r.reply == "Je lance votre playlist Focus, monsieur."
    assert r.actions == ["launched Spotify", "♫ Focus"]


def test_media_commands_use_spotify(connected, client):
    assert route("pause", connected).silent
    assert route("chanson suivante", connected).reply == "Titre suivant, monsieur."
    route("previous song", connected)
    route("shuffle on", connected)
    names = [c[0] for c in client.calls]
    assert names[-4:] == ["pause", "next", "prev", "shuffle"]
    assert connected._pc.keys == []


def test_now_playing_and_like(connected, client):
    r = route("c'est quoi cette chanson ?", connected)
    assert r.reply == "C'est Get Lucky, de Daft Punk, monsieur."
    r = route("like this song", connected)
    assert "Get Lucky" in r.reply and ("save", (["lucky"],), {}) in client.calls
    client.playing = None
    assert "Nothing is playing" in route("what's playing", connected).reply


def test_no_device_launches_spotify_then_plays(connected, client):
    devices = client.device_list
    client.device_list = []

    def launch(target):
        connected._opened.append(target)
        client.device_list = devices      # the app appears a moment later
    connected._launch = launch
    r = route("play Daft Punk", connected)
    assert r.reply == "Playing Daft Punk, sir." and connected._opened == ["spotify:"]


def test_no_device_at_all(connected, client):
    client.device_list = []
    r = route("play Daft Punk", connected)
    assert "isn't open on any device" in r.reply


def test_inactive_device_is_transferred(connected, client):
    client.fail_next["play"] = SpotifyException(404, -1, "Device not found", reason="NO_ACTIVE_DEVICE")
    r = route("play Daft Punk", connected)
    assert r.reply == "Playing Daft Punk, sir."
    assert [c[0] for c in client.calls][-3:] == ["play", "transfer", "play"]


@pytest.mark.parametrize("exc,words", [
    (SpotifyException(403, -1, "Player command failed: Premium required", reason="PREMIUM_REQUIRED"), "Premium"),
    (SpotifyException(401, -1, "The access token expired"), "reconnect"),
    (SpotifyException(403, -1, "Forbidden"), "refused"),
])
def test_spotify_errors_are_explained(connected, client, exc, words):
    client.fail_next["play"] = exc
    assert words in route("play Daft Punk", connected).reply


def test_pause_when_already_paused_is_fine(connected, client):
    client.fail_next["pause"] = SpotifyException(403, -1, "Player command failed: Restriction violated")
    assert route("pause", connected).reply == "Paused, sir."


def test_not_found(connected, client):
    client.catalog = {}
    client.playlists = []
    r = route("play the song Zzzqx", connected)
    assert r.reply == "I couldn't find Zzzqx on Spotify, sir."


# --- not connected: media keys and Spotify's own search -----------------------

def test_not_connected_uses_media_keys(api):
    assert not api._spotify.connected
    route("pause", api)
    route("next", api)
    route("chanson précédente", api)
    assert api._pc.keys == ["play_pause", "next", "prev"]


def test_not_connected_opens_spotify_search(api):
    r = route("play Get Lucky by Daft Punk", api)
    assert api._opened == ["spotify:search:Get+Lucky+Daft+Punk"]
    assert "isn't connected" in r.reply and "dashboard" in r.reply
    route("play my liked songs", api)
    assert api._opened[-1] == "spotify:collection:tracks"


def test_not_connected_like_needs_spotify(api):
    assert "connect" in route("like this song", api).reply.lower()


# --- volume and PC ------------------------------------------------------------

def test_volume_commands(api):
    assert route("volume 30", api).reply == "Volume at 30 %, sir."
    assert route("monte le son", api).reply == "Volume à 40 %, monsieur."
    assert api._pc.level == 40
    r = route("mute", api)
    assert api._pc.muted and r.silent
    route("unmute", api)
    assert not api._pc.muted


def test_lock_pc_is_not_lock_dashboard(api):
    r = route("Ultron, lock the computer", api)
    assert r.reply == "Locking the computer, sir." and api._pc.locked
    assert not api._locked
    r = route("verrouille l'ordinateur", api)
    assert r.reply == "Je verrouille l'ordinateur, monsieur."


def test_screenshot(api):
    r = route("take a screenshot", api)
    assert "Screenshot saved" in r.reply
    r = route("fais une capture d'écran", api)
    assert "Capture enregistrée" in r.reply


def test_close_apps(api):
    assert route("close Spotify", api).reply == "Spotify is closed, sir."
    assert api._pc.closed[-1] == ["Spotify.exe"]
    assert route("ferme Chrome", api).reply == "Chrome n'est pas ouvert, monsieur."
    assert "website" in route("close youtube", api).reply
    assert "Windows needs it" in route("close file explorer", api).reply
    assert "apps.yaml" in route("close banana", api).reply


def test_hide_dashboard(api):
    r = route("ferme-toi", api)
    assert r.actions == ["collapse"] and r.silent


def test_state_has_music_and_volume(connected, client):
    st = connected.get_state()
    assert st["volume"] == {"level": 40, "muted": False}
    assert st["music"]["connected"] is True
    for _ in range(40):                       # the now-playing refresh runs in the background
        if connected.get_state()["music"].get("track"):
            break
        time.sleep(0.05)
    m = connected.get_state()["music"]
    assert m["track"] == "Get Lucky" and m["artist"] == "Daft Punk" and m["art"] == "mid"


def test_media_buttons(connected, client):
    connected._spotify.now_playing()            # it is playing -> the button pauses
    connected.media_button("toggle")
    assert client.calls[-1][0] == "pause"
    connected._spotify.now_playing()
    connected.media_button("toggle")
    assert client.calls[-1][0] == "play"
    assert connected.media_button("rm -rf") == {"ok": False}
    assert connected.volume_set(55)["level"] == 55


# --- connecting Spotify (PKCE, local callback) -------------------------------

def _free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class FakeAuth:
    def __init__(self, token_file, state):
        self.token_file, self.state = token_file, state
        self.codes = []

    def get_authorize_url(self):
        return f"https://accounts.spotify.com/authorize?client_id=x&state={self.state}"

    def get_access_token(self, code, check_cache=False):
        self.codes.append(code)
        Path(self.token_file).write_text('{"access_token": "t"}')
        return "t"


def _spotify_for_connect(tmp_path, monkeypatch):
    port = _free_port()
    opened = []
    sp = Spotify(tmp_path / "secrets", {"redirect_uri": f"http://127.0.0.1:{port}/callback"}, open_url=opened.append)
    auths = []

    def make_auth(cid, state=None):
        auths.append(FakeAuth(sp._token_file, state))
        return auths[-1]
    monkeypatch.setattr(sp, "_make_auth", make_auth)
    return sp, port, opened, auths


def test_connect_rejects_bad_client_id(tmp_path):
    sp = Spotify(tmp_path / "secrets", {})
    assert sp.begin_connect("not-an-id") == {"ok": False, "error": "bad_client_id"}
    assert not sp.connected


def test_connect_flow(tmp_path, monkeypatch):
    sp, port, opened, auths = _spotify_for_connect(tmp_path, monkeypatch)
    res = sp.begin_connect("0123456789abcdef0123456789ABCDEF")
    assert res["ok"] and opened == [res["url"]]
    assert sp.connect_status()["stage"] == "waiting"
    state = parse_qs(urlparse(res["url"]).query)["state"][0]
    page = urllib.request.urlopen(f"http://127.0.0.1:{port}/callback?code=abc&state={state}", timeout=5).read()
    assert b"SPOTIFY CONNECTED" in page
    for _ in range(50):
        if sp.connect_status()["stage"] == "done":
            break
        time.sleep(0.05)
    st = sp.connect_status()
    assert st["stage"] == "done" and st["connected"] and auths[0].codes == ["abc"]
    # the Client ID is remembered locally, never in the repo
    assert '"client_id": "0123456789abcdef0123456789ABCDEF"' in (tmp_path / "secrets" / "spotify.json").read_text()
    again = Spotify(tmp_path / "secrets", {})
    assert again.client_id and again.connected
    again.disconnect()
    assert not again.connected


def test_connect_flow_wrong_state_is_refused(tmp_path, monkeypatch):
    sp, port, opened, auths = _spotify_for_connect(tmp_path, monkeypatch)
    sp.begin_connect("0123456789abcdef0123456789abcdef")
    urllib.request.urlopen(f"http://127.0.0.1:{port}/callback?code=abc&state=forged", timeout=5).read()
    for _ in range(50):
        if sp.connect_status()["stage"] != "waiting":
            break
        time.sleep(0.05)
    assert sp.connect_status()["stage"] == "error" and auths[0].codes == []
    assert not sp.connected


def test_connect_cancel(tmp_path, monkeypatch):
    sp, port, opened, auths = _spotify_for_connect(tmp_path, monkeypatch)
    sp.begin_connect("0123456789abcdef0123456789abcdef")
    sp.cancel_connect()
    for _ in range(50):
        if sp.connect_status()["stage"] == "idle":
            break
        time.sleep(0.05)
    assert sp.connect_status()["stage"] == "idle"


def test_spotify_error_codes_without_client(tmp_path):
    sp = Spotify(tmp_path / "secrets", {})
    with pytest.raises(SpotifyError) as e:
        sp.play("Daft Punk")
    assert e.value.code == "not_connected"


def test_real_pc_is_harmless_off_windows():
    from pc import PC, WINDOWS
    if WINDOWS:
        pytest.skip("Windows: would press real keys")
    pc = PC()
    assert pc.key("play_pause") is False
    assert pc.volume() == {"level": None, "muted": None}
    assert pc.lock() is False
