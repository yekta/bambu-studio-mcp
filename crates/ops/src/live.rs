//! Live mode: while the app runs it serves the ops on a localhost port, so the CLI
//! and MCP server act on the open window (the user sees every change). The port and
//! a random token are in `app_data()/live.json`.
use crate::{Ctx, error::OpError, registry};
use base64::Engine as _;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

pub fn discovery_file() -> PathBuf {
    bambu_core::paths::app_data().join("live.json")
}

/// Start serving (from the app). Returns once the listener is up.
pub fn serve(ctx: Ctx) -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token: String = (0..32).map(|_| format!("{:x}", rand::random::<u8>() % 16)).collect();
    let info = json!({ "port": port, "token": token, "pid": std::process::id() });
    let path = discovery_file();
    std::fs::write(&path, serde_json::to_vec_pretty(&info)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    std::thread::Builder::new().name("live-bridge".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let ctx = ctx.clone();
            let token = token.clone();
            std::thread::spawn(move || {
                let _ = handle_conn(ctx, &token, stream);
            });
        }
    })?;
    Ok(())
}

pub fn remove_discovery() {
    if let Ok(info) = read_discovery() {
        if info.get("pid").and_then(Value::as_u64) == Some(std::process::id() as u64) {
            let _ = std::fs::remove_file(discovery_file());
        }
    }
}

fn handle_conn(ctx: Ctx, token: &str, stream: TcpStream) -> anyhow::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let req: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
        line.clear();
        let reply = if req.get("token").and_then(Value::as_str) != Some(token) {
            json!({ "err": OpError::new("unauthorized", "bad live token").to_json() })
        } else {
            let tool = req.get("tool").and_then(Value::as_str).unwrap_or("");
            let args = req.get("args").cloned().unwrap_or(json!({}));
            match registry::by_tool_name(tool) {
                None => json!({ "err": OpError::new("unknown_tool", registry::unknown_tool_message(tool)).to_json() }),
                Some(op) => match registry::run(&ctx, op, &args) {
                    Ok(o) => json!({
                        "ok": o.value,
                        "images": o.images.iter().map(|i| json!({ "mime": i.mime, "b64": base64::engine::general_purpose::STANDARD.encode(&i.bytes) })).collect::<Vec<_>>(),
                    }),
                    Err(e) => json!({ "err": e.to_json() }),
                },
            }
        };
        serde_json::to_writer(&mut out, &reply)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}

fn read_discovery() -> anyhow::Result<Value> {
    Ok(serde_json::from_slice(&std::fs::read(discovery_file())?)?)
}

/// A connection to the running app, if there is one.
pub struct LiveClient {
    token: String,
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl LiveClient {
    pub fn connect() -> Option<LiveClient> {
        let info = read_discovery().ok()?;
        let port = info.get("port")?.as_u64()? as u16;
        let token = info.get("token")?.as_str()?.to_string();
        let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(500)).ok()?;
        Some(LiveClient { token, reader: BufReader::new(stream.try_clone().ok()?), writer: stream })
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> Result<registry::OpOutput, OpError> {
        let req = json!({ "token": self.token, "tool": tool, "args": args });
        let io = |e: std::io::Error| OpError::new("live_bridge", format!("lost the connection to the app: {e}"));
        serde_json::to_writer(&mut self.writer, &req).map_err(|e| OpError::new("live_bridge", e.to_string()))?;
        self.writer.write_all(b"\n").map_err(io)?;
        let mut line = String::new();
        self.reader.read_line(&mut line).map_err(io)?;
        let v: Value = serde_json::from_str(&line).map_err(|e| OpError::new("live_bridge", e.to_string()))?;
        if let Some(err) = v.get("err") {
            return Err(OpError {
                code: Box::leak(err["error"].as_str().unwrap_or("failed").to_string().into_boxed_str()),
                message: err["message"].as_str().unwrap_or("").to_string(),
                param: err["param"].as_str().map(String::from),
                hint: err["hint"].as_str().map(String::from),
            });
        }
        let images = v["images"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| {
                        let bytes = base64::engine::general_purpose::STANDARD.decode(i["b64"].as_str()?).ok()?;
                        let mime = if i["mime"].as_str() == Some("image/jpeg") { "image/jpeg" } else { "image/png" };
                        Some(registry::Image { bytes, mime })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(registry::OpOutput { value: v["ok"].clone(), images })
    }
}
