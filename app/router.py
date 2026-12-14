"""Fast command router.

Common commands (timers, reminders, objectives, opening apps, searches, memory, lock)
are recognised here with simple patterns, so they run instantly without the AI model.
Anything not recognised goes to the brain (LLM).
"""
from __future__ import annotations

import re
import time
from dataclasses import dataclass, field
from datetime import datetime, timedelta
from typing import Protocol
from urllib.parse import quote_plus

from i18n import detect_lang, fmt_duration, t

# how Whisper may write "Ultron" (French and English pronunciations)
WAKE_RE = re.compile(r"^\s*(?:hey\s+|ok\s+|dis\s+|eh\s+)?(?:ultr?ons?e?|altrons?|oultrons?|hultron)\b[\s,!.:;-]*",
                     re.IGNORECASE)

_UNITS = {
    "s": 1, "sec": 1, "secs": 1, "second": 1, "seconds": 1, "seconde": 1, "secondes": 1,
    "m": 60, "min": 60, "mins": 60, "minute": 60, "minutes": 60, "mn": 60,
    "h": 3600, "hr": 3600, "hrs": 3600, "hour": 3600, "hours": 3600, "heure": 3600, "heures": 3600,
}
DUR_RE = re.compile(
    r"(\d+(?:[.,]\d+)?)\s*-?\s*(secondes?|seconds?|secs?|minutes?|mins?|mn|heures?|hours?|hrs?|h|m|s)\b",
    re.IGNORECASE,
)
# "at 18:30", "at 6pm", "à 18h30", "a 7h"
AT_RE = re.compile(
    r"\b(?:at|à|a|vers)\s+(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\b", re.IGNORECASE
)
IN_RE = re.compile(r"\b(?:in|dans)\s+(.+?)(?=\s+(?:to|de|d'|that|que|pour)\b|$)", re.IGNORECASE)


def parse_duration(text: str) -> float:
    total = 0.0
    for num, unit in DUR_RE.findall(text):
        total += float(num.replace(",", ".")) * _UNITS[unit.lower()]
    if not total and re.search(r"\b(une|a|an|one)\s+(heure|hour)\b", text, re.I):
        total = 3600
    if re.search(r"\b(half an hour|demi[- ]heure)\b", text, re.I):
        total += 1800
    return total


def parse_clock(text: str, now: datetime | None = None) -> datetime | None:
    m = AT_RE.search(text)
    if not m:
        return None
    now = now or datetime.now()
    hour = int(m.group(1))
    minute = int(m.group(2) or 0)
    suffix = (m.group(3) or "").lower()
    if suffix == "pm" and hour < 12:
        hour += 12
    if suffix == "am" and hour == 12:
        hour = 0
    if hour > 23 or minute > 59:
        return None
    due = now.replace(hour=hour, minute=minute, second=0, microsecond=0)
    if due <= now:
        due += timedelta(days=1)
    return due


def _reminder_text(text: str) -> str:
    m = re.search(
        r"\b(?:remind me|rappelle[- ]moi)\b.*?\b(?:to|that|about|de|d'|que|qu'|pour)\s*(.+)$",
        text, re.IGNORECASE,
    )
    body = m.group(1) if m else text
    body = AT_RE.sub("", body)
    body = re.sub(r"\b(?:in|dans)\s+\d+\s*\w+", "", body, flags=re.I)
    body = re.sub(r"\s+(?:on my phone|sur mon (?:téléphone|telephone|portable))\b", "", body, flags=re.I)
    return body.strip(" .,!?") or text.strip()


class Context(Protocol):
    def add_timer(self, seconds: float, label: str, lang: str) -> None: ...
    def add_reminder(self, text: str, due: float, lang: str) -> None: ...
    def add_objective(self, text: str) -> None: ...
    def remember(self, fact: str) -> None: ...
    def open_target(self, name: str) -> str | None: ...
    def open_url(self, url: str) -> None: ...
    def lock(self) -> None: ...
    def stop_speaking(self) -> None: ...
    def log(self, kind: str, text: str) -> None: ...


@dataclass
class Result:
    reply: str
    lang: str
    actions: list[str] = field(default_factory=list)
    silent: bool = False  # True = show the reply but don't speak it

    @property
    def action(self) -> str | None:
        return " · ".join(self.actions) if self.actions else None


def strip_wake(text: str) -> str:
    return WAKE_RE.sub("", text, count=1).strip()


def route(raw: str, ctx: Context) -> Result | None:
    text = strip_wake(raw)
    if not text:
        lang = detect_lang(raw)
        return Result(t(lang, "Yes, sir?", "Oui, monsieur ?"), lang)
    lang = detect_lang(text)
    low = text.lower()

    for handler in (_stop, _lock, _show, _timer, _reminder, _objective, _remember, _youtube, _search, _open):
        res = handler(text, low, lang, ctx)
        if res:
            return res
    return None


# --- handlers ----------------------------------------------------------------

def _stop(text, low, lang, ctx):
    if re.fullmatch(r"(stop|stop talking|be quiet|quiet|silence|shut up|enough|tais[- ]toi|chut|arrête|arrete|"
                    r"arrête de parler|ça suffit|ca suffit)[ .!]*", low):
        ctx.stop_speaking()
        return Result(t(lang, "Of course, sir.", "Bien, monsieur."), lang, ["voice stopped"], silent=True)
    return None


def _lock(text, low, lang, ctx):
    if re.match(r"^(lock|lock (?:yourself|the dashboard|up)|verrouille(?:-toi)?|verrouiller)\b", low):
        ctx.lock()
        ctx.log("security", "Locked by owner")
        return Result(t(lang, "Locking down, sir.", "Verrouillage, monsieur."), lang, ["locked"])
    return None


def _show(text, low, lang, ctx):
    if re.fullmatch(r"(show yourself|show (?:me )?(?:the |your )?dashboard|open (?:the |your )?dashboard|wake up|"
                    r"montre[- ]toi|affiche[- ]toi|réveille[- ]toi|reveille[- ]toi|"
                    r"(?:ouvre|affiche|montre)(?:[- ]moi)? (?:le |ton )?tableau de bord)[ .!]*", low):
        return Result(t(lang, "At your service, sir.", "À votre service, monsieur."), lang, ["dashboard"], silent=True)
    return None


def _timer(text, low, lang, ctx):
    if not re.search(r"\b(timer|minuteur|chrono|countdown|compte à rebours)\b", low):
        return None
    seconds = parse_duration(text)
    if seconds <= 0:
        return Result(t(lang, "For how long, sir?", "Pour combien de temps, monsieur ?"), lang)
    human = fmt_duration(seconds, lang)
    ctx.add_timer(seconds, t(lang, f"{human} timer", f"minuteur de {human}"), lang)
    res = Result(
        t(lang, f"Done, sir. Timer set for {human}.", f"C'est fait, monsieur. Minuteur réglé sur {human}."),
        lang, [f"timer {_mmss(seconds)}"],
    )
    # "set a 25 minute timer and remind me to drink water"
    if re.search(r"\b(remind me|rappelle[- ]moi)\b", low):
        what = _reminder_text(text)
        due = time.time() + seconds
        ctx.add_reminder(what, due, lang)
        at = datetime.fromtimestamp(due).strftime("%H:%M")
        res.reply += t(lang, f" I'll remind you to {what} at {at}.", f" Je vous rappellerai « {what} » à {at}.")
        res.actions.append(f"reminder {at}")
    return res


def _reminder(text, low, lang, ctx):
    if not re.search(r"\b(remind me|rappelle[- ]moi|reminder|rappel)\b", low):
        return None
    due_dt = parse_clock(text)
    if due_dt is None:
        m = IN_RE.search(text)
        secs = parse_duration(m.group(1)) if m else 0
        if secs:
            due_dt = datetime.now() + timedelta(seconds=secs)
    if due_dt is None:
        return Result(
            t(lang, "When should I remind you, sir? For example: “remind me at 18:30 to call mom”.",
              "Quand dois-je vous le rappeler, monsieur ? Par exemple : « rappelle-moi à 18h30 d'appeler maman »."),
            lang,
        )
    what = _reminder_text(text)
    ctx.add_reminder(what, due_dt.timestamp(), lang)
    when = due_dt.strftime("%H:%M")
    if due_dt.date() != datetime.now().date():
        when = t(lang, f"tomorrow at {when}", f"demain à {when}")
    else:
        when = t(lang, f"at {when}", f"à {when}")
    return Result(
        t(lang, f"Very well, sir. I'll remind you {when}: {what}.",
          f"Très bien, monsieur. Je vous le rappellerai {when} : {what}."),
        lang, [f"reminder {due_dt.strftime('%H:%M')}"],
    )


def _objective(text, low, lang, ctx):
    m = re.match(
        r"^(?:add|new|set)\s+(?:an?\s+|a new\s+)?(?:objective|goal|task)s?\s*:?\s*(.+)$"
        r"|^(?:ajoute|ajouter|nouvel?|nouvelle)\s+(?:un\s+|une\s+|l'|l’)?(?:objectif|tâche|tache)\s*:?\s*(.+)$"
        r"|^(?:objective|objectif)\s*:\s*(.+)$",
        text, re.IGNORECASE,
    )
    if not m:
        return None
    what = next(g for g in m.groups() if g).strip(" .")
    ctx.add_objective(what)
    return Result(
        t(lang, f"Added to today's objectives, sir: {what}.",
          f"Ajouté aux objectifs du jour, monsieur : {what}."),
        lang, ["objective added"],
    )


def _remember(text, low, lang, ctx):
    m = re.match(
        r"^(?:remember(?:\s+that)?|note that|souviens[- ]toi(?:\s+que)?|retiens(?:\s+que)?|n'oublie pas que)\s+(.+)$",
        text, re.IGNORECASE,
    )
    if not m:
        return None
    ctx.remember(m.group(1).strip(" ."))
    return Result(t(lang, "Noted, sir. I'll remember that.", "C'est noté, monsieur. Je m'en souviendrai."),
                  lang, ["memory saved"])


def _youtube(text, low, lang, ctx):
    m = re.match(
        r"^(?:search|play|find|cherche|mets|joue|trouve)\s+(?:on\s+|sur\s+)?youtube\s+(?:for\s+|pour\s+)?(.+)$"
        r"|^(?:play|mets|joue)\s+(.+?)\s+(?:on|sur)\s+youtube$",
        text, re.IGNORECASE,
    )
    if not m:
        return None
    q = next(g for g in m.groups() if g).strip()
    ctx.open_url("https://www.youtube.com/results?search_query=" + quote_plus(q))
    ctx.log("search", f"YouTube: {q}")
    return Result(t(lang, f"Searching YouTube for {q}, sir.", f"Je cherche « {q} » sur YouTube, monsieur."),
                  lang, ["opened YouTube search"])


def _search(text, low, lang, ctx):
    m = re.match(
        r"^(?:search(?:\s+the web)?(?:\s+for)?|google|look up|cherche(?:\s+sur\s+(?:internet|le web))?|recherche)\s+(.+)$",
        text, re.IGNORECASE,
    )
    if not m:
        return None
    q = m.group(1).strip(" ?")
    # Step 7 will search in the background and read the answer aloud.
    ctx.open_url("https://duckduckgo.com/?q=" + quote_plus(q))
    ctx.log("search", q)
    return Result(t(lang, f"Here are the results for {q}, sir.", f"Voici les résultats pour « {q} », monsieur."),
                  lang, ["opened web search"])


def _open(text, low, lang, ctx):
    m = re.match(r"^(?:open|launch|start|run|ouvre|ouvrir|lance|lancer|démarre)\s+(.+)$", text, re.IGNORECASE)
    if not m:
        return None
    rest = m.group(1)
    # "ouvre Spotify et mets ma playlist focus" -> only the app part here
    target, extra = _split_and(rest)
    opened = ctx.open_target(target)
    if not opened:
        return Result(
            t(lang, f"I don't know how to open “{target}” yet, sir. You can add it in config/apps.yaml.",
              f"Je ne sais pas encore ouvrir « {target} », monsieur. Vous pouvez l'ajouter dans config/apps.yaml."),
            lang,
        )
    ctx.log("app", f"Opened {opened}")
    reply = t(lang, f"{opened} is open, sir.", f"{opened} est ouvert, monsieur.")
    if extra and re.search(r"playlist|song|music|chanson|musique|titre", extra, re.I):
        reply += t(lang, " Playlist control arrives once Spotify is connected.",
                   " Le contrôle des playlists arrivera quand Spotify sera connecté.")
    return Result(reply, lang, [f"launched {opened}"])


def _split_and(rest: str) -> tuple[str, str]:
    parts = re.split(r"\s+(?:and|et)\s+", rest, maxsplit=1)
    target = parts[0].strip(" .!?")
    extra = parts[1] if len(parts) > 1 else ""
    return target, extra


def _mmss(seconds: float) -> str:
    seconds = int(seconds)
    h, rem = divmod(seconds, 3600)
    m, s = divmod(rem, 60)
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m:02d}:{s:02d}"
