//! Account, printers and printing: in the app (official network plugin); the
//! printer tools fall back to direct LAN/cloud access (bambu-net) when it's closed.
use crate::registry::{Args, Field, Mode, Op, OpOutput, in_app, opt, req};
use crate::{Ctx, OpError};
use serde_json::Value;
use sha2::{Digest, Sha256};
use serde_json::json;

fn op(group: &'static str, verb: &'static str, summary: &'static str, description: &'static str, fields: Vec<Field>, mutates: bool, destructive: bool) -> Op {
    Op { group, verb, summary, description, fields, mutates, destructive, mode: Mode::App, run: in_app }
}

fn printer() -> Field {
    req("id", json!({"type": "string"}), "Printer serial (id from printer_list).")
}

fn confirm() -> Field {
    opt("confirm", json!({"type": "boolean"}), "Required: this changes the printer's state. Ask the user first.")
}

pub fn ops() -> Vec<Op> {
    vec![
        op("account", "status", "The signed-in Bambu account (cloud features need it)", "", vec![], false, false),
        op("account", "login", "Ask the user to sign in to their Bambu account", "Opens the official sign-in window in the app; the user types their own password there (agents can't). Poll account_status until logged_in.", vec![], true, false),
        op("account", "logout", "Sign out of the Bambu account", "", vec![opt("confirm", json!({"type": "boolean"}), "Required.")], true, true),
        Op {
            group: "printer",
            verb: "list",
            summary: "The user's printers with their live state",
            description: "Each: id (serial; what every bambu-studio printer tool takes), dashboard_id (the id the bambu-dashboard MCP uses for the same printer: its dedicated camera and fan), name, model, online, connection (cloud / lan), state (idle, running, pause, finish, failed...), progress %, remaining minutes, current task, and whether it is the one selected in the Device tab. Always identify printers from this list; never assume which is which.",
            fields: vec![],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: printer_list,
        },
        op("printer", "select", "Show a printer in the Device tab (and make it the default target)", "", vec![printer()], true, false),
        Op {
            group: "printer",
            verb: "status",
            summary: "Everything about one printer right now",
            description: "Print stage and progress, layer, remaining time, task name; temperatures (nozzle, bed, chamber) with targets; fans; speed level; lights; AMS units and trays (filament type, colour, remaining %, humidity) and the external spool, which tray is loaded; HMS errors and print errors with their text; SD card; Wi-Fi; nozzle; firmware.",
            fields: vec![printer(), opt("select", json!({"type": "boolean"}), "Select the printer first for its full state (the app keeps full state only for the selected printer; default false returns key fields for others)."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: printer_status,
        },
        Op { group: "printer", verb: "control", summary: "Pause, resume or stop the current print", description: "stop cancels the print and can't be undone. Needs confirm=true; tell the user first. Bambu only accepts these from its signed app, so when our app is refused the command goes through the signed Bambu Studio (its Device page is checked to show exactly this printer and job before the button is pressed). That route takes about 15-20 s (more if the signed app has to open first), so for a deadline start the call that much early.", fields: vec![printer(), req("action", json!({"type": "string", "enum": ["pause", "resume", "stop"]}), "What to do."), confirm()], mutates: true, destructive: true, mode: Mode::Local, run: crate::ops::cloud::printer_control },
        op(
            "printer",
            "set",
            "Set temperatures, fans, print speed or the light",
            "Give any of the fields. speed: silent / standard / sport / ludicrous (only during a print). Needs confirm=true.",
            vec![
                printer(),
                opt("nozzle_temp", json!({"type": "number"}), "°C (0 = off)."),
                opt("bed_temp", json!({"type": "number"}), "°C (0 = off)."),
                opt("chamber_temp", json!({"type": "number"}), "°C (printers with chamber heating)."),
                opt("speed", json!({"type": "string", "enum": ["silent", "standard", "sport", "ludicrous"]}), "Print speed level."),
                opt("light", json!({"type": "string", "enum": ["on", "off"]}), "Chamber/work light."),
                opt("part_fan_pct", json!({"type": "number"}), "Part cooling fan 0-100."),
                opt("aux_fan_pct", json!({"type": "number"}), "Auxiliary fan 0-100."),
                opt("chamber_fan_pct", json!({"type": "number"}), "Chamber fan 0-100."),
                confirm(), opt("extruder", json!({"type": "integer"}), "Which nozzle on multi-nozzle printers (0-based).")],
            true,
            true,
        ),
        op("printer", "gcode", "Send G-code lines to a printer", "For maintenance only (not during a print unless you know it's safe). Needs confirm=true.", vec![printer(), req("gcode", json!({"type": "string"}), "G-code, lines separated by \\n."), confirm()], true, true),
        op("printer", "move", "Home the axes or jog an axis / the extruder", "", vec![printer(), opt("home", json!({"type": "boolean"}), "Home all axes."), opt("axis", json!({"type": "string", "enum": ["x", "y", "z", "e"]}), "Axis to jog."), opt("distance_mm", json!({"type": "number"}), "Signed distance."), confirm()], true, true),
        op("printer", "ams", "Load or unload filament from an AMS slot (or the external spool)", "ams: unit index (0-based; 255 = external spool), slot: 0-3.", vec![printer(), req("action", json!({"type": "string", "enum": ["load", "unload"]}), "What to do."), opt("ams", json!({"type": "integer"}), "AMS unit (0-based)."), opt("slot", json!({"type": "integer"}), "Tray 0-3."), confirm(), opt("extruder", json!({"type": "integer"}), "Which nozzle on multi-nozzle printers (0-based).")], true, true),
        op("printer", "files", "Files on a printer's SD card / storage", "", vec![printer(), opt("type", json!({"type": "string", "enum": ["model", "timelapse", "video"]}), "Which files (default model)."), opt("storage", json!({"type": "string", "enum": ["sd", "internal"]}), "Where (default sd)."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")], false, false),
        op("printer", "camera", "A photo from the printer's camera (JPEG)", "", vec![printer(), opt("route", json!({"type": "string", "enum": ["auto", "lan", "cloud"]}), "How to fetch the frame (default auto)."), opt("timeout_s", json!({"type": "integer"}), "Max wait in seconds.")], false, false),
        op(
            "print",
            "send",
            "Send the sliced plate to a printer and start printing",
            "Like Print plate: the plate is sliced if needed, the app checks that the printer is idle, the plate type and that the project's filaments match what's loaded (AMS mapping), uploads and starts. Mismatches come back as errors with hints; ams_mapping (one AMS tray index per filament slot, e.g. [2] for slot 1 → tray 3) overrides the automatic mapping. Needs confirm=true: tell the user which printer, plate and filaments first.",
            vec![
                printer(),
                opt("plate", json!({"type": "integer"}), "Plate index (default current)."),
                opt("use_ams", json!({"type": "boolean"}), "Use the AMS (default true when the printer has one)."),
                opt("ams_mapping", json!({"type": "array", "items": {"type": "integer"}}), "AMS tray per filament slot."),
                opt("bed_leveling", json!({"type": "boolean"}), "Auto bed leveling (default true)."),
                opt("flow_calibration", json!({"type": "boolean"}), "Flow dynamics calibration."),
                opt("vibration_calibration", json!({"type": "boolean"}), "Vibration compensation calibration."),
                opt("timelapse", json!({"type": "boolean"}), "Record a timelapse."),
                opt("layer_inspect", json!({"type": "boolean"}), "First layer inspection (printers with lidar)."),
                opt("dry_run", json!({"type": "boolean"}), "Run every check and return what would be sent (printer, plate, options, AMS mapping) without printing. No confirm needed."),
                confirm(), opt("accept_warnings", json!({"type": "boolean"}), "Go ahead despite the app's pre-print warnings (errors still stop it)."), opt("nozzle_offset_calibration", json!({"type": "boolean"}), "Nozzle offset calibration (multi-nozzle printers)."), opt("wait", json!({"type": "boolean"}), "Wait until the job is sent (default true)."), opt("wait_timeout_s", json!({"type": "integer"}), "Max wait for the send.")],
            true,
            true,
        ),
        op("print", "job_status", "Progress of the last print_send (uploading, starting, failed)", "", vec![], false, false),
    ]
}

/// The id the bambu-dashboard uses for a printer: the first 16 hex characters of sha256(serial).
pub fn dashboard_id(serial: &str) -> String {
    let digest = Sha256::digest(serial.as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn add_dashboard_id(printer: &mut Value) {
    if let Some(serial) = printer.get("id").and_then(Value::as_str).map(str::to_string) {
        printer["dashboard_id"] = Value::String(dashboard_id(&serial));
    }
}

fn printer_list(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let mut out = ctx.app_call("printer_list", &json!({}))?;
    if let Some(printers) = out.value.get_mut("printers").and_then(Value::as_array_mut) {
        printers.iter_mut().for_each(add_dashboard_id);
    }
    Ok(out)
}

fn printer_status(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let mut out = ctx.app_call("printer_status", a.value)?;
    add_dashboard_id(&mut out.value);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashboard_id_is_sha256_prefix() {
        // sha256("abc") = ba7816bf8f01cfea...
        assert_eq!(super::dashboard_id("abc"), "ba7816bf8f01cfea");
    }
}
