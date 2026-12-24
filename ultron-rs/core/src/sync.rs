//! What linked PCs share: memories, objectives, reminders and home devices. Each PC keeps its own database; this file notes
//! what changed when (table `shared`), and brings two PCs to the same state. The last change wins, deletions included.
//! The tables themselves are not touched by hand anywhere else, so nothing else in Ultron has to know about it.
use crate::storage::{now, Storage};
use chrono::{Local, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS shared (uid TEXT PRIMARY KEY, data TEXT NOT NULL, changed INTEGER NOT NULL,
    gone INTEGER NOT NULL, origin TEXT NOT NULL)";
/// More than any home has.
pub const MOST: usize = 50_000;

/// One shared thing. `uid`: the same on every PC for the same thing. A deleted one keeps no content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub uid: String,
    pub data: String,
    /// when it last changed (ms since 1970)
    pub changed: i64,
    pub gone: bool,
    /// the PC where it was made
    pub origin: String,
}
impl Row {
    /// Which of two versions stays, the same choice on both PCs.
    fn rank(&self) -> (i64, bool, &str, &str) {
        (self.changed, self.gone, &self.data, &self.origin)
    }
}

fn uid(kind: char, parts: &[&str]) -> String {
    let h = Sha256::digest(parts.join("\u{1f}").as_bytes());
    kind.to_string() + &h.iter().take(12).map(|b| format!("{b:02x}")).collect::<String>()
}
fn plain(s: &str) -> String {
    s.trim().trim_end_matches(['.', '!']).to_lowercase()
}
fn ms(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}
fn day_of(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

pub fn reminder_uid(text: &str, due: f64) -> String {
    uid('r', &[&plain(text), &ms(due).to_string()])
}

/// The uid that goes with this content (None: not something Ultron shares).
fn uid_of(kind: char, d: &Value) -> Option<String> {
    let text = |k: &str| d[k].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 8000);
    Some(match kind {
        'm' => uid('m', &[&plain(text("fact")?)]),
        // the day it was made: "Morning workout" comes back every day
        'o' => uid('o', &[&plain(text("text")?), text("made")?]),
        'r' => uid('r', &[&plain(text("text")?), &d["due"].as_i64()?.to_string()]),
        'd' => uid('d', &[text("id")?]),
        _ => return None,
    })
}

/// Always written the same way, so that two PCs can compare.
fn written(d: &Value) -> String {
    let sorted: BTreeMap<&String, &Value> = d.as_object().into_iter().flatten().collect();
    serde_json::to_string(&sorted).unwrap_or_default()
}

/// What is in the tables now: uid -> (its content, its rows, when it was made).
type Here = BTreeMap<String, (String, Vec<i64>, i64)>;

fn here(db: &Connection, devices: &[Value]) -> rusqlite::Result<Here> {
    let mut out = Here::new();
    let mut add = |kind: char, id: i64, made: i64, d: Value| if let Some(u) = uid_of(kind, &d) {
        out.entry(u).or_insert_with(|| (written(&d), vec![], made)).1.push(id);
    };
    let mut st = db.prepare("SELECT id, fact, ts FROM memory ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let ts = ms(r.get(2)?);
        add('m', r.get(0)?, ts, json!({"fact": r.get::<_, String>(1)?, "ts": ts}));
    }
    let mut st = db.prepare("SELECT id, text, done, day, ts FROM objectives ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let ts = ms(r.get(4)?);
        add('o', r.get(0)?, ts, json!({"text": r.get::<_, String>(1)?, "done": r.get::<_, i64>(2)?, "day": r.get::<_, String>(3)?, "made": day_of(ts), "ts": ts}));
    }
    let mut st = db.prepare("SELECT id, text, due, fired, lang, ts FROM reminders ORDER BY id")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let ts = ms(r.get(5)?);
        add('r', r.get(0)?, ts, json!({"text": r.get::<_, String>(1)?, "due": ms(r.get(2)?), "fired": r.get::<_, i64>(3)?, "lang": r.get::<_, String>(4)?, "ts": ts}));
    }
    for d in devices {
        add('d', 0, 0, d.clone());
    }
    Ok(out)
}

fn noted(db: &Connection) -> rusqlite::Result<HashMap<String, Row>> {
    let mut st = db.prepare("SELECT uid, data, changed, gone, origin FROM shared")?;
    let rows = st.query_map([], |r| Ok(Row { uid: r.get(0)?, data: r.get(1)?, changed: r.get(2)?, gone: r.get(3)?, origin: r.get(4)? }))?;
    rows.map(|r| r.map(|r| (r.uid.clone(), r))).collect()
}
fn note(db: &Connection, r: &Row) -> rusqlite::Result<()> {
    db.execute("INSERT OR REPLACE INTO shared(uid, data, changed, gone, origin) VALUES(?1,?2,?3,?4,?5)", params![r.uid, r.data, r.changed, r.gone, r.origin])?;
    Ok(())
}

/// Notes what changed on this PC since the last look.
fn look(db: &Connection, me: &str, devices: &[Value]) -> rusqlite::Result<(Here, HashMap<String, Row>)> {
    db.execute_batch(TABLE)?;
    let (here, mut known) = (here(db, devices)?, noted(db)?);
    let t = ms(now());
    for (u, (data, _, made)) in &here {
        let new = match known.get(u) {
            None => Row { uid: u.clone(), data: data.clone(), changed: *made, gone: false, origin: me.into() },
            Some(k) if k.gone || k.data != *data => Row { uid: u.clone(), data: data.clone(), changed: t.max(k.changed + 1), gone: false,
                                                          origin: if k.gone { me.into() } else { k.origin.clone() } },
            _ => continue,
        };
        note(db, &new)?;
        known.insert(u.clone(), new);
    }
    let gone: Vec<Row> = known.values().filter(|k| !k.gone && !here.contains_key(&k.uid))
        .map(|k| Row { data: String::new(), gone: true, changed: t.max(k.changed + 1), ..k.clone() }).collect();
    for g in gone {
        note(db, &g)?;
        known.insert(g.uid.clone(), g);
    }
    Ok((here, known))
}

/// Puts another PC's version in the tables. A device is given back instead.
fn apply(db: &Connection, r: &Row, ids: &[i64], d: &Value) -> rusqlite::Result<()> {
    let table = match r.uid.as_bytes().first() { Some(b'm') => "memory", Some(b'o') => "objectives", Some(b'r') => "reminders", _ => return Ok(()) };
    if r.gone {
        for id in ids {
            db.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
        }
        return Ok(());
    }
    let id = ids.first();
    let (text, ts) = (|k: &str| d[k].as_str().unwrap_or("").to_string(), d["ts"].as_i64().unwrap_or(0) as f64 / 1000.0);
    match table {
        "memory" => db.execute("INSERT OR REPLACE INTO memory(id, fact, ts) VALUES(?1,?2,?3)", params![id, text("fact"), ts])?,
        "objectives" => db.execute("INSERT OR REPLACE INTO objectives(id, text, done, day, ts) VALUES(?1,?2,?3,?4,?5)",
            params![id, text("text"), (d["done"] == 1) as i64, text("day"), ts])?,
        _ => db.execute("INSERT OR REPLACE INTO reminders(id, text, due, fired, lang, ts) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, text("text"), d["due"].as_i64().unwrap_or(0) as f64 / 1000.0, (d["fired"] == 1) as i64, if d["lang"] == "fr" { "fr" } else { "en" }, ts])?,
    };
    Ok(())
}

impl Storage {
    /// Everything this PC shares, up to date.
    pub fn shared(&self, me: &str, devices: &[Value]) -> Vec<Row> {
        let mut db = self.db.lock();
        let mut run = || -> rusqlite::Result<Vec<Row>> {
            let tx = db.transaction()?;
            let mut rows: Vec<Row> = look(&tx, me, devices)?.1.into_values().collect();
            tx.commit()?;
            rows.sort_by(|a, b| a.uid.cmp(&b.uid));
            Ok(rows)
        };
        run().unwrap_or_else(|e| { eprintln!("[sync] {e}"); vec![] })
    }

    /// Takes over what is newer on another PC. How many things changed here, and the devices that did: (uid, the device
    /// or None when it was removed).
    pub fn take(&self, me: &str, devices: &[Value], theirs: &[Row]) -> (usize, Vec<(String, Option<Value>)>) {
        let mut db = self.db.lock();
        let mut run = || -> rusqlite::Result<(usize, Vec<(String, Option<Value>)>)> {
            let tx = db.transaction()?;
            let (here, known) = look(&tx, me, devices)?;
            let (mut n, mut moved) = (0, vec![]);
            for r in theirs.iter().take(MOST) {
                if known.get(&r.uid).is_some_and(|k| k.rank() >= r.rank()) {
                    continue;
                }
                let kind = r.uid.chars().next().unwrap_or(' ');
                let d: Value = if r.gone { Value::Null } else { serde_json::from_str(&r.data).unwrap_or(Value::Null) };
                if if r.gone { !"mord".contains(kind) || !r.data.is_empty() } else { uid_of(kind, &d).as_deref() != Some(&r.uid) } {
                    continue; // not something Ultron wrote
                }
                let ids = here.get(&r.uid).map(|h| h.1.as_slice()).unwrap_or(&[]);
                if kind == 'd' {
                    moved.push((r.uid.clone(), (!r.gone).then_some(d)));
                } else {
                    apply(&tx, r, ids, &d)?;
                }
                note(&tx, r)?;
                n += 1;
            }
            tx.commit()?;
            Ok((n, moved))
        };
        run().unwrap_or_else(|e| { eprintln!("[sync] {e}"); (0, vec![]) })
    }

    /// The PC where a shared thing was made.
    pub fn made_on(&self, uid: &str) -> Option<String> {
        let db = self.db.lock();
        db.query_row("SELECT origin FROM shared WHERE uid = ?1", [uid], |r| r.get(0)).optional().ok().flatten()
    }
}

/// The same for two PCs that share the same things.
pub fn digest(rows: &[Row]) -> String {
    let mut h = Sha256::new();
    for r in rows {
        h.update(format!("{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1e}", r.uid, r.data, r.changed, r.gone));
    }
    h.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect()
}

pub fn device_uid(id: &str) -> String {
    uid('d', &[id])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc() -> (tempfile::TempDir, Storage) {
        let d = tempfile::tempdir().unwrap();
        let s = Storage::open(&d.path().join("u.db")).unwrap();
        (d, s)
    }
    /// Both ways, as home.rs does it.
    fn meet(a: &Storage, b: &Storage) {
        let rows = a.shared("A", &[]);
        b.take("B", &[], &rows);
        a.take("A", &[], &b.shared("B", &[]));
        assert_eq!(digest(&a.shared("A", &[])), digest(&b.shared("B", &[])));
    }

    #[test]
    fn two_pcs_end_up_the_same() {
        let ((_d, a), (_e, b)) = (pc(), pc());
        a.remember("I like jazz");
        b.remember("I like jazz."); // the same thing, known by both
        b.remember("My dog is called Rex");
        let o = a.add_objective("Read 30 pages");
        a.add_reminder("Water", now() + 60.25, "fr");
        meet(&a, &b);
        assert_eq!((a.memory_count(), b.memory_count()), (2, 2));
        assert_eq!(b.upcoming_reminders(5)[0]["text"], "Water");
        let due = b.upcoming_reminders(5)[0]["due"].as_f64().unwrap();
        assert_eq!(b.made_on(&reminder_uid("Water", due)).unwrap(), "A");
        // nothing changed: nothing moves any more
        let before = digest(&a.shared("A", &[]));
        meet(&a, &b);
        assert_eq!(digest(&a.shared("A", &[])), before);

        // ticked here, deleted there
        a.toggle_objective(o);
        let r = b.upcoming_reminders(5)[0]["id"].as_i64().unwrap();
        b.delete_reminder(r);
        meet(&a, &b);
        assert_eq!(b.objectives_today()[0]["done"], 1);
        assert!(a.upcoming_reminders(5).is_empty());
        // what was deleted leaves no text behind
        assert!(a.shared("A", &[]).iter().filter(|r| r.gone).all(|r| r.data.is_empty()));

        // the last change wins, and what was deleted can be added again
        std::thread::sleep(std::time::Duration::from_millis(5));
        let id = b.objectives_today()[0]["id"].as_i64().unwrap();
        b.delete_objective(id);
        meet(&a, &b);
        assert!(a.objectives_today().is_empty());
        a.add_objective("Read 30 pages");
        meet(&a, &b);
        assert_eq!(b.objectives_today().len(), 1);
    }

    #[test]
    fn devices_and_nonsense() {
        let ((_d, a), (_e, b)) = (pc(), pc());
        let lamp = json!({"id": "wled-1", "name": "Desk"});
        let (n, moved) = b.take("B", &[], &a.shared("A", &[lamp.clone()]));
        assert_eq!((n, &moved), (1, &vec![(device_uid("wled-1"), Some(lamp.clone()))]));
        let gone = a.shared("A", &[]);
        assert_eq!(b.take("B", &[lamp], &gone).1, vec![(device_uid("wled-1"), None)]);
        // rows that aren't what they say are left out
        let bad = |uid: &str, data: &str, gone| Row { uid: uid.into(), data: data.into(), changed: 9, gone, origin: "A".into() };
        assert_eq!(b.take("B", &[], &[bad("m00", "{\"fact\":\"x\"}", false), bad("x1", "", true), bad("m01", "secret", true), bad("m2", "nope", false)]).0, 0);
    }
}
