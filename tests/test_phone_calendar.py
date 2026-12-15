"""Step 8: your phone (Telegram bot) and Google Calendar (run: python -m pytest tests).

No real internet: fake Telegram and Google servers answer like the real APIs.
"""
import json
import shutil
import sys
import threading
import time
import urllib.request
from datetime import datetime, timedelta
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from gcal import GoogleCalendar  # noqa: E402
from net import Offline  # noqa: E402
from router import parse_day, parse_when, route  # noqa: E402
from telegram import Telegram  # noqa: E402

TOKEN = "123456789:AAH-abcdefghijklmnopqrstuvwxyz012345"
OWNER = 4242


# --- fake servers ---------------------------------------------------------------

class FakeTelegram:
    """Answers like api.telegram.org."""

    def __init__(self):
        self.calls, self.updates, self.offline, self.next_id = [], [], False, 100
        self.valid = {TOKEN}

    def __call__(self, method, url, *, params=None, form=None, body=None, headers=None, timeout=10):
        if self.offline:
            raise Offline("no internet")
        token, api_method = url.split("/bot", 1)[1].split("/", 1)
        self.calls.append((api_method, body or {}))
        if token not in self.valid:
            return 404, {"ok": False, "description": "Not Found"}
        if api_method == "getMe":
            return 200, {"ok": True, "result": {"id": 1, "is_bot": True, "username": "UltronHomeBot"}}
        if api_method == "getUpdates":
            ups, self.updates = self.updates, []
            return 200, {"ok": True, "result": ups}
        return 200, {"ok": True, "result": {"message_id": 1} if api_method == "sendMessage" else True}

    def push(self, text, chat=OWNER, name="Yassine", kind="private", age=0):
        self.next_id += 1
        self.updates.append({"update_id": self.next_id, "message": {
            "message_id": self.next_id, "date": int(time.time() - age), "text": text,
            "from": {"id": chat, "first_name": name}, "chat": {"id": chat, "type": kind, "first_name": name}}})

    def sent(self):
        return [b.get("text") for m, b in self.calls if m == "sendMessage"]


class FakeGoogle:
    """Answers like oauth2.googleapis.com and the Calendar API."""

    def __init__(self):
        self.calls, self.items, self.offline = [], [], False
        self.refresh_ok, self.api_disabled = True, False
        self.access = "at-1"

    def __call__(self, method, url, *, params=None, form=None, body=None, headers=None, timeout=10):
        if self.offline:
            raise Offline("no internet")
        self.calls.append((method, url, params, form, body, headers))
        if url.endswith("/token"):
            if form["grant_type"] == "authorization_code":
                return 200, {"access_token": "at-0", "expires_in": 3599, "refresh_token": "rt-0"}
            if not self.refresh_ok:
                return 400, {"error": "invalid_grant", "error_description": "Token has been expired or revoked."}
            return 200, {"access_token": self.access, "expires_in": 3599}
        if url.endswith("/revoke"):
            return 200, {}
        if headers.get("Authorization") != f"Bearer {self.access}":
            return 401, {"error": {"message": "Invalid Credentials"}}
        if self.api_disabled:
            return 403, {"error": {"message": "Google Calendar API has not been used in project 1 before or it is "
                                              "disabled."}}
        if method == "GET":
            return 200, {"items": self.items}
        ev = {"id": "new1", **body}
        self.items.append(ev)
        return 200, ev


def no_proxy_get(url):
    return urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=5).read()


def client_file(folder, kind="installed", cid="123-abc.apps.googleusercontent.com"):
    folder.mkdir(parents=True, exist_ok=True)
    f = folder / "client_secret_123-abc.apps.googleusercontent.com.json"
    f.write_text(json.dumps({kind: {"client_id": cid, "client_secret": "GOCSPX-secret"}}))
    return f


def connected_calendar(tmp_path, google):
    cal = GoogleCalendar(tmp_path / "secrets", {"alert_minutes": 10}, http=google, downloads=tmp_path / "dl")
    (tmp_path / "secrets").mkdir(exist_ok=True)
    (tmp_path / "secrets" / "google_client.json").write_text(json.dumps(
        {"client_id": "123-abc.apps.googleusercontent.com", "client_secret": "GOCSPX-secret"}))
    (tmp_path / "secrets" / "google_token.json").write_text(json.dumps(
        {"access_token": "at-1", "refresh_token": "rt-0", "expires_at": time.time() + 3000}))
    return cal


# --- Telegram -------------------------------------------------------------------

def test_bad_tokens_are_refused(tmp_path):
    tg = Telegram(tmp_path, http=FakeTelegram())
    assert tg.begin_pair("hello") == {"ok": False, "error": "bad_token"}
    assert tg.begin_pair("987654321:AAH-abcdefghijklmnopqrstuvwxyz012345") == {"ok": False, "error": "bad_token"}
    assert not (tmp_path / "telegram.json").exists() and not tg.token


def test_offline_while_pairing(tmp_path):
    fake = FakeTelegram()
    fake.offline = True
    assert Telegram(tmp_path, http=fake).begin_pair(TOKEN) == {"ok": False, "error": "offline"}


def test_pairing_with_the_code_then_only_the_owner_is_heard(tmp_path, monkeypatch):
    fake = FakeTelegram()
    tg = Telegram(tmp_path, http=fake)
    monkeypatch.setattr(tg, "start", lambda: None)
    strangers, heard = [], []
    tg.on_stranger, tg.on_message = strangers.append, lambda text: heard.append(text) or f"echo {text}"
    res = tg.begin_pair(TOKEN)
    assert res["ok"] and res["bot"] == "UltronHomeBot" and len(res["code"]) == 6
    assert res["link"] == f"https://t.me/UltronHomeBot?start={res['code']}"
    fake.push("/start 000000" if res["code"] != "000000" else "/start 111111", chat=7, name="Nope")
    fake.push(f"/start {res['code']}")
    tg.poll_once()
    assert tg.connected and tg.chat_id == OWNER and tg.owner == "Yassine"
    assert tg.pair_status()["stage"] == "done" and strangers == ["Nope"]
    assert "connected to your phone" in fake.sent()[-1]
    saved = json.loads((tmp_path / "telegram.json").read_text())
    assert saved == {"token": TOKEN, "bot": "UltronHomeBot", "chat_id": OWNER, "owner": "Yassine"}

    fake.push("what's the weather?")
    fake.push("hi Ultron", chat=99, name="Stranger")
    fake.push("hi again", chat=99, name="Stranger")
    fake.push("in a group", kind="group")
    fake.push("sent last night", age=3600)
    assert tg.poll_once() == 1
    assert heard == ["what's the weather?"] and fake.sent()[-1] == "echo what's the weather?"
    assert strangers == ["Nope", "Stranger"]                 # told once per stranger
    assert ("sendChatAction", {"chat_id": OWNER, "action": "typing"}) in fake.calls

    again = Telegram(tmp_path, http=fake)                    # after a restart: still paired
    assert again.connected and again.chat_id == OWNER


def test_send_splits_long_messages_and_survives_offline(tmp_path):
    fake = FakeTelegram()
    (tmp_path / "telegram.json").write_text(json.dumps({"token": TOKEN, "bot": "b", "chat_id": OWNER}))
    tg = Telegram(tmp_path, http=fake)
    assert tg.send("x" * 9000)
    assert [len(t) for t in fake.sent()] == [4000, 4000, 1000]
    fake.offline = True
    assert tg.send("hello") is False
    assert Telegram(tmp_path / "none", http=fake).send("hi") is False      # not connected


def test_polling_problems_and_disconnect(tmp_path):
    fake = FakeTelegram()
    (tmp_path / "telegram.json").write_text(json.dumps({"token": TOKEN, "bot": "b", "chat_id": OWNER}))
    tg = Telegram(tmp_path, http=fake)
    fake.valid = set()                                       # the token was revoked in BotFather
    with pytest.raises(Exception) as e:
        tg.poll_once()
    assert e.value.code == "bad_token"
    fake.valid = {TOKEN}
    tg.disconnect()
    assert not tg.connected and not (tmp_path / "telegram.json").exists()
    assert "disconnected" in fake.sent()[-1]


# --- Google Calendar ---------------------------------------------------------------

def test_finds_the_downloaded_client_file(tmp_path):
    cal = GoogleCalendar(tmp_path / "s", http=FakeGoogle(), downloads=tmp_path / "dl")
    assert cal.find_download() == (None, None)
    assert cal.begin_connect() == {"ok": False, "error": "no_client"}
    f = client_file(tmp_path / "dl", kind="web")
    assert cal.find_download() == (f, "web_client") and cal.begin_connect()["error"] == "web_client"
    f.unlink()
    f = client_file(tmp_path / "dl")
    assert cal.find_download() == (f, None) and cal.status()["download"] == f.name
    assert cal.begin_connect("not-an-id", "x") == {"ok": False, "error": "bad_client"}


def test_connect_through_the_browser(tmp_path):
    google = FakeGoogle()
    opened = []
    cal = GoogleCalendar(tmp_path / "s", http=google, downloads=tmp_path / "dl", open_url=opened.append)
    client_file(tmp_path / "dl")
    res = cal.begin_connect()
    assert res["ok"] and opened == [res["url"]]
    q = {k: v[0] for k, v in parse_qs(urlparse(res["url"]).query).items()}
    assert q["access_type"] == "offline" and q["code_challenge_method"] == "S256"
    assert q["scope"] == "https://www.googleapis.com/auth/calendar.events"
    assert q["redirect_uri"].startswith("http://127.0.0.1:")
    assert cal.connect_status()["stage"] == "waiting"
    page = no_proxy_get(f"{q['redirect_uri']}?state={q['state']}&code=4/abc&scope=x").decode()
    assert "GOOGLE CALENDAR CONNECTED" in page
    for _ in range(100):
        if cal.connect_status()["stage"] != "waiting":
            break
        time.sleep(0.02)
    assert cal.connect_status()["stage"] == "done" and cal.connected
    form = [c[3] for c in google.calls if c[1].endswith("/token")][0]
    assert form["code"] == "4/abc" and form["code_verifier"] and form["client_secret"] == "GOCSPX-secret"
    saved = json.loads((tmp_path / "s" / "google_client.json").read_text())
    assert saved["client_id"] == "123-abc.apps.googleusercontent.com"


def test_connect_denied_and_wrong_state(tmp_path):
    cal = GoogleCalendar(tmp_path / "s", http=FakeGoogle(), downloads=tmp_path / "dl")
    res = cal.begin_connect("123-abc.apps.googleusercontent.com", "GOCSPX-x")
    redirect = parse_qs(urlparse(res["url"]).query)["redirect_uri"][0]
    no_proxy_get(f"{redirect}?error=access_denied&state=x")
    for _ in range(100):
        if cal.connect_status()["stage"] != "waiting":
            break
        time.sleep(0.02)
    assert cal.connect_status() == {"stage": "error", "error": "access_denied", "connected": False}


def test_events_refresh_token_and_errors(tmp_path):
    google = FakeGoogle()
    cal = connected_calendar(tmp_path, google)
    google.items = [
        {"id": "a", "summary": "Dentist", "start": {"dateTime": "2026-12-16T15:00:00+01:00"},
         "end": {"dateTime": "2026-12-16T16:00:00+01:00"}, "location": "Agdal"},
        {"id": "b", "summary": "Mom's birthday", "start": {"date": "2027-01-03"}, "end": {"date": "2027-01-04"}},
        {"id": "c", "status": "cancelled", "start": {"date": "2027-01-03"}},
    ]
    day = datetime(2026, 12, 15)
    evs = cal.events(day, day + timedelta(days=30))
    assert [e["title"] for e in evs] == ["Dentist", "Mom's birthday"]
    assert evs[0]["start"] == datetime.fromisoformat("2026-12-16T15:00:00+01:00").timestamp()
    assert not evs[0]["all_day"] and evs[1]["all_day"] and evs[0]["where"] == "Agdal"
    params = google.calls[-1][2]
    assert params["singleEvents"] == "true" and params["orderBy"] == "startTime"

    google.access = "at-2"                     # Google expired the access token: refreshed and retried
    assert len(cal.events(day, day)) == 2
    assert json.loads((tmp_path / "secrets" / "google_token.json").read_text())["access_token"] == "at-2"

    google.access, google.refresh_ok = "at-3", False      # the login itself expired (7 days in Testing)
    with pytest.raises(Exception) as e:
        cal.events(day, day)
    assert e.value.code == "auth" and cal.problem == "auth"

    google.refresh_ok, google.api_disabled = True, True
    with pytest.raises(Exception) as e:
        cal.events(day, day)
    assert e.value.code == "api_disabled"


def test_add_event_with_phone_reminder(tmp_path):
    google = FakeGoogle()
    cal = connected_calendar(tmp_path, google)
    start = datetime(2026, 12, 16, 15, 0)
    ev = cal.add_event("Dentist", start)
    body = google.calls[-1][4]
    assert body["summary"] == "Dentist"
    assert body["reminders"] == {"useDefault": False, "overrides": [{"method": "popup", "minutes": 10}]}
    assert datetime.fromisoformat(body["end"]["dateTime"]) - datetime.fromisoformat(body["start"]["dateTime"]) \
        == timedelta(hours=1)
    assert ev["start"] == start.timestamp() and ev["title"] == "Dentist"
    cal.add_event("Birthday", datetime(2027, 1, 3), all_day=True)
    assert google.calls[-1][4]["start"] == {"date": "2027-01-03"} and google.calls[-1][4]["end"] == {"date": "2027-01-04"}


def test_disconnect_revokes(tmp_path):
    google = FakeGoogle()
    cal = connected_calendar(tmp_path, google)
    cal.disconnect()
    assert not cal.connected and google.calls[-1][1].endswith("/revoke")
    assert cal.cached() == []


# --- dates ---------------------------------------------------------------------------

NOW = datetime(2026, 12, 15, 10, 0)      # a Tuesday


@pytest.mark.parametrize("text,start,end,all_day", [
    ("add dentist tomorrow at 15:00 to my calendar", (12, 16, 15, 0), None, False),
    ("schedule a meeting with Karim tomorrow at 10 for 2 hours", (12, 16, 10, 0), (12, 16, 12, 0), False),
    ("planifie une réunion demain de 10h à 11h30", (12, 16, 10, 0), (12, 16, 11, 30), False),
    ("football Saturday from 6pm to 8pm", (12, 19, 18, 0), (12, 19, 20, 0), False),
    ("anniversaire de maman le 3 janvier", (1, 3, 0, 0), None, True),
    ("dinner on 20/12 at 20h", (12, 20, 20, 0), None, False),
    ("gym at 9:00", (12, 16, 9, 0), None, False),             # 9:00 already passed today: tomorrow
    ("call at 6pm for half an hour", (12, 15, 18, 0), (12, 15, 18, 30), False),
    ("mardi à 9h", (12, 22, 9, 0), None, False),               # the next Tuesday, not today
])
def test_parse_when(text, start, end, all_day):
    w = parse_when(text, NOW)
    year = lambda m: 2027 if m == 1 else 2026  # noqa: E731
    assert w["start"] == datetime(year(start[0]), *start) and w["all_day"] == all_day
    assert w["end"] == (datetime(year(end[0]), *end) if end else None)


def test_parse_day_weeks_and_nothing():
    assert parse_day("my agenda this week", NOW)[:2] == (datetime(2026, 12, 15), "week")
    assert parse_day("la semaine prochaine", NOW)[:2] == (datetime(2026, 12, 21), "week")
    assert parse_day("what's up", NOW)[0] is None and parse_when("hello there", NOW) is None


# --- through the router and the Api -----------------------------------------------

@pytest.fixture
def api(tmp_path, monkeypatch):
    from api import Api
    (tmp_path / "config").mkdir()
    for f in ("settings.yaml", "apps.yaml"):
        shutil.copy(ROOT / "config" / f, tmp_path / "config" / f)
    a = Api(tmp_path)
    a._web._search = lambda *args, **kw: []
    a._tg = FakeTelegram()
    a._phone._http = a._tg
    a._google = FakeGoogle()
    a._cal._http = a._google
    monkeypatch.setattr(a, "open_url", lambda url: None)
    monkeypatch.setattr(a._phone, "notify", a._phone.send)        # synchronous in tests
    return a


def pair(api):
    api._phone.token, api._phone.chat_id, api._phone.bot = TOKEN, OWNER, "UltronHomeBot"


def test_phone_not_connected(api):
    assert "Click Phone" in route("send that to my phone", api).reply
    assert "Cliquez sur Téléphone" in route("fais sonner mon téléphone", api).reply


def test_send_to_phone(api):
    pair(api)
    api._store.add_message("ultron", "The pharmacy closes at 21:00, sir.", source="system")
    r = route("send that to my phone", api)
    assert r.reply == "Sent to your phone, sir." and r.actions == ["sent to phone"]
    assert api._tg.sent()[-1] == "The pharmacy closes at 21:00, sir."
    assert route("envoie sur mon portable : acheter du pain", api).reply == "C'est envoyé sur votre téléphone, monsieur."
    assert api._tg.sent()[-1] == "acheter du pain"
    api._tg.offline = True
    assert "couldn't reach your phone" in route("text me buy milk", api).reply


def test_find_my_phone(api):
    pair(api)
    r = route("call my phone", api)
    assert r.reply.startswith("I can't place phone calls, sir, but I've sent three alerts")
    assert "🔔" in api._tg.sent()[0]
    assert route("où est mon téléphone ?", api).reply.startswith("J'ai envoyé trois alertes")


def test_messages_from_the_phone(api):
    pair(api)
    reply = api._from_phone("set a 5 minute timer")
    assert reply == "Done, sir. Timer set for 5 minutes."
    assert any(tm["phone"] for tm in api._timers.values())
    msgs = api._store.messages_after(0)
    assert msgs[-2]["source"] == "phone" and msgs[-2]["text"] == "set a 5 minute timer"
    for tm in api._timers.values():
        tm["end"] = time.time() - 1
    api._check_due()
    assert api._tg.sent()[-1] == "⏱ Sir, your 5 minutes timer is done."
    api._locked = True
    assert "locked" in api._from_phone("what's on my calendar?")


def test_typed_timers_stay_on_the_laptop_but_reminders_reach_the_phone(api):
    pair(api)
    api.send_message("set a 1 minute timer")
    api.add_reminder("call mom", time.time() - 1)
    for tm in api._timers.values():
        tm["end"] = time.time() - 1
    api._check_due()
    assert api._tg.sent() == ["⏰ Reminder, sir: call mom."]


def test_search_from_the_phone_answers_on_the_phone(api):
    pair(api)
    api._web._search = lambda kind, *a, **k: [] if kind == "news" else [
        {"title": "Pharmacies de garde", "href": "https://example.ma/garde", "body": "Pharmacie Agdal is open tonight."}]
    api._brain = type("B", (), {"summarize": lambda self, q, c, l: "Pharmacie Agdal is open tonight, sir.",
                                "status": "ready", "model_name": "x"})()
    assert api._from_phone("cherche la pharmacie de garde à Rabat") == "Un instant, monsieur, je me renseigne."
    for _ in range(200):
        if len(api._tg.sent()) >= 1:
            break
        time.sleep(0.02)
    assert api._tg.sent()[-1] == "Pharmacie Agdal is open tonight, sir."
    assert not [e for e in api.get_state()["events"] if e["type"] == "search_done"]   # the laptop stays quiet


def test_calendar_without_google_uses_reminders(api):
    r = route("add dentist tomorrow at 15:00 to my calendar", api)
    assert r.reply.startswith("Google Calendar isn't connected yet, sir, so I've kept it as a reminder: Dentist, "
                              "tomorrow at 15:00.")
    rem = api._store.upcoming_reminders()[0]
    assert rem["text"] == "Dentist"
    assert datetime.fromtimestamp(rem["due"]).strftime("%H:%M") == "15:00"
    r = route("what do I have tomorrow?", api)
    assert r.reply.startswith("You have 1 reminder tomorrow, sir: Dentist at 15:00.")
    assert "isn't connected" in r.reply


def test_calendar_with_google(api, tmp_path):
    connected_calendar(tmp_path, api._google)
    r = route("ajoute rendez-vous dentiste demain à 15h à mon agenda", api)
    assert r.reply == "C'est fait, monsieur. « Rendez-vous dentiste » est dans votre agenda demain à 15:00."
    body = api._google.calls[-1][4]
    assert body["summary"] == "Rendez-vous dentiste"
    tomorrow = datetime.now().replace(hour=0, minute=0, second=0, microsecond=0) + timedelta(days=1)
    api._google.items = [
        {"id": "x", "summary": "Gym", "start": {"dateTime": (tomorrow + timedelta(hours=18)).astimezone().isoformat()},
         "end": {"dateTime": (tomorrow + timedelta(hours=19)).astimezone().isoformat()}},
        {"id": "y", "summary": "Dentist", "start": {"dateTime": (tomorrow + timedelta(hours=15)).astimezone().isoformat()},
         "end": {"dateTime": (tomorrow + timedelta(hours=16)).astimezone().isoformat()}},
    ]
    assert route("what's on my calendar tomorrow?", api).reply == \
        "You have 2 events tomorrow, sir: Gym at 18:00 and Dentist at 15:00."
    api._google.items = []
    assert route("qu'est-ce que j'ai demain ?", api).reply == "Rien dans votre agenda demain, monsieur. Vous êtes libre."
    api._google.refresh_ok, api._google.access = False, "expired"
    assert "sign in again" in route("what's on my calendar today?", api).reply


def test_calendar_alert_before_an_event(api, tmp_path):
    pair(api)
    connected_calendar(tmp_path, api._google)
    cal = api._cal
    soon = time.time() + 5 * 60
    cal._events, cal._fetched = [{"id": "e1", "title": "Dentist", "start": soon, "end": soon + 3600,
                                  "all_day": False, "where": ""}], time.time()
    api._check_due()
    api._check_due()                                       # only once
    ev = [e for e in api.get_state()["events"] if e["type"] == "calendar"]
    assert len(ev) == 1 and ev[0]["text"].startswith("Sir, Dentist starts in 5 minutes, at ")
    assert api._tg.sent() == ["📅 " + ev[0]["text"]]


def test_state_and_dashboard_endpoints(api):
    st = api.get_state()
    assert st["phone"] == {"connected": False, "problem": None}
    assert st["calendar"] == {"connected": False, "problem": None, "events": []}
    assert api.phone_connect("bad") == {"ok": False, "error": "bad_token"}
    assert api.calendar_connect() == {"ok": False, "error": "no_client"}
    api._locked = True
    assert api.phone_connect(TOKEN) == {"ok": False, "error": "locked"}


def test_questions_that_are_not_calendar_or_phone(api):
    assert route("what's the weather tomorrow?", api).actions != ["calendar read"]
    assert "phone" not in (route("send a message to mom", api) or type("R", (), {"action": ""})).action or ""
    assert route("add objective read 30 pages", api).actions == ["objective added"]
    assert route("remind me at 18:30 on my phone to call mom", api).actions == ["reminder 18:30"]


def test_half_an_hour_is_thirty_minutes(api):
    from router import parse_duration
    assert parse_duration("half an hour") == 1800 and parse_duration("une demi-heure") == 1800
    assert parse_duration("an hour") == 3600 and parse_duration("1 hour and half an hour") == 5400
    assert route("set a timer for half an hour", api).reply == "Done, sir. Timer set for 30 minutes."
