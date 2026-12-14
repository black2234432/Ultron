"""Live weather from Open-Meteo (free, no account, no API key)."""
from __future__ import annotations

import json
import threading
import time
import urllib.parse
import urllib.request

WMO = {  # code: (english, french)
    0: ("Clear sky", "Ciel dégagé"), 1: ("Mainly clear", "Plutôt dégagé"),
    2: ("Partly cloudy", "Partiellement nuageux"), 3: ("Overcast", "Couvert"),
    45: ("Fog", "Brouillard"), 48: ("Fog", "Brouillard"),
    51: ("Light drizzle", "Bruine légère"), 53: ("Drizzle", "Bruine"), 55: ("Heavy drizzle", "Forte bruine"),
    61: ("Light rain", "Pluie légère"), 63: ("Rain", "Pluie"), 65: ("Heavy rain", "Forte pluie"),
    66: ("Freezing rain", "Pluie verglaçante"), 67: ("Freezing rain", "Pluie verglaçante"),
    71: ("Light snow", "Neige légère"), 73: ("Snow", "Neige"), 75: ("Heavy snow", "Forte neige"),
    80: ("Rain showers", "Averses"), 81: ("Rain showers", "Averses"), 82: ("Violent showers", "Fortes averses"),
    95: ("Thunderstorm", "Orage"), 96: ("Thunderstorm", "Orage"), 99: ("Thunderstorm", "Orage"),
}

API = "https://api.open-meteo.com/v1/forecast"
GEO = "https://geocoding-api.open-meteo.com/v1/search"


class Weather:
    def __init__(self, cities: list[dict], refresh_minutes: int = 15):
        self.cities = cities
        self.refresh = refresh_minutes * 60
        self.data: list[dict] = []
        self.updated = 0.0
        self.error: str | None = None

    def start(self) -> None:
        threading.Thread(target=self._loop, daemon=True, name="weather").start()

    def _loop(self) -> None:
        while True:
            self.update()
            time.sleep(self.refresh if not self.error else 120)

    def update(self) -> None:
        results = []
        try:
            for c in self.cities:
                results.append(self.fetch(c))
            self.data, self.updated, self.error = results, time.time(), None
        except Exception as exc:  # noqa: BLE001 - offline is normal sometimes
            self.error = str(exc)

    def fetch(self, c: dict) -> dict:
        """Current weather + tomorrow for one place {"name", "lat", "lon"}."""
        q = urllib.parse.urlencode({
            "latitude": c["lat"], "longitude": c["lon"],
            "current": "temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m",
            "daily": "temperature_2m_max,temperature_2m_min,weather_code",
            "forecast_days": 2, "timezone": "auto",
        })
        with urllib.request.urlopen(f"{API}?{q}", timeout=8) as r:
            d = json.load(r)
        cur, daily = d["current"], d["daily"]
        code = int(cur.get("weather_code", 0))
        tcode = int((daily.get("weather_code") or [0, code])[1])
        return {
            "name": c["name"],
            "temp": round(cur["temperature_2m"]),
            "humidity": cur.get("relative_humidity_2m"),
            "wind": round(cur.get("wind_speed_10m", 0)),
            "code": code,
            "desc_en": WMO.get(code, ("—", "—"))[0],
            "desc_fr": WMO.get(code, ("—", "—"))[1],
            "tomorrow_min": round(daily["temperature_2m_min"][1]),
            "tomorrow_max": round(daily["temperature_2m_max"][1]),
            "tomorrow_en": WMO.get(tcode, ("—", "—"))[0],
            "tomorrow_fr": WMO.get(tcode, ("—", "—"))[1],
        }

    def lookup(self, place: str, lang: str = "en") -> dict | None:
        """Weather for any town ("Paris", "Marrakech"): find it with Open-Meteo's geocoder, then fetch."""
        known = self.find(place)
        if known:
            return known
        q = urllib.parse.urlencode({"name": place.strip(), "count": 1, "language": lang, "format": "json"})
        with urllib.request.urlopen(f"{GEO}?{q}", timeout=6) as r:
            hits = (json.load(r) or {}).get("results") or []
        if not hits:
            return None
        h = hits[0]
        return self.fetch({"name": h.get("name", place), "lat": h["latitude"], "lon": h["longitude"]})

    def find(self, place: str) -> dict | None:
        for c in self.data:
            if _plain(c["name"]) == _plain(place):
                return c
        return None

    def snapshot(self) -> dict:
        return {"cities": self.data, "updated": self.updated, "error": self.error}


def _plain(s: str) -> str:
    import unicodedata  # noqa: PLC0415
    return unicodedata.normalize("NFKD", s or "").encode("ascii", "ignore").decode().lower().strip()
