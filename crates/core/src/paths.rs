//! Where things live on disk.
use std::path::PathBuf;

/// The installed official Bambu Studio app bundle (macOS). We use its slicing
/// engine (CLI mode) and its read-only resources (profiles, images, bed models).
pub fn bambu_studio_app() -> PathBuf {
    if let Ok(p) = std::env::var("BAMBU_STUDIO_APP") {
        return PathBuf::from(p);
    }
    PathBuf::from("/Applications/BambuStudio.app")
}

/// The official app's executable, which doubles as the slicing CLI.
pub fn bambu_studio_exe() -> PathBuf {
    bambu_studio_app().join("Contents/MacOS/BambuStudio")
}

/// The official app's resources dir (profiles/, images/, printers/, ...).
pub fn bambu_studio_resources() -> PathBuf {
    bambu_studio_app().join("Contents/Resources")
}

/// The official app's data dir (~/Library/Application Support/BambuStudio):
/// user presets, cached system presets, plugins.
pub fn bambu_studio_data() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("BambuStudio")
}

/// Our own data dir: auth tokens, settings, recent projects, live-mode files.
pub fn app_data() -> PathBuf {
    let p = std::env::var("BAMBU_AGENT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("BambuAgentStudio"));
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Scratch space for slicing jobs etc.
pub fn work_dir() -> PathBuf {
    let p = std::env::temp_dir().join("bambu-agent-studio");
    let _ = std::fs::create_dir_all(&p);
    p
}
