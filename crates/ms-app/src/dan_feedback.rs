//! Local personal feedback for 4K dan estimates (underrated / accurate / overrated).
//! Stored in `<config>/dan_feedback.json` for curating personal practice or course pools.

use ms_data::paths::config;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Underrated,
    Accurate,
    Overrated,
}

impl Verdict {
    fn as_str(self) -> &'static str {
        match self {
            Verdict::Underrated => "underrated",
            Verdict::Accurate => "accurate",
            Verdict::Overrated => "overrated",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "underrated" => Some(Verdict::Underrated),
            "accurate" => Some(Verdict::Accurate),
            "overrated" => Some(Verdict::Overrated),
            _ => None,
        }
    }
}

fn file() -> PathBuf {
    config().join("dan_feedback.json")
}

fn store() -> &'static Mutex<BTreeMap<String, String>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut map = BTreeMap::new();
        if let Ok(raw) = std::fs::read_to_string(file()) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = v.as_object() {
                    for (k, val) in obj {
                        if let Some(s) = val.as_str() {
                            map.insert(k.clone(), s.to_string());
                        }
                    }
                }
            }
        }
        Mutex::new(map)
    })
}

pub fn make_key(title: &str, version: &str, rate: f64) -> String {
    let rate_bp = (rate * 10000.0).round() as i64;
    format!("{title} [{version}]@{rate_bp}")
}

pub fn get(key: &str) -> Option<Verdict> {
    let guard = store().lock().ok()?;
    Verdict::from_str(guard.get(key)?)
}

pub fn file_path() -> PathBuf {
    file()
}

pub fn all() -> Vec<(String, String)> {
    let Ok(guard) = store().lock() else { return Vec::new() };
    guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub fn remove(key: &str) {
    let Ok(mut guard) = store().lock() else { return };
    if guard.remove(key).is_some() {
        flush(&guard);
    }
}

pub fn to_csv() -> String {
    let Ok(guard) = store().lock() else { return String::new() };
    let mut out = String::from("map,verdict\n");
    for (k, v) in guard.iter() {
        let escaped = k.replace('"', "\"\"");
        out.push_str(&format!("\"{escaped}\",{v}\n"));
    }
    out
}

fn flush(map: &BTreeMap<String, String>) {
    let path = file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json!(*map).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn toggle(key: String, verdict: Verdict) {
    let Ok(mut guard) = store().lock() else { return };
    if guard.get(&key).and_then(|s| Verdict::from_str(s)) == Some(verdict) {
        guard.remove(&key);
    } else {
        guard.insert(key, verdict.as_str().to_string());
    }
    flush(&guard);
}
