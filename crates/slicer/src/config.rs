//! Config values in Bambu Studio's profile/JSON string form.
//!
//! Bambu Studio stores every option in its JSON profiles either as a single
//! string (`"layer_height": "0.2"`) or as an array of strings
//! (`"nozzle_diameter": ["0.4"]`). [`Config`] keeps exactly that form so a
//! config can round-trip to the official files and the official CLI without
//! loss; typed access goes through [`crate::options`].

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One option value as stored in a profile / project JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConfigValue {
    /// A scalar option (`"0.2"`, `"1"`, `"aligned"`, `"15%"`).
    Scalar(String),
    /// A vector option (`["0.4"]`, `["0x0","256x0"]`).
    Vector(Vec<String>),
}

impl ConfigValue {
    /// The scalar string, or the first element of a vector.
    pub fn first(&self) -> Option<&str> {
        match self {
            ConfigValue::Scalar(s) => Some(s),
            ConfigValue::Vector(v) => v.first().map(|s| s.as_str()),
        }
    }
    /// The element at `idx` for vectors (clamped to the last element like the
    /// app's `get_at`), or the scalar itself.
    pub fn at(&self, idx: usize) -> Option<&str> {
        match self {
            ConfigValue::Scalar(s) => Some(s),
            ConfigValue::Vector(v) => v.get(idx).or(v.last()).map(|s| s.as_str()),
        }
    }
    /// True for vector values.
    pub fn is_vector(&self) -> bool {
        matches!(self, ConfigValue::Vector(_))
    }
    /// Values as a slice-like Vec (a scalar becomes one element).
    pub fn as_vec(&self) -> Vec<String> {
        match self {
            ConfigValue::Scalar(s) => vec![s.clone()],
            ConfigValue::Vector(v) => v.clone(),
        }
    }
    /// The value serialized the way the G-code config block / `.config` INI
    /// form prints it (vectors joined by `,` — `;` for strings, as Slic3r does).
    pub fn to_ini_string(&self, string_vector: bool) -> String {
        match self {
            ConfigValue::Scalar(s) => s.clone(),
            ConfigValue::Vector(v) => {
                if string_vector {
                    v.iter().map(|s| quote_if_needed(s)).collect::<Vec<_>>().join(";")
                } else {
                    v.join(",")
                }
            }
        }
    }
}

fn quote_if_needed(s: &str) -> String {
    if s.contains(';') || s.contains('"') || s.contains('\n') || s.is_empty() {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                c => o.push(c),
            }
        }
        o.push('"');
        o
    } else {
        s.to_string()
    }
}

impl From<&str> for ConfigValue {
    fn from(s: &str) -> Self {
        ConfigValue::Scalar(s.to_string())
    }
}
impl From<String> for ConfigValue {
    fn from(s: String) -> Self {
        ConfigValue::Scalar(s)
    }
}
impl From<Vec<String>> for ConfigValue {
    fn from(v: Vec<String>) -> Self {
        ConfigValue::Vector(v)
    }
}
impl From<Vec<&str>> for ConfigValue {
    fn from(v: Vec<&str>) -> Self {
        ConfigValue::Vector(v.into_iter().map(String::from).collect())
    }
}

/// A set of options keyed by option key, in profile JSON form (sorted keys,
/// like the files the official app writes).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Config(pub BTreeMap<String, ConfigValue>);

impl Config {
    /// An empty config.
    pub fn new() -> Self {
        Self::default()
    }
    /// Value of `key`, if present.
    pub fn get(&self, key: &str) -> Option<&ConfigValue> {
        self.0.get(key)
    }
    /// True if `key` is present.
    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    /// Set `key` to `value`.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<ConfigValue>) {
        self.0.insert(key.into(), value.into());
    }
    /// Remove `key`, returning its old value.
    pub fn remove(&mut self, key: &str) -> Option<ConfigValue> {
        self.0.remove(key)
    }
    /// Scalar string (or first vector element) of `key`.
    pub fn str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|v| v.first())
    }
    /// Element `idx` of `key` (scalars ignore `idx`).
    pub fn str_at(&self, key: &str, idx: usize) -> Option<&str> {
        self.get(key).and_then(|v| v.at(idx))
    }
    /// `key` parsed as f64 (first element; a trailing `%` is stripped).
    pub fn f64(&self, key: &str) -> Option<f64> {
        self.f64_at(key, 0)
    }
    /// Element `idx` of `key` parsed as f64 (a trailing `%` is stripped).
    pub fn f64_at(&self, key: &str, idx: usize) -> Option<f64> {
        self.str_at(key, idx).and_then(|s| s.trim().trim_end_matches('%').parse().ok())
    }
    /// `key` parsed as a bool (`"1"`/`"true"`).
    pub fn bool(&self, key: &str) -> Option<bool> {
        self.str(key).map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
    }
    /// The values of a vector option (a scalar becomes one element).
    pub fn vec(&self, key: &str) -> Vec<String> {
        self.get(key).map(|v| v.as_vec()).unwrap_or_default()
    }
    /// Copy every option of `other` into `self` (overwriting).
    pub fn apply(&mut self, other: &Config) {
        for (k, v) in &other.0 {
            self.0.insert(k.clone(), v.clone());
        }
    }
    /// Keys whose values differ between `self` and `other` (keys missing from
    /// either side are included).
    pub fn diff_keys(&self, other: &Config) -> Vec<String> {
        let mut out = Vec::new();
        for (k, v) in &self.0 {
            if other.0.get(k) != Some(v) {
                out.push(k.clone());
            }
        }
        for k in other.0.keys() {
            if !self.0.contains_key(k) {
                out.push(k.clone());
            }
        }
        out.sort();
        out.dedup();
        out
    }
    /// Iterate over `(key, value)`.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &ConfigValue)> {
        self.0.iter()
    }
    /// Number of options.
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// True when empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Keep only the keys for which `f` returns true.
    pub fn retain(&mut self, mut f: impl FnMut(&str) -> bool) {
        self.0.retain(|k, _| f(k));
    }
    /// Parse a JSON object of option values (non-string values such as
    /// numbers/bools are converted to their string form).
    pub fn from_json_value(v: &serde_json::Value) -> Config {
        let mut c = Config::new();
        if let Some(obj) = v.as_object() {
            for (k, v) in obj {
                if let Some(cv) = json_to_value(v) {
                    c.0.insert(k.clone(), cv);
                }
            }
        }
        c
    }
    /// This config as a JSON object.
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

/// Convert a JSON value into a config value (strings, arrays of strings;
/// numbers and bools are stringified the way the app would write them).
pub fn json_to_value(v: &serde_json::Value) -> Option<ConfigValue> {
    fn scalar(v: &serde_json::Value) -> Option<String> {
        match v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            serde_json::Value::Bool(b) => Some(if *b { "1".into() } else { "0".into() }),
            _ => None,
        }
    }
    match v {
        serde_json::Value::Array(a) => Some(ConfigValue::Vector(a.iter().filter_map(scalar).collect())),
        other => scalar(other).map(ConfigValue::Scalar),
    }
}

impl FromIterator<(String, ConfigValue)> for Config {
    fn from_iter<T: IntoIterator<Item = (String, ConfigValue)>>(iter: T) -> Self {
        Config(iter.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_json() {
        let j = serde_json::json!({"layer_height": "0.2", "nozzle_diameter": ["0.4"], "n": 3});
        let c = Config::from_json_value(&j);
        assert_eq!(c.f64("layer_height"), Some(0.2));
        assert_eq!(c.f64_at("nozzle_diameter", 5), Some(0.4));
        assert_eq!(c.str("n"), Some("3"));
        let back = c.to_json_value();
        assert_eq!(back["nozzle_diameter"][0], "0.4");
    }
    #[test]
    fn ini_strings() {
        let v = ConfigValue::Vector(vec!["a;b".into(), "c".into()]);
        assert_eq!(v.to_ini_string(true), "\"a;b\";c");
        let v = ConfigValue::Vector(vec!["0x0".into(), "1x1".into()]);
        assert_eq!(v.to_ini_string(false), "0x0,1x1");
    }
}
