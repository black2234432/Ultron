"""Tiny helpers for Ultron's two languages (English / French)."""
from __future__ import annotations

import re

_FR_WORDS = re.compile(
    r"\b(le|la|les|un|une|des|du|mets|mettre|ouvre|ouvrir|lance|minuteur|rappelle|ajoute|"
    r"cherche|recherche|souviens|retiens|verrouille|bonjour|bonsoir|salut|merci|quoi|"
    r"est-ce|c'est|qu'est|pour|moi|toi|dans|avec|quel|quelle|comment|pourquoi|aujourd'hui|"
    r"demain|météo|heure|objectif|tâche|s'il|stp|svp|je|tu|nous|vous|mon|ma|mes|"
    r"joue|jouer|ferme|fermer|quitte|quitter|chanson|chansons|musique|suivant|suivante|titre|morceau|"
    r"baisse|monte|coupe|reprends|passe|sourdine|capture|ordinateur|ordi|plus|moins|fort)\b",
    re.IGNORECASE,
)
_FR_CHARS = re.compile(r"[éèêàâçùûôîœ]", re.IGNORECASE)


def detect_lang(text: str) -> str:
    """Return 'fr' if the text looks French, else 'en'."""
    if _FR_CHARS.search(text) or len(_FR_WORDS.findall(text)) >= 1:
        return "fr"
    return "en"


def t(lang: str, en: str, fr: str) -> str:
    return fr if lang == "fr" else en


def fmt_duration(seconds: float, lang: str) -> str:
    seconds = int(round(seconds))
    h, rem = divmod(seconds, 3600)
    m, s = divmod(rem, 60)
    parts = []
    if h:
        parts.append(f"{h} " + t(lang, "hour" if h == 1 else "hours", "heure" if h == 1 else "heures"))
    if m:
        parts.append(f"{m} " + t(lang, "minute" if m == 1 else "minutes", "minute" if m == 1 else "minutes"))
    if s and not h:
        parts.append(f"{s} " + t(lang, "second" if s == 1 else "seconds", "seconde" if s == 1 else "secondes"))
    return t(lang, " and ", " et ").join(parts) if parts else t(lang, "0 seconds", "0 seconde")
