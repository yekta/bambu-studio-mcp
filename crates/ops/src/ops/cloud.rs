//! Cloud print dispatch. Bambu's network plugin refuses cloud print from any app it hasn't
//! signed (−26 BAMBU_NETWORK_SIGNED_ERROR), so the one dispatch step runs in the genuine
//! signed Bambu Studio installed on this machine (logged in to the same account). Everything
//! else happens in our app:
//!   1. slice + export the printer-ready .gcode.3mf (our app),
//!   2. select the target printer in our app (shared config: the signed app's Send dialog
//!      opens on it),
//!   3. open the file in the signed app, press "Print plate",
//!   4. read the Send dialog (on-device OCR) and refuse unless it names the target printer
//!      and shows no blocking error,
//!   5. press "Send", watch the upload, then confirm on the printer that the job started.
//! The clicks are real mouse events (the signed app has no other interface), so the window
//! comes to the front for a few seconds.
use crate::registry::{Args, Mode, Op, OpOutput, opt, req};
use crate::{Ctx, OpError};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The installed genuine, Bambu-signed Studio (the only thing that can cloud-dispatch).
fn genuine_app() -> PathBuf {
    std::env::var("BAMBU_GENUINE_APP").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/Applications/BambuStudio.app"))
}

/// The small native helper (window list, clicks, Vision OCR): tools/bambu-gui.
fn gui_helper() -> Result<PathBuf, OpError> {
    if let Ok(p) = std::env::var("BAMBU_GUI_HELPER") {
        return Ok(PathBuf::from(p));
    }
    let exe = std::env::current_exe().map_err(|e| OpError::new("helper_missing", e.to_string()))?;
    let dir = exe.parent().unwrap_or(Path::new("."));
    for cand in [dir.join("bambu-gui"), dir.join("../../tools/bambu-gui"), dir.join("../tools/bambu-gui")] {
        if cand.exists() {
            return Ok(cand);
        }
    }
    Err(OpError::new("helper_missing", "tools/bambu-gui is not built").with_hint("swiftc -O tools/bambu-gui.swift -o tools/bambu-gui"))
}

#[derive(Clone, Debug)]
struct Win {
    id: i64,
    pid: i64,
    path: String,
    title: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn windows(helper: &Path) -> Vec<Win> {
    let out = Command::new(helper).arg("windows").output().ok();
    let v: Value = out.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or(json!([]));
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|w| Win {
                    id: w["id"].as_i64().unwrap_or(0),
                    pid: w["pid"].as_i64().unwrap_or(0),
                    path: w["path"].as_str().unwrap_or("").to_string(),
                    title: w["title"].as_str().unwrap_or("").to_string(),
                    x: w["x"].as_f64().unwrap_or(0.0),
                    y: w["y"].as_f64().unwrap_or(0.0),
                    w: w["w"].as_f64().unwrap_or(0.0),
                    h: w["h"].as_f64().unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn genuine_windows(helper: &Path) -> Vec<Win> {
    let app = genuine_app();
    let app = app.to_string_lossy().to_string();
    windows(helper).into_iter().filter(|w| w.path == app).collect()
}

fn click(helper: &Path, x: f64, y: f64) {
    let _ = Command::new(helper).args(["click", &format!("{x:.0}"), &format!("{y:.0}")]).output();
}

fn front(pid: i64) {
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", &format!("tell application \"System Events\" to set frontmost of (first process whose unix id is {pid}) to true")])
        .output();
}

fn capture(id: i64) -> Option<Vec<u8>> {
    let path = bambu_core::paths::work_dir().join(format!("cloud-{id}-{}.png", std::process::id()));
    let ok = Command::new("/usr/sbin/screencapture").args(["-x", "-o", "-l", &id.to_string()]).arg(&path).status().map(|s| s.success()).unwrap_or(false);
    let bytes = if ok { std::fs::read(&path).ok() } else { None };
    let _ = std::fs::remove_file(&path);
    bytes
}

fn ocr(helper: &Path, png: &[u8]) -> String {
    let path = bambu_core::paths::work_dir().join(format!("ocr-{}.png", std::process::id()));
    if std::fs::write(&path, png).is_err() {
        return String::new();
    }
    let text = Command::new(helper).arg("ocr").arg(&path).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    text
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn find_dialog(helper: &Path, pid: i64) -> Option<Win> {
    windows(helper).into_iter().find(|w| w.pid == pid && w.title == "Send print job")
}

pub fn ops() -> Vec<Op> {
    vec![Op {
        group: "print",
        verb: "cloud",
        summary: "Print the current plate (or a sliced file) on a printer over the Bambu cloud",
        description: "Slices the plate in our app, exports the printer-ready file, and dispatches it over the Bambu cloud. \
            Bambu only accepts cloud prints from its own signed software, so the dispatch itself runs in the signed Bambu Studio \
            installed on this machine (same account): the tool opens the file there, presses Print plate, reads the Send dialog to \
            make sure it names the requested printer and shows no blocking error, presses Send and then confirms on the printer that \
            the job started. The signed app's window comes to the front for a few seconds (real clicks). If the dialog names another \
            printer or shows an error, nothing is sent and the reply carries the dialog's text and a screenshot. \
            Needs \"confirm\": true: tell the user the printer, model, print time and filament first (slice shows them).",
        fields: vec![
            req("printer", json!({"type": "string"}), "Printer id (serial) or name, from printer_list."),
            opt("plate", json!({"type": "integer"}), "Plate index (default current)."),
            opt("file", json!({"type": "string"}), "A pre-sliced .gcode.3mf to send instead of slicing the current plate."),
            opt("confirm", json!({"type": "boolean"}), "Required: this starts a real print."),
        ],
        mutates: true,
        destructive: true,
        mode: Mode::Local,
        run: print_cloud,
    }]
}

fn print_cloud(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    if !a.bool_or("confirm", false)? {
        return Err(OpError::new("confirmation_required", "This starts a real print over the cloud. Pass \"confirm\": true once the user has agreed.").with_hint("Tell the user the printer, model and print time first."));
    }
    let want = a.str("printer")?.to_string();
    let helper = gui_helper()?;
    let app = genuine_app();
    if !app.exists() {
        return Err(OpError::new("genuine_app_missing", format!("the signed Bambu Studio is not at {}", app.display())).with_hint("Install the official Bambu Studio and sign in, or set BAMBU_GENUINE_APP."));
    }
    if !genuine_windows(&helper).is_empty() {
        return Err(OpError::new("genuine_app_busy", "the signed Bambu Studio is already open")
            .with_hint("Close it (save anything the user has open there), then retry: the tool needs it to open the print file fresh."));
    }

    // Resolve the printer and make it the selected one (the signed app's dialog opens on it).
    let list = ctx.app_call("printer_list", &json!({}))?.value;
    let printers = list["printers"].as_array().cloned().unwrap_or_default();
    let target = printers
        .iter()
        .find(|p| p["id"].as_str() == Some(want.as_str()) || p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&want)))
        .cloned()
        .ok_or_else(|| OpError::new("printer_not_found", format!("no printer `{want}`")).with_hint("printer_list shows ids (serials) and names."))?;
    let serial = target["id"].as_str().unwrap_or("").to_string();
    let name = target["name"].as_str().unwrap_or("").to_string();
    if target["online"].as_bool() == Some(false) {
        return Err(OpError::new("printer_offline", format!("{name} is offline")));
    }
    if let Some(state) = target["state"].as_str() {
        if matches!(state, "running" | "prepare" | "pause" | "slicing") {
            return Err(OpError::new("printer_busy", format!("{name} is busy ({state})")).with_hint("Wait for the current print to finish."));
        }
    }
    ctx.app_call("printer_select", &json!({ "id": serial }))?;

    // 1. A printer-ready file.
    let file = match a.opt_str("file")? {
        Some(p) => shellexpand(p),
        None => {
            let plate = a.opt_i64("plate")?;
            let mut sa = json!({ "timeout_s": 600 });
            if let Some(p) = plate {
                sa["plate"] = json!(p);
            }
            let sliced = ctx.app_call("slice", &sa)?;
            if sliced.value.get("errors").and_then(Value::as_array).is_some_and(|e| !e.is_empty()) {
                return Err(OpError::new("slice_failed", "the plate has slicing errors; fix them before printing").with_hint("slice shows the errors."));
            }
            let out = bambu_core::paths::work_dir().join(format!("agent-print-{}.gcode.3mf", std::process::id()));
            let mut ea = json!({ "path": out.to_string_lossy(), "overwrite": true });
            if let Some(p) = plate {
                ea["plate"] = json!(p);
            }
            ctx.app_call("export_sliced_3mf", &ea)?;
            out
        }
    };
    if !file.exists() {
        return Err(OpError::new("no_file", format!("{} doesn't exist", file.display())));
    }
    let stem = file.file_name().map(|f| f.to_string_lossy().replace(".gcode.3mf", "").replace(".3mf", "")).unwrap_or_default();

    // 2. Open it in the signed app and wait for its window.
    Command::new("/usr/bin/open").arg("-a").arg(&app).arg(&file).status().map_err(|e| OpError::new("open_failed", e.to_string()))?;
    let t = Instant::now();
    let main = loop {
        if let Some(w) = genuine_windows(&helper).into_iter().find(|w| w.title.contains(&stem) && w.w > 600.0) {
            break w;
        }
        if t.elapsed() > Duration::from_secs(120) {
            return Err(OpError::new("genuine_app_timeout", "the signed Bambu Studio didn't open the file within 2 minutes"));
        }
        sleep(Duration::from_millis(500));
    };
    sleep(Duration::from_secs(6)); // loading the sliced plate into Preview

    // 3. Print plate (top-right button, right-anchored), retried once.
    let mut dialog = None;
    for _ in 0..2 {
        front(main.pid);
        sleep(Duration::from_millis(600));
        let main = genuine_windows(&helper).into_iter().find(|w| w.id == main.id).unwrap_or(main.clone());
        click(&helper, main.x + main.w - 62.0, main.y + 50.0);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(12) {
            if let Some(d) = find_dialog(&helper, main.pid) {
                dialog = Some(d);
                break;
            }
            sleep(Duration::from_millis(300));
        }
        if dialog.is_some() {
            break;
        }
    }
    let dlg = dialog.ok_or_else(|| OpError::new("send_dialog_missing", "the signed app's Send dialog didn't open").with_hint("Check the signed app with a screenshot; is it signed in?"))?;

    // 4. Read the dialog: it must name the target printer and show no blocking error.
    sleep(Duration::from_secs(3)); // printer card + filament mapping load
    let shot = capture(dlg.id).unwrap_or_default();
    let text = ocr(&helper, &shot);
    let ntext = norm(&text);
    let close_dialog = || {
        click(&helper, dlg.x + 16.0, dlg.y + 16.0); // the dialog's close button
    };
    // Exact line matches only: printer names can be prefixes of each other ("printer" vs
    // "printer-mini"), so a substring check could send to the wrong printer.
    let model = target["model"].as_str().unwrap_or("").to_string();
    let lines: Vec<String> = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let name_ok = !name.is_empty() && lines.iter().any(|l| norm(l) == norm(&name));
    // The model line reads "<model> <nozzle>mm", e.g. "Bambu Lab A1 mini 0.4mm".
    let strip_nozzle = |l: &str| -> String {
        let t = l.trim();
        match t.rsplit_once(' ') {
            Some((head, tail)) if tail.ends_with("mm") && tail.trim_end_matches("mm").parse::<f64>().is_ok() => head.to_string(),
            _ => t.to_string(),
        }
    };
    let model_ok = model.is_empty() || lines.iter().any(|l| norm(&strip_nozzle(l)) == norm(&model));
    if !name_ok || !model_ok {
        close_dialog();
        return Ok(OpOutput::from(json!({
            "status": "not_sent",
            "reason": format!("the Send dialog doesn't show {name} ({model}) as the printer"),
            "dialog_text": text,
        }))
        .with_image(shot, "image/png"));
    }
    let blockers = ["offline", "busy", "notsupport", "mismatch", "insufficient", "notmatch", "error", "failed", "update the firmware", "pleaseinsert", "nosdcard"];
    if let Some(b) = blockers.iter().find(|b| ntext.contains(&norm(b))) {
        close_dialog();
        return Ok(OpOutput::from(json!({ "status": "not_sent", "reason": format!("the Send dialog shows a problem ({b})"), "dialog_text": text })).with_image(shot, "image/png"));
    }

    // 5. Send (bottom-right button), then watch the upload.
    front(main.pid);
    sleep(Duration::from_millis(400));
    click(&helper, dlg.x + dlg.w - 69.0, dlg.y + dlg.h - 44.0);
    let t = Instant::now();
    let mut last_text = String::new();
    loop {
        match find_dialog(&helper, main.pid) {
            None => break, // the dialog closes when the job is handed to the cloud
            Some(d) => {
                if let Some(png) = capture(d.id) {
                    last_text = ocr(&helper, &png);
                    let n = norm(&last_text);
                    if n.contains("failed") || n.contains("notsigned") || n.contains("timeout") {
                        return Ok(OpOutput::from(json!({ "status": "send_failed", "dialog_text": last_text })).with_image(png, "image/png"));
                    }
                }
            }
        }
        if t.elapsed() > Duration::from_secs(300) {
            return Err(OpError::new("send_timeout", "the upload didn't finish within 5 minutes").with_hint(format!("Last dialog text: {last_text}")));
        }
        sleep(Duration::from_millis(1500));
    }

    // 6. Confirm on the printer that the job arrived.
    let t = Instant::now();
    let mut seen = Value::Null;
    while t.elapsed() < Duration::from_secs(90) {
        if let Ok(st) = ctx.app_call("printer_status", &json!({ "id": serial })) {
            let state = st.value["state"].as_str().unwrap_or("").to_string();
            let task = st.value["task"].as_str().or(st.value["job"]["task"].as_str()).unwrap_or("").to_string();
            seen = json!({ "state": state, "task": task });
            if matches!(state.as_str(), "running" | "prepare" | "slicing") && (task.is_empty() || norm(&task).contains(&norm(&stem)) || norm(&stem).contains(&norm(&task))) {
                // Close the signed app: the print is on the printer now.
                let _ = Command::new("/bin/kill").arg(main.pid.to_string()).status();
                return Ok(json!({ "status": "printing", "printer": name, "id": serial, "task": task, "state": state, "file": file.to_string_lossy(), "dispatcher": "signed Bambu Studio (cloud)" }).into());
            }
        }
        sleep(Duration::from_secs(3));
    }
    Ok(json!({ "status": "sent_unconfirmed", "printer": name, "id": serial, "file": file.to_string_lossy(), "last_status": seen, "hint": "The upload finished but the printer hasn't reported the job yet; check printer_status." }).into())
}

fn shellexpand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

// ------------------------------------------------------------------------------------------
// Print control (pause / resume / stop). Bambu refuses these from unsigned apps (−2 from the
// plugin), so after trying our app they go through the signed app's Device tab: open it on the
// printer, read the page (exact printer name + the job), then press the button by
// accessibility (no mouse) and answer its confirmation.

#[derive(Clone, Copy)]
struct AxButton {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    enabled: bool,
}

fn ax_buttons(helper: &Path, pid: i64) -> Vec<AxButton> {
    let out = Command::new(helper).args(["axbuttons", &pid.to_string()]).output().ok();
    let v: Value = out.and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or(json!([]));
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|b| AxButton {
                    x: b["x"].as_f64().unwrap_or(0.0),
                    y: b["y"].as_f64().unwrap_or(0.0),
                    w: b["w"].as_f64().unwrap_or(0.0),
                    h: b["h"].as_f64().unwrap_or(0.0),
                    enabled: b["enabled"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn ax_press(helper: &Path, pid: i64, b: &AxButton) -> bool {
    Command::new(helper)
        .args(["axpress", &pid.to_string(), &format!("{:.0}", b.x + b.w / 2.0), &format!("{:.0}", b.y + b.h / 2.0)])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("pressed"))
        .unwrap_or(false)
}

fn set_frame(pid: i64) {
    let _ = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!("tell application \"System Events\" to tell (first process whose unix id is {pid}) to set position of window 1 to {{100, 60}}"),
            "-e",
            &format!("tell application \"System Events\" to tell (first process whose unix id is {pid}) to set size of window 1 to {{1440, 900}}"),
        ])
        .output();
}

/// `printer_control`: our app first; the signed app when Bambu refuses it.
pub fn printer_control(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let action = a.str("action")?.to_string();
    if !matches!(action.as_str(), "pause" | "resume" | "stop") {
        return Err(OpError::param("action", "pause, resume or stop"));
    }
    a.require_confirm(&format!("This will {action} the print."))?;
    let args = a.value.clone();
    match ctx.app_call("printer_control", &args) {
        Ok(o) => return Ok(o),
        Err(e) if e.code == "command_failed" => {} // the plugin refused it: relay
        Err(e) => return Err(e),
    }
    relay_control(ctx, a.str("id")?, &action)
}

fn relay_control(ctx: &Ctx, want: &str, action: &str) -> Result<OpOutput, OpError> {
    let helper = gui_helper()?;
    let app = genuine_app();
    // Who and what: the exact printer name and its current job, from our app.
    let list = ctx.app_call("printer_list", &json!({}))?.value;
    let target = list["printers"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["id"].as_str() == Some(want) || p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(want))).cloned())
        .ok_or_else(|| OpError::new("printer_not_found", format!("no printer `{want}`")))?;
    let serial = target["id"].as_str().unwrap_or("").to_string();
    let name = target["name"].as_str().unwrap_or("").to_string();
    ctx.app_call("printer_select", &json!({ "id": serial }))?; // the signed app opens on the selected printer
    let st = ctx.app_call("printer_status", &json!({ "id": serial }))?.value;
    let task = st["job"]["task"].as_str().or(st["task"].as_str()).unwrap_or("").to_string();

    // The signed app (launch it if needed; close it again at the end if we launched it).
    let mut launched = false;
    let mut main = genuine_windows(&helper).into_iter().find(|w| w.w > 600.0);
    if main.is_none() {
        Command::new("/usr/bin/open").arg("-a").arg(&app).status().map_err(|e| OpError::new("open_failed", e.to_string()))?;
        launched = true;
        let t = Instant::now();
        while main.is_none() && t.elapsed() < Duration::from_secs(90) {
            sleep(Duration::from_millis(500));
            main = genuine_windows(&helper).into_iter().find(|w| w.w > 600.0);
        }
        sleep(Duration::from_secs(4));
    }
    let main = main.ok_or_else(|| OpError::new("genuine_app_timeout", "the signed Bambu Studio didn't open"))?;
    let finish = |r: Result<OpOutput, OpError>| {
        if launched {
            let _ = Command::new("/bin/kill").arg(main.pid.to_string()).status();
        }
        r
    };
    set_frame(main.pid);
    front(main.pid);
    sleep(Duration::from_millis(600));
    click(&helper, 100.0 + 385.0, 60.0 + 50.0); // the Device tab
    sleep(Duration::from_secs(5));

    // Read the page: it must show exactly this printer and its job.
    let shot = capture(main.id).unwrap_or_default();
    let text = ocr(&helper, &shot);
    let name_ok = text.lines().any(|l| norm(l.trim_start_matches(['›', '>', ' '])) == norm(&name));
    let task_ok = task.is_empty() || norm(&text).contains(&norm(&task));
    if !name_ok || !task_ok {
        return finish(Ok(OpOutput::from(json!({ "status": "not_done", "reason": format!("the signed app's Device page doesn't show {name} with job {task}"), "page_text": text })).with_image(shot, "image/png")));
    }

    // The pause/resume and stop buttons: the pair of small buttons in the Printing Progress row.
    let buttons = ax_buttons(&helper, main.pid);
    let mut small: Vec<AxButton> = buttons.into_iter().filter(|b| (b.w - b.h).abs() < 2.0 && b.w > 12.0 && b.w < 30.0 && b.y > main.y + 400.0).collect();
    small.sort_by(|p, q| p.x.partial_cmp(&q.x).unwrap());
    let pair = small.windows(2).find(|w| (w[0].y - w[1].y).abs() < 2.0 && (w[1].x - w[0].x) > 20.0 && (w[1].x - w[0].x) < 50.0).map(|w| (w[0], w[1]));
    let (pause_btn, stop_btn) = match pair {
        Some(p) => p,
        None => return finish(Err(OpError::new("controls_not_found", "couldn't find the print controls in the signed app"))),
    };
    let btn = if action == "stop" { stop_btn } else { pause_btn };
    if !btn.enabled {
        return finish(Err(OpError::new("invalid_state", format!("{action} isn't available right now (button disabled)"))));
    }
    if !ax_press(&helper, main.pid, &btn) {
        return finish(Err(OpError::new("press_failed", "the signed app didn't take the button press")));
    }

    // Stop asks "Are you sure you want to stop this print?": answer Yes (the left button).
    if action == "stop" {
        let t = Instant::now();
        let mut dlg = None;
        while dlg.is_none() && t.elapsed() < Duration::from_secs(8) {
            dlg = windows(&helper).into_iter().find(|w| w.pid == main.pid && w.title == "Cancel print");
            sleep(Duration::from_millis(250));
        }
        let d = match dlg {
            Some(d) => d,
            None => return finish(Err(OpError::new("confirm_missing", "the stop confirmation didn't appear"))),
        };
        let dtext = capture(d.id).map(|p| ocr(&helper, &p)).unwrap_or_default();
        if !norm(&dtext).contains("stopthisprint") {
            return finish(Err(OpError::new("confirm_unexpected", format!("unexpected confirmation: {dtext}"))));
        }
        // Its Yes/No are drawn by the app (not exposed to accessibility), so click Yes inside the
        // verified dialog itself: the left of the two buttons at its bottom right.
        front(main.pid);
        sleep(Duration::from_millis(300));
        click(&helper, d.x + d.w - 95.0, d.y + d.h - 29.0);
        let pressed = true;
        if !pressed {
            return finish(Err(OpError::new("press_failed", "couldn't confirm the stop")));
        }
    }

    // Confirm on the printer.
    let want_state: &[&str] = match action {
        "stop" => &["failed", "idle", "finish"],
        "pause" => &["pause"],
        _ => &["running", "prepare"],
    };
    let t = Instant::now();
    let mut last = String::new();
    while t.elapsed() < Duration::from_secs(45) {
        if let Ok(s) = ctx.app_call("printer_status", &json!({ "id": serial })) {
            last = s.value["state"].as_str().unwrap_or("").to_string();
            if want_state.contains(&last.as_str()) {
                return finish(Ok(json!({ "ok": true, "action": action, "printer": name, "state": last, "via": "signed Bambu Studio" }).into()));
            }
        }
        sleep(Duration::from_secs(2));
    }
    finish(Ok(json!({ "ok": false, "action": action, "printer": name, "state": last, "hint": "The button was pressed but the printer hasn't reported the change yet; check printer_status." }).into()))
}
