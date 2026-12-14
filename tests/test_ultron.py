"""Tests for Ultron's Python side (run: python -m pytest tests)."""
import shutil
import sys
import time
from datetime import datetime
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from i18n import detect_lang  # noqa: E402
from router import parse_clock, parse_duration, route  # noqa: E402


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
    return a


# --- parsing -----------------------------------------------------------------

@pytest.mark.parametrize("text,secs", [
    ("25 minutes", 1500), ("25 minute timer", 1500), ("10 min", 600), ("1 hour 30 min", 5400),
    ("2h", 7200), ("45 secondes", 45), ("une heure", 3600), ("une demi-heure", 1800), ("1,5 heures", 5400),
])
def test_parse_duration(text, secs):
    assert parse_duration(text) == secs


def test_parse_clock_future_and_tomorrow():
    now = datetime(2026, 12, 14, 20, 0)
    assert parse_clock("remind me at 21:15 to x", now) == datetime(2026, 12, 14, 21, 15)
    assert parse_clock("rappelle-moi à 18h30 de x", now) == datetime(2026, 12, 15, 18, 30)
    assert parse_clock("at 7pm", now) == datetime(2026, 12, 15, 19, 0)
    assert parse_clock("à 22h", now) == datetime(2026, 12, 14, 22, 0)


@pytest.mark.parametrize("text,lang", [
    ("Set a 25 minute timer", "en"), ("open spotify", "en"), ("what's the capital of Japan?", "en"),
    ("mets un minuteur de 10 minutes", "fr"), ("ouvre Spotify", "fr"), ("quelle heure est-il ?", "fr"),
])
def test_detect_lang(text, lang):
    assert detect_lang(text) == lang


# --- router through the real Api ---------------------------------------------

def test_timer_en(api):
    r = route("Ultron, set a 25 minute timer", api)
    assert r and r.lang == "en" and "25 minutes" in r.reply and "sir" in r.reply
    assert len(api._timers) == 1


def test_timer_fr_with_reminder(api):
    r = route("Ultron, mets un minuteur de 10 minutes et rappelle-moi de boire de l'eau", api)
    assert r.lang == "fr" and "monsieur" in r.reply
    rem = api._store.upcoming_reminders()
    assert rem and rem[0]["text"] == "boire de l'eau"
    assert abs(rem[0]["due"] - (time.time() + 600)) < 5


def test_compound_english(api):
    r = route("Set a 25 minute timer and remind me to drink water on my phone", api)
    assert "drink water" in r.reply
    assert api._store.upcoming_reminders()[0]["text"] == "drink water"


def test_reminder_in_duration(api):
    r = route("remind me in 20 minutes to call mom", api)
    assert r and "call mom" in r.reply
    assert abs(api._store.upcoming_reminders()[0]["due"] - (time.time() + 1200)) < 5


def test_reminder_needs_time(api):
    r = route("remind me to call mom", api)
    assert "When" in r.reply and not api._store.upcoming_reminders()


def test_objective_fr_and_en(api):
    route("ajoute l'objectif finir le chapitre 4", api)
    route("add objective: read 30 pages", api)
    texts = [o["text"] for o in api._store.objectives_today()]
    assert texts == ["finir le chapitre 4", "read 30 pages"]


def test_open_app_and_unknown(api):
    r = route("Ultron, ouvre Spotify et mets ma playlist focus", api)
    # Spotify not connected: the app opens, then its own search for the playlist
    assert "Spotify" in r.reply and api._opened == ["spotify:", "spotify:search:focus"]
    r = route("open youtube", api)
    assert api._opened[-1] == "https://www.youtube.com"
    r = route("open banana app", api)
    assert "apps.yaml" in r.reply


def test_search_and_youtube_search(api):
    api._web.enabled = False   # search switched off: results open in the browser (step 7 tests cover the rest)
    route("search best restaurants in Rabat", api)
    assert api._opened[-1].startswith("https://duckduckgo.com/?q=best+restaurants")
    route("cherche sur youtube recette tajine", api)
    assert "youtube.com/results?search_query=recette+tajine" in api._opened[-1]


def test_remember(api):
    route("remember that my mom's birthday is on 3 January", api)
    assert api._store.memories() == ["my mom's birthday is on 3 January"]


def test_unrouted_goes_to_brain(api):
    assert route("what is the capital of Japan?", api) is None
    r = api.send_message("what is the capital of Japan?")
    assert r["ok"] and "brain" in r["reply"].lower()  # model not installed in tests


# --- PIN / lock --------------------------------------------------------------

def test_pin_flow(api):
    assert not api.has_pin()
    assert not api.set_pin("12")["ok"]
    assert api.set_pin("2580")["ok"] and api.has_pin()
    assert "2580" not in (api._store.get_setting("pin_hash") or "")
    api.lock()
    assert api.get_state()["locked"]
    assert api.send_message("hello")["error"] == "locked"
    assert api.get_state()["messages"] == []
    bad = api.unlock("1111")
    assert not bad["ok"] and bad["left"] == 4
    assert api.unlock("2580")["ok"] and not api.get_state()["locked"]


def test_pin_blocks_after_max_attempts(api):
    api.set_pin("2580")
    api.lock()
    for _ in range(4):
        api.unlock("0000")
    r = api.unlock("0000")
    assert r["error"] == "blocked" and r["wait"] == 60
    assert api.unlock("2580")["error"] == "blocked"  # even the right PIN waits


# --- timers / reminders firing -----------------------------------------------

def test_timer_and_reminder_fire_events(api):
    api.add_timer(0.01, "test timer", "en")
    api.add_reminder("stretch", time.time() - 1, "en")
    time.sleep(0.05)
    st = api.get_state()
    kinds = sorted(e["type"] for e in st["events"])
    assert kinds == ["reminder", "timer_done"]
    assert not st["timers"]
    assert any("stretch" in m["text"] for m in st["messages"])
