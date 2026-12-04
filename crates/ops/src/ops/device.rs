//! Account, printers and printing: in the app (official network plugin); the
//! printer tools fall back to direct LAN/cloud access (bambu-net) when it's closed.
use crate::registry::{Field, Mode, Op, in_app, opt, req};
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
        op(
            "printer",
            "list",
            "The user's printers with their live state",
            "Each: id (serial), name, model, online, connection (cloud / lan), state (IDLE, RUNNING, PAUSE, FINISH, FAILED...), progress %, remaining minutes, current task, and whether it is the one selected in the Device tab.",
            vec![],
            false,
            false,
        ),
        op("printer", "select", "Show a printer in the Device tab (and make it the default target)", "", vec![printer()], true, false),
        op(
            "printer",
            "status",
            "Everything about one printer right now",
            "Print stage and progress, layer, remaining time, task name; temperatures (nozzle, bed, chamber) with targets; fans; speed level; lights; AMS units and trays (filament type, colour, remaining %, humidity) and the external spool, which tray is loaded; HMS errors and print errors with their text; SD card; Wi-Fi; nozzle; firmware.",
            vec![printer()],
            false,
            false,
        ),
        Op { group: "printer", verb: "control", summary: "Pause, resume or stop the current print", description: "stop cancels the print and can't be undone. Needs confirm=true; tell the user first. Bambu only accepts these from its signed app, so when our app is refused the command goes through the signed Bambu Studio (its Device page is checked to show exactly this printer and job before the button is pressed).", fields: vec![printer(), req("action", json!({"type": "string", "enum": ["pause", "resume", "stop"]}), "What to do."), confirm()], mutates: true, destructive: true, mode: Mode::Local, run: crate::ops::cloud::printer_control },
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
                confirm(),
            ],
            true,
            true,
        ),
        op("printer", "gcode", "Send G-code lines to a printer", "For maintenance only (not during a print unless you know it's safe). Needs confirm=true.", vec![printer(), req("gcode", json!({"type": "string"}), "G-code, lines separated by \\n."), confirm()], true, true),
        op("printer", "move", "Home the axes or jog an axis / the extruder", "", vec![printer(), opt("home", json!({"type": "boolean"}), "Home all axes."), opt("axis", json!({"type": "string", "enum": ["x", "y", "z", "e"]}), "Axis to jog."), opt("distance_mm", json!({"type": "number"}), "Signed distance."), confirm()], true, true),
        op("printer", "ams", "Load or unload filament from an AMS slot (or the external spool)", "ams: unit index (0-based; 255 = external spool), slot: 0-3.", vec![printer(), req("action", json!({"type": "string", "enum": ["load", "unload"]}), "What to do."), opt("ams", json!({"type": "integer"}), "AMS unit (0-based)."), opt("slot", json!({"type": "integer"}), "Tray 0-3."), confirm()], true, true),
        op("printer", "files", "Files on a printer's SD card / storage", "", vec![printer()], false, false),
        op("printer", "camera", "A photo from the printer's camera (JPEG)", "", vec![printer()], false, false),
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
                confirm(),
            ],
            true,
            true,
        ),
        op("print", "job_status", "Progress of the last print_send (uploading, starting, failed)", "", vec![], false, false),
    ]
}
