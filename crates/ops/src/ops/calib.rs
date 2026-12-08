//! Agent tools: calibration (Calibration tab wizards + the Prepare tab's calibration generators),
//! the Filament Manager (the user's spools, kept in the Bambu cloud) and print history.
//!
//! calib_* and filament_* run in the app (AgentToolsCalib.cpp) because they use the app's own
//! calibration code, presets, printer connections and network plugin. print_history runs here,
//! with bambu-net's native cloud client, so it works without the app.
use crate::registry::{Args, Field, Mode, Op, OpOutput, in_app, opt, req};
use crate::{Ctx, OpError};
use serde_json::{Value, json};

fn app(group: &'static str, verb: &'static str, summary: &'static str, description: &'static str, fields: Vec<Field>, mutates: bool, destructive: bool) -> Op {
    Op { group, verb, summary, description, fields, mutates, destructive, mode: Mode::App, run: in_app }
}

fn printer_opt() -> Field {
    opt("id", json!({"type": "string"}), "Printer serial (id from printer_list). Default: the printer selected in the Device tab.")
}

fn confirm(what: &'static str) -> Field {
    opt("confirm", json!({"type": "boolean"}), what)
}

fn calib_type() -> Field {
    req(
        "type",
        json!({"type": "string", "enum": ["flow_dynamics", "flow_rate", "max_volumetric_speed", "pa_line", "pa_pattern", "pa_tower", "temperature", "retraction", "vfa"]}),
        "Which calibration (calib_list shows what the printer supports). flow_dynamics = pressure advance / K value (Calibration tab); flow_rate = flow ratio (pass 1 coarse, pass 2 fine); max_volumetric_speed; pa_line / pa_pattern / pa_tower = manual pressure advance test models; temperature = temperature tower; retraction = retraction tower; vfa = vertical fine artifacts speed tower.",
    )
}

fn tray_field() -> Field {
    opt(
        "tray",
        json!({"type": ["string", "integer"]}),
        "The filament to calibrate: an AMS tray name like \"A1\" (AMS A, slot 1), \"Ext\" for the external spool, or a tray_id (printer_status lists the trays). Default: the external spool if loaded, else the first loaded tray.",
    )
}

fn calib_params() -> Vec<Field> {
    vec![
        opt("method", json!({"type": "string", "enum": ["auto", "manual"]}), "flow_dynamics / flow_rate: auto = the printer measures it itself (printers with a lidar / force sensor; nothing to read off a print), manual = print a test model and pick the best result. Default: auto when supported."),
        opt("pa_method", json!({"type": "string", "enum": ["line", "pattern"]}), "flow_dynamics manual: print PA lines (default) or the PA pattern, as the wizard's method choice."),
        opt("pass", json!({"type": "integer", "enum": [1, 2]}), "flow_rate manual: 1 = coarse (-20%..+5%), 2 = fine (needs `flow_ratio`, the coarse result)."),
        opt("flow_ratio", json!({"type": "number"}), "flow_rate pass 2: the current/coarse flow ratio to refine (0-2)."),
        opt("start", json!({"type": "number"}), "Range start: K value (pa_* / flow_dynamics manual, default 0), °C (temperature, the hottest block), mm³/s (max_volumetric_speed, default 5), mm (retraction, default 0), mm/s (vfa, default 40)."),
        opt("end", json!({"type": "number"}), "Range end (same unit as start). Defaults: pa_line 0.1, pa_pattern 0.08, pa_tower 0.1, max_volumetric_speed 20, retraction 2, vfa 200; temperature: the coolest block."),
        opt("step", json!({"type": "number"}), "Range step. Defaults: pa_line/pa_tower 0.002, pa_pattern 0.005, max_volumetric_speed 0.5, retraction 0.1, vfa 10; temperature is always 5 °C."),
        opt("print_numbers", json!({"type": "boolean"}), "pa_line / pa_pattern: print the K value next to each line (default true)."),
        opt("filament_preset", json!({"type": "string"}), "Filament preset name to use (default: the preset the app matches to the tray, as the wizard does)."),
        opt("bed_type", json!({"type": "string"}), "Plate type: cool_plate / engineering_plate / high_temp_plate / textured_pei_plate / supertack_plate (default: the printer's / filament's recommendation)."),
        opt("nozzle_diameter", json!({"type": "number"}), "Nozzle diameter in mm (default: what the printer reports)."),
    ]
}

pub fn ops() -> Vec<Op> {
    let mut prepare_fields = vec![
        calib_type(),
        req("id", json!({"type": "string"}), "Printer serial (id from printer_list): the calibration is built for this printer (its model, nozzle and loaded filament). Nothing is sent to it."),
        tray_field(),
    ];
    prepare_fields.extend(calib_params());
    prepare_fields.push(opt("slice", json!({"type": "boolean"}), "Also slice the generated plate and return print time / filament (default false)."));
    prepare_fields.push(confirm("Needed when the current project has unsaved changes: the calibration replaces the project in the Prepare tab."));

    let mut start_fields = vec![calib_type(), req("id", json!({"type": "string"}), "Printer serial (id from printer_list). Required: the calibration runs on this printer."), tray_field()];
    start_fields.extend(calib_params());
    start_fields.push(opt("dry_run", json!({"type": "boolean"}), "Run every check and return exactly what would be sent (printer, mode, presets, tray, parameters, AMS mapping) without starting anything. No confirm needed."));
    start_fields.push(confirm("Required to really start: the printer heats up and prints/calibrates. Ask the user first; the plate must be empty."));

    vec![
        app(
            "calib",
            "list",
            "Which calibrations the printer supports, with their parameters and defaults",
            "For the printer (default: the Device tab's printer; works without one, listing the generic test models): each calibration type, whether it runs in the Calibration tab wizard (sent straight to the printer) or as a test model in the Prepare tab, the methods (auto / manual), the parameters with defaults and limits, the printer's nozzle and the loaded trays (with the filament preset the app matches to each). Read-only.",
            vec![printer_opt()],
            false,
            false,
        ),
        app(
            "calib",
            "prepare",
            "Generate a calibration project (test model + settings) without printing it",
            "Does what the calibration does up to, but not including, sending it to the printer: picks the presets the wizard would (system printer preset for the printer + nozzle, its default process, the tray's filament preset), selects them, and builds the calibration plate in the Prepare tab with the app's own generator (the window shows it). Returns the plate's objects, the settings it changed, the calibration parameters, the plan calib_start would send and the printer pre-checks. For flow_dynamics/flow_rate in auto mode there is no model: the printer measures itself; the plan is returned. Replaces the current project (confirm if it has unsaved changes). Follow with view_render to look at it, slice_plate / export_sliced_3mf, or calib_start.",
            prepare_fields,
            true,
            false,
        ),
        Op {
            group: "calib",
            verb: "start",
            summary: "Start a calibration on the printer (the Calibration tab's Start button)",
            description: "Builds the calibration exactly as the Calibration tab does (presets, tray, parameters) and runs its pre-checks (printer idle, connected, nozzle and filament match). Manual calibrations (flow_rate passes, pa_line / pa_pattern / pa_tower, temperature, retraction, vfa, max_volumetric_speed, manual flow_dynamics) are test prints: the plate is generated and sliced in this app and sent over the Bambu cloud like print_cloud (through the signed Bambu Studio, which comes to the front briefly). Auto calibrations (method auto: the printer measures itself) are sent by the app. Use dry_run first and show the user the plan; then confirm=true. Results: calib_results; save them with calib_apply.",
            fields: start_fields,
            mutates: true,
            destructive: true,
            mode: Mode::Local,
            run: calib_start,
        },
        app(
            "calib",
            "results",
            "Read the printer's calibration results and history (flow dynamics K values, flow ratio)",
            "What the Calibration tab reads from the printer: the stored flow dynamics (pressure advance) history table (name, filament, nozzle, K, N, index), the results of the last auto calibration (K values / flow ratios per tray, with confidence), and the K-value profile each AMS tray currently uses. Asks the printer over MQTT and waits (timeout_s, default 20). Read-only.",
            vec![
                req("id", json!({"type": "string"}), "Printer serial (id from printer_list)."),
                opt("nozzle_diameter", json!({"type": "number"}), "Only history for this nozzle diameter (mm)."),
                opt("filament_id", json!({"type": "string"}), "Only history for this filament id (e.g. GFA00)."),
                opt("refresh", json!({"type": "boolean"}), "Re-read the history from the printer even if the app has it (default true)."),
                opt("timeout_s", json!({"type": "number"}), "How long to wait for the printer (default 20)."),
            ],
            false,
            false,
        ),
        app(
            "calib",
            "apply",
            "Save a calibration result (the wizard's save step)",
            "flow_dynamics: saves a K value to the printer's flow dynamics table under `name` for the filament/nozzle (as the wizard's Save / the history's New/Edit), optionally also selecting it for an AMS tray (`tray`); `delete_index` removes a history entry instead. flow_rate / max_volumetric_speed: saves a new filament preset `name` based on `filament_preset` with the new filament_flow_ratio / filament_max_volumetric_speed (as the wizard's save page; user presets sync to the Bambu cloud). Use dry_run to see exactly what would be written. Needs confirm.",
            vec![
                req("type", json!({"type": "string", "enum": ["flow_dynamics", "flow_rate", "max_volumetric_speed"]}), "Which result to save."),
                req("id", json!({"type": "string"}), "Printer serial (id from printer_list). flow_dynamics writes to it; for presets it picks the nozzle variant and the tray's filament."),
                opt("name", json!({"type": "string"}), "flow_dynamics: the K profile name; presets: the new preset name."),
                opt("k", json!({"type": "number"}), "flow_dynamics: the K value (0-2)."),
                opt("n", json!({"type": "number"}), "flow_dynamics: the N coefficient (default 0)."),
                opt("filament_id", json!({"type": "string"}), "flow_dynamics: filament id (e.g. GFA00); default from filament_preset or the tray."),
                opt("filament_preset", json!({"type": "string"}), "The filament preset the result belongs to (presets: the base of the new preset; default: the tray's preset)."),
                opt("nozzle_diameter", json!({"type": "number"}), "Nozzle diameter in mm (default: the printer's)."),
                opt("tray", json!({"type": ["string", "integer"]}), "flow_dynamics: also select the saved K profile for this tray (\"A1\", \"Ext\" or a tray_id); default tray for presets."),
                opt("delete_index", json!({"type": "integer"}), "flow_dynamics: delete the history entry with this cali_idx (from calib_results) instead of saving."),
                opt("value", json!({"type": "number"}), "flow_rate: the new flow ratio (0-2); max_volumetric_speed: mm³/s."),
                opt("dry_run", json!({"type": "boolean"}), "Validate and return what would be written, without writing."),
                confirm("Required: writes to the printer (flow_dynamics) or creates a preset."),
            ],
            true,
            true,
        ),
        // ---------------------------------------------------------------- Filament Manager
        app(
            "filament",
            "spools_list",
            "The user's filament spools (Filament Manager)",
            "The spools in the Bambu cloud filament library that the Filament Manager tab shows: spool_id, brand, material type, name (series), colour (hex + name), diameter, net weight remaining / total (g), remaining %, status (active / low / empty / archived), where it is (printer, AMS, slot) and note. Reads the cloud through the app's network plugin (needs account_login). Filters are optional.",
            vec![
                opt("status", json!({"type": "string", "enum": ["active", "low", "empty", "archived"]}), "Only spools with this status."),
                opt("material", json!({"type": "string"}), "Only this material type (PLA, PETG, ...), case-insensitive."),
                opt("brand", json!({"type": "string"}), "Only this brand, case-insensitive."),
                opt("printer", json!({"type": "string"}), "Only spools loaded in this printer (serial)."),
                opt("query", json!({"type": "string"}), "Text that must appear in the name, brand, colour or note."),
            ],
            false,
            false,
        ),
        app(
            "filament",
            "spool_add",
            "Add a spool to the filament library",
            "Creates a spool in the Bambu cloud filament library, as the Filament Manager's Add does. Give at least brand + material + colour; weights in grams (net filament, without the spool). Returns the new spool (with its spool_id).",
            vec![
                req("brand", json!({"type": "string"}), "Vendor, e.g. \"Bambu Lab\", \"Generic\"."),
                req("material", json!({"type": "string"}), "Material type, e.g. PLA, PETG, ABS, TPU."),
                opt("name", json!({"type": "string"}), "Filament name / series shown in the list, e.g. \"PLA Basic\" (default: the material)."),
                req("color", json!({"type": "string"}), "Colour as hex #RRGGBB or #RRGGBBAA."),
                opt("colors", json!({"type": "array", "items": {"type": "string"}}), "Several hex colours for multicolour spools."),
                opt("color_name", json!({"type": "string"}), "Colour name, e.g. \"Jade White\"."),
                opt("filament_id", json!({"type": "string"}), "Bambu filament id of the matching preset (e.g. GFA00), if known (filament presets carry it)."),
                opt("diameter_mm", json!({"type": "number"}), "1.75 (default) or 2.85."),
                opt("total_weight_g", json!({"type": "number"}), "Net filament weight of a full spool (default 1000)."),
                opt("remaining_g", json!({"type": "number"}), "Net filament left now (default = total)."),
                opt("note", json!({"type": "string"}), "Free text."),
            ],
            true,
            false,
        ),
        app(
            "filament",
            "spool_edit",
            "Change a spool in the filament library",
            "Updates the given fields of one spool in the cloud library (others stay), as the Filament Manager's Edit does. Returns the spool after the change.",
            vec![
                req("spool_id", json!({"type": "string"}), "spool_id from filament_spools_list."),
                opt("brand", json!({"type": "string"}), "Vendor."),
                opt("material", json!({"type": "string"}), "Material type."),
                opt("name", json!({"type": "string"}), "Filament name / series."),
                opt("color", json!({"type": "string"}), "Hex colour."),
                opt("colors", json!({"type": "array", "items": {"type": "string"}}), "Hex colours (multicolour)."),
                opt("filament_id", json!({"type": "string"}), "Bambu filament id (e.g. GFA00)."),
                opt("total_weight_g", json!({"type": "number"}), "Net weight of a full spool."),
                opt("remaining_g", json!({"type": "number"}), "Net filament left."),
                opt("note", json!({"type": "string"}), "Free text."),
            ],
            true,
            false,
        ),
        app(
            "filament",
            "spool_delete",
            "Delete spools from the filament library",
            "Removes the spools from the cloud library (the Filament Manager's Delete). Can't be undone; needs confirm.",
            vec![
                req("spool_ids", json!({"type": "array", "items": {"type": "string"}}), "spool_id values from filament_spools_list."),
                confirm("Required: deletes the spools permanently."),
            ],
            true,
            true,
        ),
        app(
            "filament",
            "spool_bind",
            "Record that a spool is loaded in an AMS slot / the external spool holder",
            "Binds a library spool to a printer slot in the cloud (the slot mapping the AMS filament settings' spool picker writes), so the Filament Manager shows it as in that printer and AMS remaining-weight sync applies to it; unbind=true clears it. Only changes the cloud library, not the printer's own tray settings. Use dry_run to see the mapping. Needs confirm.",
            vec![
                req("spool_id", json!({"type": "string"}), "spool_id from filament_spools_list."),
                req("id", json!({"type": "string"}), "Printer serial."),
                opt("tray", json!({"type": ["string", "integer"]}), "\"A1\".. or \"Ext\" or a tray_id (required unless unbind)."),
                opt("unbind", json!({"type": "boolean"}), "Remove the spool's slot binding instead."),
                opt("dry_run", json!({"type": "boolean"}), "Return the mapping that would be written."),
                confirm("Required: changes the cloud library."),
            ],
            true,
            false,
        ),
        // ---------------------------------------------------------------- Print history
        Op {
            group: "print",
            verb: "history",
            summary: "The user's print history from the Bambu cloud (works without the app)",
            description: "Newest first: task id, title, printer (serial, name, model), status (printing / finished / failed / created), start and end time (UTC, RFC 3339), duration, estimated time, filament weight (g) and length (m), plate, bed type, cover image URL (valid ~30 min), MakerWorld design id. `printer` filters by serial or name (server side); `status` filters the fetched entries (up to 10 pages are scanned to fill `limit`). Uses the saved cloud session (bambu-studio account login).",
            fields: vec![
                opt("limit", json!({"type": "integer", "minimum": 1, "maximum": 100}), "How many tasks (default 20, max 100)."),
                opt("offset", json!({"type": "integer", "minimum": 0}), "Skip this many (newest first) for paging; with `status` it counts unfiltered entries."),
                opt("printer", json!({"type": "string"}), "Only this printer: serial or name."),
                opt("status", json!({"type": "string", "enum": ["printing", "finished", "failed", "created"]}), "Only tasks in this state."),
                opt("raw", json!({"type": "boolean"}), "Also include each entry exactly as the cloud returns it."),
            ],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: print_history,
        },
    ]
}

// ------------------------------------------------------------------------------------------ print_history

fn status_name(code: i64) -> &'static str {
    match code {
        1 => "created",
        2 => "finished",
        3 => "failed",
        4 => "printing",
        _ => "unknown",
    }
}

fn cloud() -> Result<bambu_net::cloud::Cloud, OpError> {
    let c = bambu_net::cloud::Cloud::load_saved().ok_or_else(|| {
        OpError::new("not_logged_in", "no saved Bambu cloud session").with_hint("Sign in once with `bambu-studio account login` (or account_login in the app).")
    })?;
    if c.session_info().expired {
        return Err(OpError::new("session_expired", "the saved Bambu cloud session has expired").with_hint("Sign in again with `bambu-studio account login`."));
    }
    Ok(c)
}

fn net_err(e: bambu_net::Error) -> OpError {
    OpError::new("cloud_error", format!("Bambu cloud request failed: {e}")).with_hint("Check the network; if it says unauthorized, sign in again (`bambu-studio account login`).")
}

fn secs_between(a: &str, b: &str) -> Option<i64> {
    let a = chrono_parse(a)?;
    let b = chrono_parse(b)?;
    (b > a).then_some(b - a)
}

/// Seconds since the epoch from an RFC 3339 timestamp (no chrono dependency here).
fn chrono_parse(s: &str) -> Option<i64> {
    // YYYY-MM-DDTHH:MM:SS(.fff)?(Z|±HH:MM)
    if s.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let off = match rest.chars().next() {
        Some('+') | Some('-') if rest.len() >= 6 => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            sign * (rest[1..3].parse::<i64>().ok()? * 3600 + rest[4..6].parse::<i64>().ok()? * 60)
        }
        _ => 0,
    };
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se - off)
}

fn task_json(t: &bambu_net::cloud::CloudTask, raw: bool) -> Value {
    // While printing, endTime is only the last update.
    let duration = if t.status == 4 { None } else { secs_between(&t.start_time, &t.end_time) };
    let mut v = json!({
        "id": t.id,
        "title": t.title,
        "printer": {"id": t.device_id, "name": t.device_name, "model": t.device_model},
        "status": status_name(t.status),
        "status_code": t.status,
        "start_time": t.start_time,
        "end_time": if t.status == 4 || t.end_time.is_empty() || t.end_time.starts_with("0001") { Value::Null } else { json!(t.end_time) },
        "duration_s": duration,
        "estimated_s": t.cost_time,
        "weight_g": (t.weight * 100.0).round() / 100.0,
        "length_m": (t.length as f64 / 10.0).round() / 100.0,
        "plate": t.plate_index,
        "bed_type": t.bed_type,
        "mode": t.mode,
        "cover_url": t.cover,
        "design_id": if t.design_id > 0 { json!(t.design_id) } else { Value::Null },
        "model_id": t.model_id,
        "profile_id": t.profile_id,
    });
    if raw {
        v["raw"] = t.raw.clone();
    }
    v
}

fn print_history(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let limit = a.opt_i64("limit")?.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(OpError::param("limit", "must be 1..100"));
    }
    let offset = a.opt_i64("offset")?.unwrap_or(0);
    if offset < 0 {
        return Err(OpError::param("offset", "must be >= 0"));
    }
    let want_status = a.opt_str("status")?.map(str::to_string);
    if let Some(s) = &want_status {
        if !["printing", "finished", "failed", "created"].contains(&s.as_str()) {
            return Err(OpError::param("status", "must be printing, finished, failed or created"));
        }
    }
    let raw = a.bool_or("raw", false)?;
    let printer = a.opt_str("printer")?.map(str::to_string);
    let cloud = cloud()?;

    ctx.block_on(async move {
        // printer: serial or name -> serial
        let mut device_id = None;
        let mut printer_json = Value::Null;
        if let Some(p) = &printer {
            let devs = cloud.devices().await.map_err(net_err)?;
            let d = devs.iter().find(|d| d.dev_id == *p).or_else(|| devs.iter().find(|d| d.name.eq_ignore_ascii_case(p)));
            match d {
                Some(d) => {
                    device_id = Some(d.dev_id.clone());
                    printer_json = json!({"id": d.dev_id, "name": d.name, "model": d.product_name});
                }
                None => {
                    let names: Vec<String> = devs.iter().map(|d| format!("{} ({})", d.name, d.dev_id)).collect();
                    return Err(OpError::param("printer", format!("no printer `{p}` on this account")).with_hint(format!("Printers: {}", names.join(", "))));
                }
            }
        }
        let page = if want_status.is_some() { 50 } else { limit as u32 };
        let mut out = Vec::new();
        let mut off = offset as u32;
        let mut total = 0;
        let mut scanned = 0u32;
        for _ in 0..10 {
            let q = bambu_net::cloud::TaskQuery { device_id: device_id.clone(), limit: Some(page), offset: Some(off) };
            let p = cloud.tasks(&q).await.map_err(net_err)?;
            total = p.total;
            let n = p.tasks.len() as u32;
            for t in &p.tasks {
                scanned += 1;
                if want_status.as_deref().is_none_or(|s| s == status_name(t.status)) {
                    out.push(task_json(t, raw));
                    if out.len() as i64 >= limit {
                        break;
                    }
                }
            }
            off += n;
            if want_status.is_none() || out.len() as i64 >= limit || n < page || off as i64 >= total {
                break;
            }
        }
        let next = if (off as i64) < total { json!(offset + scanned as i64) } else { Value::Null };
        let mut v = json!({"total": total, "offset": offset, "count": out.len(), "next_offset": next, "tasks": out});
        if !printer_json.is_null() {
            v["printer"] = printer_json;
        }
        if let Some(s) = want_status {
            v["status_filter"] = json!(s);
        }
        Ok(OpOutput::from(v))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339() {
        assert_eq!(chrono_parse("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(chrono_parse("2024-03-01T12:00:00Z").unwrap() - chrono_parse("2024-02-28T12:00:00Z").unwrap(), 2 * 86400);
        assert_eq!(chrono_parse("2026-12-04T10:00:00+01:00"), chrono_parse("2026-12-04T09:00:00Z"));
        assert_eq!(secs_between("2026-12-04T09:00:00Z", "2026-12-04T10:30:05.123Z"), Some(5405));
    }
}

/// calib_start: dry runs and auto calibrations in the app; manual ones are test prints, prepared
/// here and sent through print_cloud (Bambu refuses print jobs from unsigned apps).
fn calib_start(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    if a.bool_or("dry_run", false)? {
        return ctx.app_call("calib_start", a.value);
    }
    a.require_confirm("This starts a calibration on the printer.")?;
    let printer = a.str("id")?.to_string();
    let kind = a.str("type")?.to_string();
    let method = a.opt_str("method")?.unwrap_or("").to_string();
    let auto = matches!(kind.as_str(), "flow_dynamics" | "flow_rate") && method != "manual";
    if auto {
        return ctx.app_call("calib_start", a.value);
    }
    let mut prep = a.value.clone();
    if let Some(m) = prep.as_object_mut() {
        m.remove("dry_run");
        m.insert("slice".into(), json!(true));
        m.insert("confirm".into(), json!(true));
    }
    let prepared = ctx.app_call("calib_prepare", &prep)?;
    let send = crate::registry::by_tool_name("print_cloud").ok_or_else(|| OpError::new("failed", "print_cloud is missing"))?;
    let sent = crate::registry::run(ctx, send, &json!({ "printer": printer, "confirm": true }))?;
    let mut out = sent;
    out.value["calibration"] = json!({ "type": kind, "prepared": prepared.value });
    Ok(out)
}
