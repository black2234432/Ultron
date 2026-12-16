"""Runs the Python command router (app/router.py) on hundreds of phrases and saves what it answers and does.

The Rust router test (core/tests/router.rs) replays the same phrases and must give the same answers.
Regenerate after changing app/router.py:  python ultron-rs/core/tests/golden/make_golden.py
Time is frozen at Tuesday 10 March 2026, 14:05, so the file does not change from day to day.
"""
from __future__ import annotations

import ast
import json
import sys
import types
from datetime import datetime, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
sys.path.insert(0, str(ROOT / "app"))
import router  # noqa: E402

FIXED = datetime(2026, 3, 10, 14, 5, 0)


class FrozenDT(datetime):
    @classmethod
    def now(cls, tz=None):  # noqa: ARG003
        return cls(2026, 3, 10, 14, 5, 0)


router.datetime = FrozenDT
router.time = types.SimpleNamespace(time=lambda: FIXED.timestamp())


def wall(x) -> str:
    if isinstance(x, (int, float)):
        x = datetime.fromtimestamp(x)
    return x.strftime("%Y-%m-%d %H:%M:%S")


APPS = {"chrome": "Chrome", "spotify": "Spotify", "notepad": "Notepad", "youtube": "YouTube"}


class Fake:
    """The same fake as FakeCtx in core/tests/router.rs."""

    def __init__(self):
        self.calls: list = []

    def _c(self, *a):
        self.calls.append(list(a))

    def add_timer(self, seconds, label, lang): self._c("add_timer", float(seconds), label, lang)
    def add_reminder(self, text, due, lang): self._c("add_reminder", text, wall(due), lang)
    def add_objective(self, text): self._c("add_objective", text)
    def remember(self, fact): self._c("remember", fact)
    def open_url(self, url): self._c("open_url", url)
    def lock(self): self._c("lock")
    def stop_speaking(self): self._c("stop_speaking")
    def log(self, kind, text): self._c("log", kind, text)

    def open_target(self, name):
        self._c("open_target", name)
        return APPS.get(name.lower().strip())

    def play_music(self, query, kind, by, mine):
        self._c("play_music", query, kind, by, mine)
        if query.lower() == "nothingfound":
            return {"ok": False, "error": "not_found"}
        return {"ok": True, "name": query, "by": by or "", "kind": kind or "track", "mine": mine}

    def music(self, cmd, value=None):
        self._c("music", cmd, value)
        if cmd == "now":
            return {"ok": True, "track": "Get Lucky", "artist": "Daft Punk"}
        return {"ok": True, "track": "Get Lucky"}

    def set_volume(self, level=None, delta=None, mute=None):
        self._c("set_volume", level, delta, mute)
        return {"ok": True, "level": level}

    def pc_command(self, cmd, target=None):
        self._c("pc_command", cmd, target)
        t = (target or "").lower()
        if t == "explorer":
            return {"ok": False, "error": "protected", "name": "File Explorer"}
        if t == "youtube":
            return {"ok": False, "error": "website", "name": "YouTube"}
        if t == "notepad":
            return {"ok": False, "error": "not_running", "name": "Notepad"}
        if t == "zzz":
            return {"ok": False, "error": "unknown"}
        return {"ok": True, "name": target}

    def web_search(self, query, lang): self._c("web_search", query, lang); return {"ok": True}
    def open_last_search(self): self._c("open_last_search"); return "https://duckduckgo.com/?q=x"

    def weather(self, place, lang):
        self._c("weather", place, lang)
        if place and place.lower() == "atlantis":
            return {"ok": False, "error": "not_found"}
        city = {"temp": 20, "desc_en": "Clear sky", "desc_fr": "Ciel dégagé", "tomorrow_min": 11, "tomorrow_max": 22,
                "tomorrow_en": "Rain", "tomorrow_fr": "Pluie"}
        names = [place] if place else ["Rabat", "Salé"]
        return {"ok": True, "cities": [{"name": n, **city} for n in names]}

    def phone_send(self, text):
        self._c("phone_send", text)
        return {"ok": True} if text else {"ok": False, "error": "empty"}

    def phone_ring(self): self._c("phone_ring"); return {"ok": True}
    def last_reply(self): self._c("last_reply"); return "The last answer"

    def calendar_events(self, start, end):
        self._c("calendar_events", wall(start), wall(end))
        return {"ok": True, "source": "google", "events": [
            {"title": "Dentist", "start": (start + timedelta(hours=1)).timestamp(), "all_day": False},
            {"title": "Holiday", "start": start.timestamp(), "all_day": True}]}

    def calendar_add(self, title, start, end, all_day, lang):
        self._c("calendar_add", title, wall(start), wall(end) if end else None, all_day, lang)
        return {"ok": True}

    def briefing(self, lang): self._c("briefing", lang); return f"BRIEF-{lang}"


EXTRA = [
    "", "Ultron", "hey ultron, set a timer for 5 minutes", "Ultron, mets un minuteur de 10 minutes",
    "set a 25 minute timer and remind me to drink water", "timer", "minuteur d'une heure et demie",
    "remind me in 10 minutes to call mom", "rappelle-moi dans 2 heures de sortir le chien", "remind me at 6pm to cook",
    "rappelle-moi à 9h30 que la réunion commence", "remind me to stretch", "remind me at 10:00 to stretch",
    "add objective: finish the report", "ajoute un objectif : courir 5 km", "objectif: lire", "new goal learn rust",
    "remember that my sister is called Lina", "souviens-toi que j'aime le café", "note that the wifi code is 1234",
    "open chrome", "ouvre spotify et mets ma playlist Focus", "open spotify and play Daft Punk", "lance chrome",
    "open the unknown app", "ouvre le bloc-notes", "close chrome", "ferme explorer", "quit youtube", "close notepad",
    "close zzz", "lock", "verrouille-toi", "lock the computer", "verrouille l'ordinateur", "take a screenshot",
    "fais une capture d'écran", "stop", "tais-toi", "show yourself", "cache-toi", "hide",
    "volume 40", "mets le volume à 30 %", "volume up", "turn it down a bit", "monte le son de 20", "baisse un peu le son",
    "mute", "unmute", "coupe le son", "max volume", "le son à fond", "louder please",
    "qui est plus fort, Messi ou Ronaldo ou le monde entier", "pause", "next", "chanson suivante", "previous",
    "what's playing", "c'est quoi cette chanson", "like this song", "shuffle off", "active l'aléatoire",
    "reprends la musique", "play some jazz", "play Get Lucky by Daft Punk", "mets l'album Discovery de Daft Punk",
    "play my Focus playlist", "joue ma playlist de chill", "play my liked songs", "mets mes titres likés",
    "play the artist Daft Punk", "play songs by Daft Punk", "joue du rap", "play nothingfound",
    "play lofi on spotify", "lance une playlist jazz", "play the song Hello by Adele",
    "search the web for the best laptop", "cherche sur internet le prix du pétrole", "google rust lang",
    "what's the news", "les actualités du jour", "latest news about Raja", "quoi de neuf sur Apple",
    "who won the match yesterday?", "prix du bitcoin ?", "how much is 5 plus 3?", "open the results",
    "ouvre les résultats", "play lofi on youtube", "search youtube for cats", "cherche sur youtube des recettes",
    "what's the weather", "météo demain", "weather in Paris", "quel temps fait-il à Marrakech ?",
    "weather in Atlantis", "will it rain tomorrow?", "il fait chaud à Fès aujourd'hui ?",
    "send it to my phone", "envoie ça sur mon téléphone", "text me: buy bread", "send hello to my phone",
    "envoie-moi la liste sur mon portable", "where is my phone", "fais sonner mon téléphone", "call me",
    "appelle-moi", "what's on my calendar today", "my day", "qu'est-ce que j'ai demain ?",
    "what do i have this week", "mon agenda de la semaine prochaine", "am i free on friday",
    "add meeting with Sam tomorrow at 15:00 to my calendar", "ajoute dentiste vendredi à 10h à mon agenda",
    "schedule a call with Paul on 12 april from 9 to 10", "book lunch on 3/4 at 1pm for 2 hours",
    "add an event to my calendar", "ajoute un rendez-vous chez le coiffeur le 20 mars",
    "put gym in my calendar next monday at 7am for an hour", "schedule review", "plan party on march 30",
    "brief me", "fais-moi le point", "bonjour", "good morning sir", "how does my day look?",
    "tell me a joke", "what's the capital of Japan?", "who are you", "merci", "thanks",
    "a timer for 1.5 minutes", "minuteur 90 secondes", "set a countdown of 2h30", "start a timer of half an hour",
]


def harvest() -> list[str]:
    found: list[str] = []
    for name in ("test_ultron.py", "test_music.py", "test_search.py", "test_phone_calendar.py", "test_polish.py"):
        tree = ast.parse((ROOT / "tests" / name).read_text(encoding="utf-8"))
        for node in ast.walk(tree):
            if isinstance(node, ast.Constant) and isinstance(node.value, str):
                s = node.value
                if 2 <= len(s) <= 140 and " " in s.strip() and "\n" not in s and not s.startswith(("http", "$")):
                    found.append(s)
    return found


def main() -> None:
    phrases: list[str] = []
    for p in EXTRA + harvest():
        if p not in phrases:
            phrases.append(p)
    cases = []
    for p in phrases:
        ctx = Fake()
        res = router.route(p, ctx)
        out = None if res is None else {"reply": res.reply, "lang": res.lang, "actions": res.actions,
                                         "silent": res.silent}
        cases.append({"text": p, "result": out, "calls": ctx.calls})
    with open(HERE / "router.json", "w", encoding="utf-8", newline="\n") as f:   # same bytes on Windows
        f.write(json.dumps({"now": wall(FIXED), "cases": cases}, ensure_ascii=False, indent=1))
    print(f"{len(cases)} phrases, {sum(c['result'] is not None for c in cases)} handled by the router")


if __name__ == "__main__":
    main()
