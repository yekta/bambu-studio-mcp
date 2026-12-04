//! The operations, by group. Add a module here and its ops show up in the CLI,
//! the MCP server and `ops_list`.
use crate::registry::Op;

pub mod app;
pub mod cloud;
pub mod device;
pub mod prep;
pub mod project;

pub fn all() -> Vec<Op> {
    let mut v = Vec::new();
    v.extend(app::ops());
    v.extend(project::ops());
    v.extend(prep::ops());
    v.extend(device::ops());
    v.extend(cloud::ops());
    v
}

/// Start the background parts (presets for the headless fallbacks).
pub fn init(ctx: &crate::Ctx) {
    prep::init(ctx);
}
