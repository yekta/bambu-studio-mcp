//! Discovery and app-level ops.
use crate::registry::{self, Args, Mode, Op, OpOutput, in_app, opt, req};
use crate::{Ctx, OpError};
use serde_json::{Value, json};

pub fn ops() -> Vec<Op> {
    vec![
        Op {
            group: "ops",
            verb: "list",
            summary: "List every tool, by group, with a one-line summary",
            description: "Use `group` to list one group with each tool's fields (required ones marked *), or `search` to find tools by words.",
            fields: vec![opt("group", json!({"type": "string"}), "Only this group (app, ui, project, object, plate, preset, filament, settings, slice, export, view, account, printer, print)."), opt("search", json!({"type": "string"}), "Words to look for.")],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: ops_list,
        },
        Op {
            group: "ops",
            verb: "describe",
            summary: "Show a tool's full description and input schema",
            description: "",
            fields: vec![req("tool", json!({"type": "string"}), "The tool name, e.g. printer_status.")],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: ops_describe,
        },
        Op {
            group: "app",
            verb: "status",
            summary: "What the app is showing and doing right now; start here",
            description: "Returns whether the Bambu Studio Agent app is running, its tab, the signed-in Bambu account, the open project (name, unsaved changes) and the tool count. Follow with printer_list for printers and project_objects for the plate.",
            fields: vec![],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: app_status,
        },
        Op {
            group: "app",
            verb: "open",
            summary: "Open the Bambu Studio Agent app window (if it isn't running)",
            description: "Tools that need the app open it on their own; use this to show the user the window first.",
            fields: vec![],
            mutates: true,
            destructive: false,
            mode: Mode::Local,
            run: app_open,
        },
        Op {
            group: "ui",
            verb: "tab",
            summary: "Switch the window to a tab: home, prepare, preview, device, project or calibration",
            description: "Only changes what the window shows; every tool works whatever the tab.",
            fields: vec![req("tab", json!({"type": "string", "enum": ["home", "prepare", "preview", "device", "project", "calibration"]}), "The tab to show.")],
            mutates: true,
            destructive: false,
            mode: Mode::App,
            run: in_app,
        },
        Op {
            group: "ui",
            verb: "raise",
            summary: "Bring the app window to the front",
            description: "",
            fields: vec![],
            mutates: true,
            destructive: false,
            mode: Mode::App,
            run: in_app,
        },
        Op {
            group: "ui",
            verb: "dismiss",
            summary: "Close any stray app popup (update prompt, tip, consent) that appeared on its own",
            description: "App-initiated popups aren't triggered by a tool, so they aren't auto-answered. app_status lists them under open_dialogs; this closes them. By default it cancels/declines each; pass accept=true to accept them instead.",
            fields: vec![opt("accept", json!({"type": "boolean"}), "Accept the dialogs (default: cancel/decline).")],
            mutates: true,
            destructive: false,
            mode: Mode::App,
            run: in_app,
        },
        Op {
            group: "ui",
            verb: "screenshot",
            summary: "A screenshot of the app window, as the user sees it",
            description: "Use it to check what the user sees (dialogs, the plate, the Device tab). view_render renders just the 3D plate.",
            fields: vec![],
            mutates: false,
            destructive: false,
            mode: Mode::Local,
            run: ui_screenshot,
        },
    ]
}

fn ops_list(_ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let group = a.opt_str("group")?;
    let search = a.opt_str("search")?.map(|s| s.to_lowercase());
    let mut groups: Vec<(&str, Vec<Value>)> = Vec::new();
    for op in registry::all() {
        if group.is_some_and(|g| g != op.group) {
            continue;
        }
        if let Some(s) = &search {
            let hay = format!("{} {} {}", op.tool_name(), op.summary, op.description).to_lowercase();
            if !s.split_whitespace().all(|w| hay.contains(w)) {
                continue;
            }
        }
        let entry = if group.is_some() || search.is_some() {
            json!({ "tool": op.tool_name(), "summary": op.summary, "fields": op.fields.iter().map(|f| if f.required { format!("{}*", f.name) } else { f.name.to_string() }).collect::<Vec<_>>() })
        } else {
            json!(format!("{}: {}", op.tool_name(), op.summary))
        };
        match groups.iter_mut().find(|(g, _)| *g == op.group) {
            Some((_, v)) => v.push(entry),
            None => groups.push((op.group, vec![entry])),
        }
    }
    Ok(json!({ "groups": groups.into_iter().map(|(g, v)| json!({ "group": g, "tools": v })).collect::<Vec<_>>() }).into())
}

fn ops_describe(_ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let name = a.str("tool")?;
    let op = registry::by_tool_name(name).ok_or_else(|| OpError::not_found(registry::unknown_tool_message(name)))?;
    Ok(json!({ "tool": op.tool_name(), "description": op.full_description(), "input_schema": op.input_schema(), "changes_state": op.mutates, "needs_confirm": op.destructive, "runs_in": format!("{:?}", op.mode) }).into())
}

fn app_status(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    if ctx.app_running() {
        let info = ctx.app_call("app_info", &json!({}))?.value;
        let mut v = json!({ "app_running": true });
        if let Value::Object(m) = info {
            for (k, val) in m {
                if k == "tools" {
                    continue;
                }
                v[k] = val;
            }
        }
        return Ok(v.into());
    }
    Ok(json!({
        "app_running": false,
        "note": "The app opens on its own when a tool needs it (or call app_open). Printer tools work without it.",
    })
    .into())
}

fn app_open(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let pid = ctx.app_open()?;
    Ok(json!({ "app_running": true, "pid": pid }).into())
}

fn ui_screenshot(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let info = ctx.app_call("app_info", &json!({}))?.value;
    let wn = info["window_number"].as_i64().filter(|n| *n > 0).ok_or_else(|| OpError::new("no_window", "the app window is not on screen"))?;
    let path = bambu_core::paths::work_dir().join(format!("window-{}.png", std::process::id()));
    let st = std::process::Command::new("/usr/sbin/screencapture").args(["-x", "-o", "-l", &wn.to_string()]).arg(&path).status().map_err(|e| OpError::new("failed", e.to_string()))?;
    if !st.success() {
        return Err(OpError::new("failed", "screencapture failed").with_hint("Screen Recording permission may be missing for this terminal/agent."));
    }
    let bytes = std::fs::read(&path).map_err(|e| OpError::new("failed", e.to_string()))?;
    let _ = std::fs::remove_file(&path);
    Ok(OpOutput::from(json!({ "tab": info["tab"] })).with_image(bytes, "image/png"))
}
