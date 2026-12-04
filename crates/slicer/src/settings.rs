//! Effective configs of a project: the selected presets plus unsaved
//! overrides, and the merged "full config" the official app stores as
//! `Metadata/project_settings.config` (a port of `PresetBundle::full_fff_config`
//! for printers without extruder variants, e.g. A1, A1 mini, P1, X1).

use crate::config::{Config, ConfigValue};
use crate::options::registry;
use crate::presets::{PresetBundle, PresetError, PresetKind};
use crate::project::Project;

/// Project-level options (stored in the project, not in presets), from
/// `s_project_options` in PresetBundle.cpp.
pub const PROJECT_OPTIONS: &[&str] = &[
    "curr_bed_type",
    "filament_colour",
    "filament_multi_colour",
    "filament_colour_type",
    "wipe_tower_x",
    "wipe_tower_y",
    "wipe_tower_rotation_angle",
    "flush_volumes_matrix",
    "flush_volumes_vector",
    "flush_multiplier",
    "nozzle_volume_type",
    "filament_map_mode",
    "filament_map",
    "filament_nozzle_map",
    "filament_volume_map",
];

/// Process preset config with the project's process overrides.
pub fn effective_process(project: &Project, bundle: &PresetBundle) -> Result<Config, PresetError> {
    let p = bundle.require(PresetKind::Process, &project.process)?;
    let mut c = p.config.clone();
    c.apply(&project.process_overrides);
    c.set("print_settings_id", project.process.as_str());
    Ok(c)
}

/// Printer preset config with the project's printer overrides.
pub fn effective_printer(project: &Project, bundle: &PresetBundle) -> Result<Config, PresetError> {
    let p = bundle.require(PresetKind::Machine, &project.printer)?;
    let mut c = p.config.clone();
    c.apply(&project.printer_overrides);
    c.set("printer_settings_id", project.printer.as_str());
    Ok(c)
}

/// Filament preset config of a slot (1-based) with its overrides and colour.
pub fn effective_filament(project: &Project, bundle: &PresetBundle, slot: u32) -> Result<Config, PresetError> {
    let s = project
        .filaments
        .get(slot.wrapping_sub(1) as usize)
        .ok_or_else(|| PresetError::Invalid(format!("filament slot {slot} does not exist")))?;
    let p = bundle.require(PresetKind::Filament, &s.preset)?;
    let mut c = p.config.clone();
    c.apply(&s.overrides);
    c.set("filament_settings_id", vec![s.preset.as_str()]);
    c.set("filament_colour", vec![s.colour.as_str()]);
    Ok(c)
}

fn dirty_keys(kind: PresetKind, name: &str, cfg: &Config, bundle: &PresetBundle) -> String {
    // dirty_options_without_option_list: differences against the system parent,
    // ignoring identity keys.
    const IGNORE: &[&str] = &["inherits", "print_settings_id", "filament_settings_id", "printer_settings_id", "compatible_printers", "compatible_prints", "filament_colour"];
    let Some(sys) = bundle.system_parent(kind, name) else { return String::new() };
    let keys: Vec<String> = cfg.diff_keys(&sys.config).into_iter().filter(|k| !IGNORE.contains(&k.as_str()) && sys.config.has(k)).collect();
    keys.join(";")
}

fn inherits_of(kind: PresetKind, name: &str, bundle: &PresetBundle) -> String {
    match bundle.get(kind, name) {
        Some(p) if !p.is_system() => bundle.system_parent(kind, name).map(|s| s.name.clone()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The merged config of the project (what the app writes to
/// `project_settings.config` and to the G-code config block): defaults ←
/// process ← filaments (vectors concatenated per slot) ← printer ← project
/// options, plus `*_settings_id`, `inherits_group`,
/// `different_settings_to_system`, `filament_ids`, `filament_self_index`.
pub fn full_config(project: &Project, bundle: &PresetBundle) -> Result<Config, PresetError> {
    let reg = registry();
    let mut out = Config::new();
    for o in reg.all() {
        if let Some(d) = &o.default {
            if o.preset_type.is_some() || PROJECT_OPTIONS.contains(&o.key.as_str()) || matches!(o.key.as_str(), "different_settings_to_system" | "inherits_group" | "filament_ids") {
                out.set(o.key.clone(), d.clone());
            }
        }
    }
    let process = effective_process(project, bundle)?;
    let printer = effective_printer(project, bundle)?;
    out.apply(&process);
    let fil_default = bundle.default_config(PresetKind::Filament);
    out.apply(fil_default);
    out.apply(&printer);
    let n = project.filaments.len().max(1);
    let fils: Vec<Config> = if project.filaments.is_empty() {
        vec![fil_default.clone()]
    } else {
        (1..=n as u32).map(|s| effective_filament(project, bundle, s)).collect::<Result<_, _>>()?
    };
    for key in fil_default.0.keys() {
        if key == "compatible_prints" || key == "compatible_printers" {
            continue;
        }
        let first = fils[0].get(key).or(fil_default.get(key));
        match first {
            Some(ConfigValue::Scalar(_)) | None => {
                if let Some(v) = first {
                    out.set(key.clone(), v.clone());
                }
            }
            Some(ConfigValue::Vector(_)) => {
                let mut all = vec![];
                for f in &fils {
                    all.extend(f.get(key).or(fil_default.get(key)).map(|v| v.as_vec()).unwrap_or_default());
                }
                out.set(key.clone(), ConfigValue::Vector(all));
            }
        }
    }
    let variants = out.vec("filament_extruder_variant").len().max(n);
    out.set("filament_self_index", ConfigValue::Vector((1..=variants).map(|i| i.min(n).to_string()).collect()));
    // Project options.
    out.apply(&project.project_config);
    if !project.filaments.is_empty() {
        out.set("filament_colour", ConfigValue::Vector(project.filaments.iter().map(|f| f.colour.clone()).collect()));
        out.set("filament_settings_id", ConfigValue::Vector(project.filaments.iter().map(|f| f.preset.clone()).collect()));
    }
    // filament_map: one extruder per filament (1-based); default all on extruder 1.
    let fmap = out.vec("filament_map");
    let mut fmap: Vec<String> = fmap.into_iter().take(n).collect();
    fmap.resize(n, "1".into());
    out.set("filament_map", fmap);
    // Flush volumes sized to the filament count (keep given values when the size matches).
    let fm = out.vec("flush_volumes_matrix");
    if fm.len() != n * n {
        let v = fm.get(1).cloned().unwrap_or_else(|| "280".into());
        out.set("flush_volumes_matrix", ConfigValue::Vector((0..n * n).map(|i| if i / n == i % n { "0".to_string() } else { v.clone() }).collect()));
    }
    // Identity / provenance keys.
    out.set("print_settings_id", project.process.as_str());
    out.set("printer_settings_id", project.printer.as_str());
    let mut inherits = vec![inherits_of(PresetKind::Process, &project.process, bundle)];
    let mut diffs = vec![dirty_keys(PresetKind::Process, &project.process, &process, bundle)];
    let mut ids = vec![];
    for (i, s) in project.filaments.iter().enumerate() {
        inherits.push(inherits_of(PresetKind::Filament, &s.preset, bundle));
        diffs.push(dirty_keys(PresetKind::Filament, &s.preset, &fils[i], bundle));
        ids.push(bundle.get(PresetKind::Filament, &s.preset).and_then(|p| p.filament_id.clone()).unwrap_or_default());
    }
    inherits.push(inherits_of(PresetKind::Machine, &project.printer, bundle));
    diffs.push(dirty_keys(PresetKind::Machine, &project.printer, &printer, bundle));
    out.set("inherits_group", inherits);
    out.set("different_settings_to_system", diffs);
    out.set("filament_ids", ids);
    out.set("print_compatible_printers", process.vec("compatible_printers"));
    out.remove("inherits");
    out.remove("compatible_printers");
    out.remove("compatible_prints");
    Ok(out)
}

/// The full config as the JSON document of `project_settings.config`.
pub fn project_settings_json(project: &Project, bundle: &PresetBundle, app_version: &str) -> Result<serde_json::Value, PresetError> {
    let c = full_config(project, bundle)?;
    let mut m = serde_json::Map::new();
    for (k, v) in c.iter() {
        m.insert(k.clone(), serde_json::to_value(v).unwrap());
    }
    m.insert("from".into(), "project".into());
    m.insert("name".into(), "project_settings".into());
    m.insert("version".into(), app_version.into());
    let sorted: std::collections::BTreeMap<_, _> = m.into_iter().collect();
    Ok(serde_json::to_value(sorted).unwrap())
}

/// Apply a loaded project config (from a 3MF) to a project: select the
/// presets it names when they exist (falling back to their system parents
/// from `inherits_group`) and keep every differing value as an override, so
/// the effective configs equal the file's.
pub fn apply_project_config(project: &mut Project, bundle: &PresetBundle, cfg: &Config) -> Vec<String> {
    let mut warnings = vec![];
    let inherits = cfg.vec("inherits_group");
    let pick = |kind: PresetKind, name: &str, inh: Option<&String>| -> Option<String> {
        if bundle.get(kind, name).is_some() {
            Some(name.to_string())
        } else {
            inh.filter(|i| !i.is_empty() && bundle.get(kind, i).is_some()).cloned()
        }
    };
    let keys_of = |kind: PresetKind| -> Vec<String> { bundle.default_config(kind).0.keys().cloned().collect() };
    let skip = ["inherits", "print_settings_id", "printer_settings_id", "filament_settings_id", "compatible_printers", "compatible_prints"];
    // Printer
    let printer_name = cfg.str("printer_settings_id").unwrap_or("").to_string();
    match pick(PresetKind::Machine, &printer_name, inherits.last()) {
        Some(n) => {
            if n != printer_name {
                warnings.push(format!("printer preset '{printer_name}' not installed; using '{n}' with the project's values"));
            }
            let _ = project.set_printer(bundle, &n);
            let base = bundle.get(PresetKind::Machine, &n).unwrap().config.clone();
            for k in keys_of(PresetKind::Machine) {
                if skip.contains(&k.as_str()) {
                    continue;
                }
                if let Some(v) = cfg.get(&k) {
                    if base.get(&k) != Some(v) {
                        project.printer_overrides.set(k.clone(), v.clone());
                    }
                }
            }
            project.bed = crate::project::BedShape::from_config(&{
                let mut c = base;
                c.apply(&project.printer_overrides);
                c
            });
        }
        None => warnings.push(format!("printer preset '{printer_name}' not found")),
    }
    // Process
    let process_name = cfg.str("print_settings_id").unwrap_or("").to_string();
    match pick(PresetKind::Process, &process_name, inherits.first()) {
        Some(n) => {
            if n != process_name {
                warnings.push(format!("process preset '{process_name}' not installed; using '{n}' with the project's values"));
            }
            project.process = n.clone();
            project.process_overrides = Config::new();
            let base = &bundle.get(PresetKind::Process, &n).unwrap().config;
            for k in keys_of(PresetKind::Process) {
                if skip.contains(&k.as_str()) {
                    continue;
                }
                if let Some(v) = cfg.get(&k) {
                    if base.get(&k) != Some(v) {
                        project.process_overrides.set(k.clone(), v.clone());
                    }
                }
            }
        }
        None => warnings.push(format!("process preset '{process_name}' not found")),
    }
    // Filaments
    let names = cfg.vec("filament_settings_id");
    let colours = cfg.vec("filament_colour");
    let nfil = names.len();
    project.filaments.clear();
    let fkeys = keys_of(PresetKind::Filament);
    for (i, name) in names.iter().enumerate() {
        let inh = inherits.get(i + 1);
        let chosen = pick(PresetKind::Filament, name, inh);
        let Some(n) = chosen else {
            warnings.push(format!("filament preset '{name}' not found"));
            continue;
        };
        if &n != name {
            warnings.push(format!("filament preset '{name}' not installed; using '{n}' with the project's values"));
        }
        let p = bundle.get(PresetKind::Filament, &n).unwrap();
        let mut overrides = Config::new();
        for k in &fkeys {
            if skip.contains(&k.as_str()) || k == "filament_colour" {
                continue;
            }
            let Some(v) = cfg.get(k) else { continue };
            let pv = p.config.get(k);
            let val = match (v, pv) {
                (ConfigValue::Vector(all), Some(ConfigValue::Vector(own))) if nfil > 0 && all.len() % nfil == 0 => {
                    let per = all.len() / nfil;
                    let slice = all[i * per..(i + 1) * per].to_vec();
                    if slice.len() != own.len() {
                        continue;
                    }
                    ConfigValue::Vector(slice)
                }
                (ConfigValue::Scalar(_), _) if i > 0 => continue,
                (v, _) => v.clone(),
            };
            if pv != Some(&val) {
                overrides.set(k.clone(), val);
            }
        }
        project.filaments.push(crate::project::FilamentSlot {
            preset: n.clone(),
            colour: colours.get(i).cloned().unwrap_or_else(|| p.filament_colour().unwrap_or("#00AE42").to_string()),
            filament_type: cfg.str_at("filament_type", i).unwrap_or("").to_string(),
            overrides,
        });
    }
    // Project options.
    for k in PROJECT_OPTIONS {
        if *k == "filament_colour" {
            continue;
        }
        if let Some(v) = cfg.get(k) {
            project.project_config.set(*k, v.clone());
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a1_full_config() {
        let Ok(b) = crate::presets::PresetBundle::load(&crate::presets::LoadOptions {
            profiles_dir: bambu_core::paths::bambu_studio_resources().join("profiles"),
            vendors: vec!["BBL".into()],
            official_user_dirs: vec![],
            user_dir: None,
        }) else {
            return;
        };
        let p = Project::for_printer(&b, "Bambu Lab A1 0.4 nozzle").unwrap();
        assert_eq!(p.process, "0.20mm Standard @BBL A1");
        assert_eq!(p.filaments[0].preset, "Bambu PLA Basic @BBL A1");
        assert_eq!(p.project_config.str("curr_bed_type"), Some("Textured PEI Plate"));
        let c = full_config(&p, &b).unwrap();
        assert_eq!(c.str("printer_model"), Some("Bambu Lab A1"));
        assert_eq!(c.vec("filament_settings_id"), vec!["Bambu PLA Basic @BBL A1"]);
        assert_eq!(c.vec("filament_ids"), vec!["GFA00"]);
        assert_eq!(c.vec("inherits_group"), vec!["", "", ""]);
        assert_eq!(c.str("layer_height"), Some("0.2"));
        // Round trip through apply_project_config.
        let mut q = Project::new();
        let w = apply_project_config(&mut q, &b, &c);
        assert!(w.is_empty(), "{w:?}");
        assert!(q.process_overrides.is_empty(), "{:?}", q.process_overrides);
        assert!(q.printer_overrides.is_empty(), "{:?}", q.printer_overrides);
        assert!(q.filaments[0].overrides.is_empty(), "{:?}", q.filaments[0].overrides);
    }
}
