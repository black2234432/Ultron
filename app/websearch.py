"""Web search (step 7): free, no account, no API key.

Ultron searches with the `ddgs` library (DuckDuckGo first, with Bing, Brave,
Wikipedia… as automatic fallbacks), keeps the best few snippets, and the local
brain turns them into a short spoken answer. Only snippets are used, not whole
pages: that keeps the answer under half a minute on a laptop CPU.
"""
from __future__ import annotations

import re
from datetime import datetime
from urllib.parse import urlparse

NEWS_RE = re.compile(
    r"\b(news|latest|headlines?|breaking|today|tonight|yesterday|this (?:week|morning|evening)|score|who won|"
    r"result of the (?:match|game)|actualités?|actus?|nouvelles|dernières?|derniere|aujourd'hui|ce soir|hier|"
    r"cette semaine|ce matin|qui a gagné|résultat du match|resultat du match)\b", re.I)


class SearchError(Exception):
    """code: offline | no_results | missing"""

    def __init__(self, code: str, detail: str = ""):
        super().__init__(detail or code)
        self.code = code


def _ddgs_search(kind: str, query: str, region: str, max_results: int, timelimit: str | None, timeout: int):
    from ddgs import DDGS  # noqa: PLC0415  (imported lazily: only when you search)
    with DDGS(timeout=timeout) as d:
        fn = d.news if kind == "news" else d.text
        kw = {"region": region, "max_results": max_results, "safesearch": "moderate"}
        if timelimit:
            kw["timelimit"] = timelimit
        return fn(query, **kw)


def domain(url: str) -> str:
    host = urlparse(url or "").netloc.lower()
    return host[4:] if host.startswith("www.") else host


def clean(text: str, limit: int = 320) -> str:
    text = re.sub(r"\s+", " ", (text or "")).strip()
    if len(text) > limit:
        cut = text[:limit].rsplit(" ", 1)[0]
        text = cut.rstrip(",;:") + "…"
    return text


class WebSearch:
    def __init__(self, cfg: dict | None = None, searcher=None):
        cfg = cfg or {}
        self.enabled = cfg.get("enabled", True)
        self.max_results = int(cfg.get("results", 5))
        self.timeout = int(cfg.get("timeout", 6))
        self._search = searcher or _ddgs_search   # (kind, query, region, max_results, timelimit, timeout) -> list

    @staticmethod
    def region(lang: str) -> str:
        return "fr-fr" if lang == "fr" else "us-en"

    @staticmethod
    def wants_news(query: str) -> bool:
        return bool(NEWS_RE.search(query))

    def search(self, query: str, lang: str = "en") -> dict:
        """-> {"query", "news": bool, "results": [{"title", "url", "snippet", "source", "date"}]}"""
        if not self.enabled:
            raise SearchError("disabled")
        query = query.strip()
        news = self.wants_news(query)
        found: list[dict] = []
        errors: list[Exception] = []
        kinds = ["news", "text"] if news else ["text"]
        for kind in kinds:
            try:
                raw = self._search(kind, query, self.region(lang), self.max_results,
                                   "w" if kind == "news" else None, self.timeout) or []
            except ImportError as exc:
                raise SearchError("missing", str(exc)) from exc
            except Exception as exc:  # noqa: BLE001  (network, rate limit, no results)
                errors.append(exc)
                continue
            for r in raw:
                url = r.get("url") or r.get("href") or ""
                snippet = clean(r.get("body") or r.get("excerpt") or "")
                if not url or not snippet:
                    continue
                found.append({
                    "title": clean(r.get("title") or "", 120), "url": url, "snippet": snippet,
                    "source": r.get("source") or domain(url), "date": (r.get("date") or "")[:10],
                })
        seen, results = set(), []
        for r in found:
            key = r["url"].split("#")[0].rstrip("/")
            if key in seen:
                continue
            seen.add(key)
            results.append(r)
        results = results[: self.max_results + 1]
        if not results:
            if errors and not any("no results" in str(e).lower() for e in errors):
                raise SearchError("offline", str(errors[-1]))
            raise SearchError("no_results")
        return {"query": query, "news": news, "results": results}

    @staticmethod
    def context(results: list[dict], limit_chars: int = 1800) -> str:
        """The snippets as the brain will read them: numbered, short."""
        lines, total = [], 0
        for i, r in enumerate(results, 1):
            date = f" ({r['date']})" if r.get("date") else ""
            line = f"[{i}] {r['title']} — {r['snippet']} [{r['source']}{date}]"
            if total + len(line) > limit_chars and lines:
                break
            lines.append(line)
            total += len(line)
        return "\n".join(lines)


def fallback_answer(query: str, results: list[dict], lang: str) -> str:
    """No brain: read the best snippet, politely."""
    best = results[0]
    first = re.split(r"(?<=[.!?])\s+", best["snippet"])[0].rstrip("…")
    if lang == "fr":
        return f"Voici ce que j'ai trouvé, monsieur, selon {best['source']} : {first}"
    return f"Here's what I found, sir, according to {best['source']}: {first}"


def tidy_answer(text: str) -> str:
    """Make the brain's answer good to hear: no [1] marks, links or markdown."""
    text = re.sub(r"\s*\[\d+(?:\s*,\s*\d+)*\]", "", text or "")
    text = re.sub(r"https?://\S+", "", text)
    text = re.sub(r"[*_#`>]+", "", text)
    return re.sub(r"\s+", " ", text).strip()


def today_line() -> str:
    return datetime.now().strftime("%A %d %B %Y")
