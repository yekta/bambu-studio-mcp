//! The Prepare tab: printer / filament / process presets, settings, plates and objects.
use crate::registry::{Args, Op, OpOutput, opt, req};
use crate::{Ctx, OpError};
use bambu_slicer::options::{self, OptionMode};
use bambu_slicer::presets::{PresetBundle, PresetKind};
use bambu_slicer::project::{Id, Project};
use bambu_slicer::{Config, ConfigValue};
use serde_json::{Value, json};
use std::sync::Arc;

/// The prepare-side state: the preset bundle and the open project.
#[derive(Default)]
pub struct Prep {
    pub bundle: Option<Arc<PresetBundle>>,
    pub project: Project,
    /// Selected object ids (the canvas / object list selection).
    pub selection: Vec<Id>,
    /// The project file, once saved or opened.
    pub path: Option<std::path::PathBuf>,
    pub dirty: bool,
    pub undo: Vec<Project>,
    pub redo: Vec<Project>,
    pub load_error: Option<String>,
}

impl Prep {
    pub fn bundle(&self) -> Result<Arc<PresetBundle>, OpError> {
        self.bundle.clone().ok_or_else(|| match &self.load_error {
            Some(e) => OpError::new("presets_unavailable", format!("presets failed to load: {e}")),
            None => OpError::new("presets_loading", "presets are still loading").with_hint("Retry in a second."),
        })
    }
    /// Snapshot for undo before an edit.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.project.clone());
        if self.undo.len() > 50 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }
}

/// Load presets in the background and start a project the way the official app
/// would: with the printer, process and filaments last used there.
pub fn init(ctx: &Ctx) {
    let session = ctx.session.clone();
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        match PresetBundle::load_default() {
            Ok(bundle) => {
                let bundle = Arc::new(bundle);
                let (printer, process, filaments, colours, bed) = official_last_used();
                let mut project = Project::new();
                let printer = printer.filter(|p| bundle.get(PresetKind::Machine, p).is_some()).unwrap_or_else(|| "Bambu Lab A1 0.4 nozzle".into());
                let _ = project.set_printer(&bundle, &printer);
                if let Some(p) = process.filter(|p| bundle.get(PresetKind::Process, p).is_some()) {
                    project.process = p;
                }
                if !filaments.is_empty() {
                    project.filaments.clear();
                    for (i, f) in filaments.iter().enumerate() {
                        let col = colours.get(i).map(String::as_str);
                        let _ = project.add_filament(&bundle, f, col);
                    }
                }
                if let Some(b) = bed {
                    project.project_config.set("curr_bed_type", b.as_str());
                }
                let mut s = session.state.write();
                s.prep.bundle = Some(bundle);
                s.prep.project = project;
                drop(s);
                log::info!("presets loaded in {:?}", t.elapsed());
            }
            Err(e) => session.state.write().prep.load_error = Some(e.to_string()),
        }
        session.bump();
    });
}

/// Block until presets are loaded (or failed), up to `timeout`.
pub fn wait_loaded(ctx: &Ctx, timeout: std::time::Duration) {
    let t = std::time::Instant::now();
    while t.elapsed() < timeout {
        {
            let s = ctx.session.state.read();
            if s.prep.bundle.is_some() || s.prep.load_error.is_some() {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The official app's last selections (BambuStudio.conf "presets" section).
fn official_last_used() -> (Option<String>, Option<String>, Vec<String>, Vec<String>, Option<String>) {
    let path = bambu_core::paths::bambu_studio_data().join("BambuStudio.conf");
    let Ok(text) = std::fs::read_to_string(path) else { return (None, None, vec![], vec![], None) };
    // The conf is JSON followed by a trailing checksum line.
    let json_part = text.rfind('}').map(|i| &text[..=i]).unwrap_or(&text);
    let Ok(v) = serde_json::from_str::<Value>(json_part) else { return (None, None, vec![], vec![], None) };
    let p = &v["presets"];
    let printer = p["machine"].as_str().map(String::from);
    let process = p["process"].as_str().map(String::from);
    let filaments = p["filaments"]
        .as_str()
        .map(|s| s.trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('\'').trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    let colours = p["filament_colors"].as_str().map(|s| s.split(',').map(|c| c.trim().to_string()).collect()).unwrap_or_default();
    let bed = v["app"]["curr_bed_type"].as_str().and_then(|n| match n {
        "1" => Some("Cool Plate"),
        "2" => Some("Engineering Plate"),
        "3" => Some("High Temp Plate"),
        "4" => Some("Textured PEI Plate"),
        "5" => Some("Supertack Plate"),
        _ => None,
    });
    (printer, process, filaments, colours, bed.map(String::from))
}

fn kind_of(s: &str) -> Result<PresetKind, OpError> {
    match s {
        "printer" | "machine" => Ok(PresetKind::Machine),
        "filament" => Ok(PresetKind::Filament),
        "process" | "print" => Ok(PresetKind::Process),
        _ => Err(OpError::param("kind", "printer, filament or process")),
    }
}

fn kind_name(k: PresetKind) -> &'static str {
    match k {
        PresetKind::Machine => "printer",
        PresetKind::Filament => "filament",
        PresetKind::Process => "process",
    }
}

/// A config value as JSON for agents: a string, or an array for vector options.
pub fn value_json(v: &ConfigValue) -> Value {
    match v {
        ConfigValue::Scalar(s) => json!(s),
        ConfigValue::Vector(items) if items.len() == 1 => json!(items[0]),
        ConfigValue::Vector(items) => json!(items),
    }
}

/// The resolved config of a tab with the project's unsaved edits.
pub fn effective_config(prep: &Prep, tab: PresetKind, slot: u32) -> Result<(Config, Config), OpError> {
    let bundle = prep.bundle()?;
    let p = &prep.project;
    let (name, overrides) = match tab {
        PresetKind::Process => (p.process.clone(), p.process_overrides.clone()),
        PresetKind::Machine => (p.printer.clone(), p.printer_overrides.clone()),
        PresetKind::Filament => {
            let s = p.filaments.get(slot.saturating_sub(1) as usize).ok_or_else(|| OpError::param("slot", format!("no filament slot {slot}; the project has {}", p.filaments.len())))?;
            (s.preset.clone(), s.overrides.clone())
        }
    };
    let preset = bundle.get(tab, &name).ok_or_else(|| OpError::not_found(format!("preset `{name}`")))?;
    let mut cfg = preset.config.clone();
    cfg.apply(&overrides);
    Ok((cfg, overrides))
}

fn option_json(key: &str, cfg: &Config, overrides: &Config) -> Value {
    let reg = options::registry();
    let def = reg.get(key);
    let mut v = json!({ "key": key });
    if let Some(d) = def {
        v["label"] = json!(d.full_label.clone().or(d.label.clone()).unwrap_or_default());
        if let Some(u) = &d.sidetext {
            v["unit"] = json!(u);
        }
        v["type"] = json!(d.ty);
        if let Some(ev) = &d.enum_values {
            v["choices"] = json!(ev);
        }
        if d.min.is_some() || d.max.is_some() {
            v["range"] = json!([d.min, d.max]);
        }
        v["mode"] = json!(d.mode);
    }
    if let Some(val) = cfg.get(key) {
        v["value"] = value_json(val);
        if let (Some(d), Some(s)) = (def, val.first()) {
            if let Some(l) = d.enum_label(s) {
                if l != s {
                    v["value_label"] = json!(l);
                }
            }
        }
    }
    if overrides.has(key) {
        v["modified"] = json!(true);
    }
    v
}

pub fn ops() -> Vec<Op> {
    vec![
        Op {
            group: "preset",
            verb: "list",
            summary: "List printer, filament or process presets",
            description: "kind=printer lists printer models with their nozzle variants (the preset name to select is per nozzle, e.g. \"Bambu Lab A1 0.4 nozzle\"). kind=filament / process list the presets compatible with the selected printer (and process), system and user ones, unless compatible_only=false. `selected` marks what the project uses.",
            fields: vec![
                req("kind", json!({"type": "string", "enum": ["printer", "filament", "process"]}), "Which presets."),
                opt("search", json!({"type": "string"}), "Only names containing these words (case-insensitive)."),
                opt("compatible_only", json!({"type": "boolean"}), "Default true: only presets compatible with the selected printer."),
            ],
            mutates: false,
            destructive: false,
            headless: true,
            run: preset_list,
        },
        Op {
            group: "preset",
            verb: "select",
            summary: "Select the printer, a filament slot's preset, or the process preset",
            description: "Like the sidebar's combo boxes. kind=printer takes a preset name (\"Bambu Lab A1 mini 0.4 nozzle\") or a model name (\"Bambu Lab A1 mini\", picks the 0.4 nozzle); switching printers re-picks a compatible process and filaments as the official app does. kind=filament needs `slot` (1-based, default 1). Unsaved setting edits on the replaced preset are dropped.",
            fields: vec![
                req("kind", json!({"type": "string", "enum": ["printer", "filament", "process"]}), "Which preset."),
                req("name", json!({"type": "string"}), "Preset name (see preset_list)."),
                opt("slot", json!({"type": "integer", "minimum": 1}), "Filament slot (1-based) for kind=filament."),
            ],
            mutates: true,
            destructive: false,
            headless: true,
            run: preset_select,
        },
        Op {
            group: "filament",
            verb: "list",
            summary: "The project's filament slots (preset, colour, type)",
            description: "Slot numbers are what objects and the AMS mapping refer to.",
            fields: vec![],
            mutates: false,
            destructive: false,
            headless: true,
            run: filament_list,
        },
        Op {
            group: "filament",
            verb: "add",
            summary: "Add a filament slot",
            description: "Without `preset`, copies the last slot's preset. Colour is #RRGGBB.",
            fields: vec![opt("preset", json!({"type": "string"}), "Filament preset name."), opt("color", json!({"type": "string"}), "#RRGGBB.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: filament_add,
        },
        Op {
            group: "filament",
            verb: "set",
            summary: "Change a filament slot's preset and/or colour",
            description: "",
            fields: vec![req("slot", json!({"type": "integer", "minimum": 1}), "1-based slot."), opt("preset", json!({"type": "string"}), "Filament preset name."), opt("color", json!({"type": "string"}), "#RRGGBB.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: filament_set,
        },
        Op {
            group: "filament",
            verb: "remove",
            summary: "Remove a filament slot (objects using it move to slot 1)",
            description: "",
            fields: vec![req("slot", json!({"type": "integer", "minimum": 1}), "1-based slot.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: filament_remove,
        },
        Op {
            group: "settings",
            verb: "get",
            summary: "Read settings: one page as the sidebar shows it, or chosen keys",
            description: "tab=process (default), filament (with `slot`) or printer. With `page` (e.g. \"Quality\", \"Strength\", \"Support\", \"Others\" for process) returns its groups and options in order with values, units, choices and `modified` for unsaved edits; `advanced` true includes the options the sidebar shows only in Advanced mode. With `keys` returns just those. Without either: the page list, and the modified options.",
            fields: vec![
                opt("tab", json!({"type": "string", "enum": ["process", "filament", "printer"]}), "Default process."),
                opt("page", json!({"type": "string"}), "A page title."),
                opt("keys", json!({"type": "array", "items": {"type": "string"}}), "Option keys."),
                opt("slot", json!({"type": "integer", "minimum": 1}), "Filament slot for tab=filament (default 1)."),
                opt("advanced", json!({"type": "boolean"}), "Include advanced options (default: the sidebar's Advanced switch)."),
            ],
            mutates: false,
            destructive: false,
            headless: true,
            run: settings_get,
        },
        Op {
            group: "settings",
            verb: "set",
            summary: "Change settings (unsaved edits on the selected preset, like typing in the sidebar)",
            description: "`values` maps option keys to values: numbers, strings, enum values (see `choices` in settings_get / settings_search), booleans, or arrays for vector options. Each value is validated (type, range, choices). Percentages as \"15%\". Edits stay on the project (shown as modified) until preset_save.",
            fields: vec![
                req("values", json!({"type": "object"}), "{key: value}, e.g. {\"layer_height\": 0.12, \"sparse_infill_density\": \"25%\", \"enable_support\": true}."),
                opt("tab", json!({"type": "string", "enum": ["process", "filament", "printer"]}), "Default: the tab the key belongs to."),
                opt("slot", json!({"type": "integer", "minimum": 1}), "Filament slot for filament options (default 1)."),
            ],
            mutates: true,
            destructive: false,
            headless: true,
            run: settings_set,
        },
        Op {
            group: "settings",
            verb: "reset",
            summary: "Undo unsaved setting edits (all, or the given keys) back to the preset's values",
            description: "",
            fields: vec![opt("keys", json!({"type": "array", "items": {"type": "string"}}), "Keys to reset; all when omitted."), opt("tab", json!({"type": "string", "enum": ["process", "filament", "printer"]}), "Default: all tabs."), opt("slot", json!({"type": "integer"}), "Filament slot.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: settings_reset,
        },
        Op {
            group: "settings",
            verb: "search",
            summary: "Find settings by meaning: words in their labels, keys and explanations",
            description: "Returns each match's key, label, explanation (the app's tooltip), unit, range, choices, current value and where it is in the UI (tab / page / group). Use it before settings_set when unsure of a key, e.g. \"infill density\", \"brim\", \"supports\", \"wall loops\", \"ironing\".",
            fields: vec![req("query", json!({"type": "string"}), "Words to look for."), opt("limit", json!({"type": "integer"}), "Default 10.")],
            mutates: false,
            destructive: false,
            headless: true,
            run: settings_search,
        },
        Op {
            group: "plate",
            verb: "type",
            summary: "Get or set the build plate type (Textured PEI Plate, Cool Plate, Engineering Plate, High Temp Plate...)",
            description: "Without `bed_type`, returns the current one and the types the printer supports. Must match the plate physically on the printer.",
            fields: vec![opt("bed_type", json!({"type": "string"}), "Plate type name.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: plate_type,
        },
    ]
}

fn preset_list(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let kind = kind_of(a.str("kind")?)?;
    let search = a.opt_str("search")?.map(str::to_lowercase);
    let compatible_only = a.bool_or("compatible_only", true)?;
    let s = ctx.session.state.read();
    let bundle = s.prep.bundle()?;
    let p = &s.prep.project;
    let matches = |name: &str| search.as_ref().is_none_or(|q| q.split_whitespace().all(|w| name.to_lowercase().contains(w)));
    if kind == PresetKind::Machine {
        let models: Vec<Value> = bundle
            .models
            .iter()
            .filter(|m| matches(&m.name))
            .map(|m| {
                json!({
                    "model": m.name,
                    "nozzles": m.variants.iter().map(|v| json!({"nozzle": v.nozzle, "preset": v.preset, "selected": v.preset == p.printer})).collect::<Vec<_>>(),
                    "default_bed_type": m.default_bed_type,
                })
            })
            .collect();
        let user: Vec<Value> = bundle.list(PresetKind::Machine).into_iter().filter(|x| x.is_user() && matches(&x.name)).map(|x| json!({"preset": x.name, "inherits": x.inherits, "selected": x.name == p.printer})).collect();
        return Ok(json!({ "selected": p.printer, "models": models, "user_presets": user }).into());
    }
    let list = if compatible_only {
        match kind {
            PresetKind::Process => bundle.compatible_processes(&p.printer),
            _ => bundle.compatible_filaments(&p.printer, Some(&p.process)),
        }
    } else {
        bundle.list(kind)
    };
    let selected: Vec<String> = match kind {
        PresetKind::Process => vec![p.process.clone()],
        _ => p.filaments.iter().map(|f| f.preset.clone()).collect(),
    };
    let items: Vec<Value> = list
        .into_iter()
        .filter(|x| x.instantiable && matches(&x.name))
        .map(|x| {
            let mut v = json!({ "name": x.name, "source": if x.is_user() { "user" } else { "system" } });
            if kind == PresetKind::Filament {
                v["type"] = json!(x.filament_type());
                v["vendor_alias"] = json!(x.alias);
            }
            if selected.contains(&x.name) {
                v["selected"] = json!(true);
            }
            v
        })
        .collect();
    Ok(json!({ "kind": kind_name(kind), "count": items.len(), "presets": items }).into())
}

fn preset_select(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let kind = kind_of(a.str("kind")?)?;
    let name = a.str("name")?;
    let mut s = ctx.session.state.write();
    let bundle = s.prep.bundle()?;
    match kind {
        PresetKind::Machine => {
            let preset = if bundle.get(PresetKind::Machine, name).is_some() {
                name.to_string()
            } else if let Some(m) = bundle.models.iter().find(|m| m.name.eq_ignore_ascii_case(name)) {
                m.variants.iter().find(|v| v.nozzle == "0.4").or(m.variants.first()).map(|v| v.preset.clone()).ok_or_else(|| OpError::not_found(format!("no nozzle variant of {name}")))?
            } else {
                return Err(OpError::not_found(format!("no printer preset or model named `{name}`")).with_hint("preset_list kind=printer lists them."));
            };
            s.prep.checkpoint();
            s.prep.project.set_printer(&bundle, &preset).map_err(|e| OpError::new("failed", e.to_string()))?;
        }
        PresetKind::Process => {
            if bundle.get(PresetKind::Process, name).is_none() {
                return Err(OpError::not_found(format!("no process preset `{name}`")).with_hint("preset_list kind=process lists the compatible ones."));
            }
            s.prep.checkpoint();
            s.prep.project.process = name.to_string();
            s.prep.project.process_overrides = Config::new();
        }
        PresetKind::Filament => {
            let slot = a.opt_i64("slot")?.unwrap_or(1) as u32;
            s.prep.checkpoint();
            s.prep.project.set_filament(&bundle, slot, name, None).map_err(|e| OpError::new("failed", e.to_string()))?;
        }
    }
    let p = &s.prep.project;
    Ok(json!({ "printer": p.printer, "process": p.process, "filaments": p.filaments.iter().map(|f| &f.preset).collect::<Vec<_>>(), "bed_type": p.project_config.str("curr_bed_type") }).into())
}

fn filament_list(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let s = ctx.session.state.read();
    Ok(json!({ "filaments": slots_json(&s.prep.project) }).into())
}

fn slots_json(p: &Project) -> Vec<Value> {
    p.filaments
        .iter()
        .enumerate()
        .map(|(i, f)| json!({ "slot": i + 1, "preset": f.preset, "color": f.colour, "type": f.filament_type, "modified_settings": f.overrides.len() }))
        .collect()
}

fn filament_add(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let mut s = ctx.session.state.write();
    let bundle = s.prep.bundle()?;
    let preset = match a.opt_str("preset")? {
        Some(p) => p.to_string(),
        None => s.prep.project.filaments.last().map(|f| f.preset.clone()).ok_or_else(|| OpError::param("preset", "required when the project has no filament"))?,
    };
    s.prep.checkpoint();
    let slot = s.prep.project.add_filament(&bundle, &preset, a.opt_str("color")?).map_err(|e| OpError::new("failed", e.to_string()))?;
    Ok(json!({ "slot": slot, "filaments": slots_json(&s.prep.project) }).into())
}

fn filament_set(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let slot = a.f64("slot")? as u32;
    let mut s = ctx.session.state.write();
    let bundle = s.prep.bundle()?;
    s.prep.checkpoint();
    if let Some(p) = a.opt_str("preset")? {
        s.prep.project.set_filament(&bundle, slot, p, a.opt_str("color")?).map_err(|e| OpError::new("failed", e.to_string()))?;
    } else if let Some(c) = a.opt_str("color")? {
        s.prep.project.set_filament_colour(slot, c).map_err(|e| OpError::new("failed", e.to_string()))?;
    }
    Ok(json!({ "filaments": slots_json(&s.prep.project) }).into())
}

fn filament_remove(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let slot = a.f64("slot")? as u32;
    let mut s = ctx.session.state.write();
    s.prep.checkpoint();
    s.prep.project.remove_filament(slot).map_err(|e| OpError::new("failed", e.to_string()))?;
    Ok(json!({ "filaments": slots_json(&s.prep.project) }).into())
}

fn tab_of(a: &Args) -> Result<PresetKind, OpError> {
    Ok(match a.opt_str("tab")? {
        None | Some("process") => PresetKind::Process,
        Some(t) => kind_of(t)?,
    })
}

fn tab_layout_name(k: PresetKind) -> &'static str {
    match k {
        PresetKind::Process => "process",
        PresetKind::Filament => "filament",
        PresetKind::Machine => "printer",
    }
}

fn settings_get(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let tab = tab_of(a)?;
    let slot = a.opt_i64("slot")?.unwrap_or(1) as u32;
    let s = ctx.session.state.read();
    let advanced = a.bool_or("advanced", s.ui.advanced_settings)?;
    let (cfg, overrides) = effective_config(&s.prep, tab, slot)?;
    let reg = options::registry();
    if let Some(keys) = a.get("keys").and_then(Value::as_array) {
        let items: Vec<Value> = keys.iter().filter_map(Value::as_str).map(|k| option_json(k, &cfg, &overrides)).collect();
        return Ok(json!({ "options": items }).into());
    }
    let layout = options::layout();
    let pages = layout.tab(tab_layout_name(tab));
    if let Some(page) = a.opt_str("page")? {
        let pg = pages.iter().find(|p| p.title.eq_ignore_ascii_case(page)).ok_or_else(|| OpError::param("page", format!("one of: {}", pages.iter().map(|p| p.title.as_str()).collect::<Vec<_>>().join(", "))))?;
        let groups: Vec<Value> = pg
            .groups
            .iter()
            .filter_map(|g| {
                let opts: Vec<Value> = g
                    .lines
                    .iter()
                    .flat_map(|l| l.options.iter())
                    .filter(|o| reg.get(&o.key).is_some_and(|d| advanced || d.mode == OptionMode::Simple))
                    .map(|o| option_json(&o.key, &cfg, &overrides))
                    .collect();
                (!opts.is_empty()).then(|| json!({ "group": g.title, "options": opts }))
            })
            .collect();
        return Ok(json!({ "tab": tab_layout_name(tab), "page": pg.title, "advanced": advanced, "groups": groups }).into());
    }
    Ok(json!({
        "tab": tab_layout_name(tab),
        "preset": match tab { PresetKind::Process => s.prep.project.process.clone(), PresetKind::Machine => s.prep.project.printer.clone(), PresetKind::Filament => s.prep.project.filaments.get(slot as usize - 1).map(|f| f.preset.clone()).unwrap_or_default() },
        "pages": pages.iter().map(|p| p.title.clone()).collect::<Vec<_>>(),
        "modified": overrides.iter().map(|(k, _)| option_json(k, &cfg, &overrides)).collect::<Vec<_>>(),
    })
    .into())
}

fn settings_set(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let values = a.get("values").and_then(Value::as_object).ok_or_else(|| OpError::param("values", "an object of {key: value}"))?.clone();
    let slot = a.opt_i64("slot")?.unwrap_or(1) as u32;
    let reg = options::registry();
    let mut s = ctx.session.state.write();
    s.prep.bundle()?;
    let mut parsed = Vec::new();
    for (k, v) in &values {
        let def = reg.get(k).ok_or_else(|| {
            let near: Vec<String> = reg.search(k).into_iter().take(5).map(|d| d.key.clone()).collect();
            OpError::param(k, "unknown setting").with_hint(format!("settings_search finds keys; similar: {}", near.join(", ")))
        })?;
        let cv = def.from_json(v).map_err(|e| OpError::param(k, e.message.clone()))?;
        def.validate(&cv).map_err(|e| OpError::param(k, e.message.clone()))?;
        let tab = match a.opt_str("tab")? {
            Some(t) => kind_of(t)?,
            None => match def.preset_type {
                Some(options::OptionPresetType::Filament) => PresetKind::Filament,
                Some(options::OptionPresetType::Printer) => PresetKind::Machine,
                _ => PresetKind::Process,
            },
        };
        parsed.push((k.clone(), cv, tab));
    }
    s.prep.checkpoint();
    let p = &mut s.prep.project;
    for (k, cv, tab) in &parsed {
        match tab {
            PresetKind::Process => p.process_overrides.set(k.clone(), cv.clone()),
            PresetKind::Machine => p.printer_overrides.set(k.clone(), cv.clone()),
            PresetKind::Filament => {
                let f = p.filaments.get_mut(slot as usize - 1).ok_or_else(|| OpError::param("slot", "no such filament slot"))?;
                f.overrides.set(k.clone(), cv.clone());
            }
        }
    }
    let out: Vec<Value> = parsed.iter().map(|(k, cv, tab)| json!({ "key": k, "value": value_json(cv), "tab": tab_layout_name(*tab) })).collect();
    Ok(json!({ "set": out }).into())
}

fn settings_reset(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let keys: Option<Vec<String>> = a.get("keys").and_then(Value::as_array).map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect());
    let tab = a.opt_str("tab")?.map(kind_of).transpose()?;
    let mut s = ctx.session.state.write();
    s.prep.checkpoint();
    let p = &mut s.prep.project;
    let reset = |c: &mut Config| match &keys {
        Some(k) => c.retain(|x| !k.iter().any(|y| y == x)),
        None => *c = Config::new(),
    };
    if tab.is_none_or(|t| t == PresetKind::Process) {
        reset(&mut p.process_overrides);
    }
    if tab.is_none_or(|t| t == PresetKind::Machine) {
        reset(&mut p.printer_overrides);
    }
    if tab.is_none_or(|t| t == PresetKind::Filament) {
        for f in &mut p.filaments {
            reset(&mut f.overrides);
        }
    }
    Ok(json!({ "ok": true }).into())
}

fn settings_search(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let q = a.str("query")?;
    let limit = a.opt_i64("limit")?.unwrap_or(10).max(1) as usize;
    let s = ctx.session.state.read();
    let reg = options::registry();
    let layout = options::layout();
    let mut out = Vec::new();
    for d in reg.search(q).into_iter().take(limit) {
        let tab = match d.preset_type {
            Some(options::OptionPresetType::Filament) => PresetKind::Filament,
            Some(options::OptionPresetType::Printer) => PresetKind::Machine,
            _ => PresetKind::Process,
        };
        let mut v = match effective_config(&s.prep, tab, 1) {
            Ok((cfg, ov)) => option_json(&d.key, &cfg, &ov),
            Err(_) => json!({ "key": d.key }),
        };
        if let Some(t) = &d.tooltip {
            v["explanation"] = json!(t);
        }
        if let Some((t, p, g)) = layout.locate(&d.key) {
            v["where"] = json!(format!("{t} › {p} › {g}"));
        }
        if d.per_object {
            v["per_object"] = json!(true);
        }
        out.push(v);
    }
    Ok(json!({ "results": out }).into())
}

fn plate_type(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let mut s = ctx.session.state.write();
    let bundle = s.prep.bundle()?;
    let model = bundle.model_of(&s.prep.project.printer).cloned();
    let all = ["Cool Plate", "Engineering Plate", "High Temp Plate", "Textured PEI Plate", "Supertack Plate"];
    let supported: Vec<&str> = all.iter().copied().filter(|b| model.as_ref().is_none_or(|m| !m.not_support_bed_type.iter().any(|x| x == b))).collect();
    if let Some(b) = a.opt_str("bed_type")? {
        let found = supported.iter().find(|x| x.eq_ignore_ascii_case(b)).ok_or_else(|| OpError::param("bed_type", format!("one of: {}", supported.join(", "))))?;
        s.prep.checkpoint();
        s.prep.project.project_config.set("curr_bed_type", *found);
    }
    Ok(json!({ "bed_type": s.prep.project.project_config.str("curr_bed_type"), "supported": supported }).into())
}

/// app_status part.
pub fn status(ctx: &Ctx) -> (&'static str, Value) {
    let s = ctx.session.state.read();
    let p = &s.prep.project;
    let loaded = s.prep.bundle.is_some();
    (
        "project",
        json!({
            "presets_loaded": loaded,
            "name": p.name,
            "path": s.prep.path,
            "unsaved_changes": s.prep.dirty,
            "printer": p.printer,
            "bed_type": p.project_config.str("curr_bed_type"),
            "process": p.process,
            "process_modified": p.process_overrides.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            "filaments": slots_json(p),
            "plates": p.plates.len(),
            "objects": p.objects.iter().map(|o| json!({"id": o.id, "name": o.name, "instances": o.instances.len(), "filament": o.filament})).collect::<Vec<_>>(),
            "selection": s.prep.selection,
        }),
    )
}
