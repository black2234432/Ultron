//! config\settings.yaml (shared with the Python version), read as a tree with small helpers.
use serde_yaml::Value;
use std::path::Path;

#[derive(Clone, Default)]
pub struct Settings(pub Value);

impl Settings {
    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(root.join("config").join("settings.yaml"))?;
        Ok(Self(serde_yaml::from_str(&text)?))
    }
    pub fn get(&self, path: &str) -> &Value {
        let mut v = &self.0;
        for key in path.split('.') {
            v = v.get(key).unwrap_or(&Value::Null);
        }
        v
    }
    pub fn bool(&self, path: &str, default: bool) -> bool {
        self.get(path).as_bool().unwrap_or(default)
    }
    pub fn i64(&self, path: &str, default: i64) -> i64 {
        self.get(path).as_i64().unwrap_or(default)
    }
    pub fn str(&self, path: &str, default: &str) -> String {
        self.get(path).as_str().unwrap_or(default).to_string()
    }
}
