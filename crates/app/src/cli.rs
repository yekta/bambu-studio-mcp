//! The command line: `bambu-studio <group> <verb> [--field value]... [--json '{...}']`,
//! `bambu-studio call <tool> '<json>'`, `bambu-studio tools`. Calls go to the running app when
//! there is one (live mode), else run in this process.
use bambu_ops::{Ctx, OpError, Session, registry};
use serde_json::{Value, json};

pub fn usage() -> String {
    let mut s = String::from(
        "bambu-studio: Bambu Studio for agents and humans.\n\n\
         USAGE\n  bambu-studio                   open the app (Bambu Studio Agent)\n  bambu-studio mcp [--headless]  run the MCP server on stdio\n  bambu-studio <group> <verb> [--field value]... [--json '{...}']\n  bambu-studio call <tool> ['{json args}']\n  bambu-studio tools             every tool with its JSON schema\n  bambu-studio <group> <verb> --help\n\nCommands act on the app's window (opened when needed); printer commands also work without it.\n\nCOMMANDS\n",
    );
    let mut last = "";
    for op in registry::all() {
        if op.group != last {
            s.push_str(&format!("\n  {}\n", op.group));
            last = op.group;
        }
        s.push_str(&format!("    {:<26} {}\n", format!("{} {}", op.group, op.verb), op.summary));
    }
    s
}

fn op_help(op: &registry::Op) -> String {
    let mut s = format!("bambu-studio {} {}  (MCP tool: {})\n\n{}\n\nFIELDS\n", op.group, op.verb, op.tool_name(), op.full_description());
    for f in &op.fields {
        s.push_str(&format!("  --{:<20} {}{} {}\n", f.name, f.schema.get("type").and_then(Value::as_str).unwrap_or("json"), if f.required { " (required)" } else { "" }, f.description));
    }
    if op.destructive {
        s.push_str("  --confirm true        required: this changes printer state or deletes data\n");
    }
    s
}

/// Parse a CLI value: JSON when it parses, else a string.
fn parse_value(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_string()))
}

pub fn run(args: Vec<String>) -> i32 {
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
        print!("{}", usage());
        return 0;
    }
    if args[0] == "tools" {
        let tools: Vec<Value> = registry::all().iter().map(|o| json!({ "name": o.tool_name(), "description": o.full_description(), "inputSchema": o.input_schema() })).collect();
        println!("{}", serde_json::to_string_pretty(&tools).unwrap());
        return 0;
    }
    let (op, mut rest): (&registry::Op, Vec<String>) = if args[0] == "call" {
        let Some(name) = args.get(1) else {
            eprintln!("bambu-studio call <tool> ['{{json}}']");
            return 2;
        };
        match registry::by_tool_name(name) {
            Some(op) => (op, args[2..].to_vec()),
            None => return fail(&OpError::new("unknown_tool", registry::unknown_tool_message(name))),
        }
    } else {
        let verb = args.get(1).map(String::as_str).unwrap_or("");
        // `bambu-studio <group> <verb>`, or a one-word tool (`bambu-studio slice`, `bambu-studio undo`).
        let two_word = if verb.is_empty() || verb.starts_with('-') { None } else { registry::by_group_verb(&args[0], verb) };
        match two_word.or_else(|| registry::by_tool_name(&args[0])) {
            Some(op) => {
                let skip = if two_word.is_some() { 2 } else { 1 };
                (op, args[skip.min(args.len())..].to_vec())
            }
            None => return fail(&OpError::new("unknown_command", registry::unknown_tool_message(&format!("{}_{}", args[0], verb)))),
        }
    };
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", op_help(op));
        return 0;
    }
    let mut obj = serde_json::Map::new();
    if args[0] == "call" && !rest.is_empty() && !rest[0].starts_with("--") {
        match serde_json::from_str::<Value>(&rest.remove(0)) {
            Ok(Value::Object(m)) => obj = m,
            _ => return fail(&OpError::new("invalid_args", "the arguments must be a JSON object")),
        }
    }
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        let Some(name) = a.strip_prefix("--") else {
            return fail(&OpError::new("invalid_args", format!("unexpected argument `{a}`; fields are given as --name value")));
        };
        if name == "json" {
            match rest.get(i + 1).map(|s| serde_json::from_str::<Value>(s)) {
                Some(Ok(Value::Object(m))) => obj.extend(m),
                _ => return fail(&OpError::new("invalid_args", "--json takes a JSON object")),
            }
            i += 2;
            continue;
        }
        let (name, val) = match name.split_once('=') {
            Some((n, v)) => (n.to_string(), parse_value(v)),
            None => match rest.get(i + 1) {
                Some(v) if !v.starts_with("--") => {
                    i += 1;
                    (name.to_string(), parse_value(v))
                }
                _ => (name.to_string(), Value::Bool(true)),
            },
        };
        obj.insert(name.replace('-', "_"), val);
        i += 1;
    }
    let args = Value::Object(obj);
    match call(op, &args, false) {
        Ok(out) => {
            println!("{}", serde_json::to_string_pretty(&out.value).unwrap());
            for (n, img) in out.images.iter().enumerate() {
                let ext = if img.mime == "image/jpeg" { "jpg" } else { "png" };
                let path = bambu_core::paths::work_dir().join(format!("{}-{}.{ext}", op.tool_name(), n));
                if std::fs::write(&path, &img.bytes).is_ok() {
                    eprintln!("image: {}", path.display());
                }
            }
            0
        }
        Err(e) => fail(&e),
    }
}

fn fail(e: &OpError) -> i32 {
    println!("{}", serde_json::to_string_pretty(&e.to_json()).unwrap());
    2
}

thread_local! {
    static CTX: std::cell::RefCell<Option<Ctx>> = const { std::cell::RefCell::new(None) };
}

/// Run an op (in the app or in this process, as the op's mode says).
pub fn call(op: &registry::Op, args: &Value, headless: bool) -> Result<registry::OpOutput, OpError> {
    CTX.with(|h| {
        let mut h = h.borrow_mut();
        let ctx = h.get_or_insert_with(|| {
            let ctx = Ctx::new(Session::new(), !headless);
            bambu_ops::ops::init(&ctx);
            ctx
        });
        if op.mode != registry::Mode::App {
            bambu_ops::ops::prep::wait_loaded(ctx, std::time::Duration::from_secs(30));
        }
        registry::run(ctx, op, args)
    })
}
