//! Small JSON helpers shared by the protocol modules.

use serde_json::{Map, Value};

/// Serialize a JSON value compactly with object keys in ASCII order, like `nlohmann::json`
/// (`std::map` ordering) does in Bambu Studio. This makes our command payloads byte-identical
/// to the official app's.
pub fn to_sorted_string(v: &Value) -> String {
    serde_json::to_string(&sorted(v)).expect("json values always serialize")
}

/// Return a copy of `v` with all object keys sorted (recursively).
pub fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sorted(&m[k]));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// Deep-merge `delta` into `base` with Bambu Studio's `json_diff` rules: objects recurse, every
/// other value (scalars **and arrays**) is replaced whole, keys only in `delta` are added and
/// keys missing from `delta` keep their old value.
pub fn deep_merge(base: &mut Value, delta: &Value) {
    match (base, delta) {
        (Value::Object(b), Value::Object(d)) => {
            for (k, dv) in d {
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && dv.is_object() => deep_merge(bv, dv),
                    _ => {
                        b.insert(k.clone(), dv.clone());
                    }
                }
            }
        }
        (b, d) => *b = d.clone(),
    }
}

/// Read an integer that may be encoded as a JSON number, a numeric string or a bool.
pub fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let s = s.trim();
            s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
        }
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

/// Read a float that may be encoded as a JSON number or a numeric string.
pub fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// Read a bool that may be encoded as bool, number, or "true"/"enable"/"on" strings.
pub fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|i| i != 0),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "true" | "enable" | "enabled" | "on" | "1" => Some(true),
            "false" | "disable" | "disabled" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// Read a string (numbers are formatted).
pub fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Decode a hex bitfield of any length (e.g. `"3EC1AFFF9CFF"` or a number) into 64-bit words,
/// least-significant word first. Bambu Studio's own decoder silently returns 0 for strings
/// longer than 16 digits; this one handles any length.
pub fn hex_bits(v: &Value) -> Vec<u64> {
    match v {
        Value::Number(n) => vec![n.as_u64().unwrap_or_else(|| n.as_i64().unwrap_or(0) as u64)],
        Value::String(s) => {
            let s = s.trim().trim_start_matches("0x");
            let mut words = Vec::new();
            let bytes = s.as_bytes();
            let mut end = bytes.len();
            while end > 0 {
                let start = end.saturating_sub(16);
                let chunk = &s[start..end];
                words.push(u64::from_str_radix(chunk, 16).unwrap_or(0));
                end = start;
            }
            if words.is_empty() {
                words.push(0);
            }
            words
        }
        _ => vec![0],
    }
}

/// Test bit `n` of a decoded bitfield (see [`hex_bits`]).
pub fn bit(words: &[u64], n: u32) -> bool {
    let w = (n / 64) as usize;
    words.get(w).map(|x| (x >> (n % 64)) & 1 == 1).unwrap_or(false)
}

/// Extract `len` bits starting at `start` from a decoded bitfield.
pub fn bits(words: &[u64], start: u32, len: u32) -> u64 {
    let mut out = 0u64;
    for i in 0..len {
        if bit(words, start + i) {
            out |= 1 << i;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorted_output_matches_nlohmann_order() {
        let v = json!({"print": {"sequence_id": "20000", "command": "pause", "param": ""}});
        assert_eq!(to_sorted_string(&v), r#"{"print":{"command":"pause","param":"","sequence_id":"20000"}}"#);
    }

    #[test]
    fn merge_rules() {
        let mut base = json!({"print": {"a": 1, "ams": {"ams": [1, 2], "tray_now": "1"}, "keep": true}});
        deep_merge(&mut base, &json!({"print": {"a": 2, "ams": {"ams": [3]}, "new": "x"}}));
        assert_eq!(base, json!({"print": {"a": 2, "ams": {"ams": [3], "tray_now": "1"}, "keep": true, "new": "x"}}));
    }

    #[test]
    fn hex_bits_any_length() {
        let w = hex_bits(&json!("3EC1AFFF9CFF"));
        assert!(bit(&w, 29)); // MQTT signature required flag in `fun`
        let w2 = hex_bits(&json!("1000000000000000000")); // 19 digits
        assert!(bit(&w2, 72));
        assert_eq!(bits(&hex_bits(&json!("0F00")), 8, 4), 0xF);
    }

    #[test]
    fn lenient_numbers() {
        assert_eq!(as_i64(&json!("42")), Some(42));
        assert_eq!(as_i64(&json!(4.9)), Some(4));
        assert_eq!(as_f64(&json!("0.0257")), Some(0.0257));
        assert_eq!(as_bool(&json!("enable")), Some(true));
    }
}
