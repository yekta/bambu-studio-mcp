//! Read-only access to the official Bambu Studio's configuration
//! (`~/Library/Application Support/BambuStudio/BambuStudio.conf`): the LAN access codes it
//! knows (keyed by printer serial), the selected region and the last selected printer.
//!
//! The file is JSON followed by an optional `# MD5 checksum ...` trailer line.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::{Error, Result};

/// Path of the official app's config file.
pub fn bambu_studio_conf_path() -> PathBuf {
    bambu_core::paths::bambu_studio_data().join("BambuStudio.conf")
}

/// Parse the official app's config file into JSON.
pub fn read_bambu_studio_conf() -> Result<Value> {
    let path = bambu_studio_conf_path();
    let text = std::fs::read_to_string(&path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    parse_conf(&text)
}

/// Parse config text (JSON with an optional trailer after the last `}`).
pub fn parse_conf(text: &str) -> Result<Value> {
    let end = text.rfind('}').ok_or_else(|| Error::Parse("BambuStudio.conf has no JSON object".into()))?;
    serde_json::from_str(&text[..=end]).map_err(|e| Error::Parse(format!("BambuStudio.conf: {e}")))
}

/// LAN access codes known to the official app, keyed by printer serial (`access_code` and
/// `user_access_code` sections; the latter wins).
pub fn access_codes() -> Result<BTreeMap<String, String>> {
    Ok(access_codes_from(&read_bambu_studio_conf()?))
}

/// Extract access codes from a parsed config.
pub fn access_codes_from(conf: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for key in ["access_code", "user_access_code"] {
        if let Some(map) = conf.get(key).and_then(Value::as_object) {
            for (serial, code) in map {
                if let Some(code) = code.as_str().filter(|c| !c.is_empty()) {
                    out.insert(serial.clone(), code.to_string());
                }
            }
        }
    }
    out
}

/// The access code for one printer, if the official app knows it.
pub fn access_code(serial: &str) -> Option<String> {
    access_codes().ok()?.remove(serial)
}

/// The region selected in the official app (`app.region`, e.g. "North America", "China").
pub fn region_name() -> Option<String> {
    read_bambu_studio_conf().ok()?.pointer("/app/region")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_conf_with_trailer() {
        let text = "{\n \"access_code\": {\"S1\": \"12345678\", \"S2\": \"\"},\n \"user_access_code\": {\"S3\": \"abc\"},\n \"app\": {\"region\": \"China\"}\n}\n# MD5 checksum 0123\n";
        let v = parse_conf(text).unwrap();
        let codes = access_codes_from(&v);
        assert_eq!(codes.get("S1").map(String::as_str), Some("12345678"));
        assert!(!codes.contains_key("S2"));
        assert_eq!(codes.get("S3").map(String::as_str), Some("abc"));
        assert_eq!(v.pointer("/app/region").unwrap(), "China");
    }
}
