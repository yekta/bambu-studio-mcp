//! Everything the app shows, shared by the GUI and the ops. The GUI renders from it
//! and re-renders when its revision changes; ops change it.
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Home,
    #[default]
    Prepare,
    Preview,
    Device,
    Project,
    Calibration,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        Some(match s.to_ascii_lowercase().as_str() {
            "home" => Tab::Home,
            "prepare" | "3d" | "plater" => Tab::Prepare,
            "preview" => Tab::Preview,
            "device" | "monitor" | "printer" => Tab::Device,
            "project" => Tab::Project,
            "calibration" => Tab::Calibration,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiState {
    pub tab: Tab,
    /// The process settings page shown in the sidebar (Quality, Strength, Support, Others).
    pub process_page: String,
    pub advanced_settings: bool,
    /// The printer the Device tab shows (serial).
    pub device_selected: Option<String>,
}

/// A message for the user (the app's notification area) and for agents (`app_status`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    pub level: String,
    pub text: String,
    pub time: String,
}

/// The signed-in Bambu account (as the Home tab shows it).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccountInfo {
    pub uid: String,
    pub name: String,
    pub email: Option<String>,
    pub region: String,
    pub avatar_url: Option<String>,
    /// Downloaded avatar image.
    pub avatar_path: Option<std::path::PathBuf>,
}

/// A recently opened project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentProject {
    pub name: String,
    pub path: std::path::PathBuf,
    pub thumbnail: Option<std::path::PathBuf>,
    pub opened: String,
}

/// A model card from MakerWorld (Home › Online Models).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OnlineModel {
    pub id: String,
    pub title: String,
    pub author: String,
    pub likes: u64,
    pub downloads: u64,
    pub url: String,
    pub cover_url: Option<String>,
    pub cover_path: Option<std::path::PathBuf>,
}

#[derive(Default)]
pub struct State {
    pub account: Option<AccountInfo>,
    pub recent: Vec<RecentProject>,
    pub online_models: Vec<OnlineModel>,
    pub ui: UiState,
    pub prep: crate::ops::prep::Prep,
    pub notices: VecDeque<Notice>,
    /// Extension slots for the domain modules (account, printers, project, slicing),
    /// keyed by module name. Each module keeps its typed state here.
    pub ext: std::collections::HashMap<&'static str, Box<dyn std::any::Any + Send + Sync>>,
}

impl State {
    pub fn ext<T: Default + Send + Sync + 'static>(&mut self, key: &'static str) -> &mut T {
        self.ext.entry(key).or_insert_with(|| Box::new(T::default())).downcast_mut::<T>().expect("ext type")
    }
    pub fn ext_ref<T: Send + Sync + 'static>(&self, key: &'static str) -> Option<&T> {
        self.ext.get(key).and_then(|b| b.downcast_ref::<T>())
    }
}

pub struct Session {
    pub state: RwLock<State>,
    rev_tx: watch::Sender<u64>,
}

impl Session {
    pub fn new() -> Arc<Self> {
        let (rev_tx, _) = watch::channel(0);
        Arc::new(Self { state: RwLock::new(State { ui: UiState { process_page: "Quality".into(), ..Default::default() }, ..Default::default() }), rev_tx })
    }
    /// Mark the state as changed: every view re-renders.
    pub fn bump(&self) {
        self.rev_tx.send_modify(|r| *r += 1);
    }
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.rev_tx.subscribe()
    }
    pub fn notice(&self, level: &str, text: impl Into<String>) {
        let text = text.into();
        log::info!("[{level}] {text}");
        let mut s = self.state.write();
        s.notices.push_back(Notice { level: level.into(), text, time: now_string() });
        while s.notices.len() > 50 {
            s.notices.pop_front();
        }
        drop(s);
        self.bump();
    }
}

pub fn now_string() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}", d.as_secs())
}

/// Things only the app window can do (screenshots of the window, raising it).
pub trait UiBridge: Send + Sync {
    /// A PNG of the app window as the user sees it.
    fn screenshot(&self) -> anyhow::Result<Vec<u8>>;
    /// Bring the window to the front.
    fn raise(&self) {}
    /// Any UI-only state worth reporting (open dialog etc.).
    fn ui_details(&self) -> Value {
        Value::Null
    }
}
