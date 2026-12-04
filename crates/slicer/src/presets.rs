//! System and user presets, resolved exactly like Bambu Studio's
//! `PresetBundle` / `PresetCollection`:
//!
//! * vendor bundles (`profiles/BBL.json` + `BBL/{machine,process,filament}`)
//!   are loaded in list order; each preset starts from its `inherits` parent
//!   (or the type's default preset), applies its `include` templates, then its
//!   own keys; non-instantiable entries are kept only as parents;
//! * user presets (`user/<uid>/{machine,filament,process}[/base]/*.json` and
//!   our own `app_data()/presets/...`) are diffs on top of a system parent,
//!   merged per extruder variant;
//! * compatibility follows `is_compatible_with_printer` /
//!   `is_compatible_with_print` (`compatible_printers`, `compatible_prints`,
//!   `*_condition` expressions, vendor match, user printers inheriting from a
//!   compatible system printer).
//!
//! Every preset keeps its fully resolved [`Config`] and the keys from its own
//! file, so [`PresetBundle::diff_to_parent`] can show "modified" options the way
//! the settings tabs do.

use crate::condition;
use crate::config::{Config, ConfigValue};
use crate::options::{OptionType, registry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Errors from preset loading and editing.
#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    /// File system error.
    #[error("{path}: {source}")]
    Io {
        /// Path involved.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
    /// Invalid JSON.
    #[error("{path}: invalid JSON: {message}")]
    Json {
        /// Path involved.
        path: PathBuf,
        /// Parser message.
        message: String,
    },
    /// A preset was not found.
    #[error("{kind:?} preset '{name}' not found")]
    NotFound {
        /// Preset kind.
        kind: PresetKind,
        /// Preset name.
        name: String,
    },
    /// The operation is not allowed (e.g. editing a system preset).
    #[error("{0}")]
    Invalid(String),
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> PresetError + '_ {
    move |source| PresetError::Io { path: path.to_path_buf(), source }
}

/// The three preset types (named as in the profile JSON `type` field).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetKind {
    /// Process ("print settings").
    Process,
    /// Filament.
    Filament,
    /// Printer ("machine").
    Machine,
}

impl PresetKind {
    /// All kinds.
    pub const ALL: [PresetKind; 3] = [PresetKind::Process, PresetKind::Filament, PresetKind::Machine];
    /// The `type` string / sub-directory name: `process`, `filament`, `machine`.
    pub fn as_str(self) -> &'static str {
        match self {
            PresetKind::Process => "process",
            PresetKind::Filament => "filament",
            PresetKind::Machine => "machine",
        }
    }
    /// Parse `process`/`print`, `filament`, `machine`/`printer`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "process" | "print" => Some(PresetKind::Process),
            "filament" => Some(PresetKind::Filament),
            "machine" | "printer" => Some(PresetKind::Machine),
            _ => None,
        }
    }
    /// The `*_settings_id` key naming the preset inside a config.
    pub fn settings_id_key(self) -> &'static str {
        match self {
            PresetKind::Process => "print_settings_id",
            PresetKind::Filament => "filament_settings_id",
            PresetKind::Machine => "printer_settings_id",
        }
    }
    fn option_keys(self) -> &'static [String] {
        let r = registry();
        match self {
            PresetKind::Process => &r.preset_keys.print,
            PresetKind::Filament => &r.preset_keys.filament,
            PresetKind::Machine => &r.preset_keys.printer,
        }
    }
}

/// Where a preset comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetSource {
    /// A vendor (system) profile; read-only.
    System,
    /// A user preset in the official app's data dir (read-only for us).
    OfficialUser,
    /// A user preset in our own data dir (editable).
    User,
    /// Embedded in a project 3MF.
    Project,
}

/// One resolved preset.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    /// Preset name (unique per kind).
    pub name: String,
    /// Preset kind.
    pub kind: PresetKind,
    /// Origin.
    pub source: PresetSource,
    /// Vendor id (e.g. `BBL`) of the preset or of its system ancestor.
    pub vendor: Option<String>,
    /// Direct parent (`inherits`), if any.
    pub inherits: Option<String>,
    /// Bambu setting id (e.g. `GP004`).
    pub setting_id: Option<String>,
    /// Base setting id of a user preset (from its `.info`).
    pub base_id: Option<String>,
    /// Filament id (e.g. `GFA00`), filaments only.
    pub filament_id: Option<String>,
    /// Display alias (name before ` @`), e.g. "Bambu PLA Basic".
    pub alias: String,
    /// Description text.
    pub description: Option<String>,
    /// Can be selected (system `instantiation != false`, user presets visible).
    pub instantiable: bool,
    /// Profile version.
    pub version: Option<String>,
    /// Owner user id (user presets).
    pub user_id: Option<String>,
    /// Last update (unix seconds, user presets).
    pub updated_time: Option<i64>,
    /// Source file.
    pub file: Option<PathBuf>,
    /// Fully resolved config (all keys of the preset type).
    #[serde(skip)]
    pub config: Config,
    /// Keys as written in the preset's own file (before inheritance).
    #[serde(skip)]
    pub own: Config,
}

impl Preset {
    /// True for system (vendor) presets.
    pub fn is_system(&self) -> bool {
        self.source == PresetSource::System
    }
    /// True for any user preset (official or ours).
    pub fn is_user(&self) -> bool {
        matches!(self.source, PresetSource::User | PresetSource::OfficialUser)
    }
    /// The resolved config.
    pub fn config(&self) -> &Config {
        &self.config
    }
    /// `filament_type` (filaments).
    pub fn filament_type(&self) -> Option<&str> {
        self.config.str("filament_type")
    }
    /// Default colour (filaments).
    pub fn filament_colour(&self) -> Option<&str> {
        self.config.str("default_filament_colour").filter(|s| !s.is_empty()).or_else(|| self.config.str("filament_colour"))
    }
    /// Nozzle diameter (printers).
    pub fn nozzle_diameter(&self) -> Option<f64> {
        self.config.f64("nozzle_diameter")
    }
    /// `printer_model` (printers).
    pub fn printer_model(&self) -> Option<&str> {
        self.config.str("printer_model")
    }
}

/// A printer model of a vendor (from `machine/<model>.json`, type `machine_model`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PrinterModel {
    /// Model name, e.g. "Bambu Lab A1".
    pub name: String,
    /// Vendor id, e.g. `BBL`.
    pub vendor: String,
    /// Bambu model id (e.g. `N2S` for A1, `N1` for A1 mini).
    pub model_id: Option<String>,
    /// Family, e.g. `BBL-3DP`.
    pub family: Option<String>,
    /// Available nozzle diameters ("0.4", "0.2", ...), in profile order.
    pub nozzle_diameters: Vec<String>,
    /// Printer preset per nozzle diameter (system presets, instantiable).
    pub variants: Vec<PrinterVariant>,
    /// Bed model file name (`bbl-3dp-X1.stl`) and resolved path.
    pub bed_model: Option<String>,
    /// Resolved bed model path, if it exists.
    pub bed_model_path: Option<PathBuf>,
    /// Bed texture file name (`bbl-3dp-logo.svg`).
    pub bed_texture: Option<String>,
    /// Resolved bed texture path, if it exists.
    pub bed_texture_path: Option<PathBuf>,
    /// Hotend model file name.
    pub hotend_model: Option<String>,
    /// Cover image (`<model>_cover.png`), if it exists.
    pub cover_image: Option<PathBuf>,
    /// Default bed type, e.g. "Textured PEI Plate".
    pub default_bed_type: Option<String>,
    /// Bed types this model does not support.
    pub not_support_bed_type: Vec<String>,
    /// Image bed type size hint.
    pub image_bed_type: Option<String>,
    /// Default materials offered by the wizard.
    pub default_materials: Vec<String>,
    /// Raw JSON of the model file.
    pub raw: serde_json::Value,
}

/// One nozzle variant of a printer model.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PrinterVariant {
    /// Nozzle diameter string ("0.4").
    pub nozzle: String,
    /// Printer preset name ("Bambu Lab A1 0.4 nozzle").
    pub preset: String,
}

/// A loaded vendor bundle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VendorInfo {
    /// Vendor id (file stem, e.g. `BBL`).
    pub id: String,
    /// Display name (`name` field, e.g. "Bambulab").
    pub name: String,
    /// Bundle version.
    pub version: String,
    /// Directory containing the vendor's files.
    pub dir: PathBuf,
}

/// One option that differs from the parent.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OptionChange {
    /// Option key.
    pub key: String,
    /// Label (from option metadata).
    pub label: Option<String>,
    /// Value in this preset.
    pub value: Option<ConfigValue>,
    /// Value in the parent.
    pub parent_value: Option<ConfigValue>,
}

/// Result of comparing a preset with its parent.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresetDiff {
    /// Preset name.
    pub name: String,
    /// Parent compared against (system ancestor), if any.
    pub parent: Option<String>,
    /// Changed options (identity keys like `*_settings_id`, `inherits` are skipped).
    pub changes: Vec<OptionChange>,
}

/// Where to load presets from.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoadOptions {
    /// Directory with `<Vendor>.json` + `<Vendor>/` (system profiles).
    pub profiles_dir: PathBuf,
    /// Vendors to load (`BBL` first; empty = only BBL).
    pub vendors: Vec<String>,
    /// Official user preset dirs (`.../user/<uid>`), loaded read-only.
    pub official_user_dirs: Vec<PathBuf>,
    /// Our own writable user preset dir (`app_data()/presets`).
    pub user_dir: Option<PathBuf>,
}

impl LoadOptions {
    /// The default locations: the newer of the official app's bundled profiles
    /// and its synced `system/` copy, all official user dirs, and
    /// `app_data()/presets`.
    pub fn default_locations() -> Self {
        let bundled = bambu_core::paths::bambu_studio_resources().join("profiles");
        let synced = bambu_core::paths::bambu_studio_data().join("system");
        let ver = |dir: &Path| -> Option<Vec<u32>> {
            let s = std::fs::read_to_string(dir.join("BBL.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&s).ok()?;
            Some(v["version"].as_str()?.split('.').filter_map(|p| p.parse().ok()).collect())
        };
        let profiles_dir = match (ver(&bundled), ver(&synced)) {
            (Some(a), Some(b)) if b > a => synced,
            (None, Some(_)) => synced,
            _ => bundled,
        };
        let mut official_user_dirs = Vec::new();
        if let Ok(rd) = std::fs::read_dir(bambu_core::paths::bambu_studio_data().join("user")) {
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            v.sort();
            // Real accounts (numeric ids) before "default".
            v.sort_by_key(|p| p.file_name().map(|n| n == "default").unwrap_or(false));
            official_user_dirs = v;
        }
        LoadOptions {
            profiles_dir,
            vendors: vec!["BBL".into()],
            official_user_dirs,
            user_dir: Some(bambu_core::paths::app_data().join("presets")),
        }
    }
}

/// Metadata keys of profile JSON files (not config options).
const META_KEYS: &[&str] = &[
    "name",
    "inherits",
    "instantiation",
    "setting_id",
    "filament_id",
    "from",
    "type",
    "description",
    "include",
    "version",
    "url",
    "is_custom_defined",
    "base_id",
    "user_id",
    "updated_time",
];

/// All presets and printer models.
#[derive(Clone, Debug, Default)]
pub struct PresetBundle {
    /// Loaded vendors.
    pub vendors: Vec<VendorInfo>,
    /// Printer models of all vendors.
    pub models: Vec<PrinterModel>,
    presets: Vec<Preset>,
    index: HashMap<(PresetKind, String), usize>,
    /// Non-instantiable vendor parents (`fdm_process_common` ...), by kind+name.
    templates: HashMap<(PresetKind, String), Config>,
    defaults: HashMap<PresetKind, Config>,
    /// Problems found while loading (skipped files etc.).
    pub warnings: Vec<String>,
    user_dir: Option<PathBuf>,
}

/// The default ("empty") preset config of a kind: every option of the type at
/// its default value, plus the UI identity keys.
pub fn default_config(kind: PresetKind) -> Config {
    let r = registry();
    let mut c = Config::new();
    for key in kind.option_keys() {
        let v = match r.get(key) {
            Some(def) => {
                let mut v = def.default.clone().unwrap_or_else(|| empty_value(def.ty));
                // Nullable filament override keys default to nil.
                if kind == PresetKind::Filament && def.nullable && r.is_filament_override_key(key) {
                    v = ConfigValue::Vector(vec!["nil".into()]);
                }
                v
            }
            None => continue,
        };
        c.set(key.clone(), v);
    }
    let extra: &[(&str, ConfigValue)] = match kind {
        PresetKind::Process => &[],
        PresetKind::Filament => &[],
        PresetKind::Machine => &[],
    };
    let _ = extra;
    let empty_s = || ConfigValue::Scalar(String::new());
    match kind {
        PresetKind::Process => {
            c.0.entry("print_settings_id".into()).or_insert_with(empty_s);
            c.0.entry("compatible_printers_condition".into()).or_insert_with(empty_s);
            c.0.entry("inherits".into()).or_insert_with(empty_s);
        }
        PresetKind::Filament => {
            c.set("filament_settings_id", vec![""]);
            c.0.entry("compatible_printers_condition".into()).or_insert_with(empty_s);
            c.0.entry("inherits".into()).or_insert_with(empty_s);
        }
        PresetKind::Machine => {
            for k in ["printer_settings_id", "printer_model", "printer_variant", "default_print_profile", "inherits"] {
                c.0.entry(k.into()).or_insert_with(empty_s);
            }
            if !c.has("thumbnail_size") {
                c.set("thumbnail_size", registry().default_value("thumbnail_size").cloned().unwrap_or(ConfigValue::Vector(vec![])));
            }
            c.0.entry("default_filament_profile".into()).or_insert_with(|| ConfigValue::Vector(vec![]));
        }
    }
    c
}

fn empty_value(ty: OptionType) -> ConfigValue {
    if ty.is_vector() { ConfigValue::Vector(vec![]) } else { ConfigValue::Scalar(String::new()) }
}

fn read_json(path: &Path) -> Result<serde_json::Map<String, serde_json::Value>, PresetError> {
    let s = std::fs::read_to_string(path).map_err(io_err(path))?;
    let v: serde_json::Value =
        serde_json::from_str(&s).map_err(|e| PresetError::Json { path: path.to_path_buf(), message: e.to_string() })?;
    match v {
        serde_json::Value::Object(m) => Ok(m),
        _ => Err(PresetError::Json { path: path.to_path_buf(), message: "not an object".into() }),
    }
}

fn split_meta(j: &serde_json::Map<String, serde_json::Value>) -> (BTreeMap<String, serde_json::Value>, Config) {
    let mut meta = BTreeMap::new();
    let mut cfg = Config::new();
    for (k, v) in j {
        if META_KEYS.iter().any(|m| m.eq_ignore_ascii_case(k)) {
            meta.insert(k.to_ascii_lowercase(), v.clone());
        } else if let Some(cv) = crate::config::json_to_value(v) {
            cfg.0.insert(k.clone(), cv);
        }
    }
    (meta, cfg)
}

fn meta_str(meta: &BTreeMap<String, serde_json::Value>, k: &str) -> Option<String> {
    match meta.get(k)? {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn alias_of(name: &str) -> String {
    match name.find('@') {
        Some(p) => name[..p].trim_end().to_string(),
        None => name.to_string(),
    }
}

/// `Preset::normalize`: resize filament vectors to the number of filaments.
fn normalize(kind: PresetKind, cfg: &mut Config) {
    if kind != PresetKind::Filament {
        return;
    }
    let Some(ConfigValue::Vector(d)) = cfg.get("filament_diameter") else { return };
    let n = d.len().max(1);
    let r = registry();
    let variant = &r.variant_keys.filament_options_with_variant;
    for key in &r.preset_keys.filament {
        if key == "compatible_prints" || key == "compatible_printers" || variant.contains(key) || key.starts_with("filament_dev_") {
            continue;
        }
        if let Some(ConfigValue::Vector(v)) = cfg.0.get_mut(key) {
            if v.len() != n {
                let fill = r.default_value(key).and_then(|d| d.first().map(String::from)).or_else(|| v.last().cloned());
                if let Some(fill) = fill {
                    v.resize(n, fill);
                } else {
                    v.truncate(n);
                }
            }
        }
    }
    if let Some(ConfigValue::Vector(v)) = cfg.0.get_mut("filament_settings_id") {
        v.resize(n, String::new());
    }
}

/// Merge a child's own keys onto the parent config like
/// `DynamicPrintConfig::update_diff_values_to_child_config`.
fn merge_child(kind: PresetKind, parent: &Config, child: &Config) -> Config {
    let r = registry();
    let vk = &r.variant_keys;
    let (id_name, variant_name, set1, set2): (Option<&str>, &str, &[String], &[String]) = match kind {
        PresetKind::Process => (Some("print_extruder_id"), "print_extruder_variant", &vk.print_options_with_variant, &[]),
        PresetKind::Machine => (
            Some("printer_extruder_id"),
            "printer_extruder_variant",
            &vk.printer_options_with_variant_1,
            &vk.printer_options_with_variant_2,
        ),
        PresetKind::Filament => (None, "filament_extruder_variant", &vk.filament_options_with_variant, &[]),
    };
    let mut out = parent.clone();
    // extend_default_config_length: take variant/id lists from the parent when missing.
    let cur_variants = parent.vec(variant_name);
    let target_variants = child.get(variant_name).map(|v| v.as_vec());
    let cur_ids = id_name.map(|k| parent.vec(k)).unwrap_or_default();
    let target_ids = id_name.and_then(|k| child.get(k).map(|v| v.as_vec())).unwrap_or_default();
    let variant_index: Vec<i64> = match &target_variants {
        None => vec![0],
        Some(tv) if cur_variants.is_empty() => {
            let _ = tv;
            vec![0]
        }
        Some(tv) => cur_variants
            .iter()
            .enumerate()
            .map(|(i, cv)| {
                tv.iter()
                    .enumerate()
                    .position(|(j, t)| t == cv && (cur_ids.is_empty() || target_ids.is_empty() || cur_ids.get(i) == target_ids.get(j)))
                    .map(|j| j as i64)
                    .unwrap_or(-1)
            })
            .collect(),
    };
    for (key, tv) in child.iter() {
        if Some(key.as_str()) == id_name || key == variant_name {
            continue;
        }
        let Some(sv) = out.0.get_mut(key) else { continue };
        if sv == tv {
            continue;
        }
        let in1 = set1.contains(key);
        let in2 = set2.contains(key);
        let simple = !sv.is_vector() || r.is_filament_override_key(key) || (!in1 && !in2);
        if simple || target_variants.is_none() {
            *sv = tv.clone();
            continue;
        }
        let stride = if in2 { 2 } else { 1 };
        let (ConfigValue::Vector(dst), ConfigValue::Vector(src)) = (&mut *sv, tv) else {
            *sv = tv.clone();
            continue;
        };
        if dst.len() != variant_index.len() * stride {
            *sv = tv.clone();
            continue;
        }
        for (i, &di) in variant_index.iter().enumerate() {
            if di < 0 {
                continue;
            }
            for j in 0..stride {
                let s = di as usize * stride + j;
                if s < src.len() && src[di as usize * stride] != "nil" {
                    dst[i * stride + j] = src[s].clone();
                }
            }
        }
    }
    out
}

impl PresetBundle {
    /// Load from the default locations ([`LoadOptions::default_locations`]).
    pub fn load_default() -> Result<Self, PresetError> {
        Self::load(&LoadOptions::default_locations())
    }

    /// Load system vendors and user presets.
    pub fn load(opts: &LoadOptions) -> Result<Self, PresetError> {
        let mut b = PresetBundle::default();
        for k in PresetKind::ALL {
            b.defaults.insert(k, default_config(k));
        }
        let vendors = if opts.vendors.is_empty() { vec!["BBL".to_string()] } else { opts.vendors.clone() };
        for v in &vendors {
            b.load_vendor(&opts.profiles_dir, v)?;
        }
        for dir in &opts.official_user_dirs {
            b.load_user_dir(dir, PresetSource::OfficialUser);
        }
        if let Some(dir) = &opts.user_dir {
            b.user_dir = Some(dir.clone());
            b.load_user_dir(dir, PresetSource::User);
        }
        Ok(b)
    }

    /// Load one vendor bundle (`<profiles_dir>/<vendor>.json`).
    pub fn load_vendor(&mut self, profiles_dir: &Path, vendor: &str) -> Result<(), PresetError> {
        let index_path = profiles_dir.join(format!("{vendor}.json"));
        let index = read_json(&index_path)?;
        let dir = profiles_dir.join(vendor);
        self.vendors.push(VendorInfo {
            id: vendor.to_string(),
            name: index.get("name").and_then(|v| v.as_str()).unwrap_or(vendor).to_string(),
            version: index.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            dir: dir.clone(),
        });
        let version = index.get("version").and_then(|v| v.as_str()).map(String::from);
        let list = |key: &str| -> Vec<(String, String)> {
            index
                .get(key)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|e| Some((e.get("name")?.as_str()?.to_string(), e.get("sub_path")?.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        };
        // Printer models.
        for (_name, sub) in list("machine_model_list") {
            let path = dir.join(&sub);
            match read_json(&path) {
                Ok(j) => self.models.push(self.make_model(vendor, profiles_dir, &dir, j)),
                Err(e) => self.warnings.push(e.to_string()),
            }
        }
        for (kind, key) in [
            (PresetKind::Process, "process_list"),
            (PresetKind::Filament, "filament_list"),
            (PresetKind::Machine, "machine_list"),
        ] {
            // Per-kind maps, like `configs` / `filament_id_maps` in parse_subfile.
            let mut configs: HashMap<String, Config> = HashMap::new();
            let mut fil_ids: HashMap<String, String> = HashMap::new();
            let mut descriptions: HashMap<String, String> = HashMap::new();
            for (list_name, sub) in list(key) {
                let path = dir.join(&sub);
                let j = match read_json(&path) {
                    Ok(j) => j,
                    Err(e) => {
                        self.warnings.push(e.to_string());
                        continue;
                    }
                };
                let (meta, src) = split_meta(&j);
                let name = meta_str(&meta, "name").unwrap_or_default();
                let instantiation = meta_str(&meta, "instantiation").unwrap_or_default();
                let inherits = meta_str(&meta, "inherits");
                let mut filament_id = meta_str(&meta, "filament_id").unwrap_or_default();
                let mut description = None;
                let base = match &inherits {
                    Some(parent) => match configs.get(parent) {
                        Some(c) => {
                            if filament_id.is_empty() && kind == PresetKind::Filament {
                                filament_id = fil_ids.get(parent).cloned().unwrap_or_default();
                            }
                            description = descriptions.get(parent).cloned();
                            c.clone()
                        }
                        None => {
                            self.warnings.push(format!("{}: can not find inherits {parent} for {name}", path.display()));
                            continue;
                        }
                    },
                    None => self.defaults[&kind].clone(),
                };
                let mut cfg = base;
                // includes
                let includes: Vec<String> = match meta.get("include") {
                    Some(serde_json::Value::String(s)) => vec![s.clone()],
                    Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
                    _ => vec![],
                };
                for inc in includes {
                    match configs.get(&inc) {
                        Some(ic) => {
                            let def = &self.defaults[&kind];
                            for (k, v) in ic.iter() {
                                if def.get(k) != Some(v) {
                                    cfg.0.insert(k.clone(), v.clone());
                                }
                            }
                        }
                        None => self.warnings.push(format!("can not find include {inc} for {name}")),
                    }
                }
                if let Some(d) = meta_str(&meta, "description") {
                    description = Some(d);
                }
                if let Some(d) = &description {
                    descriptions.insert(name.clone(), d.clone());
                }
                cfg.apply(&src);
                if instantiation == "false" {
                    if name.is_empty() || name.contains("gcode") {
                        configs.insert(list_name.clone(), src.clone());
                    } else {
                        configs.insert(name.clone(), cfg.clone());
                        self.templates.insert((kind, name.clone()), cfg);
                    }
                    if kind == PresetKind::Filament && !filament_id.is_empty() {
                        fil_ids.insert(name.clone(), filament_id);
                    }
                    continue;
                } else if instantiation.is_empty() && (name.is_empty() || name.contains("gcode")) {
                    configs.insert(list_name.clone(), src.clone());
                    continue;
                }
                normalize(kind, &mut cfg);
                let def = &self.defaults[&kind];
                cfg.retain(|k| def.has(k));
                if kind == PresetKind::Machine {
                    let model = cfg.str("printer_model").unwrap_or("");
                    let variant = cfg.str("printer_variant").unwrap_or("");
                    let ok = self
                        .models
                        .iter()
                        .any(|m| m.vendor == vendor && m.name == model && m.nozzle_diameters.iter().any(|n| n == variant));
                    if !ok {
                        self.warnings.push(format!("{name}: invalid printer model/variant '{model}'/'{variant}', ignored"));
                        continue;
                    }
                }
                if self.index.contains_key(&(kind, name.clone())) {
                    self.warnings.push(format!("{name}: duplicated preset, ignored"));
                    continue;
                }
                if kind == PresetKind::Filament {
                    if filament_id.is_empty() {
                        self.warnings.push(format!("{name}: no filament_id, ignored"));
                        continue;
                    }
                    fil_ids.insert(name.clone(), filament_id.clone());
                }
                configs.insert(name.clone(), cfg.clone());
                let preset = Preset {
                    name: name.clone(),
                    kind,
                    source: PresetSource::System,
                    vendor: Some(vendor.to_string()),
                    inherits: inherits.clone(),
                    setting_id: meta_str(&meta, "setting_id"),
                    base_id: None,
                    filament_id: if filament_id.is_empty() { None } else { Some(filament_id) },
                    alias: alias_of(&name),
                    description,
                    instantiable: true,
                    version: version.clone(),
                    user_id: None,
                    updated_time: None,
                    file: Some(path),
                    config: cfg,
                    own: src,
                };
                self.insert(preset);
            }
        }
        // Fill the model variants from the loaded printer presets.
        for m in self.models.iter_mut().filter(|m| m.vendor == vendor) {
            let mut vars: Vec<PrinterVariant> = self
                .presets
                .iter()
                .filter(|p| p.kind == PresetKind::Machine && p.is_system() && p.config.str("printer_model") == Some(&m.name))
                .map(|p| PrinterVariant { nozzle: p.config.str("printer_variant").unwrap_or("").to_string(), preset: p.name.clone() })
                .collect();
            vars.sort_by(|a, b| a.nozzle.parse::<f64>().unwrap_or(0.0).total_cmp(&b.nozzle.parse::<f64>().unwrap_or(0.0)));
            m.variants = vars;
        }
        Ok(())
    }

    fn make_model(&self, vendor: &str, profiles_dir: &Path, dir: &Path, j: serde_json::Map<String, serde_json::Value>) -> PrinterModel {
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).map(String::from).filter(|s| !s.is_empty());
        let list = |k: &str| s(k).map(|v| v.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        let name = s("name").unwrap_or_default();
        let find = |file: &Option<String>| -> Option<PathBuf> {
            let f = file.as_ref()?;
            [dir.join(f), profiles_dir.join(f)].into_iter().find(|p| p.exists())
        };
        let bed_model = s("bed_model");
        let bed_texture = s("bed_texture");
        let cover = [dir.join(format!("{name}_cover.png")), profiles_dir.join(vendor).join(format!("{name}_cover.png"))]
            .into_iter()
            .find(|p| p.exists());
        PrinterModel {
            vendor: vendor.to_string(),
            model_id: s("model_id"),
            family: s("family"),
            nozzle_diameters: list("nozzle_diameter"),
            variants: vec![],
            bed_model_path: find(&bed_model),
            bed_model,
            bed_texture_path: find(&bed_texture),
            bed_texture,
            hotend_model: s("hotend_model"),
            cover_image: cover,
            default_bed_type: s("default_bed_type"),
            not_support_bed_type: list("not_support_bed_type"),
            image_bed_type: s("image_bed_type"),
            default_materials: list("default_materials"),
            raw: serde_json::Value::Object(j.clone()),
            name,
        }
    }

    fn insert(&mut self, p: Preset) {
        let key = (p.kind, p.name.clone());
        if let Some(&i) = self.index.get(&key) {
            self.presets[i] = p;
        } else {
            self.index.insert(key, self.presets.len());
            self.presets.push(p);
        }
    }

    fn remove_entry(&mut self, kind: PresetKind, name: &str) -> Option<Preset> {
        let i = self.index.remove(&(kind, name.to_string()))?;
        let p = self.presets.remove(i);
        for v in self.index.values_mut() {
            if *v > i {
                *v -= 1;
            }
        }
        Some(p)
    }

    /// Load user presets from `<dir>/{machine,process,filament}[/base]/*.json`.
    pub fn load_user_dir(&mut self, dir: &Path, source: PresetSource) {
        // Machines first so filament/process compatibility can see them (order
        // doesn't affect resolution: user presets only inherit system ones or
        // custom roots in base/).
        for kind in [PresetKind::Machine, PresetKind::Process, PresetKind::Filament] {
            let kd = dir.join(kind.as_str());
            self.load_user_kind_dir(&kd.join("base"), kind, source);
            self.load_user_kind_dir(&kd, kind, source);
        }
    }

    fn load_user_kind_dir(&mut self, dir: &Path, kind: PresetKind, source: PresetSource) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        files.sort();
        for path in files {
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            if let Some(existing) = self.get(kind, &name) {
                // Our own presets shadow the official app's user presets; never system ones.
                if !(source == PresetSource::User && existing.source == PresetSource::OfficialUser) {
                    continue;
                }
            }
            match self.read_user_preset(&path, &name, kind, source) {
                Ok(Some(p)) => self.insert(p),
                Ok(None) => {}
                Err(e) => self.warnings.push(e.to_string()),
            }
        }
    }

    fn read_user_preset(&self, path: &Path, name: &str, kind: PresetKind, source: PresetSource) -> Result<Option<Preset>, PresetError> {
        let j = read_json(path)?;
        let (meta, own) = split_meta(&j);
        let version = meta_str(&meta, "version");
        let major_ok = version.as_deref().and_then(|v| v.split('.').next()?.parse::<u32>().ok()).map(|m| m <= 2);
        if major_ok != Some(true) {
            return Err(PresetError::Invalid(format!("{}: unsupported or missing version", path.display())));
        }
        let mut info: HashMap<String, String> = HashMap::new();
        if let Ok(s) = std::fs::read_to_string(path.with_extension("info")) {
            for line in s.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    info.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
        let inherits = meta_str(&meta, "inherits").filter(|s| !s.is_empty());
        let mut filament_id = meta_str(&meta, "filament_id");
        let mut vendor = None;
        let mut cfg = match &inherits {
            Some(parent) => {
                let Some(pp) = self.get(kind, parent) else {
                    return Err(PresetError::Invalid(format!("{}: parent '{parent}' not found, skipped", path.display())));
                };
                filament_id = pp.filament_id.clone();
                vendor = pp.vendor.clone();
                let mut c = merge_child(kind, &pp.config, &own);
                c.set("inherits", parent.as_str());
                c
            }
            None => {
                let mut c = self.defaults[&kind].clone();
                c.apply(&own);
                c
            }
        };
        normalize(kind, &mut cfg);
        let def = &self.defaults[&kind];
        cfg.retain(|k| def.has(k));
        if kind == PresetKind::Filament && inherits.is_none() {
            if cfg.vec("compatible_printers").is_empty() {
                if let Some(at) = name.find('@') {
                    cfg.set("compatible_printers", vec![name[at + 1..].to_string()]);
                }
            }
        }
        let opt = |k: &str| info.get(k).cloned().filter(|s| !s.is_empty() && s != "null");
        let mut setting_id = opt("setting_id");
        let base_id = opt("base_id");
        if setting_id.is_some() && setting_id == base_id {
            setting_id = None;
        }
        Ok(Some(Preset {
            name: name.to_string(),
            kind,
            source,
            vendor,
            inherits,
            setting_id,
            base_id,
            filament_id,
            alias: name.to_string(),
            description: meta_str(&meta, "description"),
            instantiable: meta_str(&meta, "instantiation").as_deref() != Some("false"),
            version,
            user_id: opt("user_id"),
            updated_time: opt("updated_time").and_then(|t| t.parse().ok()),
            file: Some(path.to_path_buf()),
            config: cfg,
            own,
        }))
    }

    // ---------------------------------------------------------------- queries

    /// A preset by kind and name.
    pub fn get(&self, kind: PresetKind, name: &str) -> Option<&Preset> {
        self.index.get(&(kind, name.to_string())).map(|&i| &self.presets[i])
    }

    /// A preset by kind and name, or [`PresetError::NotFound`].
    pub fn require(&self, kind: PresetKind, name: &str) -> Result<&Preset, PresetError> {
        self.get(kind, name).ok_or_else(|| PresetError::NotFound { kind, name: name.to_string() })
    }

    /// All selectable presets of a kind (system first, then user), in load order.
    pub fn list(&self, kind: PresetKind) -> Vec<&Preset> {
        self.presets.iter().filter(|p| p.kind == kind && p.instantiable).collect()
    }

    /// All presets including non-selectable user ones.
    pub fn all(&self) -> impl Iterator<Item = &Preset> {
        self.presets.iter()
    }

    /// A printer model by name ("Bambu Lab A1").
    pub fn model(&self, name: &str) -> Option<&PrinterModel> {
        self.models.iter().find(|m| m.name == name)
    }

    /// The printer model of a printer preset.
    pub fn model_of(&self, printer: &str) -> Option<&PrinterModel> {
        let p = self.get(PresetKind::Machine, printer)?;
        self.model(p.config.str("printer_model")?)
    }

    /// The system printer preset for a model and nozzle diameter
    /// (e.g. "Bambu Lab A1", 0.4 → "Bambu Lab A1 0.4 nozzle").
    pub fn printer_for(&self, model: &str, nozzle: f64) -> Option<&Preset> {
        let m = self.model(model)?;
        let v = m.variants.iter().find(|v| (v.nozzle.parse::<f64>().unwrap_or(-1.0) - nozzle).abs() < 1e-6)?;
        self.get(PresetKind::Machine, &v.preset)
    }

    /// The root system ancestor of a preset (itself if system).
    pub fn system_parent(&self, kind: PresetKind, name: &str) -> Option<&Preset> {
        let mut p = self.get(kind, name)?;
        let mut guard = 0;
        while !p.is_system() {
            p = self.get(kind, p.inherits.as_deref()?)?;
            guard += 1;
            if guard > 16 {
                return None;
            }
        }
        Some(p)
    }

    /// The vendor of a preset (its own or its system ancestor's).
    pub fn vendor_of(&self, p: &Preset) -> Option<String> {
        p.vendor.clone().or_else(|| self.system_parent(p.kind, &p.name).and_then(|s| s.vendor.clone()))
    }

    /// `is_compatible_with_printer`: can `preset` (process or filament) be used
    /// with `printer`?
    pub fn is_compatible_with_printer(&self, preset: &Preset, printer: &Preset) -> bool {
        let pv = self.vendor_of(preset);
        if pv.is_some() && pv != self.vendor_of(printer) {
            return false;
        }
        let compat = preset.config.vec("compatible_printers");
        let cond = preset.config.str("compatible_printers_condition").unwrap_or("");
        if compat.is_empty() && !cond.is_empty() {
            let mut extra = Config::new();
            extra.set("printer_preset", printer.name.as_str());
            extra.set("num_extruders", printer.config.vec("nozzle_diameter").len().to_string());
            return condition::evaluate(cond, &[&printer.config, &extra]).unwrap_or(true);
        }
        compat.is_empty()
            || compat.iter().any(|c| *c == printer.name)
            || (!printer.is_system() && printer.inherits.as_ref().is_some_and(|i| compat.contains(i)))
    }

    /// `is_compatible_with_print`: can a filament be used with a process?
    pub fn is_compatible_with_print(&self, filament: &Preset, process: &Preset, printer: &Preset) -> bool {
        let fv = self.vendor_of(filament);
        if fv.is_some() && fv != self.vendor_of(printer) {
            return false;
        }
        let compat = filament.config.vec("compatible_prints");
        let cond = filament.config.str("compatible_prints_condition").unwrap_or("");
        if compat.is_empty() && !cond.is_empty() {
            return condition::evaluate(cond, &[&process.config]).unwrap_or(true);
        }
        compat.is_empty() || compat.contains(&process.name)
    }

    /// Processes selectable for a printer.
    pub fn compatible_processes(&self, printer: &str) -> Vec<&Preset> {
        let Some(pr) = self.get(PresetKind::Machine, printer) else { return vec![] };
        self.list(PresetKind::Process).into_iter().filter(|p| self.is_compatible_with_printer(p, pr)).collect()
    }

    /// Filaments selectable for a printer (and process, if given).
    pub fn compatible_filaments(&self, printer: &str, process: Option<&str>) -> Vec<&Preset> {
        let Some(pr) = self.get(PresetKind::Machine, printer) else { return vec![] };
        let proc_ = process.and_then(|n| self.get(PresetKind::Process, n));
        self.list(PresetKind::Filament)
            .into_iter()
            .filter(|f| self.is_compatible_with_printer(f, pr) && proc_.is_none_or(|pp| self.is_compatible_with_print(f, pp, pr)))
            .collect()
    }

    /// The process the app selects for a printer: its `default_print_profile`
    /// if compatible, else the first compatible one.
    pub fn default_process(&self, printer: &str) -> Option<&Preset> {
        let pr = self.get(PresetKind::Machine, printer)?;
        let compat = self.compatible_processes(printer);
        let want = pr.config.str("default_print_profile").unwrap_or("");
        compat.iter().find(|p| p.name == want).or(compat.first()).copied()
    }

    /// The filament(s) the app selects for a printer: `default_filament_profile`
    /// entries that are compatible, else the first compatible filament.
    pub fn default_filaments(&self, printer: &str) -> Vec<&Preset> {
        let Some(pr) = self.get(PresetKind::Machine, printer) else { return vec![] };
        let mut out: Vec<&Preset> = pr
            .config
            .vec("default_filament_profile")
            .iter()
            .filter_map(|n| self.get(PresetKind::Filament, n))
            .filter(|f| self.is_compatible_with_printer(f, pr))
            .collect();
        if out.is_empty() {
            if let Some(f) = self.compatible_filaments(printer, None).first() {
                out.push(f);
            }
        }
        out
    }

    /// Printer models whose name or variants are "installed" in the official
    /// app (from its `BambuStudio.conf` `models` section), if readable.
    pub fn installed_models_from_official_app() -> Vec<String> {
        let path = bambu_core::paths::bambu_studio_data().join("BambuStudio.conf");
        let Ok(s) = std::fs::read_to_string(path) else { return vec![] };
        // The conf file may have a trailing checksum comment line.
        let json = s.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return vec![] };
        v["models"].as_array().map(|a| a.iter().filter_map(|m| m["model"].as_str().map(String::from)).collect()).unwrap_or_default()
    }

    // ------------------------------------------------------------- flattening

    /// The full resolved config of a preset in the format the official CLI
    /// accepts for `--load-settings` / `--load-filaments`: every option plus
    /// `name`, `from` (`system`/`User`), `type`, `inherits` (system parent for
    /// user presets), `*_settings_id`, `setting_id`/`filament_id`, `version`.
    pub fn flatten(&self, kind: PresetKind, name: &str) -> Result<serde_json::Value, PresetError> {
        let p = self.require(kind, name)?;
        Ok(self.flatten_config(p, &p.config))
    }

    /// Like [`flatten`](Self::flatten) but with `overrides` applied on top of
    /// the preset's config (unsaved edits / project overrides).
    pub fn flatten_with(&self, kind: PresetKind, name: &str, overrides: &Config) -> Result<serde_json::Value, PresetError> {
        let p = self.require(kind, name)?;
        let mut c = p.config.clone();
        let def = &self.defaults[&kind];
        for (k, v) in overrides.iter() {
            if def.has(k) {
                c.0.insert(k.clone(), v.clone());
            }
        }
        Ok(self.flatten_config(p, &c))
    }

    fn flatten_config(&self, p: &Preset, cfg: &Config) -> serde_json::Value {
        let mut c = cfg.clone();
        let sys = self.system_parent(p.kind, &p.name);
        match p.kind {
            PresetKind::Filament => c.set(p.kind.settings_id_key(), vec![p.name.as_str()]),
            k => c.set(k.settings_id_key(), p.name.as_str()),
        }
        let inherits = if p.is_system() { String::new() } else { sys.map(|s| s.name.clone()).unwrap_or_default() };
        c.set("inherits", inherits.as_str());
        let mut m = serde_json::Map::new();
        for (k, v) in c.iter() {
            m.insert(k.clone(), serde_json::to_value(v).unwrap());
        }
        m.insert("name".into(), p.name.clone().into());
        m.insert("from".into(), if p.is_system() { "system" } else { "User" }.into());
        m.insert("type".into(), p.kind.as_str().into());
        let version = p.version.clone().or_else(|| sys.and_then(|s| s.version.clone()));
        if let Some(v) = version {
            m.insert("version".into(), v.into());
        }
        if let Some(s) = p.setting_id.clone().or_else(|| if p.is_system() { None } else { sys.and_then(|s| s.setting_id.clone()) }) {
            m.insert("setting_id".into(), s.into());
        }
        if p.kind == PresetKind::Filament {
            if let Some(f) = &p.filament_id {
                m.insert("filament_id".into(), f.clone().into());
            }
        }
        serde_json::Value::Object(m)
    }

    /// The default config of a kind (all options at defaults).
    pub fn default_config(&self, kind: PresetKind) -> &Config {
        &self.defaults[&kind]
    }

    // ------------------------------------------------------------------ diffs

    /// Options of a preset that differ from its system parent (what the
    /// settings tabs mark as modified relative to the system preset).
    pub fn diff_to_parent(&self, kind: PresetKind, name: &str) -> Result<PresetDiff, PresetError> {
        let p = self.require(kind, name)?;
        let parent = if p.is_system() {
            p.inherits.as_deref().and_then(|i| self.get(kind, i).or(None)).map(|x| (x.name.clone(), x.config.clone())).or_else(|| {
                p.inherits.as_deref().and_then(|i| self.templates.get(&(kind, i.to_string())).map(|c| (i.to_string(), c.clone())))
            })
        } else {
            self.system_parent(kind, name).filter(|s| s.name != p.name).map(|s| (s.name.clone(), s.config.clone()))
        };
        let (parent_name, parent_cfg) = match parent {
            Some((n, c)) => (Some(n), c),
            None => (None, self.defaults[&kind].clone()),
        };
        Ok(PresetDiff { name: name.to_string(), parent: parent_name, changes: diff_configs(&p.config, &parent_cfg) })
    }

    // ------------------------------------------------------- user preset CRUD

    /// Our writable user preset directory.
    pub fn user_dir(&self) -> Option<&Path> {
        self.user_dir.as_deref()
    }

    /// Set the writable user preset directory.
    pub fn set_user_dir(&mut self, dir: impl Into<PathBuf>) {
        self.user_dir = Some(dir.into());
    }

    /// Save a user preset `name` = `base` preset + `changes`. The file is
    /// written in the official format (only the differences to the system
    /// parent, plus `name`/`from`/`inherits`/`version`) with an `.info` file
    /// under our user dir. Overwrites an existing user preset of that name.
    pub fn save_user_preset(&mut self, kind: PresetKind, name: &str, base: &str, changes: &Config) -> Result<&Preset, PresetError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PresetError::Invalid("preset name is empty".into()));
        }
        if let Some(existing) = self.get(kind, name) {
            if existing.is_system() {
                return Err(PresetError::Invalid(format!("'{name}' is a system preset name")));
            }
        }
        let base_p = self.require(kind, base)?.clone();
        let reg = registry();
        for (k, v) in changes.iter() {
            if let Some(def) = reg.get(k) {
                def.validate(v).map_err(|e| PresetError::Invalid(e.to_string()))?;
            }
        }
        let mut cfg = base_p.config.clone();
        let def = &self.defaults[&kind];
        for (k, v) in changes.iter() {
            if def.has(k) {
                cfg.0.insert(k.clone(), v.clone());
            }
        }
        let sys = self.system_parent(kind, base).cloned();
        let dir = self.user_dir.clone().ok_or_else(|| PresetError::Invalid("no user preset directory".into()))?.join(kind.as_str());
        std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let file = dir.join(format!("{}.json", sanitize_file_name(name)));
        // Identity keys.
        match kind {
            PresetKind::Filament => cfg.set(kind.settings_id_key(), vec![name]),
            k => cfg.set(k.settings_id_key(), name),
        }
        let version = sys.as_ref().and_then(|s| s.version.clone()).unwrap_or_else(|| "02.09.00.00".into());
        let mut out = serde_json::Map::new();
        let filament_id = base_p.filament_id.clone();
        match &sys {
            Some(sp) => {
                cfg.set("inherits", sp.name.as_str());
                let mut keys = cfg.diff_keys(&sp.config);
                let (id_name, variant_name) = match kind {
                    PresetKind::Process => (Some("print_extruder_id"), "print_extruder_variant"),
                    PresetKind::Machine => (Some("printer_extruder_id"), "printer_extruder_variant"),
                    PresetKind::Filament => (None, "filament_extruder_variant"),
                };
                keys.extend(id_name.map(String::from));
                keys.push(variant_name.to_string());
                keys.sort();
                keys.dedup();
                for k in keys {
                    if let Some(v) = cfg.get(&k) {
                        out.insert(k.clone(), save_value(kind, &k, v, sp.config.get(&k)));
                    }
                }
            }
            None => {
                cfg.set("inherits", "");
                for (k, v) in cfg.iter() {
                    out.insert(k.clone(), serde_json::to_value(v).unwrap());
                }
                if let Some(fid) = &filament_id {
                    out.insert("filament_id".into(), fid.clone().into());
                }
            }
        }
        out.insert("name".into(), name.into());
        out.insert("from".into(), "User".into());
        out.insert("version".into(), version.clone().into());
        let sorted: BTreeMap<_, _> = out.into_iter().collect();
        let text = serde_json::to_string_pretty(&sorted).unwrap().replace("\n  ", "\n    ");
        let text = reindent(&text);
        std::fs::write(&file, text).map_err(io_err(&file))?;
        let now = chrono::Utc::now().timestamp();
        let info = format!(
            "sync_info = \nuser_id = \nsetting_id = \nbase_id = {}\nupdated_time = {}\n",
            sys.as_ref().and_then(|s| s.setting_id.clone()).unwrap_or_default(),
            now
        );
        let info_path = file.with_extension("info");
        std::fs::write(&info_path, info).map_err(io_err(&info_path))?;
        let preset = Preset {
            name: name.to_string(),
            kind,
            source: PresetSource::User,
            vendor: sys.as_ref().and_then(|s| s.vendor.clone()),
            inherits: sys.as_ref().map(|s| s.name.clone()),
            setting_id: None,
            base_id: sys.as_ref().and_then(|s| s.setting_id.clone()),
            filament_id,
            alias: name.to_string(),
            description: None,
            instantiable: true,
            version: Some(version),
            user_id: None,
            updated_time: Some(now),
            file: Some(file.clone()),
            own: Config::from_json_value(&serde_json::Value::Object(read_json(&file)?)),
            config: cfg,
        };
        self.insert(preset);
        Ok(self.get(kind, name).unwrap())
    }

    /// Delete one of our user presets (file + `.info`).
    pub fn delete_user_preset(&mut self, kind: PresetKind, name: &str) -> Result<(), PresetError> {
        let p = self.require(kind, name)?;
        if p.source != PresetSource::User {
            return Err(PresetError::Invalid(format!("'{name}' is not an editable user preset")));
        }
        if let Some(f) = &p.file {
            let _ = std::fs::remove_file(f);
            let _ = std::fs::remove_file(f.with_extension("info"));
        }
        self.remove_entry(kind, name);
        Ok(())
    }

    /// Rename one of our user presets (rewrites the file under the new name).
    pub fn rename_user_preset(&mut self, kind: PresetKind, old: &str, new: &str) -> Result<&Preset, PresetError> {
        let p = self.require(kind, old)?.clone();
        if p.source != PresetSource::User {
            return Err(PresetError::Invalid(format!("'{old}' is not an editable user preset")));
        }
        if self.get(kind, new).is_some() {
            return Err(PresetError::Invalid(format!("a {} preset named '{new}' already exists", kind.as_str())));
        }
        let base = p.inherits.clone().unwrap_or_else(|| old.to_string());
        let changes = if p.inherits.is_some() { p.config.clone() } else { p.config.clone() };
        if p.inherits.is_none() {
            // Custom root: save relative to itself, then remove the old file.
            self.save_user_preset(kind, new, old, &Config::new())?;
        } else {
            self.save_user_preset(kind, new, &base, &changes)?;
        }
        self.delete_user_preset(kind, old)?;
        Ok(self.get(kind, new).unwrap())
    }
}

/// Options that differ between `cfg` and `parent` (skipping identity keys).
pub fn diff_configs(cfg: &Config, parent: &Config) -> Vec<OptionChange> {
    const SKIP: &[&str] = &["inherits", "print_settings_id", "filament_settings_id", "printer_settings_id", "compatible_printers"];
    let reg = registry();
    cfg.diff_keys(parent)
        .into_iter()
        .filter(|k| !SKIP.contains(&k.as_str()))
        .map(|k| OptionChange {
            label: reg.get(&k).map(|d| d.display_label().to_string()),
            value: cfg.get(&k).cloned(),
            parent_value: parent.get(&k).cloned(),
            key: k,
        })
        .collect()
}

/// `Preset::save`: multi-variant nullable vectors store `nil` where equal to the parent.
fn save_value(kind: PresetKind, key: &str, v: &ConfigValue, parent: Option<&ConfigValue>) -> serde_json::Value {
    let reg = registry();
    let nullable = reg.get(key).map(|d| d.nullable).unwrap_or(false);
    if let (ConfigValue::Vector(src), Some(ConfigValue::Vector(inh))) = (v, parent) {
        if nullable && src.len() > 1 && !reg.is_filament_override_key(key) {
            let vk = &reg.variant_keys;
            let stride = match kind {
                PresetKind::Machine if vk.printer_options_with_variant_2.iter().any(|k| k == key) => 2,
                PresetKind::Machine if vk.printer_options_with_variant_1.iter().any(|k| k == key) => 1,
                PresetKind::Process if vk.print_options_with_variant.iter().any(|k| k == key) => 1,
                PresetKind::Filament if vk.filament_options_with_variant.iter().any(|k| k == key) => 1,
                _ => 0,
            };
            if stride > 0 && inh.len() == src.len() {
                let mut out = src.clone();
                for i in (0..src.len()).step_by(stride) {
                    if src[i..i + stride] == inh[i..i + stride] {
                        for o in out.iter_mut().skip(i).take(stride) {
                            *o = "nil".into();
                        }
                    }
                }
                return serde_json::to_value(out).unwrap();
            }
        }
    }
    serde_json::to_value(v).unwrap()
}

fn reindent(s: &str) -> String {
    // serde_json pretty uses 2 spaces; the official files use 4.
    s.lines()
        .map(|l| {
            let n = l.len() - l.trim_start().len();
            format!("{}{}", " ".repeat(n * 2), l.trim_start())
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn sanitize_file_name(n: &str) -> String {
    n.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '_' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> Option<PresetBundle> {
        let dir = bambu_core::paths::bambu_studio_resources().join("profiles");
        if !dir.join("BBL.json").exists() {
            return None;
        }
        Some(
            PresetBundle::load(&LoadOptions { profiles_dir: dir, vendors: vec!["BBL".into()], official_user_dirs: vec![], user_dir: None })
                .unwrap(),
        )
    }

    #[test]
    fn a1_defaults() {
        let Some(b) = bundle() else { return };
        let a1 = b.printer_for("Bambu Lab A1", 0.4).unwrap();
        assert_eq!(a1.name, "Bambu Lab A1 0.4 nozzle");
        assert_eq!(b.default_process(&a1.name).unwrap().name, "0.20mm Standard @BBL A1");
        assert_eq!(b.default_filaments(&a1.name)[0].name, "Bambu PLA Basic @BBL A1");
        let mini = b.printer_for("Bambu Lab A1 mini", 0.4).unwrap();
        assert_eq!(b.default_process(&mini.name).unwrap().name, "0.20mm Standard @BBL A1M");
        assert_eq!(b.default_filaments(&mini.name)[0].name, "Bambu PLA Basic @BBL A1M");
        let m = b.model("Bambu Lab A1").unwrap();
        assert_eq!(m.model_id.as_deref(), Some("N2S"));
        assert_eq!(m.default_bed_type.as_deref(), Some("Textured PEI Plate"));
        assert!(m.cover_image.is_some());
        assert_eq!(m.variants.len(), 4);
        // Machine includes were applied (start G-code comes from a template file).
        assert!(a1.config.str("machine_start_gcode").unwrap().contains("machine: A1"));
        assert_eq!(a1.config.vec("printable_area"), vec!["0x0", "256x0", "256x256", "0x256"]);
    }

    #[test]
    fn compatibility() {
        let Some(b) = bundle() else { return };
        let procs = b.compatible_processes("Bambu Lab A1 0.4 nozzle");
        assert!(procs.iter().any(|p| p.name == "0.20mm Standard @BBL A1"));
        assert!(!procs.iter().any(|p| p.name == "0.20mm Standard @BBL X1C"));
        let fils = b.compatible_filaments("Bambu Lab A1 0.4 nozzle", Some("0.20mm Standard @BBL A1"));
        assert!(fils.iter().any(|p| p.name == "Bambu PLA Basic @BBL A1"));
        assert!(!fils.iter().any(|p| p.name == "Bambu PLA Basic @BBL A1M"));
        let pla = b.get(PresetKind::Filament, "Bambu PLA Basic @BBL A1").unwrap();
        assert_eq!(pla.filament_id.as_deref(), Some("GFA00"));
        assert_eq!(pla.alias, "Bambu PLA Basic");
        assert_eq!(pla.filament_type(), Some("PLA"));
    }

    #[test]
    fn user_preset_crud() {
        let Some(mut b) = bundle() else { return };
        let dir = std::env::temp_dir().join(format!("bambu-slicer-test-presets-{}", std::process::id()));
        b.set_user_dir(&dir);
        let mut ch = Config::new();
        ch.set("sparse_infill_density", "25%");
        ch.set("wall_loops", "3");
        let p = b.save_user_preset(PresetKind::Process, "My 0.20 @BBL A1", "0.20mm Standard @BBL A1", &ch).unwrap();
        assert_eq!(p.config.str("sparse_infill_density"), Some("25%"));
        let text = std::fs::read_to_string(dir.join("process/My 0.20 @BBL A1.json")).unwrap();
        let j: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(j["inherits"], "0.20mm Standard @BBL A1");
        assert_eq!(j["from"], "User");
        assert_eq!(j["wall_loops"], "3");
        assert!(j.get("layer_height").is_none(), "only differences are saved");
        let d = b.diff_to_parent(PresetKind::Process, "My 0.20 @BBL A1").unwrap();
        let keys: Vec<_> = d.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec!["sparse_infill_density", "wall_loops"]);
        // Reload from disk gives the same config.
        let mut b2 = bundle().unwrap();
        b2.load_user_dir(&dir, PresetSource::User);
        let q = b2.get(PresetKind::Process, "My 0.20 @BBL A1").unwrap();
        assert_eq!(q.config, b.get(PresetKind::Process, "My 0.20 @BBL A1").unwrap().config);
        assert!(b.compatible_processes("Bambu Lab A1 0.4 nozzle").iter().any(|p| p.name == "My 0.20 @BBL A1"));
        b.rename_user_preset(PresetKind::Process, "My 0.20 @BBL A1", "Renamed @BBL A1").unwrap();
        assert!(b.get(PresetKind::Process, "My 0.20 @BBL A1").is_none());
        assert_eq!(b.get(PresetKind::Process, "Renamed @BBL A1").unwrap().config.str("wall_loops"), Some("3"));
        b.delete_user_preset(PresetKind::Process, "Renamed @BBL A1").unwrap();
        assert!(b.get(PresetKind::Process, "Renamed @BBL A1").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn official_user_presets() {
        let Some(mut b) = bundle() else { return };
        let opts = LoadOptions::default_locations();
        for d in &opts.official_user_dirs {
            b.load_user_dir(d, PresetSource::OfficialUser);
        }
        // Whatever the user has must resolve onto a system parent.
        for p in b.all().filter(|p| p.source == PresetSource::OfficialUser) {
            assert!(p.config.len() > 50, "{} resolved", p.name);
        }
    }
}
