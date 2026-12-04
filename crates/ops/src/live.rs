//! The connection to the running app (the forked Bambu Studio's AgentServer).
//! Discovery: `app_data()/live.json` with port, token and pid, written by the app.
use crate::{error::OpError, registry};
use base64::Engine as _;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

pub fn discovery_file() -> PathBuf {
    bambu_core::paths::app_data().join("live.json")
}

fn read_discovery() -> Option<Value> {
    serde_json::from_slice(&std::fs::read(discovery_file()).ok()?).ok()
}

fn pid_alive(pid: i64) -> bool {
    std::process::Command::new("/bin/kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// The forked app bundle to launch.
pub fn app_bundle() -> PathBuf {
    if let Ok(p) = std::env::var("BAMBU_AGENT_APP") {
        return PathBuf::from(p);
    }
    for cand in [
        PathBuf::from("/Applications/Bambu Studio Agent.app"),
        dirs_home().join("Applications/Bambu Studio Agent.app"),
        dirs_home().join("Projects/bambu-agent-studio/BambuStudio/build/arm64/BambuStudio/BambuStudio.app"),
    ] {
        if cand.exists() {
            return cand;
        }
    }
    PathBuf::from("/Applications/Bambu Studio Agent.app")
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/"))
}

/// A connection to the running app.
pub struct AppClient {
    token: String,
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    pub pid: i64,
}

impl AppClient {
    /// Connect if the app is running.
    pub fn connect() -> Option<AppClient> {
        let info = read_discovery()?;
        let pid = info.get("pid").and_then(Value::as_i64).unwrap_or(0);
        if pid > 0 && !pid_alive(pid) {
            return None;
        }
        let port = info.get("port")?.as_u64()? as u16;
        let token = info.get("token")?.as_str()?.to_string();
        let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(800)).ok()?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(900)));
        Some(AppClient { token, reader: BufReader::new(stream.try_clone().ok()?), writer: stream, pid })
    }

    /// Launch the app and connect once its server is up.
    pub fn launch() -> Result<AppClient, OpError> {
        let bundle = app_bundle();
        if !bundle.exists() {
            return Err(OpError::new("app_missing", format!("the app is not installed at {}", bundle.display())).with_hint("Build it (scripts/build-app.sh) or set BAMBU_AGENT_APP."));
        }
        let _ = std::fs::remove_file(discovery_file());
        std::process::Command::new("/usr/bin/open").arg("-n").arg(&bundle).status().map_err(|e| OpError::new("app_launch", e.to_string()))?;
        for _ in 0..240 {
            std::thread::sleep(Duration::from_millis(250));
            if let Some(c) = AppClient::connect() {
                return Ok(c);
            }
        }
        Err(OpError::new("app_launch", "the app did not start within 60 s"))
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> Result<registry::OpOutput, OpError> {
        let req = json!({ "token": self.token, "tool": tool, "args": args });
        let io = |e: std::io::Error| OpError::new("app_connection", format!("lost the connection to the app: {e}"));
        let mut line = serde_json::to_string(&req).unwrap_or_default();
        line.push('\n');
        self.writer.write_all(line.as_bytes()).map_err(io)?;
        let mut reply = String::new();
        self.reader.read_line(&mut reply).map_err(io)?;
        if reply.is_empty() {
            return Err(OpError::new("app_connection", "the app closed the connection"));
        }
        let v: Value = serde_json::from_str(&reply).map_err(|e| OpError::new("app_connection", e.to_string()))?;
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
