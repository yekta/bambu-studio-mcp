//! The operation registry: every function of the app, with its JSON input schema
//! and handler. The GUI, the CLI (`bambu-studio <group> <verb>`), the MCP server
//! (`bambu-studio mcp`, tool `<group>_<verb>`) and the live bridge all run these.
use crate::{Ctx, error::OpError};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct Field {
    pub name: &'static str,
    pub schema: Value,
    pub required: bool,
    pub description: &'static str,
}

pub fn req(name: &'static str, schema: Value, description: &'static str) -> Field {
    Field { name, schema, required: true, description }
}
pub fn opt(name: &'static str, schema: Value, description: &'static str) -> Field {
    Field { name, schema, required: false, description }
}

/// A PNG or JPEG image returned to agents as MCP image content.
#[derive(Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

pub struct OpOutput {
    pub value: Value,
    pub images: Vec<Image>,
}

impl From<Value> for OpOutput {
    fn from(value: Value) -> Self {
        OpOutput { value, images: Vec::new() }
    }
}

impl OpOutput {
    pub fn with_image(mut self, bytes: Vec<u8>, mime: &'static str) -> Self {
        self.images.push(Image { bytes, mime });
        self
    }
}

pub type Handler = fn(&Ctx, &Args) -> Result<OpOutput, OpError>;

/// Where an operation runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// In this process only (discovery, docs, screenshots...).
    Local,
    /// In the app (launched on demand): it changes what the window shows.
    App,
    /// In the app when it is running, else in this process (`run`).
    AppOrLocal,
}

/// Placeholder handler for `Mode::App` ops.
pub fn in_app(_ctx: &Ctx, _a: &Args) -> Result<OpOutput, OpError> {
    unreachable!("App-mode ops are forwarded to the app")
}

pub struct Op {
    pub group: &'static str,
    pub verb: &'static str,
    /// One line, imperative.
    pub summary: &'static str,
    /// What it does, what it returns, and how it relates to the other tools.
    pub description: &'static str,
    pub fields: Vec<Field>,
    /// Changes app or printer state.
    pub mutates: bool,
    /// Destroys data or interrupts a print; such ops require `confirm: true`.
    pub destructive: bool,
    /// Where it runs.
    pub mode: Mode,
    pub run: Handler,
}

impl Op {
    pub fn tool_name(&self) -> String {
        if self.verb.is_empty() {
            self.group.to_string()
        } else {
            format!("{}_{}", self.group, self.verb.replace('-', "_"))
        }
    }
    pub fn full_description(&self) -> String {
        if self.description.is_empty() { self.summary.to_string() } else { format!("{}\n\n{}", self.summary, self.description) }
    }
    pub fn input_schema(&self) -> Value {
        let mut props = serde_json::Map::new();
        for f in &self.fields {
            let mut s = f.schema.clone();
            if !f.description.is_empty() {
                if let Some(o) = s.as_object_mut() {
                    o.insert("description".into(), Value::String(f.description.into()));
                }
            }
            props.insert(f.name.into(), s);
        }
        let required: Vec<&str> = self.fields.iter().filter(|f| f.required).map(|f| f.name).collect();
        json!({ "type": "object", "properties": props, "required": required })
    }
}

/// Typed access to one call's arguments, with errors that name the field.
pub struct Args<'a> {
    pub op: &'a Op,
    pub value: &'a Value,
}

impl Args<'_> {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.value.get(name).filter(|v| !v.is_null())
    }
    pub fn str(&self, name: &str) -> Result<&str, OpError> {
        self.get(name).and_then(Value::as_str).ok_or_else(|| OpError::param(name, "required string"))
    }
    pub fn opt_str(&self, name: &str) -> Result<Option<&str>, OpError> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v.as_str().map(Some).ok_or_else(|| OpError::param(name, "must be a string")),
        }
    }
    pub fn f64(&self, name: &str) -> Result<f64, OpError> {
        self.get(name).and_then(Value::as_f64).ok_or_else(|| OpError::param(name, "required number"))
    }
    pub fn opt_f64(&self, name: &str) -> Result<Option<f64>, OpError> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| OpError::param(name, "must be a number")),
        }
    }
    pub fn opt_i64(&self, name: &str) -> Result<Option<i64>, OpError> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v.as_i64().map(Some).ok_or_else(|| OpError::param(name, "must be an integer")),
        }
    }
    pub fn bool_or(&self, name: &str, default: bool) -> Result<bool, OpError> {
        match self.get(name) {
            None => Ok(default),
            Some(v) => v.as_bool().ok_or_else(|| OpError::param(name, "must be true or false")),
        }
    }
    /// For destructive ops: refuse unless `confirm: true` was passed.
    pub fn require_confirm(&self, what: &str) -> Result<(), OpError> {
        if self.bool_or("confirm", false)? {
            Ok(())
        } else {
            Err(OpError::new("confirmation_required", format!("{what} Pass \"confirm\": true to do it.")).with_hint("Tell the user what will happen and get their OK first."))
        }
    }
    pub fn validate(&self) -> Result<(), OpError> {
        let Some(obj) = self.value.as_object() else {
            if self.value.is_null() {
                return Ok(());
            }
            return Err(OpError::new("invalid_args", "arguments must be a JSON object"));
        };
        for f in &self.op.fields {
            if f.required && obj.get(f.name).map_or(true, Value::is_null) {
                return Err(OpError::param(f.name, format!("is required. {}", f.description)));
            }
        }
        for k in obj.keys() {
            if k != "confirm" && !self.op.fields.iter().any(|f| f.name == k) {
                let known: Vec<&str> = self.op.fields.iter().map(|f| f.name).collect();
                return Err(OpError::param(k, format!("unknown field for {}; it takes: {}", self.op.tool_name(), known.join(", "))));
            }
        }
        Ok(())
    }
}

static REGISTRY: std::sync::OnceLock<Vec<Op>> = std::sync::OnceLock::new();

pub fn all() -> &'static [Op] {
    REGISTRY.get_or_init(crate::ops::all)
}

pub fn by_tool_name(name: &str) -> Option<&'static Op> {
    all().iter().find(|o| o.tool_name() == name)
}

pub fn by_group_verb(group: &str, verb: &str) -> Option<&'static Op> {
    all().iter().find(|o| o.group == group && o.verb == verb)
}

/// "Did you mean" suggestions for an unknown tool name.
pub fn unknown_tool_message(name: &str) -> String {
    let group = name.split('_').next().unwrap_or("");
    let mut near: Vec<String> = all().iter().map(|o| o.tool_name()).filter(|t| t.starts_with(group) || t.contains(name)).collect();
    near.truncate(12);
    if near.is_empty() {
        format!("unknown tool `{name}`; `ops_list` lists every tool")
    } else {
        format!("unknown tool `{name}`; did you mean one of: {}", near.join(", "))
    }
}

/// Run an operation with JSON arguments.
/// Printers no state-changing tool may touch (app_data()/protected_printers.json).
fn protected_printers() -> Vec<(String, String)> {
    // Always the user's main data dir as well as the current one (tests run with BAMBU_AGENT_DATA).
    let mut paths = vec![bambu_core::paths::app_data().join("protected_printers.json")];
    if let Ok(home) = std::env::var("HOME") {
        paths.push(std::path::PathBuf::from(home).join("Library/Application Support/BambuAgentStudio/protected_printers.json"));
    }
    let mut out = Vec::new();
    for path in paths {
        let v: Value = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        if let Some(a) = v["protected"].as_array() {
            out.extend(a.iter().map(|p| (p["serial"].as_str().unwrap_or("").to_string(), p["name"].as_str().unwrap_or("").to_string())));
        }
    }
    out
}

/// Tools that change a printer's state (everything in printer/print/calib that isn't a read).
fn changes_printer(op: &Op) -> bool {
    const READS: &[&str] = &["printer_list", "printer_status", "printer_files", "printer_camera", "print_job_status", "print_history", "calib_list", "calib_results"];
    matches!(op.group, "printer" | "print" | "calib") && !READS.contains(&op.tool_name().as_str()) && op.tool_name() != "printer_select"
}

/// Refuse state-changing printer tools aimed at a protected printer, or not aimed at any
/// printer explicitly (they would fall back to whichever printer is selected).
fn guard_printer(op: &Op, args: &Value) -> Result<(), OpError> {
    if !changes_printer(op) {
        return Ok(());
    }
    let target = args.get("id").or_else(|| args.get("printer")).and_then(Value::as_str).map(str::to_string);
    let Some(target) = target else {
        return Err(OpError::new("printer_required", format!("{} changes a printer's state, so it must name the printer explicitly", op.tool_name())).with_hint("Pass the printer's id (serial) from printer_list."));
    };
    for (serial, name) in protected_printers() {
        if target.eq_ignore_ascii_case(&serial) || (!name.is_empty() && target.eq_ignore_ascii_case(&name)) {
            return Err(OpError::new("protected_printer", format!("{target} is protected: no tool may change its state")).with_hint("The user has forbidden any command to this printer. Use another printer."));
        }
    }
    Ok(())
}

pub fn run(ctx: &Ctx, op: &Op, args: &Value) -> Result<OpOutput, OpError> {
    let a = Args { op, value: args };
    a.validate()?;
    guard_printer(op, args)?;
    let in_app = match op.mode {
        Mode::Local => false,
        Mode::App => true,
        Mode::AppOrLocal => ctx.app_running(),
    };
    let out = if in_app { ctx.app_call(&op.tool_name(), args)? } else { (op.run)(ctx, &a)? };
    if op.mutates {
        ctx.session.bump();
    }
    Ok(out)
}
