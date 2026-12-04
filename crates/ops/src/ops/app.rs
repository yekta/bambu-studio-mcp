//! Discovery and app-level ops: ops_list / ops_describe, app_status, ui_tab, ui_screenshot.
use crate::registry::{self, Args, Op, OpOutput, opt, req};
use crate::{Ctx, OpError, Tab};
use serde_json::{Value, json};

pub fn ops() -> Vec<Op> {
    vec![
        Op {
            group: "ops",
            verb: "list",
            summary: "List every tool, by group, with a one-line summary",
            description: "Use `group` to list one group in detail (with each tool's fields) or `search` to find tools by words in their names and summaries.",
            fields: vec![opt("group", json!({"type": "string"}), "Only this group (e.g. printer, project, slice)."), opt("search", json!({"type": "string"}), "Words to look for.")],
            mutates: false,
            destructive: false,
            headless: true,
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
            headless: true,
            run: ops_describe,
        },
        Op {
            group: "app",
            verb: "status",
            summary: "What the app is showing and doing right now",
            description: "Returns the tab shown, whether the app window is open (live mode), the signed-in account, the printers with a one-line state each, the open project (plates and objects), the selected presets, the last slice result and recent notices. Start here.",
            fields: vec![],
            mutates: false,
            destructive: false,
            headless: true,
            run: app_status,
        },
        Op {
            group: "ui",
            verb: "tab",
            summary: "Switch the window to a tab: home, prepare, preview, device, project or calibration",
            description: "Only changes what the window shows; every tool works whatever the tab.",
            fields: vec![req("tab", json!({"type": "string", "enum": ["home", "prepare", "preview", "device", "project", "calibration"]}), "The tab to show.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: ui_tab,
        },
        Op {
            group: "ui",
            verb: "advanced",
            summary: "Show or hide advanced settings in the sidebar (the \"Advanced\" switch)",
            description: "Also the default for settings_get's `advanced`.",
            fields: vec![req("on", json!({"type": "boolean"}), "true shows advanced options.")],
            mutates: true,
            destructive: false,
            headless: true,
            run: ui_advanced,
        },
        Op {
            group: "ui",
            verb: "screenshot",
            summary: "A screenshot of the app window, as the user sees it",
            description: "Needs the app to be running. Use it to check what the user sees; `view_render` renders the 3D scene without the window.",
            fields: vec![],
            mutates: false,
            destructive: false,
            headless: false,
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
    Ok(json!({ "tool": op.tool_name(), "description": op.full_description(), "input_schema": op.input_schema(), "mutates": op.mutates, "destructive": op.destructive, "needs_app_window": !op.headless }).into())
}

/// Each domain module contributes its part of `app_status` here.
pub type StatusFn = fn(&Ctx) -> (&'static str, Value);
pub static STATUS_PARTS: std::sync::Mutex<Vec<StatusFn>> = std::sync::Mutex::new(Vec::new());

fn app_status(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let s = ctx.session.state.read();
    let mut v = json!({
        "app_window_open": ctx.ui.is_some(),
        "tab": s.ui.tab,
        "notices": s.notices.iter().rev().take(8).collect::<Vec<_>>(),
    });
    drop(s);
    for f in STATUS_PARTS.lock().unwrap().iter() {
        let (k, part) = f(ctx);
        v[k] = part;
    }
    if let Some(ui) = &ctx.ui {
        let d = ui.ui_details();
        if !d.is_null() {
            v["window"] = d;
        }
    }
    Ok(v.into())
}

fn ui_tab(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let t = a.str("tab")?;
    let tab = Tab::parse(t).ok_or_else(|| OpError::param("tab", "one of home, prepare, preview, device, project, calibration"))?;
    ctx.session.state.write().ui.tab = tab;
    Ok(json!({ "tab": tab }).into())
}

fn ui_screenshot(ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    let ui = ctx.ui.as_ref().ok_or_else(|| OpError::new("app_not_running", "the app window is not open"))?;
    let png = ui.screenshot()?;
    Ok(OpOutput::from(json!({ "ok": true })).with_image(png, "image/png"))
}

fn ui_advanced(ctx: &Ctx, a: &Args) -> Result<OpOutput, OpError> {
    let on = a.bool_or("on", false)?;
    ctx.session.state.write().ui.advanced_settings = on;
    Ok(json!({ "advanced": on }).into())
}
