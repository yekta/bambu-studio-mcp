//! MCP server (stdio, JSON-RPC 2.0, one message per line). Tools come from the
//! operation registry. Unless `--headless`, the first call opens the app window so
//! the user sees what the agent does, and every call then runs in the app.
use base64::Engine as _;
use bambu_ops::{OpError, live::LiveClient, registry};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

const PROTOCOL_VERSIONS: [&str; 4] = ["2025-06-18", "2025-03-26", "2024-11-05", "2025-11-25"];
const INSTRUCTIONS: &str = include_str!("mcp_instructions.md");

pub fn serve(headless: bool) -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut server = Server { headless, launched: false };
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| server.handle(m)).collect();
                (!r.is_empty()).then_some(Value::Array(r))
            }
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } })),
        };
        if let Some(r) = reply {
            serde_json::to_writer(&mut out, &r)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

struct Server {
    headless: bool,
    launched: bool,
}

impl Server {
    fn handle(&mut self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned()?;
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOL_VERSIONS[0]);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "bambu", "title": "Bambu Studio (agent edition)", "version": bambu_ops::VERSION },
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_list() })),
            "tools/call" => Ok(self.call_tool(&params)),
            "resources/list" => Ok(json!({ "resources": [] })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "prompts/list" => Ok(json!({ "prompts": [] })),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, m)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": m } }),
        })
    }

    fn call_tool(&mut self, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let Some(op) = registry::by_tool_name(name) else {
            return tool_error(&OpError::new("unknown_tool", registry::unknown_tool_message(name)));
        };
        if !self.headless && !self.launched && LiveClient::connect().is_none() {
            self.launched = true;
            let _ = launch_app_and_wait();
        }
        match crate::cli::call(op, &args, self.headless) {
            Ok(out) => {
                let mut content = vec![json!({ "type": "text", "text": serde_json::to_string(&out.value).unwrap_or_default() })];
                for img in &out.images {
                    content.push(json!({ "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&img.bytes), "mimeType": img.mime }));
                }
                let mut r = json!({ "content": content, "isError": false });
                if out.value.is_object() {
                    r["structuredContent"] = out.value;
                }
                r
            }
            Err(e) => tool_error(&e),
        }
    }
}

fn tool_error(e: &OpError) -> Value {
    json!({ "content": [{ "type": "text", "text": serde_json::to_string(&e.to_json()).unwrap_or_default() }], "isError": true })
}

pub fn tool_list() -> Vec<Value> {
    registry::all()
        .iter()
        .map(|op| {
            json!({
                "name": op.tool_name(),
                "title": op.summary,
                "description": op.full_description(),
                "inputSchema": op.input_schema(),
                "annotations": {
                    "readOnlyHint": !op.mutates,
                    "destructiveHint": op.destructive,
                    "openWorldHint": op.group == "printer" || op.group == "account",
                },
            })
        })
        .collect()
}

/// Open the app window (detached) and wait until its live bridge answers.
pub fn launch_app_and_wait() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("app").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()?;
    for _ in 0..120 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if LiveClient::connect().is_some() {
            return Ok(());
        }
    }
    anyhow::bail!("the app did not start")
}
