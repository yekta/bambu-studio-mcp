//! Agent tools: paint. Each op here forwards to the app's tool of the same name (Mode::App),
//! unless it can run without the app. Keep descriptions agent-facing: what it does, units,
//! what it returns, and how it relates to other tools.
#[allow(unused_imports)]
use crate::registry::{Field, Mode, Op, in_app, opt, req};
#[allow(unused_imports)]
use serde_json::json;

pub fn ops() -> Vec<Op> {
    vec![]
}
