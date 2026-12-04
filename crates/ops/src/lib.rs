//! bambu-ops: every function of Bambu Agent Studio as an operation with a JSON
//! schema. See docs/ARCHITECTURE.md and docs/AGENT_API.md.
pub mod error;
pub mod live;
pub mod ops;
pub mod registry;
pub mod session;

pub use error::OpError;
pub use registry::{Args, Op, OpOutput};
pub use session::{Session, Tab, UiBridge};

use std::sync::Arc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What every operation runs with.
#[derive(Clone)]
pub struct Ctx {
    pub session: Arc<Session>,
    pub rt: Arc<tokio::runtime::Runtime>,
    /// Present when running inside the app (live mode or the GUI itself).
    pub ui: Option<Arc<dyn UiBridge>>,
}

impl Ctx {
    pub fn new(session: Arc<Session>, ui: Option<Arc<dyn UiBridge>>) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(4).thread_name("bambu-ops").build().expect("tokio runtime");
        Self { session, rt: Arc::new(rt), ui }
    }
    /// Run async work (network) from a synchronous op.
    pub fn block_on<F: std::future::Future>(&self, f: F) -> F::Output {
        match tokio::runtime::Handle::try_current() {
            Ok(_) => tokio::task::block_in_place(|| self.rt.block_on(f)),
            Err(_) => self.rt.block_on(f),
        }
    }
}
