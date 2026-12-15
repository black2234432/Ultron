"""Step 9: daily briefing, settings (gear button), start with Windows (run: python -m pytest tests)."""
import json
import shutil
import sys
from datetime import date, datetime, timedelta
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))
sys.path.insert(0, str(ROOT / "tests"))

import autostart  # noqa: E402
import briefing  # noqa: E402
from prefs import Prefs  # noqa: E402
from router import BRIEF_RE, route  # noqa: E402
from test_phone_calendar import OWNER, TOKEN, FakeTelegram  # noqa: E402

TUE = datetime(2026, 12, 15, 8, 5)
RABAT = {"ok": True, "cities": [{"name": "Rabat", "temp": 17, "desc_en": "Partly cloudy", "desc_fr": "Partiellement nuageux"}]}


# --- briefing text ------------------------------------------------------------------

@pytest.mark.parametrize("hour,en,fr", [(6, "Good morning, sir.", "Bonjour, monsieur."),
                                        (14, "Good afternoon, sir.", "Bon après-midi, monsieur."),
                                        (21, "Good evening, sir.", "Bonsoir, monsieur."),
                                        (2, "Good evening, sir.", "Bonsoir, monsieur.")])
def test_salute(hour, en, fr):
    now = TUE.replace(hour=hour)
    assert briefing.salute("en", now) == en and briefing.salute("fr", now) == fr


def test_compose_full_english():
    ev = datetime(2026, 12, 15, 15, 0).timestamp()
    cal = {"ok": True, "source": "google", "events": [{"title": "Dentist", "start": ev, "all_day": False},
                                                      {"title": "Mom's birthday", "start": ev, "all_day": True}]}
    objs = [{"text": "Workout", "done": 1}, {"text": "Finish chapter 4", "done": 0}, {"text": "Read", "done": 0}]
    text = briefing.compose("en", TUE, RABAT, cal, objs)
    assert text == ("Good morning, sir. It's Tuesday, December 15. In Rabat it's 17 degrees, partly cloudy. "
                    "Today you have 2 events: Dentist at 15:00 and Mom's birthday (all day). "
                    "2 objectives are open, starting with Finish chapter 4.")


def test_compose_french_and_missing_parts():
    text = briefing.compose("fr", TUE.replace(day=1, month=1, year=2027), {"ok": False, "error": "offline"},
                            {"ok": True, "source": "local", "events": []}, [])
    assert text == "Bonjour, monsieur. Nous sommes le vendredi 1er janvier. Aucun rappel pour le reste de la journée."
    text = briefing.compose("fr", TUE, RABAT, {"ok": False}, [{"text": "Courir", "done": 0}])
    assert "À Rabat, il fait 17 degrés, partiellement nuageux." in text
    assert text.endswith("Un objectif en cours : Courir.")


def test_compose_many_events():
    evs = [{"title": f"E{i}", "start": TUE.timestamp() + i * 3600, "all_day": False} for i in range(6)]
    text = briefing.compose("en", TUE, {}, {"ok": True, "source": "google", "events": evs}, [])
    assert "Today you have 6 events:" in text and ", and 2 more." in text and "E4" not in text


@pytest.mark.parametrize("text", ["brief me", "Briefing", "my morning briefing", "how does my day look?",
                                  "what does my day look like today", "good morning", "Good morning, sir.",
                                  "fais-moi le point", "le point du jour", "résumé de ma journée", "mon briefing",
                                  "bonjour", "Bonjour monsieur !", "comment se présente ma journée"])
def test_brief_phrases(text):
    assert BRIEF_RE.match(text)


@pytest.mark.parametrize("text", ["what do i have today", "my day", "bonjour, ouvre spotify",
                                  "brief history of time", "search good morning songs"])
def test_not_brief(text):
    assert not BRIEF_RE.match(text)


# --- prefs ----------------------------------------------------------------------------

def test_prefs_defaults_save_and_validate(tmp_path):
    p = Prefs(tmp_path / "prefs.json", {"speak": True, "brief_time": "07:30"})
    assert p.get("speak") is True and p.get("brief_time") == "07:30"
    assert p.set("speak", False) and p.set("brief_time", "6:05")
    assert not p.set("speak", "no") and not p.set("brief_time", "25:00") and not p.set("hack", True)
    again = Prefs(tmp_path / "prefs.json", {"speak": True})
    assert again.get("speak") is False and again.get("brief_time") == "06:05"
    assert json.loads((tmp_path / "prefs.json").read_text())["speak"] is False


def test_prefs_broken_file(tmp_path):
    (tmp_path / "prefs.json").write_text("{not json")
    assert Prefs(tmp_path / "prefs.json", {"sounds": True}).get("sounds") is True


# --- start with Windows ------------------------------------------------------------------

def test_autostart_writes_and_removes_launcher(tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path / "Roaming"))
    root = Path("C:/Users/Yé/Ultron")
    assert not autostart.is_on()
    assert autostart.enable(root) and autostart.is_on()
    f = autostart.startup_dir() / autostart.NAME
    raw = f.read_bytes()
    assert raw[:2] in (b"\xff\xfe", b"\xfe\xff")            # UTF-16 with BOM: accented folders work
    vbs = raw.decode("utf-16")
    assert 'CreateObject("WScript.Shell")' in vbs and ".venv\\Scripts\\pythonw.exe" in vbs
    assert "app\\main.py" in vbs and vbs.rstrip().endswith(", 0, False") and "Yé" in vbs
    assert autostart.disable() and not autostart.is_on()
    assert autostart.disable()                               # already gone: fine


def test_autostart_without_appdata(monkeypatch):
    monkeypatch.delenv("APPDATA", raising=False)
    assert not autostart.available() and not autostart.is_on() and not autostart.enable(Path("."))


# --- through the Api ---------------------------------------------------------------------

@pytest.fixture
def api(tmp_path, monkeypatch):
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    monkeypatch.setenv("APPDATA", str(tmp_path / "Roaming"))
    a = Api(tmp_path)
    a._tg = FakeTelegram()
    a._phone._http = a._tg
    monkeypatch.setattr(a._phone, "notify", a._phone.send)
    monkeypatch.setattr(a._weather, "snapshot", lambda: {"cities": RABAT["cities"]})
    return a


def pair(api):
    api._phone.token, api._phone.chat_id, api._phone.bot = TOKEN, OWNER, "UltronHomeBot"


def test_brief_command(api):
    api._store.add_objective("Finish chapter 4")
    api.add_reminder("Gym bag", (datetime.now() + timedelta(minutes=30)).timestamp())
    r = route("brief me", api)
    assert "In Rabat it's 17 degrees" in r.reply and "Gym bag at" in r.reply
    assert "One objective is open: Finish chapter 4." in r.reply and r.actions == ["briefing"]
    assert route("fais-moi le point", api).reply.startswith(("Bonjour", "Bon après-midi", "Bonsoir"))


def test_first_open_of_the_day_briefs_once(api):
    g = api.greeting()
    assert g["brief"] and "Rabat" in g["brief"] and g["text"].endswith("sir.")
    assert api._store.last_reply() == g["brief"]
    again = api.greeting()
    assert again["brief"] is None and again["text"] == "Hello, sir."


def test_briefing_off_or_locked(api):
    api._prefs.set("briefing", False)
    assert api.greeting()["brief"] is None
    api._prefs.set("briefing", True)
    api._locked = True
    assert api.greeting()["brief"] is None
    api._locked = False
    assert api.greeting()["brief"]


def test_settings_endpoints(api):
    s = api.settings_get()
    assert s["speak"] is True and s["sounds"] is True and s["briefing"] is True and s["autostart"] is False
    assert api.settings_set("sounds", False)["ok"] and api.get_state()["sounds"] is False
    assert api.settings_set("speak", False)["ok"] and api.get_state()["speak"] is False
    assert api.settings_set("brief_time", "06:45")["settings"]["brief_time"] == "06:45"
    assert api.settings_set("brief_time", "late")["error"] == "bad_value"
    assert api.settings_set("lock_on_start", True)["error"] == "no_pin"
    assert api.settings_set("phone_briefing", True)["error"] == "no_phone"
    api._locked = True
    assert api.settings_set("sounds", True)["error"] == "locked"


def test_settings_autostart(api, monkeypatch):
    monkeypatch.setattr(autostart, "available", lambda: False)
    assert api.settings_set("autostart", True)["error"] == "windows_only"
    monkeypatch.setattr(autostart, "available", lambda: True)
    r = api.settings_set("autostart", True)
    assert r["ok"] and r["settings"]["autostart"] is True and autostart.is_on()
    assert api.settings_set("autostart", False)["settings"]["autostart"] is False and not autostart.is_on()


def test_lock_on_start_from_prefs(api, tmp_path):
    from api import Api
    api.set_pin("2468")
    assert api.settings_set("lock_on_start", True)["ok"]
    assert Api(tmp_path)._locked is True


def test_phone_briefing_once_in_its_window(api):
    pair(api)
    api._prefs.set("brief_time", "07:30")
    api._prefs.set("phone_briefing", True)
    api._prefs.mark("last_phone_brief", None)
    day = datetime.now().replace(hour=7, minute=0, second=0, microsecond=0)
    api._phone_briefing(day)                                   # too early
    assert not api._tg.sent()
    api._phone_briefing(day.replace(minute=31))
    assert len(api._tg.sent()) == 1 and api._tg.sent()[0].startswith("☀️ Good morning, sir.")
    api._phone_briefing(day.replace(minute=45))                # already sent today
    assert len(api._tg.sent()) == 1
    api._prefs.mark("last_phone_brief", None)
    api._phone_briefing(day.replace(hour=11))                  # PC was off all morning: too late, skip
    assert len(api._tg.sent()) == 1


def test_enabling_phone_briefing_late_starts_tomorrow(api):
    pair(api)
    now = datetime.now()
    early = (now - timedelta(minutes=5)) if now.hour or now.minute >= 5 else now
    api._prefs.set("brief_time", f"{early:%H:%M}")
    assert api.settings_set("phone_briefing", True)["ok"]
    assert api._prefs.get("last_phone_brief") == date.today().isoformat()
