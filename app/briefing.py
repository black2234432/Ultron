"""The daily briefing: weather, today's agenda and open objectives, in a few spoken sentences."""
from __future__ import annotations

from datetime import datetime

from i18n import t

DAYS_EN = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
DAYS_FR = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"]
MONTHS_EN = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
             "October", "November", "December"]
MONTHS_FR = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre",
             "octobre", "novembre", "décembre"]


def salute(lang: str, now: datetime) -> str:
    """Good morning / afternoon / evening, sir."""
    h = now.hour
    if 5 <= h < 12:
        return t(lang, "Good morning, sir.", "Bonjour, monsieur.")
    if 12 <= h < 18:
        return t(lang, "Good afternoon, sir.", "Bon après-midi, monsieur.")
    return t(lang, "Good evening, sir.", "Bonsoir, monsieur.")


def _date(lang: str, now: datetime) -> str:
    if lang == "fr":
        day = "1er" if now.day == 1 else str(now.day)
        return f"Nous sommes le {DAYS_FR[now.weekday()]} {day} {MONTHS_FR[now.month - 1]}."
    return f"It's {DAYS_EN[now.weekday()]}, {MONTHS_EN[now.month - 1]} {now.day}."


def _join(items: list[str], lang: str) -> str:
    if len(items) == 1:
        return items[0]
    return ", ".join(items[:-1]) + t(lang, " and ", " et ") + items[-1]


def _weather(lang: str, weather: dict) -> str | None:
    cities = (weather or {}).get("cities") or []
    if not weather or not weather.get("ok") or not cities:
        return None
    c = cities[0]
    desc = ((c.get("desc_fr") if lang == "fr" else c.get("desc_en")) or "").lower()
    desc = "" if desc in ("", "—") else desc
    if lang == "fr":
        return f"À {c['name']}, il fait {c['temp']} degrés" + (f", {desc}." if desc else ".")
    return f"In {c['name']} it's {c['temp']} degrees" + (f", {desc}." if desc else ".")


def _agenda(lang: str, cal: dict) -> str | None:
    if not cal or not cal.get("ok"):
        return None
    evs = cal.get("events") or []
    local = cal.get("source") == "local"
    if not evs:
        return (t(lang, "No reminders for the rest of the day.", "Aucun rappel pour le reste de la journée.") if local
                else t(lang, "Your calendar is clear for the rest of the day.",
                       "Votre agenda est libre pour le reste de la journée."))
    items = []
    for e in evs[:4]:
        if e.get("all_day"):
            items.append(f"{e['title']} " + t(lang, "(all day)", "(toute la journée)"))
        else:
            items.append(f"{e['title']} " + t(lang, "at ", "à ") + f"{datetime.fromtimestamp(e['start']):%H:%M}")
    n = len(evs)
    if local:
        head = t(lang, f"{n} reminder{'s' if n > 1 else ''} today: ", f"{n} rappel{'s' if n > 1 else ''} aujourd'hui : ")
    else:
        head = t(lang, f"Today you have {n} event{'s' if n > 1 else ''}: ",
                 f"Aujourd'hui, vous avez {n} rendez-vous : ")
    more = t(lang, f", and {n - 4} more", f", et {n - 4} de plus") if n > 4 else ""
    return head + _join(items, lang) + more + "."


def _objectives(lang: str, objectives: list[dict]) -> str | None:
    open_ = [o for o in objectives or [] if not o.get("done")]
    if not open_:
        return None
    n = len(open_)
    if n == 1:
        return t(lang, f"One objective is open: {open_[0]['text']}.", f"Un objectif en cours : {open_[0]['text']}.")
    return t(lang, f"{n} objectives are open, starting with {open_[0]['text']}.",
             f"{n} objectifs en cours, à commencer par {open_[0]['text']}.")


def compose(lang: str, now: datetime, weather: dict, cal: dict, objectives: list[dict]) -> str:
    """Everything that is known; parts that are unavailable (offline, not connected) are left out."""
    parts = [salute(lang, now), _date(lang, now)]
    for part in (_weather(lang, weather), _agenda(lang, cal), _objectives(lang, objectives)):
        if part:
            parts.append(part)
    return " ".join(parts)
