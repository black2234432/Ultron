//! Local SQLite storage: the same data\ultron.db (same tables) as the Python version.
use anyhow::Result;
use chrono::Local;
use parking_lot::Mutex;
use rusqlite::{params, params_from_iter, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::Path;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY AUTOINCREMENT, role TEXT NOT NULL, text TEXT NOT NULL,
    source TEXT DEFAULT 'typed', action TEXT, lang TEXT DEFAULT 'en', ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS objectives (id INTEGER PRIMARY KEY AUTOINCREMENT, text TEXT NOT NULL, done INTEGER DEFAULT 0,
    day TEXT NOT NULL, ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS reminders (id INTEGER PRIMARY KEY AUTOINCREMENT, text TEXT NOT NULL, due REAL NOT NULL,
    fired INTEGER DEFAULT 0, lang TEXT DEFAULT 'en', ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS memory (id INTEGER PRIMARY KEY AUTOINCREMENT, fact TEXT NOT NULL, ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS activity (id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, text TEXT NOT NULL, ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS searches (id INTEGER PRIMARY KEY AUTOINCREMENT, query TEXT NOT NULL, lang TEXT DEFAULT 'en',
    status TEXT DEFAULT 'searching', answer TEXT, sources TEXT, ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT);
";

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub struct Storage {
    pub(crate) db: Mutex<Connection>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        // (with the journal beside it, what he notes needn't wait for the disk; a crash or a power cut never breaks it)
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn exec(&self, sql: &str, args: impl rusqlite::Params) -> i64 {
        let db = self.db.lock();
        match db.execute(sql, args) {
            Ok(_) => db.last_insert_rowid(),
            Err(e) => {
                eprintln!("[storage] {e}");
                0
            }
        }
    }

    /// Rows as JSON objects (column name -> value), like the Python dict rows.
    fn all(&self, sql: &str, args: Vec<Sql>) -> Vec<Value> {
        let db = self.db.lock();
        let run = || -> rusqlite::Result<Vec<Value>> {
            let mut st = db.prepare(sql)?;
            let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
            let rows = st.query_map(params_from_iter(args.iter()), |r| {
                let mut m = Map::new();
                for (i, n) in names.iter().enumerate() {
                    let v = match r.get_ref(i)? {
                        rusqlite::types::ValueRef::Null => Value::Null,
                        rusqlite::types::ValueRef::Integer(x) => json!(x),
                        rusqlite::types::ValueRef::Real(x) => json!(x),
                        rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                        rusqlite::types::ValueRef::Blob(_) => Value::Null,
                    };
                    m.insert(n.clone(), v);
                }
                Ok(Value::Object(m))
            })?;
            rows.collect()
        };
        run().unwrap_or_else(|e| {
            eprintln!("[storage] {e}");
            vec![]
        })
    }

    // -- settings
    pub fn get_setting(&self, key: &str) -> Option<String> {
        let db = self.db.lock();
        db.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn set_setting(&self, key: &str, value: &str) {
        self.exec(
            "INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        );
    }

    // -- messages
    pub fn add_message(&self, role: &str, text: &str, source: &str, action: Option<&str>, lang: &str) -> i64 {
        self.exec(
            "INSERT INTO messages(role, text, source, action, lang, ts) VALUES(?1,?2,?3,?4,?5,?6)",
            params![role, text, source, action, lang, now()],
        )
    }
    pub fn messages_after(&self, after_id: i64, limit: i64) -> Vec<Value> {
        let mut rows = self.all("SELECT * FROM messages WHERE id > ?1 ORDER BY id DESC LIMIT ?2",
                                vec![Sql::Integer(after_id), Sql::Integer(limit)]);
        rows.reverse();
        rows
    }
    pub fn recent_dialogue(&self, n: i64) -> Vec<Value> {
        let mut rows = self.all("SELECT role, text, action FROM messages WHERE source != 'system' ORDER BY id DESC LIMIT ?1",
                                vec![Sql::Integer(n)]);
        rows.reverse();
        rows
    }
    /// The conversation for the brain, the last message included: 5 to 10 messages before it. It begins at the same message for
    /// a few questions, instead of one later each time, so what the brain has already read of it stays right.
    /// `more`: messages still to come, for the conversation as the next question will find it.
    pub fn dialogue(&self, more: i64) -> Vec<Value> {
        let all = self.all("SELECT COUNT(*) AS n FROM messages WHERE source != 'system'", vec![]).first().and_then(|r| r["n"].as_i64()).unwrap_or(0);
        self.recent_dialogue(all - ((all + more - 6).max(0) / 6) * 6)
    }
    pub fn last_reply(&self) -> Option<String> {
        self.all("SELECT text FROM messages WHERE role = 'ultron' ORDER BY id DESC LIMIT 1", vec![])
            .first().and_then(|r| r["text"].as_str().map(String::from))
    }

    // -- objectives (unfinished ones carry over from previous days)
    pub fn add_objective(&self, text: &str) -> i64 {
        self.exec("INSERT INTO objectives(text, day, ts) VALUES(?1,?2,?3)", params![text.trim(), today(), now()])
    }
    pub fn objectives_today(&self) -> Vec<Value> {
        self.all("SELECT id, text, done FROM objectives WHERE day = ?1 OR done = 0 ORDER BY id", vec![Sql::Text(today())])
    }
    pub fn toggle_objective(&self, id: i64) {
        self.exec("UPDATE objectives SET done = 1 - done, day = ?1 WHERE id = ?2", params![today(), id]);
    }
    pub fn delete_objective(&self, id: i64) {
        self.exec("DELETE FROM objectives WHERE id = ?1", params![id]);
    }

    // -- reminders
    pub fn add_reminder(&self, text: &str, due: f64, lang: &str) -> i64 {
        self.exec("INSERT INTO reminders(text, due, lang, ts) VALUES(?1,?2,?3,?4)", params![text.trim(), due, lang, now()])
    }
    pub fn upcoming_reminders(&self, limit: i64) -> Vec<Value> {
        self.all("SELECT id, text, due FROM reminders WHERE fired = 0 ORDER BY due LIMIT ?1", vec![Sql::Integer(limit)])
    }
    pub fn pop_due_reminders(&self) -> Vec<Value> {
        let rows = self.all("SELECT id, text, due, lang FROM reminders WHERE fired = 0 AND due <= ?1", vec![Sql::Real(now())]);
        for r in &rows {
            self.exec("UPDATE reminders SET fired = 1 WHERE id = ?1", params![r["id"].as_i64()]);
        }
        rows
    }
    pub fn reminders_between(&self, start: f64, end: f64) -> Vec<Value> {
        self.all("SELECT id, text, due FROM reminders WHERE fired = 0 AND due >= ?1 AND due < ?2 ORDER BY due",
                 vec![Sql::Real(start), Sql::Real(end)])
    }
    pub fn delete_reminder(&self, id: i64) {
        self.exec("DELETE FROM reminders WHERE id = ?1", params![id]);
    }

    // -- memory
    pub fn remember(&self, fact: &str) -> i64 {
        self.exec("INSERT INTO memory(fact, ts) VALUES(?1,?2)", params![fact.trim(), now()])
    }
    pub fn memories(&self, limit: i64) -> Vec<String> {
        self.all("SELECT fact FROM memory ORDER BY id DESC LIMIT ?1", vec![Sql::Integer(limit)])
            .into_iter().filter_map(|r| r["fact"].as_str().map(String::from)).collect()
    }
    pub fn memory_count(&self) -> i64 {
        self.all("SELECT COUNT(*) AS n FROM memory", vec![]).first().and_then(|r| r["n"].as_i64()).unwrap_or(0)
    }

    // -- activity
    pub fn log(&self, kind: &str, text: &str) {
        self.exec("INSERT INTO activity(kind, text, ts) VALUES(?1,?2,?3)", params![kind, text, now()]);
    }
    pub fn recent_activity(&self, kinds: &[&str], limit: i64) -> Vec<Value> {
        let marks = vec!["?"; kinds.len()].join(",");
        let mut args: Vec<Sql> = kinds.iter().map(|k| Sql::Text(k.to_string())).collect();
        args.push(Sql::Integer(limit));
        self.all(&format!("SELECT kind, text, ts FROM activity WHERE kind IN ({marks}) ORDER BY id DESC LIMIT ?"), args)
    }

    // -- web searches
    pub fn add_search(&self, query: &str, lang: &str) -> i64 {
        self.exec("INSERT INTO searches(query, lang, status, ts) VALUES(?1,?2,'searching',?3)", params![query, lang, now()])
    }
    pub fn update_search(&self, id: i64, status: &str, answer: Option<&str>, sources: Option<&Value>) {
        let src = sources.map(|s| s.to_string());
        self.exec("UPDATE searches SET status=?1, answer=COALESCE(?2, answer), sources=COALESCE(?3, sources) WHERE id=?4",
                  params![status, answer, src, id]);
    }
    pub fn recent_searches(&self, limit: i64) -> Vec<Value> {
        let mut rows = self.all("SELECT id, query, lang, status, answer, sources, ts FROM searches ORDER BY id DESC LIMIT ?1",
                                vec![Sql::Integer(limit)]);
        for r in rows.iter_mut() {
            r["text"] = r["query"].clone();
            let parsed = r["sources"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or(json!([]));
            r["sources"] = parsed;
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_conversation_begins_at_the_same_message_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::open(&dir.path().join("ultron.db")).unwrap();
        let mut first = vec![];
        for n in 1..=40 {
            s.add_message("user", &format!("question {n}"), "typed", None, "en");
            let d = s.dialogue(0);
            assert!(d.last().unwrap()["text"] == format!("question {n}") && d.len() <= 11 && (d.len() >= 6 || n < 4), "{n}: {}", d.len());
            first.push(d[0]["text"].clone());
            s.add_message("ultron", "answer", "typed", None, "en");
            // what is read ahead is what the next question comes after
            let ahead = s.dialogue(1);
            s.add_message("user", "next", "typed", None, "en");
            let next = s.dialogue(0);
            assert_eq!(ahead[..], next[..next.len() - 1]);
            s.db.lock().execute("DELETE FROM messages WHERE text = 'next'", []).unwrap();
        }
        first.dedup();
        assert!(first.len() <= 14, "{first:?}"); // it moves every third question
    }
    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::open(&dir.path().join("data/ultron.db")).unwrap();
        let id = s.add_message("user", "hello", "typed", None, "en");
        s.add_message("ultron", "Hello, sir.", "typed", Some("greet"), "en");
        assert_eq!(s.messages_after(id, 60).len(), 1);
        assert_eq!(s.last_reply().unwrap(), "Hello, sir.");
        let o = s.add_objective("  Read 30 pages ");
        s.toggle_objective(o);
        assert_eq!(s.objectives_today()[0]["done"], 1);
        assert_eq!(s.objectives_today()[0]["text"], "Read 30 pages");
        s.add_reminder("Water", now() - 1.0, "en");
        s.add_reminder("Gym", now() + 3600.0, "en");
        assert_eq!(s.pop_due_reminders().len(), 1);
        assert!(s.pop_due_reminders().is_empty());
        assert_eq!(s.upcoming_reminders(8).len(), 1);
        s.log("app", "Opened Spotify");
        s.log("search", "x");
        assert_eq!(s.recent_activity(&["app", "system"], 5).len(), 1);
        let q = s.add_search("weather", "en");
        s.update_search(q, "done", Some("Sunny"), Some(&json!([{"url": "https://a"}])));
        assert_eq!(s.recent_searches(4)[0]["sources"][0]["url"], "https://a");
        s.set_setting("pin_hash", "x");
        assert_eq!(s.get_setting("pin_hash").unwrap(), "x");
        assert!(s.get_setting("none").is_none());
        s.remember("I like jazz");
        assert_eq!(s.memory_count(), 1);
    }
}
