"""Local SQLite storage for Ultron: chat, objectives, reminders, memory, settings.

Everything lives in one file (data/ultron.db) on the owner's laptop.
"""
from __future__ import annotations

import json
import sqlite3
import threading
import time
from datetime import date
from pathlib import Path

SCHEMA = """
CREATE TABLE IF NOT EXISTS messages (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    role    TEXT NOT NULL,          -- 'user' | 'ultron'
    text    TEXT NOT NULL,
    source  TEXT DEFAULT 'typed',   -- 'typed' | 'voice' | 'system'
    action  TEXT,                   -- short description of what Ultron did
    lang    TEXT DEFAULT 'en',
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS objectives (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    text    TEXT NOT NULL,
    done    INTEGER DEFAULT 0,
    day     TEXT NOT NULL,          -- YYYY-MM-DD
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS reminders (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    text    TEXT NOT NULL,
    due     REAL NOT NULL,          -- unix time
    fired   INTEGER DEFAULT 0,
    lang    TEXT DEFAULT 'en',
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS memory (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    fact    TEXT NOT NULL,
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS activity (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    kind    TEXT NOT NULL,          -- 'app' | 'search' | 'system' | 'phone' | 'security'
    text    TEXT NOT NULL,
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS searches (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    query   TEXT NOT NULL,
    lang    TEXT DEFAULT 'en',
    status  TEXT DEFAULT 'searching', -- 'searching' | 'reading' | 'done' | 'error'
    answer  TEXT,
    sources TEXT,                     -- JSON list of {title, url, source, date}
    ts      REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
    key     TEXT PRIMARY KEY,
    value   TEXT
);
"""


class Storage:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        self._db = sqlite3.connect(str(path), check_same_thread=False)
        self._db.row_factory = sqlite3.Row
        self._lock = threading.Lock()
        with self._lock:
            self._db.executescript(SCHEMA)
            self._db.commit()

    # -- helpers ---------------------------------------------------------
    def _exec(self, sql: str, args: tuple = ()) -> sqlite3.Cursor:
        with self._lock:
            cur = self._db.execute(sql, args)
            self._db.commit()
            return cur

    def _all(self, sql: str, args: tuple = ()) -> list[dict]:
        with self._lock:
            return [dict(r) for r in self._db.execute(sql, args).fetchall()]

    # -- settings --------------------------------------------------------
    def get_setting(self, key: str, default: str | None = None) -> str | None:
        rows = self._all("SELECT value FROM settings WHERE key=?", (key,))
        return rows[0]["value"] if rows else default

    def set_setting(self, key: str, value: str) -> None:
        self._exec(
            "INSERT INTO settings(key, value) VALUES(?, ?) "
            "ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (key, value),
        )

    # -- messages --------------------------------------------------------
    def add_message(self, role: str, text: str, source: str = "typed",
                    action: str | None = None, lang: str = "en") -> int:
        cur = self._exec(
            "INSERT INTO messages(role, text, source, action, lang, ts) VALUES(?,?,?,?,?,?)",
            (role, text, source, action, lang, time.time()),
        )
        return cur.lastrowid

    def messages_after(self, after_id: int, limit: int = 60) -> list[dict]:
        rows = self._all(
            "SELECT * FROM messages WHERE id > ? ORDER BY id DESC LIMIT ?",
            (after_id, limit),
        )
        return list(reversed(rows))

    def recent_dialogue(self, n: int = 6) -> list[dict]:
        rows = self._all(
            "SELECT role, text FROM messages WHERE source != 'system' ORDER BY id DESC LIMIT ?",
            (n,),
        )
        return list(reversed(rows))

    # -- objectives ------------------------------------------------------
    def add_objective(self, text: str) -> int:
        cur = self._exec(
            "INSERT INTO objectives(text, day, ts) VALUES(?,?,?)",
            (text.strip(), date.today().isoformat(), time.time()),
        )
        return cur.lastrowid

    def objectives_today(self) -> list[dict]:
        # Unfinished objectives carry over from previous days.
        return self._all(
            "SELECT id, text, done FROM objectives WHERE day = ? OR done = 0 ORDER BY id",
            (date.today().isoformat(),),
        )

    def toggle_objective(self, obj_id: int) -> None:
        self._exec(
            "UPDATE objectives SET done = 1 - done, day = ? WHERE id = ?",
            (date.today().isoformat(), obj_id),
        )

    def delete_objective(self, obj_id: int) -> None:
        self._exec("DELETE FROM objectives WHERE id = ?", (obj_id,))

    # -- reminders -------------------------------------------------------
    def add_reminder(self, text: str, due: float, lang: str = "en") -> int:
        cur = self._exec(
            "INSERT INTO reminders(text, due, lang, ts) VALUES(?,?,?,?)",
            (text.strip(), due, lang, time.time()),
        )
        return cur.lastrowid

    def upcoming_reminders(self, limit: int = 8) -> list[dict]:
        return self._all(
            "SELECT id, text, due FROM reminders WHERE fired = 0 ORDER BY due LIMIT ?",
            (limit,),
        )

    def pop_due_reminders(self) -> list[dict]:
        now = time.time()
        rows = self._all(
            "SELECT id, text, due, lang FROM reminders WHERE fired = 0 AND due <= ?",
            (now,),
        )
        for r in rows:
            self._exec("UPDATE reminders SET fired = 1 WHERE id = ?", (r["id"],))
        return rows

    def reminders_between(self, start: float, end: float) -> list[dict]:
        return self._all(
            "SELECT id, text, due FROM reminders WHERE fired = 0 AND due >= ? AND due < ? ORDER BY due",
            (start, end),
        )

    def last_reply(self) -> str | None:
        """Ultron's latest message (search answers included)."""
        rows = self._all("SELECT text FROM messages WHERE role = 'ultron' ORDER BY id DESC LIMIT 1")
        return rows[0]["text"] if rows else None

    def delete_reminder(self, rem_id: int) -> None:
        self._exec("DELETE FROM reminders WHERE id = ?", (rem_id,))

    # -- memory ----------------------------------------------------------
    def remember(self, fact: str) -> int:
        cur = self._exec("INSERT INTO memory(fact, ts) VALUES(?,?)", (fact.strip(), time.time()))
        return cur.lastrowid

    def memories(self, limit: int = 30) -> list[str]:
        rows = self._all("SELECT fact FROM memory ORDER BY id DESC LIMIT ?", (limit,))
        return [r["fact"] for r in rows]

    def memory_count(self) -> int:
        return self._all("SELECT COUNT(*) AS n FROM memory")[0]["n"]

    # -- activity log ----------------------------------------------------
    def log(self, kind: str, text: str) -> None:
        self._exec("INSERT INTO activity(kind, text, ts) VALUES(?,?,?)", (kind, text, time.time()))

    def recent_activity(self, kinds: tuple[str, ...], limit: int = 6) -> list[dict]:
        marks = ",".join("?" * len(kinds))
        return self._all(
            f"SELECT kind, text, ts FROM activity WHERE kind IN ({marks}) ORDER BY id DESC LIMIT ?",
            (*kinds, limit),
        )

    # -- web searches (step 7) -------------------------------------------
    def add_search(self, query: str, lang: str = "en") -> int:
        cur = self._exec("INSERT INTO searches(query, lang, status, ts) VALUES(?,?,?,?)",
                         (query, lang, "searching", time.time()))
        return cur.lastrowid

    def update_search(self, sid: int, status: str, answer: str | None = None,
                      sources: list[dict] | None = None) -> None:
        self._exec("UPDATE searches SET status=?, answer=COALESCE(?, answer), sources=COALESCE(?, sources) WHERE id=?",
                   (status, answer, json.dumps(sources, ensure_ascii=False) if sources is not None else None, sid))

    def recent_searches(self, limit: int = 4) -> list[dict]:
        rows = self._all("SELECT id, query, lang, status, answer, sources, ts FROM searches ORDER BY id DESC LIMIT ?",
                         (limit,))
        for r in rows:
            r["text"] = r["query"]  # the dashboard list shows "text"
            try:
                r["sources"] = json.loads(r["sources"]) if r["sources"] else []
            except ValueError:
                r["sources"] = []
        return rows
