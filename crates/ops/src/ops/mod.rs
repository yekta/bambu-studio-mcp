//! The operations, by group. Add a module here and its ops show up in the GUI's
//! command routing, the CLI, the MCP server and the live bridge.
use crate::registry::Op;

pub mod app;

pub fn all() -> Vec<Op> {
    let mut v = Vec::new();
    v.extend(app::ops());
    v
}

/// Start the background parts of every module (load the saved login, connect to
/// printers...). Called once per process by the app, CLI and MCP server.
pub fn init(_ctx: &crate::Ctx) {}
