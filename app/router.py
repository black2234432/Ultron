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
    half = re.compile(r"\b(?:half an hour|une demi[- ]heure|demi[- ]heure)\b", re.I)
    if half.search(text):
        total += 1800
        text = half.sub(" ", text)          # "half an hour" is not also "an hour"
    if not total and re.search(r"\b(une|a|an|one)\s+(heure|hour)\b", text, re.I):
        total = 3600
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
    # step 6: music and PC control. Each returns {"ok": bool, ...}
    def play_music(self, query: str, kind: str | None, by: str | None, mine: bool) -> dict: ...
    def music(self, cmd: str, value=None) -> dict: ...
    def set_volume(self, level: int | None = None, delta: int | None = None, mute: bool | None = None) -> dict: ...
    def pc_command(self, cmd: str, target: str | None = None) -> dict: ...
    # step 7: the web and the weather
    def web_search(self, query: str, lang: str) -> dict: ...
    def open_last_search(self) -> str | None: ...
    def weather(self, place: str | None, lang: str) -> dict: ...
    # step 8: the phone (Telegram) and Google Calendar
    def phone_send(self, text: str) -> dict: ...
    def phone_ring(self) -> dict: ...
    def last_reply(self) -> str | None: ...
    def calendar_events(self, start: datetime, end: datetime) -> dict: ...
    def calendar_add(self, title: str, start: datetime, end: datetime | None, all_day: bool, lang: str) -> dict: ...
    # step 9
    def briefing(self, lang: str) -> str: ...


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

    for handler in (_stop, _pc, _lock, _show, _volume, _media, _timer, _reminder, _objective, _remember,
                    _briefing, _calendar, _phone, _weather, _youtube, _music, _results, _search, _live, _close, _open):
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
    if re.fullmatch(r"(hide|hide yourself|minimi[sz]e(?: yourself)?|close (?:the |your )?dashboard|go away|"
                    r"cache[- ]toi|réduis[- ]toi|reduis[- ]toi|ferme[- ]toi|"
                    r"(?:ferme|cache|réduis|reduis) (?:le |ton )?tableau de bord)[ .!]*", low):
        return Result(t(lang, "As you wish, sir.", "Comme vous voudrez, monsieur."), lang, ["collapse"], silent=True)
    return None


# --- step 6: volume, music, PC ------------------------------------------------

_POLITE = re.compile(r"[\s,]*(?:please|s'il te pla[iî]t|s'il vous pla[iî]t|stp|svp|merci)[\s.!]*$", re.I)
_NUM = r"(\d{1,3})\s*(?:%|pour ?cents?|percent|per ?cent)?"
VOL_SET_RE = re.compile(
    r"^(?:(?:set|put|turn|change)\s+(?:the\s+)?(?:volume|sound)\s+(?:to|at)\s+|volume\s+(?:to\s+|at\s+|à\s+|a\s+|sur\s+)?|"
    r"(?:mets?|mettre|règle|regle|régler|regler)\s+(?:le\s+)?(?:volume|son)\s+(?:à|a|sur)\s+|(?:son|volume)\s+(?:à|a)\s+)"
    + _NUM + r"[\s.!]*$", re.I)
VOL_MAX_RE = re.compile(r"^(?:max(?:imum)? volume|volume (?:au |to )?max(?:imum)?|(?:mets? )?(?:le )?(?:son|volume) à fond|"
                        r"(?:mets? )?(?:le )?(?:son|volume) au max(?:imum)?|full volume)[\s.!]*$", re.I)
VOL_UP_RE = re.compile(
    r"\b(?:volume up|turn (?:it |the (?:volume|music|sound) )?up|turn up the (?:volume|music|sound)|louder|"
    r"(?:increase|raise) (?:the )?(?:volume|sound)|monte[rz]? (?:un peu |encore )?(?:le )?(?:son|volume)|plus fort|"
    r"augmente[rz]? (?:un peu |encore )?(?:le )?(?:son|volume))\b", re.I)
VOL_DOWN_RE = re.compile(
    r"\b(?:volume down|turn (?:it |the (?:volume|music|sound) )?down|turn down the (?:volume|music|sound)|quieter|softer|"
    r"(?:decrease|lower|reduce) (?:the )?(?:volume|sound)|baisse[rz]? (?:un peu |encore )?(?:le )?(?:son|volume)|moins fort|"
    r"diminue[rz]? (?:un peu |encore )?(?:le )?(?:son|volume))\b", re.I)
MUTE_RE = re.compile(r"^(?:mute(?: (?:the )?(?:sound|volume|pc|computer|audio))?|coupe[rz]? le son|"
                     r"(?:mets?|mettre) (?:le son |le pc )?en sourdine|sourdine)[\s.!]*$", re.I)
UNMUTE_RE = re.compile(r"^(?:unmute(?: (?:the )?(?:sound|volume|pc|computer|audio))?|sound on|"
                       r"(?:remets?|réactive|reactive|rétablis|retablis|rallume) le son|"
                       r"(?:enlève|enleve|retire|désactive|desactive) (?:la )?sourdine)[\s.!]*$", re.I)


def parse_volume(text: str) -> dict | None:
    """-> {"level": n} | {"delta": ±n} | {"mute": bool} | None"""
    low = _POLITE.sub("", text.lower()).strip(" .!")
    if UNMUTE_RE.match(low):
        return {"mute": False}
    if MUTE_RE.match(low):
        return {"mute": True}
    m = VOL_SET_RE.match(low)
    if m:
        return {"level": max(0, min(100, int(m.group(1))))}
    if VOL_MAX_RE.match(low):
        return {"level": 100}
    up, down = VOL_UP_RE.search(low), VOL_DOWN_RE.search(low)
    if not (up or down) or len(low.split()) > 9:
        return None
    # bare "plus fort" / "louder" only as a short command, not inside a question ("qui est plus fort, Messi ou…")
    if re.fullmatch(r"louder|quieter|softer|plus fort|moins fort", (up or down).group(0)) and len(low.split()) > 5:
        return None
    step = 10
    m = re.search(r"\b(?:by|de)\s+" + _NUM, low)
    if m:
        step = int(m.group(1))
    elif re.search(r"\b(?:a lot|much|way|beaucoup|bien plus|vraiment)\b", low):
        step = 25
    elif re.search(r"\b(?:a bit|a little|slightly|un peu|légèrement|legerement)\b", low):
        step = 5
    return {"delta": step if up else -step}


def _volume(text, low, lang, ctx):
    v = parse_volume(text)
    if not v:
        return None
    res = ctx.set_volume(**v)
    if not res.get("ok"):
        return Result(t(lang, "I can't reach the volume on this system, sir.",
                        "Je n'ai pas accès au volume sur ce système, monsieur."), lang)
    level = res.get("level")
    if "mute" in v:
        reply = (t(lang, "Muted, sir.", "Son coupé, monsieur.") if v["mute"]
                 else t(lang, "Sound is back, sir.", "Le son est rétabli, monsieur."))
        return Result(reply, lang, ["muted" if v["mute"] else "unmuted"], silent=v["mute"])
    if level is None:
        reply = t(lang, "Louder, sir." if v.get("delta", 0) > 0 else "Quieter, sir.",
                  "Plus fort, monsieur." if v.get("delta", 0) > 0 else "Moins fort, monsieur.")
        return Result(reply, lang, ["volume"])
    return Result(t(lang, f"Volume at {level} %, sir.", f"Volume à {level} %, monsieur."), lang, [f"volume {level}%"])


_MEDIA = [
    ("pause", re.compile(
        r"^(?:pause|pause (?:the |la |le )?(?:music|song|track|musique|chanson|morceau|titre|spotify)|"
        r"stop (?:the )?(?:music|song|track|spotify)|(?:mets?|mettre) (?:la musique |la chanson |spotify )?en pause|"
        r"(?:arrête|arrete|arrêter|coupe|couper|stoppe) (?:la |le )?(?:musique|chanson|spotify|morceau)|"
        r"pause (?:la )?musique)$")),
    ("resume", re.compile(
        r"^(?:resume|unpause|play|continue|resume (?:the )?(?:music|song|playback)|continue (?:the )?(?:music|song)|"
        r"play (?:some )?music|(?:reprends|reprend|reprendre)(?:[- ]la)?(?: la)?(?: musique| lecture| chanson)?|"
        r"(?:relance|remets|remet|rallume)[sz]? la musique|enlève la pause|enleve la pause|lecture|"
        r"(?:mets?|mettre|joue) (?:de la |la )?musique)$")),
    ("next", re.compile(
        r"^(?:next|skip|next (?:song|track|one)|skip (?:this |the )?(?:song|track|one)?|play the next (?:song|track|one)|"
        r"(?:la |le )?suivante?|(?:chanson|musique|titre|morceau|piste) suivante?|"
        r"passe(?:r)? (?:à la suivante|au suivant|à la chanson suivante|cette chanson|la chanson|ce morceau|ce titre)|"
        r"change (?:de|la) (?:chanson|musique|morceau)|"
        r"(?:mets?|joue) (?:la |le )?(?:chanson |musique |titre |morceau )?suivante?)$")),
    ("prev", re.compile(
        r"^(?:previous|back|go back|previous (?:song|track|one)|last song|play the previous (?:song|track|one)|"
        r"go back (?:a|one) (?:song|track)|(?:la |le )?précédente?|(?:la |le )?precedente?|"
        r"(?:chanson|musique|titre|morceau|piste) (?:précédente?|precedente?|d'avant)|"
        r"(?:reviens|revenir|retourne) (?:à la |a la )?(?:chanson |musique )?(?:précédente?|precedente?|d'avant)|"
        r"(?:remets?|joue) (?:la |le )?(?:chanson |morceau |titre )?(?:précédente?|precedente?|d'avant))$")),
    ("now", re.compile(
        r"^(?:what(?:'s| is) (?:this|playing|this song|that song|the song)|what song is (?:this|that|playing)|"
        r"which song is (?:this|that|playing)|who(?:'s| is) (?:singing|this)|who sings (?:this|that)(?: song)?|"
        r"(?:what's|what is) playing(?: right now| now)?|"
        r"c'est quoi (?:cette|la|ce) (?:chanson|musique|morceau|titre)|quelle est (?:cette|la) chanson|"
        r"qu'est-ce qui (?:joue|passe)|qui chante(?: ça| ca| cette chanson)?|c'est quoi (?:le|ce) titre)$")),
    ("like", re.compile(
        r"^(?:(?:like|save|love) (?:this|the|that) (?:song|track)|i (?:like|love) this (?:song|track)|"
        r"add (?:this|the) (?:song|track) to (?:my )?(?:liked songs|likes|favou?rites|library)|"
        r"j'aime (?:bien |beaucoup )?(?:cette|la) chanson|j'adore (?:cette|la) chanson|"
        r"(?:like|sauvegarde|enregistre|garde) (?:cette|la) chanson|(?:like|sauvegarde|enregistre) ce (?:titre|morceau)|"
        r"ajoute (?:cette|la) chanson (?:à|a|aux|dans) (?:mes )?(?:titres likés|titres likes|favoris|coups de c(?:oe|œ)ur))$")),
    ("shuffle", re.compile(
        r"^(?:shuffle(?: on| off)?|turn (?:on|off) shuffle|shuffle (?:mode )?(?:on|off)|(?:stop|no) shuffl(?:e|ing)|"
        r"(?:active|désactive|desactive|arrête|arrete|mets|enlève|enleve)?\s*(?:le |la )?(?:mode |lecture )?(?:aléatoire|aleatoire)"
        r"(?: activée?| désactivée?)?)$")),
]


def parse_media(text: str) -> tuple[str, object] | None:
    low = _POLITE.sub("", text.lower()).strip(" .!?")
    low = re.sub(r"\s+(?:on|sur) spotify$", "", low)
    for cmd, rx in _MEDIA:
        if rx.match(low):
            value = None
            if cmd == "shuffle":
                value = not re.search(r"\b(?:off|stop|no|désactive|desactive|arrête|arrete|enlève|enleve|désactivée?)\b", low)
            return cmd, value
    return None


def _media(text, low, lang, ctx):
    p = parse_media(text)
    if not p:
        return None
    cmd, value = p
    res = ctx.music(cmd, value)
    if not res.get("ok"):
        return Result(_music_error(res.get("error"), lang, cmd), lang)
    if cmd == "now":
        if not res.get("track"):
            return Result(t(lang, "Nothing is playing on Spotify, sir.", "Rien ne joue sur Spotify, monsieur."), lang)
        by = res.get("artist") or ""
        return Result(t(lang, f"This is {res['track']} by {by}, sir.", f"C'est {res['track']}, de {by}, monsieur."),
                      lang, ["now playing"])
    if cmd == "like":
        return Result(t(lang, f"Added {res.get('track') or 'it'} to your Liked Songs, sir.",
                        f"{res.get('track') or 'Le titre'} est ajouté à vos titres likés, monsieur."), lang, ["♥ saved"])
    if cmd == "shuffle":
        return Result(t(lang, "Shuffle on, sir." if value else "Shuffle off, sir.",
                        "Lecture aléatoire activée, monsieur." if value else "Lecture aléatoire désactivée, monsieur."),
                      lang, ["shuffle " + ("on" if value else "off")])
    replies = {
        "pause": ("Paused, sir.", "En pause, monsieur."),
        "resume": ("Resuming, sir.", "Je relance la musique, monsieur."),
        "next": ("Next track, sir.", "Titre suivant, monsieur."),
        "prev": ("Previous track, sir.", "Titre précédent, monsieur."),
    }
    en, fr = replies[cmd]
    icons = {"pause": "⏸ pause", "resume": "▶ play", "next": "⏭ next", "prev": "⏮ previous"}
    # quiet replies for quick media actions: the music says it all
    return Result(t(lang, en, fr), lang, [icons[cmd]], silent=True)


_PLAY_RE = re.compile(
    r"^(?:play|put on|listen to|i want to (?:hear|listen to)|joue|jouer|mets|mettre|met|écoute|ecoute|"
    r"je veux écouter|je veux ecouter|lance|lancer|start)\s+(.+)$", re.I)
_NOT_MUSIC = re.compile(
    r"^(?:un |une |le |la |l'|a |an |the )?(?:minuteur|timer|rappel|reminder|alarme|alarm|réveil|reveil|volume|son\b|"
    r"pause|en pause|chrono|compte)", re.I)
_MUSIC_CUE = re.compile(r"\b(?:playlist|album|song|track|music|chanson|musique|titre|morceau|artist|artiste|spotify|"
                        r"liked|favou?rites|favoris|likés|likes)\b", re.I)


def parse_play(text: str) -> dict | None:
    """"play my Focus playlist" -> {"query": "Focus", "kind": "playlist", "by": None, "mine": True}"""
    text = _POLITE.sub("", text.strip()).strip(" .!?")
    m = _PLAY_RE.match(text)
    if not m:
        return None
    verb = text.split()[0].lower()
    rest = m.group(1).strip()
    on_spotify = bool(re.search(r"\s+(?:on|sur|with|avec)\s+spotify$", rest, re.I))
    rest = re.sub(r"\s+(?:on|sur|with|avec)\s+spotify$", "", rest, flags=re.I).strip()
    if not rest or _NOT_MUSIC.match(rest):
        return None
    if verb in ("lance", "lancer", "start") and not (on_spotify or _MUSIC_CUE.search(rest)):
        return None  # "lance Chrome" is for opening apps
    low = rest.lower()
    mine = bool(re.match(r"^(?:my|ma|mon|mes)\b", low))
    bare = re.sub(r"^(?:my|ma|mon|mes|the|la|le|les|l')\s*", "", rest, flags=re.I)
    from spotify import LIKED, norm  # noqa: PLC0415
    if norm(bare) in {norm(x) for x in LIKED} or norm(rest) in {norm(x) for x in LIKED}:
        return {"query": "liked songs", "kind": "liked", "by": None, "mine": True}
    kind, by = None, None
    if re.search(r"\bplaylist\b", low):
        kind = "playlist"
        q = re.sub(r"\b(?:my|ma|mon|the|la|le|a|une|un)\b\s*", "", rest, count=1, flags=re.I)
        q = re.sub(r"\bplaylists?\b", "", q, flags=re.I)
        q = re.sub(r"^\s*(?:called|named|appelée|appelee|nommée|nommee|qui s'appelle)\s+", "", q, flags=re.I)
        q = re.sub(r"^\s*(?:de|d')\s*(?=\S)", "", q, flags=re.I) if re.match(r"^\s*(?:de|d')\s", q) else q
        return {"query": q.strip(" '\"“”«»"), "kind": kind, "by": None, "mine": mine}
    m = re.match(r"^(?:the |l'|l’|un |an |a )?album\s+(.+)$", rest, re.I)
    if m:
        kind, rest = "album", m.group(1)
    else:
        m = re.match(r"^(?:the |l'|l’)?(?:artist|artiste)\s+(.+)$", rest, re.I)
        if m:
            return {"query": m.group(1).strip(" '\""), "kind": "artist", "by": None, "mine": False}
        m = re.match(r"^(?:the |la |le |this |cette |ce )?(?:song|track|chanson|titre|morceau)\s+(.+)$", rest, re.I)
        if m:
            kind, rest = "track", m.group(1)
        else:
            # "some jazz", "du rap", "de la musique classique", "songs by Daft Punk"
            m = re.match(r"^(?:some|du|de la|de l'|des)\s+(?:music by |songs by |musique de |chansons de )?(.+)$",
                         rest, re.I)
            if m:
                return {"query": m.group(1).strip(" '\""), "kind": "playlist", "by": None, "mine": False}
            m = re.match(r"^(?:music|songs|something|musique|chansons|quelque chose) (?:by|de|d')\s*(.+)$", rest, re.I)
            if m:
                return {"query": m.group(1).strip(" '\""), "kind": "artist", "by": None, "mine": False}
    parts = re.split(r"\s+(?:by|from|de|d'|par)\s+", rest, maxsplit=1, flags=re.I)
    if len(parts) == 2 and parts[0] and parts[1] and len(parts[1].split()) <= 5:
        rest, by = parts[0], parts[1]
        kind = kind or "track"
    q = rest.strip(" '\"“”«»")
    if not q:
        return None
    return {"query": q, "kind": kind, "by": by.strip(" '\"") if by else None, "mine": mine}


def _music(text, low, lang, ctx):
    p = parse_play(text)
    if not p:
        return None
    res = ctx.play_music(p["query"], p["kind"], p["by"], p["mine"])
    return _music_result(res, p, lang)


def _music_result(res: dict, p: dict, lang: str) -> Result:
    what = p["query"] + (f" {t(lang, 'by', 'de')} {p['by']}" if p.get("by") else "")
    if not res.get("ok"):
        if res.get("error") == "not_found":
            return Result(t(lang, f"I couldn't find {what} on Spotify, sir.",
                            f"Je n'ai pas trouvé « {what} » sur Spotify, monsieur."), lang)
        return Result(_music_error(res.get("error"), lang), lang)
    if res.get("via") == "search":
        return Result(t(lang, f"Spotify isn't connected to me yet, sir, so I've opened the search for {what}. "
                              "Connect it from the dashboard and I'll press play myself.",
                        f"Spotify n'est pas encore connecté, monsieur : j'ai ouvert la recherche « {what} ». "
                        "Connectez-le depuis le tableau de bord et je lancerai la lecture moi-même."),
                      lang, ["Spotify search"])
    name, by, kind = res.get("name") or p["query"], res.get("by") or "", res.get("kind")
    if kind == "liked":
        reply = t(lang, "Playing your Liked Songs, sir.", "Je lance vos titres likés, monsieur.")
    elif kind == "playlist":
        reply = (t(lang, f"Playing your {name} playlist, sir.", f"Je lance votre playlist {name}, monsieur.")
                 if res.get("mine") else
                 t(lang, f"Playing the playlist {name}, sir.", f"Je lance la playlist {name}, monsieur."))
    elif kind == "album":
        reply = t(lang, f"Playing the album {name}" + (f" by {by}" if by else "") + ", sir.",
                  f"Je lance l'album {name}" + (f" de {by}" if by else "") + ", monsieur.")
    elif kind == "artist":
        reply = t(lang, f"Playing {name}, sir.", f"Je lance {name}, monsieur.")
    else:
        reply = t(lang, f"Playing {name}" + (f" by {by}" if by else "") + ", sir.",
                  f"Je lance {name}" + (f" de {by}" if by else "") + ", monsieur.")
    return Result(reply, lang, [f"♫ {name}"])


def _music_error(code: str | None, lang: str, cmd: str | None = None) -> str:
    msgs = {
        "no_device": ("Spotify isn't open on any device, sir. I've tried to start it; ask me again in a moment.",
                      "Spotify n'est ouvert sur aucun appareil, monsieur. J'ai essayé de le lancer ; redemandez-moi dans un instant."),
        "premium": ("Spotify says this needs a Premium account, sir.",
                    "Spotify indique qu'il faut un compte Premium, monsieur."),
        "auth": ("My access to Spotify has expired, sir. Please reconnect it from the dashboard.",
                 "Mon accès à Spotify a expiré, monsieur. Reconnectez-le depuis le tableau de bord."),
        "offline": ("I can't reach Spotify, sir. Is the internet connected?",
                    "Je n'arrive pas à joindre Spotify, monsieur. Internet est-il connecté ?"),
        "not_connected": ("That needs Spotify to be connected, sir. Click “Spotify” at the top of the dashboard.",
                          "Il faut d'abord connecter Spotify, monsieur. Cliquez sur « Spotify » en haut du tableau de bord."),
        "no_keys": ("I can't reach the media keys on this system, sir.",
                    "Je n'ai pas accès aux touches multimédia sur ce système, monsieur."),
        "not_found": ("Nothing is playing, sir.", "Rien ne joue, monsieur."),
    }
    en, fr = msgs.get(code or "", ("Spotify refused that request, sir.", "Spotify a refusé cette demande, monsieur."))
    return t(lang, en, fr)


LOCK_PC_RE = re.compile(
    r"^(?:lock|verrouille[rz]?|bloque[rz]?)\s+(?:the |my |this |l'|l’|le |la |mon |ma |cet |cette |ce )?"
    r"(?:computer|pc|laptop|screen|session|windows|ordinateur|ordi|écran|ecran|portable)\b", re.I)
SHOT_RE = re.compile(r"\b(?:screenshot|screen ?shot|capture (?:d'|d’)?(?:é|e)cran|capture (?:de |l'|l’)(?:é|e)cran|"
                     r"(?:take|grab) a (?:picture|capture) of (?:the|my) screen|"
                     r"(?:fais|prends|faire|prendre) une capture)\b", re.I)


def _pc(text, low, lang, ctx):
    if LOCK_PC_RE.match(low):
        res = ctx.pc_command("lock")
        if not res.get("ok"):
            return Result(t(lang, "I can't lock this computer, sir.", "Je ne peux pas verrouiller cet ordinateur, monsieur."),
                          lang)
        return Result(t(lang, "Locking the computer, sir.", "Je verrouille l'ordinateur, monsieur."), lang, ["PC locked"])
    if SHOT_RE.search(low) and len(low.split()) <= 10:
        res = ctx.pc_command("screenshot")
        if not res.get("ok"):
            return Result(t(lang, "I couldn't take the screenshot, sir.", "Je n'ai pas pu faire la capture, monsieur."), lang)
        return Result(t(lang, "Screenshot saved in Pictures, Ultron folder, sir.",
                        "Capture enregistrée dans Images, dossier Ultron, monsieur."), lang, ["screenshot"])
    return None


def _close(text, low, lang, ctx):
    m = re.match(r"^(?:close|quit|exit|kill|ferme|fermer|quitte|quitter)\s+(.+)$", text, re.IGNORECASE)
    if not m:
        return None
    target = _POLITE.sub("", m.group(1)).strip(" .!?")
    res = ctx.pc_command("close", target)
    if res.get("ok"):
        return Result(t(lang, f"{res['name']} is closed, sir.", f"{res['name']} est fermé, monsieur."), lang,
                      [f"closed {res['name']}"])
    err = res.get("error")
    if err == "not_running":
        return Result(t(lang, f"{res['name']} isn't open, sir.", f"{res['name']} n'est pas ouvert, monsieur."), lang)
    if err == "website":
        return Result(t(lang, f"{res['name']} is a website, sir: I can only close apps, not browser tabs.",
                        f"{res['name']} est un site web, monsieur : je ne ferme que les applications, pas les onglets."),
                      lang)
    if err == "protected":
        return Result(t(lang, f"I'd rather not close {res['name']}, sir: Windows needs it.",
                        f"Je préfère ne pas fermer {res['name']}, monsieur : Windows en a besoin."), lang)
    return Result(t(lang, f"I don't know how to close “{target}” yet, sir. Add its process to config/apps.yaml.",
                    f"Je ne sais pas encore fermer « {target} », monsieur. Ajoutez son processus dans config/apps.yaml."),
                  lang)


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


# --- step 8: dates, Google Calendar and the phone ------------------------------

_WEEKDAYS = {"monday": 0, "tuesday": 1, "wednesday": 2, "thursday": 3, "friday": 4, "saturday": 5, "sunday": 6,
             "lundi": 0, "mardi": 1, "mercredi": 2, "jeudi": 3, "vendredi": 4, "samedi": 5, "dimanche": 6}
_MONTHS = {"january": 1, "february": 2, "march": 3, "april": 4, "may": 5, "june": 6, "july": 7, "august": 8,
           "september": 9, "october": 10, "november": 11, "december": 12, "jan": 1, "feb": 2, "mar": 3, "apr": 4,
           "jun": 6, "jul": 7, "aug": 8, "sep": 9, "sept": 9, "oct": 10, "nov": 11, "dec": 12,
           "janvier": 1, "février": 2, "fevrier": 2, "mars": 3, "avril": 4, "mai": 5, "juin": 6, "juillet": 7,
           "août": 8, "aout": 8, "septembre": 9, "octobre": 10, "novembre": 11, "décembre": 12, "decembre": 12}
_WD = "|".join(_WEEKDAYS)
_MO = "|".join(sorted(_MONTHS, key=len, reverse=True))
DAY_RE = re.compile(
    r"\b(?:(?P<after>(?:the )?day after tomorrow|apr[eè]s[- ]demain)"
    r"|(?P<today>today|tonight|this (?:morning|afternoon|evening)|aujourd'hui|aujourd’hui|ce (?:matin|soir)|cet après-midi)"
    r"|(?P<tomorrow>tomorrow|demain)"
    r"|(?P<week>this week|next week|(?:the )?next (?:7|seven) days|cette semaine|la semaine prochaine|de la semaine)"
    rf"|(?:(?:on |this |next |ce |le )?(?P<wd>{_WD})(?: (?:prochain|next))?)"
    rf"|(?:(?:on |le )?(?:the )?(?P<d1>\d{{1,2}})(?:st|nd|rd|th|er)?(?: of)? (?P<m1>{_MO})\b)"
    rf"|(?:(?:on )?(?P<m2>{_MO}) (?P<d2>\d{{1,2}})(?:st|nd|rd|th)?)"
    r"|(?:(?:on |le )?(?P<dd>\d{1,2})/(?P<mm>\d{1,2})(?:/(?P<yy>\d{2,4}))?))\b",
    re.I)
FOR_RE = re.compile(r"\b(?:for|pendant|durant)\s+(?:an?\s+|une\s+)?(\d+(?:[.,]\d+)?\s*\w+|hour|heure|half an hour|"
                    r"une demi[- ]heure)\b", re.I)
SPAN_RE = re.compile(r"\b(?:from|de)\s+(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\s+(?:to|until|à|a|jusqu'à)\s+"
                     r"(\d{1,2})(?:\s*[:h]\s*(\d{2}))?\s*(am|pm|h)?\b", re.I)


def parse_day(text: str, now: datetime | None = None) -> tuple[datetime | None, str | None, re.Match | None]:
    """-> (midnight of the day, "week" for a whole week or None, the match)."""
    now = now or datetime.now()
    today = now.replace(hour=0, minute=0, second=0, microsecond=0)
    m = DAY_RE.search(text)
    if not m:
        return None, None, None
    g = m.groupdict()
    if g["after"]:
        return today + timedelta(days=2), None, m
    if g["today"]:
        return today, None, m
    if g["tomorrow"]:
        return today + timedelta(days=1), None, m
    if g["week"]:
        nxt = re.search(r"next week|semaine prochaine", g["week"], re.I)
        start = today + timedelta(days=(7 - today.weekday())) if nxt else today
        return start, "week", m
    if g["wd"]:
        ahead = (_WEEKDAYS[g["wd"].lower()] - today.weekday()) % 7 or 7
        return today + timedelta(days=ahead), None, m
    try:
        if g["m1"] or g["m2"]:
            day, month, year = int(g["d1"] or g["d2"]), _MONTHS[(g["m1"] or g["m2"]).lower()], today.year
        else:
            day, month = int(g["dd"]), int(g["mm"])
            year = int(g["yy"]) + (2000 if g["yy"] and len(g["yy"]) == 2 else 0) if g["yy"] else today.year
        d = today.replace(year=year, month=month, day=day)
    except (ValueError, KeyError):
        return None, None, None
    if d < today and not g.get("yy"):
        d = d.replace(year=d.year + 1)
    return d, None, m


def _clock_on(day: datetime, h: str, mi: str | None, suf: str | None) -> datetime | None:
    hour, minute, suf = int(h), int(mi or 0), (suf or "").lower()
    if suf == "pm" and hour < 12:
        hour += 12
    if suf == "am" and hour == 12:
        hour = 0
    if hour > 23 or minute > 59:
        return None
    return day.replace(hour=hour, minute=minute)


def parse_when(text: str, now: datetime | None = None) -> dict | None:
    """"tomorrow at 15:00 for 2 hours" -> {"start", "end", "all_day"}; None if there is no date or time."""
    now = now or datetime.now()
    day, _, _ = parse_day(text, now)
    span = SPAN_RE.search(text)
    at = AT_RE.search(text)
    if not day and not (span or at):
        return None
    base = day or now.replace(hour=0, minute=0, second=0, microsecond=0)
    start = end = None
    if span:
        start = _clock_on(base, span.group(1), span.group(2), span.group(3) or span.group(6))
        end = _clock_on(base, span.group(4), span.group(5), span.group(6))
        if start and end and end <= start:
            end += timedelta(hours=12) if end + timedelta(hours=12) > start and end.hour < 12 else timedelta(days=1)
    elif at:
        start = _clock_on(base, at.group(1), at.group(2), at.group(3))
    if start is None:
        return {"start": base, "end": None, "all_day": True} if day else None
    if not day and start <= now:
        start += timedelta(days=1)
        end = end + timedelta(days=1) if end else None
    if end is None:
        f = FOR_RE.search(text)
        secs = parse_duration(f.group(1)) if f else 0
        if f and not secs and re.search(r"hour|heure", f.group(1), re.I):
            secs = 1800 if re.search(r"half|demi", f.group(1), re.I) else 3600
        end = start + timedelta(seconds=secs) if secs else None
    return {"start": start, "end": end, "all_day": False}


CAL_WORDS = r"(?:google\s+)?(?:calendar|agenda|schedule|calendrier|planning)"
CAL_TARGET_RE = re.compile(
    rf"\s*\b(?:(?:to|in|on|into)\s+(?:my|the)\s+{CAL_WORDS}|(?:au|dans\s+(?:mon|le|l')|à\s+mon|a\s+mon|sur\s+mon)\s*"
    rf"{CAL_WORDS})\b", re.I)
CAL_ADD_RE = re.compile(
    r"^(?:please\s+)?(?:add|put|schedule|book|create|plan|note|ajoute[rz]?|mets|mettre|note[rz]?|inscris|"
    r"planifie[rz]?|programme[rz]?|crée|cree|réserve|reserve)\b\s*(?P<rest>.*)$", re.I)
CAL_EVENT_WORDS = re.compile(
    r"\b(?:an? (?:event|meeting|appointment)|un (?:événement|evenement|rendez-vous|rdv)|une réunion|une reunion)\b",
    re.I)
CAL_READ_RE = re.compile(
    r"\b(?:what(?:'s| is)? (?:on )?(?:my|the) (?:calendar|agenda|schedule)|what(?:'s| is) on (?:today|tomorrow|for)|"
    r"what do i have|do i have (?:anything|any (?:meetings?|events?|appointments?|plans))|am i (?:busy|free)|"
    r"(?:read|show|check|open)(?: me)? my (?:calendar|agenda|schedule)|^(?:my )?(?:calendar|agenda|schedule)\b|"
    r"my (?:day|meetings|appointments|events)\b|"
    r"qu'est[- ]ce que j'ai|qu’est[- ]ce que j’ai|j'ai quoi|j’ai quoi|qu'est[- ]ce qu'il y a (?:dans|sur) mon|"
    r"(?:quel est |c'est quoi |lis[- ]moi |montre[- ]moi )?mon (?:agenda|planning|programme|emploi du temps|calendrier)|"
    r"(?:ai[- ]je|j'ai) (?:des|un|une) (?:rendez-vous|rdv|réunions?|reunions?|événements?|evenements?)|"
    r"mes (?:rendez-vous|réunions|reunions|événements|evenements)|suis[- ]je (?:libre|occupé|occupe))\b", re.I)


def _calendar(text, low, lang, ctx):
    m = CAL_ADD_RE.match(text.strip())
    if m and (CAL_TARGET_RE.search(text) or CAL_EVENT_WORDS.search(text)
              or re.match(r"^(?:please\s+)?(?:schedule|book|planifie|programme|réserve|reserve)\b", text.strip(), re.I)):
        return _calendar_add(text, m.group("rest"), lang, ctx)
    if CAL_READ_RE.search(text):
        return _calendar_read(text, lang, ctx)
    return None


BRIEF_RE = re.compile(
    r"^(?:(?:give me |read me )?(?:my |the |a )?(?:daily |morning )?brief(?:ing)?(?: me)?|brief me(?: on (?:my|the) day)?|"
    r"how(?:'s| is| does) my day(?: look(?:ing)?)?(?: today)?|what does my day look like(?: today)?|"
    r"good morning(?: sir)?|"
    r"(?:fais|fait)(?:[- ]moi)? (?:le|un) (?:point|briefing|résumé|resume)(?: de (?:la|ma) journée| du jour)?|"
    r"(?:le |mon |un )?(?:point|briefing|résumé|resume)(?: de (?:la|ma) journée| du jour)|(?:mon |le |un )?briefing|"
    r"comment se présente ma journée|comment se presente ma journee|bonjour)[\s,.!?]*(?:monsieur|sir|please|s'il te plaît|stp)?[\s.!?]*$",
    re.I)


def _briefing(text, low, lang, ctx):
    if not BRIEF_RE.match(text.strip()):
        return None
    return Result(ctx.briefing(lang), lang, ["briefing"])


def _event_title(rest: str) -> str:
    title = CAL_TARGET_RE.sub(" ", rest)
    title = SPAN_RE.sub(" ", title)
    title = DAY_RE.sub(" ", title)
    title = AT_RE.sub(" ", title)
    title = FOR_RE.sub(" ", title)
    title = re.sub(r"^\s*(?:an?|the|un|une|le|la|l'|que|that)\s+(?:(?:event|événement|evenement)\s*:?\s*)?", "",
                   title.strip(), flags=re.I)
    title = re.sub(r"\s+(?:on|at|le|à|a|for|pour)\s*$", "", title.strip(" ,.:;!?"), flags=re.I)
    title = re.sub(r"\s{2,}", " ", title).strip(" ,.:;!?-")
    return title[:1].upper() + title[1:] if title else ""


def _calendar_add(text, rest, lang, ctx):
    when = parse_when(text)
    title = _event_title(rest)
    if not title:
        return Result(t(lang, "What should I put in your calendar, sir?",
                        "Que dois-je inscrire dans votre agenda, monsieur ?"), lang)
    if not when:
        return Result(t(lang, f"When is “{title}”, sir? For example: “add {title} tomorrow at 15:00 to my calendar”.",
                        f"Quand a lieu « {title} », monsieur ? Par exemple : « ajoute {title} demain à 15h "
                        f"à mon agenda »."), lang)
    res = ctx.calendar_add(title, when["start"], when["end"], when["all_day"], lang)
    day = _day_words(when["start"], lang)
    at = "" if when["all_day"] else t(lang, f" at {when['start']:%H:%M}", f" à {when['start']:%H:%M}")
    if res.get("ok"):
        return Result(t(lang, f"Done, sir. “{title}” is in your calendar {day}{at}.",
                        f"C'est fait, monsieur. « {title} » est dans votre agenda {day}{at}."),
                      lang, [f"calendar {when['start']:%d/%m}" + ("" if when["all_day"] else f" {when['start']:%H:%M}")])
    if res.get("error") == "not_connected":
        if res.get("reminder"):
            return Result(t(lang, f"Google Calendar isn't connected yet, sir, so I've kept it as a reminder: "
                                  f"{title}, {day}{at}. Click Calendar on the dashboard to connect it.",
                            f"Google Agenda n'est pas encore connecté, monsieur, je l'ai donc gardé en rappel : "
                            f"{title}, {day}{at}. Cliquez sur Agenda dans le tableau de bord pour le connecter."),
                          lang, [f"reminder {when['start']:%H:%M}"])
        return Result(_calendar_error("not_connected", lang), lang)
    return Result(_calendar_error(res.get("error"), lang), lang)


def _day_words(d: datetime, lang: str) -> str:
    today = datetime.now().date()
    diff = (d.date() - today).days
    if diff == 0:
        return t(lang, "today", "aujourd'hui")
    if diff == 1:
        return t(lang, "tomorrow", "demain")
    if 1 < diff < 7:
        en = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][d.weekday()]
        fr = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"][d.weekday()]
        return t(lang, f"on {en}", fr)
    en_m = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
            "November", "December"][d.month - 1]
    fr_m = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre",
            "novembre", "décembre"][d.month - 1]
    return t(lang, f"on {d.day} {en_m}", f"le {d.day} {fr_m}")


def _calendar_error(code: str | None, lang: str) -> str:
    return {
        "not_connected": t(lang, "Google Calendar isn't connected yet, sir. Click Calendar on the dashboard to connect it.",
                           "Google Agenda n'est pas encore connecté, monsieur. Cliquez sur Agenda dans le tableau de bord."),
        "auth": t(lang, "Google asks me to sign in again, sir. Click Calendar on the dashboard.",
                  "Google me demande de me reconnecter, monsieur. Cliquez sur Agenda dans le tableau de bord."),
        "api_disabled": t(lang, "The Google Calendar API is switched off in your Google Cloud project, sir.",
                          "L'API Google Agenda est désactivée dans votre projet Google Cloud, monsieur."),
        "offline": t(lang, "I can't reach Google right now, sir.", "Je n'arrive pas à joindre Google, monsieur."),
    }.get(code or "", t(lang, "Google Calendar refused that, sir.", "Google Agenda a refusé, monsieur."))


def _calendar_read(text, lang, ctx):
    day, span, _ = parse_day(text)
    now = datetime.now()
    if span == "week":
        start, end = day, day + timedelta(days=7)
    elif day:
        start, end = day, day + timedelta(days=1)
    else:
        start, end = now, now.replace(hour=0, minute=0, second=0, microsecond=0) + timedelta(days=1)
    if not span and start.date() == now.date():
        start = now                      # today: what's left (Google also returns what is going on now)
    res = ctx.calendar_events(start, end)
    if not res.get("ok"):
        return Result(_calendar_error(res.get("error"), lang), lang)
    evs = res.get("events") or []
    when = (t(lang, "this week", "cette semaine") if span == "week" else
            _day_words(start, lang) if day else t(lang, "for the rest of today", "pour le reste de la journée"))
    local = res.get("source") == "local"
    what = t(lang, "reminders", "rappels") if local else t(lang, "events", "rendez-vous")
    if not evs:
        reply = t(lang, f"Nothing in your calendar {when}, sir. You're free.",
                  f"Rien dans votre agenda {when}, monsieur. Vous êtes libre.")
    else:
        items = [_event_words(e, lang, show_day=span == "week") for e in evs[:6]]
        joined = items[0] if len(items) == 1 else ", ".join(items[:-1]) + t(lang, " and ", " et ") + items[-1]
        n = len(evs)
        head = t(lang, f"You have {n} {what if n > 1 else what[:-1]} {when}, sir: ",
                 f"Vous avez {n} {what if n > 1 else what[:-1]} {when}, monsieur : ")
        reply = head + joined + "."
        if n > 6:
            reply += t(lang, f" And {n - 6} more.", f" Et {n - 6} de plus.")
    if local:
        reply += t(lang, " (Google Calendar isn't connected: these are my own reminders.)",
                   " (Google Agenda n'est pas connecté : ce sont mes rappels.)")
    return Result(reply, lang, ["calendar read"])


def _event_words(e: dict, lang: str, show_day: bool) -> str:
    d = datetime.fromtimestamp(e["start"])
    day = f"{_day_words(d, lang)} " if show_day else ""
    if e.get("all_day"):
        return f"{e['title']} " + t(lang, f"({day}all day)", f"({day}toute la journée)")
    return f"{e['title']} " + t(lang, f"{day}at {d:%H:%M}", f"{day}à {d:%H:%M}")


PHONE = r"(?:my |the )?(?:phone|mobile|cell(?:phone)?|telegram)"
PHONE_FR = r"(?:mon |le )?(?:téléphone|telephone|portable|mobile|tel|tél|telegram)"
SEND_PHONE_RES = [
    re.compile(rf"^(?:please\s+)?(?:send|text|message|forward)\s+(?:it\s+|that\s+|this\s+)?(?:to|on)\s+{PHONE}"
               r"(?:\s*[:,]\s*|\s+(?:saying|that)\s+|\s+)?(?P<t>.*)$", re.I),
    re.compile(rf"^(?:please\s+)?(?:send|text|forward)\s+(?:me\s+)?(?P<t>.+?)\s+(?:to|on)\s+{PHONE}[ .!]*$", re.I),
    re.compile(r"^(?:please\s+)?text me\s*[:,]?\s*(?P<t>.+)$", re.I),
    re.compile(rf"^envoie(?:-moi|[- ]le|[- ]la| ça| ca| cela)?\s+(?:un message\s+|un texto\s+)?sur\s+{PHONE_FR}"
               r"(?:\s*[:,]\s*|\s+(?:que|disant)\s+|\s+)?(?P<t>.*)$", re.I),
    re.compile(rf"^envoie(?:-moi)?\s+(?P<t>.+?)\s+sur\s+{PHONE_FR}[ .!]*$", re.I),
]
_THAT = {"", "it", "that", "this", "me that", "me it", "the answer", "ça", "ca", "le", "la", "cela", "ceci",
         "la réponse", "la reponse", "-le", "-la", "moi ça", "moi ca"}
RING_RE = re.compile(
    rf"^(?:please\s+)?(?:find|ring|call|locate|where(?:'s| is))\s+{PHONE}\b|^call me\b|"
    rf"\b(?:fais|faire) sonner {PHONE_FR}\b|\b(?:trouve|retrouve|localise)(?:[- ]moi)? {PHONE_FR}\b|"
    rf"\boù est {PHONE_FR}\b|\bou est {PHONE_FR}\b|^appelle(?:[- ]moi)?(?: sur)? {PHONE_FR}\b|^appelle[- ]moi[ .!]*$", re.I)


def _phone(text, low, lang, ctx):
    s = text.strip()
    if RING_RE.search(s):
        res = ctx.phone_ring()
        if not res.get("ok"):
            return Result(_phone_error(res.get("error"), lang), lang)
        call = re.search(r"\b(?:call|appelle)", low)
        return Result(t(lang, ("I can't place phone calls, sir, but I've" if call else "I've") +
                        " sent three alerts to your phone. Telegram should make it ring.",
                        ("Je ne peux pas passer d'appels, monsieur, mais " if call else "") +
                        ("j'ai" if call else "J'ai") + " envoyé trois alertes sur votre téléphone" +
                        ("" if call else ", monsieur") +
                        ". Telegram devrait le faire sonner."),
                      lang, ["phone alert"])
    for rx in SEND_PHONE_RES:
        m = rx.match(s)
        if not m:
            continue
        body = (m.group("t") or "").strip(" .!")
        if body.lower() in _THAT:
            body = ctx.last_reply() or ""
        res = ctx.phone_send(body)
        if res.get("error") == "empty":
            return Result(t(lang, "What should I send to your phone, sir?",
                            "Que dois-je envoyer sur votre téléphone, monsieur ?"), lang)
        if not res.get("ok"):
            return Result(_phone_error(res.get("error"), lang), lang)
        return Result(t(lang, "Sent to your phone, sir.", "C'est envoyé sur votre téléphone, monsieur."),
                      lang, ["sent to phone"])
    return None


def _phone_error(code: str | None, lang: str) -> str:
    if code == "not_connected":
        return t(lang, "Your phone isn't connected yet, sir. Click Phone at the top of the dashboard to link it "
                       "with Telegram.",
                 "Votre téléphone n'est pas encore connecté, monsieur. Cliquez sur Téléphone en haut du tableau de "
                 "bord pour le relier à Telegram.")
    return t(lang, "I couldn't reach your phone, sir. Telegram didn't answer.",
             "Je n'ai pas pu joindre votre téléphone, monsieur. Telegram ne répond pas.")


SEARCH_RE = re.compile(
    r"^(?:search(?:\s+(?:the web|the internet|online|on the internet|on google))?(?:\s+for)?|google|look up|"
    r"find out(?:\s+about)?|check online|"
    r"cherche(?:\s+sur\s+(?:internet|le web|google))?|recherche(?:\s+sur\s+(?:internet|le web|google))?|"
    r"trouve(?:[- ]moi)?\s+sur\s+internet|renseigne[- ]toi\s+sur|regarde\s+sur\s+internet)\s+(.+)$", re.I)
NEWS_ABOUT_RE = re.compile(
    r"^(?:what(?:'s| is| are) the (?:latest )?news (?:about|on|from|in)|any news (?:about|on|from)|"
    r"(?:the )?latest (?:news )?(?:about|on)|news (?:about|on|from)|"
    r"(?:quelles sont |donne[- ]moi )?les (?:dernières |dernieres )?(?:nouvelles|actualités|actualites|actus|infos) "
    r"(?:de|du|des|d'|sur|concernant|à propos de)|quoi de neuf (?:sur|avec|chez|à|au))\s*(.+)$", re.I)
NEWS_BARE_RE = re.compile(
    r"^(?:what(?:'s| is) the news|(?:the |today's )?news|(?:the )?headlines|what's new(?: in the world)?|"
    r"(?:quelles sont )?les (?:dernières |dernieres )?(?:nouvelles|actualités|actualites|actus|infos)(?: du jour)?|"
    r"quoi de neuf(?: dans le monde)?|les infos)[ ?.!]*$", re.I)
LIVE_RE = re.compile(
    r"\b(?:score|who won|who is winning|qui a gagné|qui a gagne|qui gagne|résultat du match|resultat du match|"
    r"price of|prix (?:du|de la|de l'|des|d')|combien (?:coûte|coute|vaut)|how much (?:is|does|are|do)|exchange rate|"
    r"taux de change|cours (?:du|de l'|de la|des)|stock price|latest|news|actualités?|actualites?|"
    r"dernières nouvelles|dernieres nouvelles|release date|date de sortie)\b", re.I)
QUESTION_RE = re.compile(
    r"(?:\?\s*$)|^(?:what|who|when|where|which|how|is|are|did|does|do|quel|quelle|quels|quelles|qui|quand|où|ou|"
    r"combien|est-ce|c'est quoi|comment)\b", re.I)
RESULTS_RE = re.compile(
    r"^(?:(?:open|show)(?: me)? (?:the |those )?(?:search )?(?:results|sources?|links?)|more details|"
    r"(?:ouvre|montre)(?:[- ]moi)? (?:les |la )?(?:résultats|resultats|sources?|liens?)|plus de détails|plus de details)[ .!]*$",
    re.I)


def _search(text, low, lang, ctx):
    q = None
    m = SEARCH_RE.match(text)
    if m:
        q = m.group(1).strip(" ?.!")
    else:
        m = NEWS_ABOUT_RE.match(text.strip(" ?.!"))
        if m and m.group(1).strip():
            q = t(lang, f"latest news {m.group(1).strip()}", f"actualités {m.group(1).strip()}")
        elif NEWS_BARE_RE.match(text.strip()):
            q = t(lang, "today's top news", "actualités du jour")
    if not q:
        return None
    return _start_search(q, lang, ctx)


def _live(text, low, lang, ctx):
    """Questions only the internet can answer ("who won Raja's match?", "prix du bitcoin ?") -> search."""
    if not (LIVE_RE.search(text) and QUESTION_RE.search(text.strip())):
        return None
    if re.search(r"\b(?:calendar|agenda|reminder|rappel|timer|minuteur|objective|objectif)\b", low):
        return None
    if re.search(r"\d\s*(?:[-+*/x×]|plus|minus|times|fois|moins|divided|divisé)\s*\d", low):
        return None   # arithmetic: the brain does that instantly
    return _start_search(text.strip(" ?.!"), lang, ctx)


def _start_search(q: str, lang: str, ctx) -> Result:
    res = ctx.web_search(q, lang)
    if not res.get("ok"):
        # search switched off (or not installed): the old way, in the browser
        ctx.open_url("https://duckduckgo.com/?q=" + quote_plus(q))
        ctx.log("search", q)
        return Result(t(lang, f"Here are the results for {q}, sir.", f"Voici les résultats pour « {q} », monsieur."),
                      lang, ["opened web search"])
    return Result(t(lang, "One moment, sir. I'm looking it up.", "Un instant, monsieur, je me renseigne."),
                  lang, ["searching the web"])


def _results(text, low, lang, ctx):
    if not RESULTS_RE.match(low.strip()):
        return None
    url = ctx.open_last_search()
    if not url:
        return Result(t(lang, "I haven't searched anything yet, sir.", "Je n'ai encore rien cherché, monsieur."), lang)
    return Result(t(lang, "Here are the results, sir.", "Voici les résultats, monsieur."), lang, ["opened results"],
                  silent=True)


WEATHER_RE = re.compile(
    r"\b(?:weather|météo|meteo|temperature|température|forecast|prévisions?|previsions?|quel temps|"
    r"il (?:va )?fai(?:t|re) (?:chaud|froid|beau|combien)|is it (?:hot|cold|raining)|will it rain|rain(?:ing)? (?:today|tomorrow)|"
    r"(?:va-t-il|est-ce qu'il va|il va) pleuvoir|il pleut|umbrella|parapluie)\b", re.I)
_NOT_PLACE = {"ce", "cette", "the", "this", "today", "tomorrow", "tonight", "demain", "aujourd'hui", "moment",
              "ce soir", "now", "maintenant", "la", "le", "my", "ma", "mon", "dehors", "outside"}
_TIME_TAIL = re.compile(r"\s+(?:today|tomorrow|tonight|now|right now|this (?:morning|evening|week)|demain|"
                        r"aujourd'hui|ce soir|maintenant|en ce moment|cette semaine)$", re.I)


def parse_place(text: str) -> str | None:
    m = re.search(r"\b(?:in|at|for|à|a|au|en|sur|pour|de)\s+([^\s?.!,;]+(?:[ -][^\s?.!,;]+){0,2})", text, re.I)
    if not m:
        return None
    place = _TIME_TAIL.sub("", m.group(1).strip()).strip()
    place = _TIME_TAIL.sub("", place).strip()
    first = place.split()[0].lower() if place else ""
    if not place or first in _NOT_PLACE or place.lower() in _NOT_PLACE:
        return None
    return place


def _weather(text, low, lang, ctx):
    if not WEATHER_RE.search(text) or len(text.split()) > 16:
        return None
    if re.match(r"^(?:search|cherche|recherche|google|look up)\b", low):
        return None
    place = parse_place(text)
    tomorrow = bool(re.search(r"\b(?:tomorrow|demain)\b", low))
    res = ctx.weather(place, lang)
    if not res.get("ok"):
        if res.get("error") == "not_found":
            return Result(t(lang, f"I couldn't find a place called {place}, sir.",
                            f"Je ne trouve pas de lieu appelé {place}, monsieur."), lang)
        return Result(t(lang, "The weather isn't available right now, sir. I may be offline.",
                        "La météo n'est pas disponible pour le moment, monsieur. Je suis peut-être hors ligne."), lang)
    parts = [_weather_line(c, lang, tomorrow) for c in res["cities"]]
    reply = " ".join(parts)
    reply = reply[:-1] + t(lang, ", sir.", ", monsieur.") if reply.endswith(".") else reply
    return Result(reply, lang, ["weather"])


def _weather_line(c: dict, lang: str, tomorrow: bool) -> str:
    name = c["name"]
    if tomorrow:
        desc = (c.get("tomorrow_fr") if lang == "fr" else c.get("tomorrow_en")) or ""
        desc = f"{desc.lower()}, " if desc and desc != "—" else ""
        return t(lang, f"Tomorrow in {name}: {desc}{c['tomorrow_min']} to {c['tomorrow_max']} degrees.",
                 f"Demain à {name} : {desc}de {c['tomorrow_min']} à {c['tomorrow_max']} degrés.")
    desc = (c.get("desc_fr") if lang == "fr" else c.get("desc_en")) or ""
    return t(lang, f"In {name} it's {c['temp']} degrees, {desc.lower()}.",
             f"À {name}, il fait {c['temp']} degrés, {desc.lower()}.")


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
    actions = [f"launched {opened}"]
    # "ouvre Spotify et mets ma playlist Focus", "open Spotify and play Daft Punk"
    p = parse_play(extra) if extra else None
    if p is None and extra and re.search(r"playlist|album|song|chanson|titre|morceau", extra, re.I):
        p = parse_play("play " + extra)
    if p:
        music = _music_result(ctx.play_music(p["query"], p["kind"], p["by"], p["mine"]), p, lang)
        return Result(music.reply, lang, actions + music.actions)
    return Result(reply, lang, actions)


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
