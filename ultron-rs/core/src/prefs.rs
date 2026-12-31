//! Settings changed from the dashboard (the gear button): data\prefs.json, same file as the Python version.
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::path::PathBuf;

pub const KEYS: &[(&str, &str)] = &[("speak", "bool"), ("sounds", "bool"), ("briefing", "bool"),
    ("phone_briefing", "bool"), ("brief_time", "str"), ("lock_on_start", "bool"), ("face_again", "str"), ("camera", "str"), ("use_pc", "bool"),
    ("local_only", "bool"), ("chat_ai", "str"), ("effort", "int"), ("gemma", "bool"), ("coder", "bool"), ("library", "bool"), ("watch", "bool"), ("study_on", "bool"), ("study_time", "str"), ("study_minutes", "int"), ("study_web", "bool"),
    ("home_on", "bool"), ("home_sync", "bool"), ("home_think", "bool"), ("home_lend", "str"), ("game_close", "bool"), ("game_share", "bool"), ("calm", "bool"), ("adapt", "bool")];

pub struct Prefs {
    path: PathBuf,
    defaults: Map<String, Value>,
    data: Mutex<Map<String, Value>>,
}

/// "6:05" -> "06:05"; None if not a time of day.
pub fn clean_time(s: &str) -> Option<String> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && s.trim().len() <= 5).then(|| format!("{h:02}:{m:02}"))
}

impl Prefs {
    pub fn new(path: PathBuf, defaults: Map<String, Value>) -> Self {
        let data = std::fs::read_to_string(&path).ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        Self { path, defaults, data: Mutex::new(data) }
    }

    pub fn get(&self, key: &str) -> Value {
        if let Some(v) = self.data.lock().get(key) {
            return v.clone();
        }
        self.defaults.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn get_bool(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }
    pub fn get_str(&self, key: &str) -> Option<String> {
        self.get(key).as_str().map(String::from)
    }

    pub fn all(&self) -> Map<String, Value> {
        KEYS.iter().map(|(k, _)| (k.to_string(), self.get(k))).collect()
    }

    /// Change one setting from the dashboard. false if the name or value is not allowed.
    pub fn set(&self, key: &str, value: Value) -> bool {
        let Some((_, kind)) = KEYS.iter().find(|(k, _)| *k == key) else { return false };
        let value = match (*kind, &value) {
            ("bool", Value::Bool(_)) => value,
            ("str", Value::String(s)) if key == "brief_time" || key == "study_time" => match clean_time(s) {
                Some(t) => Value::String(t),
                None => return false,
            },
            ("str", Value::String(s)) if key == "face_again" && ["always", "5", "15", "start"].contains(&s.as_str()) => value,
            ("str", Value::String(s)) if key == "camera" && s.len() <= 200 && !s.chars().any(char::is_control) => value,
            ("str", Value::String(s)) if key == "home_lend" && ["off", "little", "full"].contains(&s.as_str()) => value,
            ("str", Value::String(s)) if key == "chat_ai" && ["auto", "chatgpt", "claude", "grok", "local"].contains(&s.as_str()) => value,
            ("int", Value::Number(n)) if key == "effort" => if n.as_u64().is_some_and(|n| n < crate::brain::EFFORTS as u64) { value } else { return false },
            ("int", Value::Number(n)) if n.as_i64().is_some_and(|n| (10..=480).contains(&n)) => value,
            _ => return false,
        };
        self.mark(key, value);
        true
    }

    /// Internal bookkeeping (e.g. the day of the last briefing).
    pub fn mark(&self, key: &str, value: Value) {
        let mut d = self.data.lock();
        d.insert(key.into(), value);
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_string_pretty(&*d).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn save_validate_reload() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("prefs.json");
        let defaults = json!({"speak": true, "brief_time": "07:30"}).as_object().unwrap().clone();
        let prefs = Prefs::new(p.clone(), defaults.clone());
        assert!(prefs.get_bool("speak"));
        assert!(prefs.set("speak", json!(false)) && prefs.set("brief_time", json!("6:05")));
        assert!(prefs.set("effort", json!(3)) && prefs.set("chat_ai", json!("claude")));
        assert!(!prefs.set("effort", json!(4)) && !prefs.set("effort", json!(-1)) && !prefs.set("chat_ai", json!("gemini")) && !prefs.set("study_minutes", json!(3)));
        assert!(!prefs.set("speak", json!("no")) && !prefs.set("brief_time", json!("25:00")) && !prefs.set("hack", json!(true)));
        let again = Prefs::new(p.clone(), defaults.clone());
        assert!(!again.get_bool("speak"));
        assert_eq!(again.get_str("brief_time").unwrap(), "06:05");
        std::fs::write(&p, "{not json").unwrap();
        assert!(Prefs::new(p, defaults).get_bool("speak"));
    }
}
