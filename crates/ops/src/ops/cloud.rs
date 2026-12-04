//! Cloud print dispatch. Bambu's plugin blocks cloud print from any non-Bambu-signed
//! app (−26), so the actual dispatch is relayed through the genuine signed Bambu
//! Studio installed on this machine (the sanctioned path, like Bambu Connect). Our
//! fork does the slicing and produces the printer-ready file; the signed app sends it.
use crate::registry::{Args, Mode, Op, OpOutput, opt, req};
use crate::{Ctx, OpError};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The installed genuine, Bambu-signed Studio (the only thing that can cloud-dispatch).
fn genuine_app() -> PathBuf {
    std::env::var("BAMBU_GENUINE_APP").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/Applications/BambuStudio.app"))
}

pub fn ops() -> Vec<Op> {
    vec![Op {
        group: "print",
        verb: "cloud",
        summary: "Send the sliced plate to a printer over the Bambu cloud (via the signed app)",
        description: "Bambu blocks cloud print from any software it hasn't signed, so this slices the plate in our app, \
            exports the printer-ready file, and hands it to the genuine signed Bambu Studio for the cloud dispatch \
            (the same hand-off Bambu Connect does for other slicers). Use `printer` to say which printer. \
            Needs \"confirm\": true. Returns the file, the printer, and the dispatch status; the signed app performs \
            the final cloud send. For LAN-free pure-agent dispatch Bambu requires its own signed component — there is \
            no way around that from unsigned software.",
        fields: vec![
            req("printer", json!({"type": "string"}), "Printer id (serial) or name, from printer_list."),
            opt("plate", json!({"type": "integer"}), "Plate index (default current)."),
            opt("file", json!({"type": "string"}), "A pre-sliced .gcode.3mf to send instead of the current plate."),
            opt("confirm", json!({"type": "boolean"}), "Required: this sends a real print to the printer."),
        ],
        mutates: true,
        destructive: true,
        mode: Mode::Local,
        run: print_cloud,
    }]
}

fn print_cloud(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    if !a.bool_or("confirm", false)? {
        return Err(OpError::new("confirmation_required", "This sends a real print to the printer over the cloud. Pass \"confirm\": true once the user has agreed.").with_hint("Tell the user the printer, model and print time first."));
    }
    let printer = a.str("printer")?.to_string();

    // 1. Get a printer-ready sliced file: either the one given, or slice+export the current plate.
    let file = match a.opt_str("file")? {
        Some(p) => shellexpand(p),
        None => {
            let plate = a.opt_i64("plate")?;
            let mut slice_args = json!({ "timeout_s": 600 });
            if let Some(p) = plate {
                slice_args["plate"] = json!(p);
            }
            let sliced = ctx.app_call("slice", &slice_args)?;
            let errs = sliced.value.get("errors").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            if errs > 0 {
                return Err(OpError::new("slice_failed", "the plate has slicing errors; fix them before printing").with_hint("See slice {} for the errors."));
            }
            let out = bambu_core::paths::work_dir().join("cloud-print.gcode.3mf");
            let mut exp = json!({ "path": out.to_string_lossy() });
            if let Some(p) = plate {
                exp["plate"] = json!(p);
            }
            ctx.app_call("export_sliced_3mf", &exp)?;
            out
        }
    };
    if !file.exists() {
        return Err(OpError::new("no_file", format!("the sliced file {} was not produced", file.display())));
    }

    // 2. Hand the file to the genuine signed Bambu Studio, which can dispatch over the cloud.
    let app = genuine_app();
    if !app.exists() {
        return Err(OpError::new("genuine_app_missing", format!("the signed Bambu Studio is not at {}", app.display())).with_hint("Install the official Bambu Studio and sign in, or set BAMBU_GENUINE_APP."));
    }
    std::process::Command::new("/usr/bin/open")
        .arg("-a")
        .arg(&app)
        .arg(&file)
        .status()
        .map_err(|e| OpError::new("open_failed", e.to_string()))?;

    Ok(json!({
        "status": "handed_off",
        "file": file.to_string_lossy(),
        "printer": printer,
        "dispatcher": "Bambu Studio (signed)",
        "next": "The sliced plate is open in the signed Bambu Studio. Complete the cloud send there: Print plate → select the printer → Send. (Bambu requires its own signed software for the final cloud dispatch; our app did everything up to it.)"
    })
    .into())
}

fn shellexpand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}
