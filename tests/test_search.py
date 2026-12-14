"""Step 7: web search read aloud, and weather questions (run: python -m pytest tests).

No real internet: a fake search engine returns canned snippets, and a fake brain
stands in for the local LLM.
"""
import shutil
import sys
import time
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "app"))

from router import parse_place, route  # noqa: E402
from websearch import SearchError, WebSearch, fallback_answer, tidy_answer  # noqa: E402

TEXT = [
    {"title": "Raja Casablanca 2-1 Wydad: match report", "href": "https://www.hespress.com/raja-wydad",
     "body": "Raja Casablanca beat Wydad 2-1 on Sunday evening at the Mohammed V stadium in the Botola Pro derby."},
    {"title": "Botola Pro: Raja wins the derby", "href": "https://le360.ma/sport/raja",
     "body": "Raja won the Casablanca derby 2-1 thanks to a late goal."},
    {"title": "duplicate", "href": "https://le360.ma/sport/raja/", "body": "same page again"},
    {"title": "no snippet", "href": "https://example.com", "body": ""},
]
NEWS = [{"title": "Raja beat Wydad", "url": "https://www.mapexpress.ma/raja", "body": "Raja beat Wydad 2-1 in the derby.",
         "source": "MAP Express", "date": "2026-12-13T21:30:00+00:00"}]


class FakeSearcher:
    def __init__(self, text=TEXT, news=NEWS, error=None):
        self.text, self.news, self.error = text, news, error
        self.calls = []

    def __call__(self, kind, query, region, max_results, timelimit, timeout):
        self.calls.append({"kind": kind, "query": query, "region": region, "timelimit": timelimit})
        if self.error:
            raise self.error
        return list(self.news if kind == "news" else self.text)


class FakeBrain:
    status = "ready"
    model_name = "fake"

    def __init__(self, answer="Raja beat Wydad 2-1 on Sunday, sir [1]. See https://hespress.com"):
        self.answer = answer
        self.asked = []

    def summarize(self, question, context, lang):
        self.asked.append((question, context, lang))
        return self.answer

    def reply(self, *a, **k):
        return "brain reply"


CITIES = [
    {"name": "Rabat", "temp": 17, "humidity": 72, "wind": 14, "code": 2, "desc_en": "Partly cloudy",
     "desc_fr": "Partiellement nuageux", "tomorrow_min": 10, "tomorrow_max": 18, "tomorrow_en": "Light rain",
     "tomorrow_fr": "Pluie légère"},
    {"name": "Salé", "temp": 16, "humidity": 78, "wind": 15, "code": 61, "desc_en": "Light rain",
     "desc_fr": "Pluie légère", "tomorrow_min": 9, "tomorrow_max": 18, "tomorrow_en": "Overcast", "tomorrow_fr": "Couvert"},
]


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
    a._searcher = FakeSearcher()
    a._web._search = a._searcher
    a._brain = FakeBrain()
    a._weather.data = [dict(c) for c in CITIES]
    return a


def wait_done(api, timeout=5.0):
    end = time.time() + timeout
    while time.time() < end:
        rows = api._store.recent_searches(1)
        if rows and rows[0]["status"] in ("done", "error"):
            return rows[0]
        time.sleep(0.02)
    raise AssertionError("search did not finish")


# --- the search module -------------------------------------------------------

def test_search_cleans_and_dedupes():
    s = WebSearch({}, searcher=FakeSearcher())
    out = s.search("best tajine in Rabat", "en")
    assert out["news"] is False
    urls = [r["url"] for r in out["results"]]
    assert urls == ["https://www.hespress.com/raja-wydad", "https://le360.ma/sport/raja"]   # no duplicate, no empty
    assert out["results"][0]["source"] == "hespress.com"


def test_news_questions_search_news_first_and_regions():
    f = FakeSearcher()
    s = WebSearch({}, searcher=f)
    out = s.search("qui a gagné le match du Raja hier", "fr")
    assert out["news"] is True
    assert [c["kind"] for c in f.calls] == ["news", "text"]
    assert f.calls[0]["timelimit"] == "w" and f.calls[0]["region"] == "fr-fr"
    assert out["results"][0]["date"] == "2026-12-13" and out["results"][0]["source"] == "MAP Express"
    s.search("capital of Japan", "en")
    assert f.calls[-1]["region"] == "us-en" and f.calls[-1]["kind"] == "text"


def test_search_errors():
    with pytest.raises(SearchError) as e:
        WebSearch({}, searcher=FakeSearcher(text=[], news=[])).search("zzqx", "en")
    assert e.value.code == "no_results"
    with pytest.raises(SearchError) as e:
        WebSearch({}, searcher=FakeSearcher(error=ConnectionError("Failed to establish"))).search("x", "en")
    assert e.value.code == "offline"
    with pytest.raises(SearchError) as e:
        WebSearch({}, searcher=FakeSearcher(error=ImportError("No module named ddgs"))).search("x", "en")
    assert e.value.code == "missing"


def test_context_is_short_and_numbered():
    long = [{"title": f"T{i}", "url": f"https://s{i}.com", "snippet": "x" * 300, "source": f"s{i}.com", "date": ""}
            for i in range(10)]
    ctx = WebSearch.context(long, limit_chars=1000)
    assert ctx.startswith("[1] T0") and len(ctx) <= 1400 and "[10]" not in ctx


def test_tidy_and_fallback():
    assert tidy_answer("Raja won 2-1, sir [1][2]. **More** at https://x.com/a") == "Raja won 2-1, sir. More at"
    res = [{"title": "t", "url": "u", "snippet": "Rabat is the capital of Morocco. It has 600,000 people.",
            "source": "wikipedia.org", "date": ""}]
    assert fallback_answer("capital", res, "en") == \
        "Here's what I found, sir, according to wikipedia.org: Rabat is the capital of Morocco."
    assert fallback_answer("capital", res, "fr").startswith("Voici ce que j'ai trouvé, monsieur, selon wikipedia.org")


def test_real_brain_summarize_without_model(tmp_path):
    from brain import Brain
    assert Brain(tmp_path / "missing.gguf").summarize("q", "ctx", "en") is None


# --- through the router and the Api ----------------------------------------------

def test_search_runs_in_background_and_is_read_aloud(api):
    r = route("Ultron, search who won the Raja match", api)
    assert r.reply == "One moment, sir. I'm looking it up." and r.actions == ["searching the web"]
    row = wait_done(api)
    assert row["status"] == "done" and row["query"] == "who won the Raja match"
    assert row["answer"] == "Raja beat Wydad 2-1 on Sunday, sir. See"
    assert [s["source"] for s in row["sources"]][:2] == ["MAP Express", "hespress.com"]
    q, ctx, lang = api._brain.asked[0]
    assert lang == "en" and "[1] Raja beat Wydad" in ctx
    st = api.get_state()
    ev = [e for e in st["events"] if e["type"] == "search_done"]
    assert ev and ev[0]["text"] == row["answer"] and ev[0]["ok"]
    last = st["messages"][-1]
    assert last["role"] == "ultron" and last["text"] == row["answer"] and last["action"] == "web · 3 sources"
    assert st["searches"][0]["answer"] == row["answer"]


def test_french_search(api):
    api._brain.answer = "Le Raja a battu le Wydad 2-1, monsieur."
    r = route("cherche le résultat du match du Raja", api)
    assert r.reply == "Un instant, monsieur, je me renseigne."
    row = wait_done(api)
    assert row["answer"] == "Le Raja a battu le Wydad 2-1, monsieur." and api._brain.asked[0][2] == "fr"


def test_no_brain_reads_best_snippet(api):
    api._brain.answer = None
    route("search capital of Morocco", api)
    row = wait_done(api)
    assert row["answer"].startswith("Here's what I found, sir, according to hespress.com:")


@pytest.mark.parametrize("err,words", [
    (ConnectionError("Failed to establish a new connection"), "can't reach the internet"),
    (ImportError("ddgs"), "setup.bat"),
])
def test_search_failures_are_spoken(api, err, words):
    api._searcher.error = err
    route("search anything", api)
    row = wait_done(api)
    assert row["status"] == "error" and words in row["answer"]
    assert any(e["type"] == "search_done" and not e["ok"] for e in api.get_state()["events"])


def test_nothing_found(api):
    api._searcher.text, api._searcher.news = [], []
    route("search zzqxv", api)
    assert wait_done(api)["answer"] == "I found nothing about zzqxv, sir."


@pytest.mark.parametrize("text,query", [
    ("who won the Raja match yesterday?", "who won the Raja match yesterday"),
    ("qui a gagné le match du Raja hier ?", "qui a gagné le match du Raja hier"),
    ("prix du bitcoin ?", "prix du bitcoin"),
    ("how much is the iPhone 17 in Morocco?", "how much is the iPhone 17 in Morocco"),
    ("what's the latest news about Morocco", "latest news Morocco"),
    ("les dernières nouvelles du Raja", "actualités Raja"),
    ("les actualités", "actualités du jour"),
    ("what's the news?", "today's top news"),
    ("look up the train times Rabat Casablanca", "the train times Rabat Casablanca"),
])
def test_questions_that_need_the_web(api, text, query):
    r = route(text, api)
    assert r and "searching the web" in r.actions
    assert wait_done(api)["query"] == query


@pytest.mark.parametrize("text", ["tell me a joke", "what's the capital of Japan?", "how much is 5 plus 3?",
                                  "what time is it?"])
def test_ordinary_questions_stay_with_the_brain(api, text):
    assert route(text, api) is None


def test_open_results(api):
    assert "haven't searched" in route("open the results", api).reply
    route("search tajine recipe", api)
    wait_done(api)
    r = route("ouvre les résultats", api)
    assert r.silent and api._opened[-1] == "https://duckduckgo.com/?q=tajine+recipe"


def test_search_disabled_opens_browser(api):
    api._web.enabled = False
    r = route("search tajine recipe", api)
    assert api._opened[-1] == "https://duckduckgo.com/?q=tajine+recipe" and "results" in r.reply


def test_open_source_only_web_links(api):
    api.open_source("https://hespress.com/x")
    api.open_source("file:///C:/Windows/system32/calc.exe")
    api.open_source("javascript:alert(1)")
    assert api._opened == ["https://hespress.com/x"]


# --- weather ------------------------------------------------------------------

@pytest.mark.parametrize("text,place", [
    ("what's the weather in Rabat today?", "Rabat"), ("quel temps fait-il à Salé demain", "Salé"),
    ("météo à Paris", "Paris"), ("weather in new york tomorrow", "new york"), ("weather", None),
    ("quelle est la météo en ce moment", None), ("will it rain tomorrow in Marrakech", "Marrakech"),
])
def test_parse_place(text, place):
    assert parse_place(text) == place


def test_weather_known_city(api):
    r = route("quel temps fait-il à Rabat ?", api)
    assert r.reply == "À Rabat, il fait 17 degrés, partiellement nuageux, monsieur."
    r = route("what's the weather in Sale tomorrow?", api)
    assert r.reply == "Tomorrow in Salé: overcast, 9 to 18 degrees, sir."


def test_weather_both_cities(api):
    r = route("Ultron, what's the weather?", api)
    assert r.reply == ("In Rabat it's 17 degrees, partly cloudy. In Salé it's 16 degrees, light rain, sir.")
    assert api._searcher.calls == []      # answered instantly, no web search


def test_weather_other_city(api, monkeypatch):
    paris = dict(CITIES[0], name="Paris", temp=4, desc_en="Fog", desc_fr="Brouillard")
    monkeypatch.setattr(api._weather, "lookup", lambda place, lang="en": paris if place.lower() == "paris" else None)
    assert route("météo à Paris", api).reply == "À Paris, il fait 4 degrés, brouillard, monsieur."
    assert route("weather in Atlantisville", api).reply == "I couldn't find a place called Atlantisville, sir."


def test_weather_offline(api):
    api._weather.data = []
    assert "isn't available" in route("what's the weather", api).reply


def test_umbrella_reminder_is_a_reminder(api):
    r = route("remind me at 8:00 to take an umbrella", api)
    assert "umbrella" in r.reply and r.actions[0].startswith("reminder")
