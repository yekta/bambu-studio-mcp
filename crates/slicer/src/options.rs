//! Machine-readable metadata for every Bambu Studio config option and the
//! settings-tab layout, generated from the official C++ source
//! (`PrintConfig.cpp`, `Preset.cpp`, `Tab.cpp`, `GUI_Factories.cpp`) by the
//! scripts in `crates/slicer/tools/` and embedded as crate data.
//!
//! Use [`registry()`] to look options up, [`OptionDef::validate`] /
//! [`OptionDef::parse`] to check and convert values, and [`layout()`] to render
//! the Process / Filament / Printer tabs like Bambu Studio does.

use crate::config::{Config, ConfigValue};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

/// The type of a config option (mirrors Slic3r's `ConfigOptionType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionType {
    /// `coBool`: "0"/"1".
    Bool,
    /// `coInt`.
    Int,
    /// `coFloat`.
    Float,
    /// `coPercent`: "15%".
    Percent,
    /// `coFloatOrPercent`: "0.5" or "50%".
    FloatOrPercent,
    /// `coString`.
    String,
    /// `coEnum`: one of `enum_values`.
    Enum,
    /// `coPoint`: "XxY".
    Point,
    /// `coPoint3`: "XxYxZ".
    Point3,
    /// `coBools`.
    Bools,
    /// `coInts`.
    Ints,
    /// `coFloats`.
    Floats,
    /// `coPercents`.
    Percents,
    /// `coFloatsOrPercents`.
    FloatsOrPercents,
    /// `coStrings`.
    Strings,
    /// `coEnums`.
    Enums,
    /// `coPoints`.
    Points,
    /// `coPointsGroups`.
    PointsGroups,
    /// `coIntsGroups`.
    IntsGroups,
}

impl OptionType {
    /// True for vector types (stored as JSON arrays).
    pub fn is_vector(self) -> bool {
        matches!(
            self,
            OptionType::Bools
                | OptionType::Ints
                | OptionType::Floats
                | OptionType::Percents
                | OptionType::FloatsOrPercents
                | OptionType::Strings
                | OptionType::Enums
                | OptionType::Points
                | OptionType::PointsGroups
                | OptionType::IntsGroups
        )
    }
    /// The scalar element type of a vector type (identity for scalars).
    pub fn scalar(self) -> OptionType {
        match self {
            OptionType::Bools => OptionType::Bool,
            OptionType::Ints => OptionType::Int,
            OptionType::Floats => OptionType::Float,
            OptionType::Percents => OptionType::Percent,
            OptionType::FloatsOrPercents => OptionType::FloatOrPercent,
            OptionType::Strings => OptionType::String,
            OptionType::Enums => OptionType::Enum,
            OptionType::Points => OptionType::Point,
            OptionType::PointsGroups => OptionType::String,
            OptionType::IntsGroups => OptionType::String,
            o => o,
        }
    }
}

/// The UI mode an option is shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionMode {
    /// Shown in the simple (default) view.
    Simple,
    /// Shown when "Advanced" is switched on.
    Advanced,
    /// Developer mode only.
    Develop,
}

/// Which preset type an option belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionPresetType {
    /// Process ("print") preset.
    Print,
    /// Filament preset.
    Filament,
    /// Printer ("machine") preset.
    Printer,
}

/// Metadata of one config option.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptionDef {
    /// Option key, e.g. `layer_height`.
    pub key: String,
    /// Value type.
    #[serde(rename = "type")]
    pub ty: OptionType,
    /// Short label as shown next to the field.
    #[serde(default)]
    pub label: Option<String>,
    /// Long label (used in lists / search); falls back to `label`.
    #[serde(default)]
    pub full_label: Option<String>,
    /// Category (used for per-object settings and search).
    #[serde(default)]
    pub category: Option<String>,
    /// Tooltip text.
    #[serde(default)]
    pub tooltip: Option<String>,
    /// Units / side text, e.g. `mm`, `mm/s`, `°C`.
    #[serde(default)]
    pub sidetext: Option<String>,
    /// Minimum allowed value.
    #[serde(default)]
    pub min: Option<f64>,
    /// Maximum allowed value.
    #[serde(default)]
    pub max: Option<f64>,
    /// Max value of a percentage before it is interpreted as absolute.
    #[serde(default)]
    pub max_literal: Option<f64>,
    /// UI mode.
    #[serde(default = "default_mode")]
    pub mode: OptionMode,
    /// Allowed enum values (serialized keys).
    #[serde(default)]
    pub enum_values: Option<Vec<String>>,
    /// Display labels for `enum_values`.
    #[serde(default)]
    pub enum_labels: Option<Vec<String>>,
    /// Default value in config string form.
    #[serde(default)]
    pub default: Option<ConfigValue>,
    /// Vector elements may be `nil`.
    #[serde(default)]
    pub nullable: bool,
    /// Read-only in the UI.
    #[serde(default)]
    pub readonly: bool,
    /// Multi-line text field.
    #[serde(default)]
    pub multiline: bool,
    /// Field spans the full width.
    #[serde(default)]
    pub full_width: bool,
    /// Field holds G-code.
    #[serde(default)]
    pub is_code: bool,
    /// Field height hint (lines).
    #[serde(default)]
    pub height: Option<i64>,
    /// Special widget type (`one_string`, `select_open`, `f_enum_open`, `color`, `slider`…).
    #[serde(default)]
    pub gui_type: Option<String>,
    /// Extra GUI flags.
    #[serde(default)]
    pub gui_flags: Option<String>,
    /// Which preset type the option lives in (`None` for project-level options).
    #[serde(default)]
    pub preset_type: Option<OptionPresetType>,
    /// Allowed as a per-object / per-part override.
    #[serde(default)]
    pub per_object: bool,
}

fn default_mode() -> OptionMode {
    OptionMode::Advanced
}

/// A validation problem with a value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{key}: {message}")]
pub struct ValidationError {
    /// Option key.
    pub key: String,
    /// What is wrong.
    pub message: String,
}

/// A typed option value (for UIs and agents); converts to/from the config
/// string form with [`OptionDef::parse`] / [`OptionDef::serialize`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TypedValue {
    /// Bool option.
    Bool(bool),
    /// Int option.
    Int(i64),
    /// Float option.
    Float(f64),
    /// Text, enum key, percent ("15%"), point ("1x2")...
    Text(String),
    /// Vector option.
    List(Vec<TypedValue>),
    /// `nil` element of a nullable vector.
    Nil,
}

impl OptionDef {
    /// The label to show in lists (`full_label`, else `label`, else the key).
    pub fn display_label(&self) -> &str {
        self.full_label.as_deref().or(self.label.as_deref()).unwrap_or(&self.key)
    }

    /// Display label of an enum value.
    pub fn enum_label(&self, value: &str) -> Option<&str> {
        let vals = self.enum_values.as_ref()?;
        let i = vals.iter().position(|v| v == value)?;
        self.enum_labels.as_ref().and_then(|l| l.get(i)).map(|s| s.as_str())
    }

    /// Check a value in config string form against type, enum and range.
    pub fn validate(&self, value: &ConfigValue) -> Result<(), ValidationError> {
        let err = |m: String| ValidationError { key: self.key.clone(), message: m };
        match (self.ty.is_vector(), value) {
            (true, ConfigValue::Scalar(_)) => return Err(err("expected a list of values".into())),
            (false, ConfigValue::Vector(_)) => return Err(err("expected a single value".into())),
            _ => {}
        }
        for s in value.as_vec() {
            if self.nullable && s == "nil" {
                continue;
            }
            self.validate_scalar(&s).map_err(err)?;
        }
        Ok(())
    }

    fn validate_scalar(&self, s: &str) -> Result<(), String> {
        let num = |s: &str| -> Result<f64, String> {
            s.trim().parse::<f64>().map_err(|_| format!("'{s}' is not a number"))
        };
        let range = |v: f64| -> Result<(), String> {
            if let Some(min) = self.min {
                if v < min {
                    return Err(format!("{v} is below the minimum {min}"));
                }
            }
            if let Some(max) = self.max {
                if v > max {
                    return Err(format!("{v} is above the maximum {max}"));
                }
            }
            Ok(())
        };
        match self.ty.scalar() {
            OptionType::Bool => match s {
                "0" | "1" | "true" | "false" => Ok(()),
                _ => Err(format!("'{s}' is not a bool (0/1)")),
            },
            OptionType::Int => {
                let v: i64 = s.trim().parse().map_err(|_| format!("'{s}' is not an integer"))?;
                range(v as f64)
            }
            OptionType::Float => range(num(s)?),
            OptionType::Percent => {
                let v = num(s.trim_end_matches('%'))?;
                range(v)
            }
            OptionType::FloatOrPercent => {
                if let Some(p) = s.strip_suffix('%') {
                    num(p).map(|_| ())
                } else {
                    range(num(s)?)
                }
            }
            OptionType::Enum => {
                if let Some(vals) = &self.enum_values {
                    if !vals.iter().any(|v| v == s)
                        && !matches!(self.gui_type.as_deref(), Some("select_open" | "f_enum_open" | "i_enum_open"))
                    {
                        return Err(format!("'{s}' is not one of {}", vals.join(", ")));
                    }
                }
                Ok(())
            }
            OptionType::Point => parse_point(s, 2).map(|_| ()),
            OptionType::Point3 => parse_point(s, 3).map(|_| ()),
            _ => {
                // Open enums on string options (e.g. filament_type) still accept anything.
                Ok(())
            }
        }
    }

    /// Parse a config string value into a typed value.
    pub fn parse(&self, value: &ConfigValue) -> Result<TypedValue, ValidationError> {
        self.validate(value)?;
        let one = |s: &str| -> TypedValue {
            if self.nullable && s == "nil" {
                return TypedValue::Nil;
            }
            match self.ty.scalar() {
                OptionType::Bool => TypedValue::Bool(s == "1" || s == "true"),
                OptionType::Int => TypedValue::Int(s.trim().parse().unwrap_or(0)),
                OptionType::Float => TypedValue::Float(s.trim().parse().unwrap_or(0.0)),
                _ => TypedValue::Text(s.to_string()),
            }
        };
        Ok(match value {
            ConfigValue::Scalar(s) => one(s),
            ConfigValue::Vector(v) => TypedValue::List(v.iter().map(|s| one(s)).collect()),
        })
    }

    /// Convert a typed value (or JSON from an agent) into the config string
    /// form, then validate it. Scalars given for a vector option become a
    /// one-element vector.
    pub fn serialize(&self, value: &TypedValue) -> Result<ConfigValue, ValidationError> {
        fn one(v: &TypedValue) -> String {
            match v {
                TypedValue::Bool(b) => if *b { "1" } else { "0" }.to_string(),
                TypedValue::Int(i) => i.to_string(),
                TypedValue::Float(f) => format_float(*f),
                TypedValue::Text(s) => s.clone(),
                TypedValue::Nil => "nil".into(),
                TypedValue::List(l) => l.iter().map(one).collect::<Vec<_>>().join(","),
            }
        }
        let cv = match (self.ty.is_vector(), value) {
            (true, TypedValue::List(l)) => ConfigValue::Vector(l.iter().map(one).collect()),
            (true, v) => ConfigValue::Vector(vec![one(v)]),
            (false, v) => ConfigValue::Scalar(one(v)),
        };
        self.validate(&cv)?;
        Ok(cv)
    }

    /// Convert a JSON value (as an agent would send it) to config form:
    /// strings are taken verbatim, numbers/bools are formatted, arrays map to vectors.
    pub fn from_json(&self, v: &serde_json::Value) -> Result<ConfigValue, ValidationError> {
        let tv = json_to_typed(v).ok_or_else(|| ValidationError {
            key: self.key.clone(),
            message: format!("unsupported JSON value {v}"),
        })?;
        self.serialize(&tv)
    }
}

fn json_to_typed(v: &serde_json::Value) -> Option<TypedValue> {
    Some(match v {
        serde_json::Value::Bool(b) => TypedValue::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                TypedValue::Int(i)
            } else {
                TypedValue::Float(n.as_f64()?)
            }
        }
        serde_json::Value::String(s) => TypedValue::Text(s.clone()),
        serde_json::Value::Array(a) => TypedValue::List(a.iter().map(json_to_typed).collect::<Option<_>>()?),
        serde_json::Value::Null => TypedValue::Nil,
        serde_json::Value::Object(_) => return None,
    })
}

/// Format a float the way Slic3r serializes doubles (shortest round-trip, no
/// trailing `.0`).
pub fn format_float(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        let s = format!("{f}");
        s
    }
}

/// Parse "XxY" / "XxYxZ".
pub fn parse_point(s: &str, dims: usize) -> Result<Vec<f64>, String> {
    let parts: Vec<&str> = s.split('x').collect();
    if parts.len() != dims {
        return Err(format!("'{s}' is not a {dims}D point (e.g. 0x0)"));
    }
    parts
        .iter()
        .map(|p| p.trim().parse::<f64>().map_err(|_| format!("'{s}' is not a point")))
        .collect()
}

/// One option reference within a layout line.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutOption {
    /// Option key.
    pub key: String,
    /// Vector index for `key#N` entries (e.g. machine limits normal/silent).
    #[serde(default)]
    pub index: Option<u32>,
    /// Label override for this placement.
    #[serde(default)]
    pub label: Option<String>,
    /// Side text override.
    #[serde(default)]
    pub sidetext: Option<String>,
}

/// One line of an option group (one or several options on a row).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutLine {
    /// Line label (None: the single option's own label).
    #[serde(default)]
    pub label: Option<String>,
    /// Line tooltip.
    #[serde(default)]
    pub tooltip: Option<String>,
    /// Wiki path for the help link.
    #[serde(default)]
    pub path: Option<String>,
    /// Options on this line.
    #[serde(default)]
    pub options: Vec<LayoutOption>,
    /// Custom widget name (e.g. `bed_shape`, `compatible_printers`).
    #[serde(default)]
    pub widget: Option<String>,
    /// C++ condition under which the line is added.
    #[serde(default)]
    pub condition: Option<String>,
}

/// An option group (titled box) on a page.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutGroup {
    /// Group title (None for untitled groups, e.g. the machine-limits legend row).
    #[serde(default)]
    pub title: Option<String>,
    /// Icon name.
    #[serde(default)]
    pub icon: Option<String>,
    /// Lines in order.
    #[serde(default)]
    pub lines: Vec<LayoutLine>,
    /// C++ condition under which the group is added.
    #[serde(default)]
    pub condition: Option<String>,
}

/// A page (sub-tab) of a settings tab.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutPage {
    /// Page title, e.g. "Quality".
    pub title: String,
    /// Icon name.
    #[serde(default)]
    pub icon: Option<String>,
    /// Groups in order.
    #[serde(default)]
    pub groups: Vec<LayoutGroup>,
    /// Template page repeated per extruder.
    #[serde(default)]
    pub extruder_page: bool,
    /// C++ condition under which the page is added.
    #[serde(default)]
    pub condition: Option<String>,
}

/// A per-object setting category ("Add settings" menu).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SettingCategory {
    /// Category name, e.g. "Quality".
    pub name: String,
    /// Icon name.
    #[serde(default)]
    pub icon: Option<String>,
    /// Option keys in the category.
    #[serde(default)]
    pub keys: Vec<String>,
}

/// The settings layout: tabs → pages → groups → lines.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Layout {
    /// Source version.
    #[serde(default)]
    pub source_version: String,
    /// `process`, `filament`, `printer` → pages.
    #[serde(default)]
    pub tabs: BTreeMap<String, Vec<LayoutPage>>,
    /// Per-object setting categories (raw, as generated).
    #[serde(default)]
    pub object_settings: serde_json::Value,
}

impl Layout {
    /// Pages of a tab (`process`, `filament` or `printer`).
    pub fn tab(&self, name: &str) -> &[LayoutPage] {
        self.tabs.get(name).map(|v| v.as_slice()).unwrap_or(&[])
    }
    /// Per-object setting categories for objects (`part == false`) or parts.
    pub fn object_categories(&self, part: bool) -> Vec<SettingCategory> {
        let v = if part {
            self.object_settings.get("part_settings").and_then(|p| p.get("categories")).or_else(|| self.object_settings.get("categories"))
        } else {
            self.object_settings.get("categories")
        };
        v.and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
    }
    /// All option keys referenced by a tab, in order.
    pub fn keys_of_tab(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for p in self.tab(name) {
            for g in &p.groups {
                for l in &g.lines {
                    for o in &l.options {
                        if seen.insert(o.key.clone()) {
                            out.push(o.key.clone());
                        }
                    }
                }
            }
        }
        out
    }
    /// Where an option appears: (tab, page, group) — first match.
    pub fn locate(&self, key: &str) -> Option<(String, String, String)> {
        for (tab, pages) in &self.tabs {
            for p in pages {
                for g in &p.groups {
                    if g.lines.iter().any(|l| l.options.iter().any(|o| o.key == key)) {
                        return Some((tab.clone(), p.title.clone(), g.title.clone().unwrap_or_default()));
                    }
                }
            }
        }
        None
    }
}

#[derive(Deserialize)]
struct OptionsFile {
    #[serde(default)]
    source_version: String,
    options: BTreeMap<String, OptionDef>,
    preset_keys: PresetKeys,
    #[serde(default)]
    extruder_option_keys: Vec<String>,
    #[serde(default)]
    filament_option_keys: Vec<String>,
    #[serde(default)]
    object_config_keys: Vec<String>,
    #[serde(default)]
    region_config_keys: Vec<String>,
}

/// The option keys of each preset type (from `Preset.cpp`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PresetKeys {
    /// Process preset keys.
    pub print: Vec<String>,
    /// Filament preset keys.
    pub filament: Vec<String>,
    /// Printer preset keys (incl. machine limits and extruder keys).
    pub printer: Vec<String>,
}

/// Extruder-variant key sets used when merging child presets.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct VariantKeys {
    /// Process keys stored per extruder variant.
    pub print_options_with_variant: Vec<String>,
    /// Filament keys stored per extruder variant.
    pub filament_options_with_variant: Vec<String>,
    /// Printer keys stored per variant (stride 1).
    pub printer_options_with_variant_1: Vec<String>,
    /// Printer keys stored per variant (stride 2: normal/silent).
    pub printer_options_with_variant_2: Vec<String>,
    /// Filament keys overriding extruder settings (nullable).
    pub filament_extruder_override_keys: Vec<String>,
}

/// All option metadata.
pub struct Registry {
    /// Version of the source the data was generated from.
    pub source_version: String,
    options: BTreeMap<String, OptionDef>,
    /// Keys per preset type.
    pub preset_keys: PresetKeys,
    /// `PrintConfigDef::extruder_option_keys()`.
    pub extruder_option_keys: Vec<String>,
    /// `PrintConfigDef::filament_option_keys()`.
    pub filament_option_keys: Vec<String>,
    /// Keys of `PrintObjectConfig`.
    pub object_config_keys: Vec<String>,
    /// Keys of `PrintRegionConfig`.
    pub region_config_keys: Vec<String>,
    /// Variant key sets.
    pub variant_keys: VariantKeys,
}

static OPTIONS_JSON: &str = include_str!("../data/options.json");
static LAYOUT_JSON: &str = include_str!("../data/layout.json");
static VARIANT_JSON: &str = include_str!("../data/variant_keys.json");

/// The global option registry (parsed once from the embedded data).
pub fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| {
        let f: OptionsFile = serde_json::from_str(OPTIONS_JSON).expect("embedded options.json is valid");
        let variant_keys: VariantKeys = serde_json::from_str(VARIANT_JSON).expect("embedded variant_keys.json is valid");
        Registry {
            source_version: f.source_version,
            options: f.options,
            preset_keys: f.preset_keys,
            extruder_option_keys: f.extruder_option_keys,
            filament_option_keys: f.filament_option_keys,
            object_config_keys: f.object_config_keys,
            region_config_keys: f.region_config_keys,
            variant_keys,
        }
    })
}

/// The settings layout (parsed once from the embedded data).
pub fn layout() -> &'static Layout {
    static L: OnceLock<Layout> = OnceLock::new();
    L.get_or_init(|| serde_json::from_str(LAYOUT_JSON).expect("embedded layout.json is valid"))
}

impl Registry {
    /// Metadata of `key`.
    pub fn get(&self, key: &str) -> Option<&OptionDef> {
        self.options.get(key)
    }
    /// All options, sorted by key.
    pub fn all(&self) -> impl Iterator<Item = &OptionDef> {
        self.options.values()
    }
    /// Number of options.
    pub fn len(&self) -> usize {
        self.options.len()
    }
    /// True if there are no options (never, for the embedded data).
    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
    }
    /// Case-insensitive search over labels, keys, category and tooltip.
    ///
    /// Ranking: exact key/label match; the whole phrase in the label (at a
    /// word start, then anywhere); every query word in the label; the phrase
    /// in the key (spaces match `_`); the phrase in the category; the phrase
    /// in the tooltip; every word in the tooltip. Ties prefer simple-mode
    /// options over advanced/develop ones, then shorter labels, then the key.
    pub fn search(&self, query: &str) -> Vec<&OptionDef> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let q_key = q.replace(' ', "_");
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut scored: Vec<(u8, OptionMode, usize, &OptionDef)> = self
            .options
            .values()
            .filter_map(|o| {
                let labels: Vec<String> =
                    [&o.label, &o.full_label].iter().filter_map(|s| s.as_deref()).map(|s| s.to_lowercase()).collect();
                let at_word_start = |l: &str| {
                    l.match_indices(&q).any(|(i, _)| i == 0 || !l.as_bytes()[i - 1].is_ascii_alphanumeric())
                };
                let tooltip = o.tooltip.as_deref().unwrap_or("").to_lowercase();
                let category = o.category.as_deref().unwrap_or("").to_lowercase();
                let score = if o.key == q || o.key == q_key || labels.iter().any(|l| *l == q) {
                    0
                } else if labels.iter().any(|l| at_word_start(l)) {
                    1
                } else if labels.iter().any(|l| l.contains(&q)) {
                    2
                } else if words.len() > 1 && labels.iter().any(|l| words.iter().all(|w| l.contains(w))) {
                    3
                } else if o.key.contains(&q_key) {
                    4
                } else if category.contains(&q) {
                    5
                } else if tooltip.contains(&q) {
                    6
                } else if words.len() > 1 && words.iter().all(|w| tooltip.contains(w) || o.key.contains(w)) {
                    7
                } else {
                    return None;
                };
                let label_len = labels.first().map(|l| l.len()).unwrap_or(o.key.len());
                Some((score, o.mode, label_len, o))
            })
            .collect();
        scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.key.cmp(&b.3.key)));
        scored.into_iter().map(|(_, _, _, o)| o).collect()
    }
    /// The default value of `key` in config form.
    pub fn default_value(&self, key: &str) -> Option<&ConfigValue> {
        self.get(key).and_then(|o| o.default.as_ref())
    }
    /// Validate every known key of `config`; unknown keys are ignored.
    pub fn validate_config(&self, config: &Config) -> Vec<ValidationError> {
        config
            .iter()
            .filter_map(|(k, v)| self.get(k).and_then(|d| d.validate(v).err()))
            .collect()
    }
    /// True if the key may be overridden per object / part.
    pub fn is_per_object(&self, key: &str) -> bool {
        self.get(key).map(|o| o.per_object).unwrap_or(false)
    }
    /// Filament keys that override the printer's extruder settings.
    pub fn is_filament_override_key(&self, key: &str) -> bool {
        self.variant_keys.filament_extruder_override_keys.iter().any(|k| k == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_loads() {
        let r = registry();
        assert!(r.len() > 500, "{} options", r.len());
        let lh = r.get("layer_height").unwrap();
        assert_eq!(lh.ty, OptionType::Float);
        assert_eq!(lh.default, Some(ConfigValue::Scalar("0.2".into())));
        assert_eq!(lh.sidetext.as_deref(), Some("mm"));
        assert!(lh.validate(&"0.28".into()).is_ok());
        assert!(lh.validate(&"-1".into()).is_err());
        assert!(lh.validate(&"abc".into()).is_err());
        let seam = r.get("seam_position").unwrap();
        assert_eq!(seam.ty, OptionType::Enum);
        assert!(seam.validate(&"aligned".into()).is_ok());
        assert!(seam.validate(&"bogus".into()).is_err());
        assert!(r.get("nozzle_diameter").unwrap().ty.is_vector());
        assert!(!r.preset_keys.print.is_empty());
    }

    #[test]
    fn search_ranking() {
        let r = registry();
        let res = r.search("infill density");
        assert_eq!(res[0].key, "sparse_infill_density", "{:?}", res.iter().take(5).map(|o| &o.key).collect::<Vec<_>>());
        assert_eq!(r.search("layer_height")[0].key, "layer_height");
        assert_eq!(r.search("Layer height")[0].key, "layer_height");
        assert!(r.search("").is_empty());
    }

    #[test]
    fn typed_roundtrip() {
        let r = registry();
        let d = r.get("sparse_infill_density").unwrap();
        let v = d.from_json(&serde_json::json!("20%")).unwrap();
        assert_eq!(v, ConfigValue::Scalar("20%".into()));
        let w = r.get("wall_loops").unwrap();
        assert_eq!(w.from_json(&serde_json::json!(3)).unwrap(), ConfigValue::Scalar("3".into()));
        assert!(w.from_json(&serde_json::json!(2.5)).is_err());
        let n = r.get("nozzle_diameter").unwrap();
        assert_eq!(n.from_json(&serde_json::json!(0.4)).unwrap(), ConfigValue::Vector(vec!["0.4".into()]));
        assert_eq!(n.parse(&ConfigValue::Vector(vec!["0.4".into()])).unwrap(), TypedValue::List(vec![TypedValue::Float(0.4)]));
    }

    #[test]
    fn layout_loads() {
        let l = layout();
        let process = l.tab("process");
        assert!(!process.is_empty());
        assert_eq!(process[0].title, "Quality");
        assert!(l.keys_of_tab("process").contains(&"layer_height".to_string()));
        assert!(!l.tab("filament").is_empty());
        assert!(!l.tab("printer").is_empty());
    }
}
