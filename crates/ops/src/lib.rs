//! bambu-ops: every function of Bambu Agent Studio as an operation with a JSON
//! schema and an agent-facing description. The CLI and MCP server are generated
//! from it. Operations run in the app (the forked Bambu Studio, over its
//! AgentServer) or, for the ones that can, in this process without the app.
pub mod error;
pub mod live;
pub mod ops;
pub mod registry;
pub mod session;

pub use error::OpError;
pub use registry::{Args, Op, OpOutput};
pub use session::Session;

use parking_lot::Mutex;
use std::sync::Arc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What every operation runs with.
#[derive(Clone)]
pub struct Ctx {
    pub session: Arc<Session>,
    pub rt: Arc<tokio::runtime::Runtime>,
    app: Arc<Mutex<Option<live::AppClient>>>,
    /// Open the app when an operation needs it and it isn't running.
    pub auto_launch: bool,
}

impl Ctx {
    pub fn new(session: Arc<Session>, auto_launch: bool) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(4).thread_name("bambu-ops").build().expect("tokio runtime");
        Self { session, rt: Arc::new(rt), app: Arc::new(Mutex::new(None)), auto_launch }
    }

    /// Run async work (network) from a synchronous op.
    pub fn block_on<F: std::future::Future>(&self, f: F) -> F::Output {
        match tokio::runtime::Handle::try_current() {
            Ok(_) => tokio::task::block_in_place(|| self.rt.block_on(f)),
            Err(_) => self.rt.block_on(f),
        }
    }

    /// Is the app running (connected or connectable)?
    pub fn app_running(&self) -> bool {
        let mut g = self.app.lock();
        if g.is_some() {
            return true;
        }
        *g = live::AppClient::connect();
        g.is_some()
    }

    /// Call a tool in the app, launching it if allowed.
    pub fn app_call(&self, tool: &str, args: &serde_json::Value) -> Result<OpOutput, OpError> {
        let mut g = self.app.lock();
        if g.is_none() {
            *g = live::AppClient::connect();
        }
        if g.is_none() {
            if !self.auto_launch {
                return Err(OpError::new("app_not_running", format!("`{tool}` needs the Bambu Studio Agent app, which isn't running")).with_hint("Call app_open (or run `bambu-studio app`) first."));
            }
            *g = Some(live::AppClient::launch()?);
        }
        let r = g.as_mut().unwrap().call(tool, args);
        if let Err(e) = &r {
            if e.code == "app_connection" {
                *g = None;
            }
        }
        r
    }

    /// Open the app now (if it isn't running).
    pub fn app_open(&self) -> Result<i64, OpError> {
        let mut g = self.app.lock();
        if g.is_none() {
            *g = live::AppClient::connect();
        }
        if g.is_none() {
            *g = Some(live::AppClient::launch()?);
        }
        Ok(g.as_ref().map(|c| c.pid).unwrap_or(0))
    }
}
