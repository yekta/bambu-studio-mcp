//! The app side of live mode: what only the window can do.
use bambu_ops::UiBridge;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::window::{kCGNullWindowID, kCGWindowListOptionOnScreenOnly, copy_window_info};

pub struct AppBridge;

/// Our largest on-screen window's CoreGraphics id.
pub fn own_window_id() -> Option<u32> {
    let pid = std::process::id() as i64;
    let list = copy_window_info(kCGWindowListOptionOnScreenOnly, kCGNullWindowID)?;
    let mut best: Option<(u32, f64)> = None;
    for item in list.iter() {
        let dict: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        let num = |k: &str| dict.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64());
        if num("kCGWindowOwnerPID") != Some(pid as f64) || num("kCGWindowLayer") != Some(0.0) {
            continue;
        }
        let Some(id) = num("kCGWindowNumber") else { continue };
        let area = dict
            .find(CFString::new("kCGWindowBounds"))
            .and_then(|b| b.downcast::<CFDictionary>())
            .map(|b| {
                let b: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
                let g = |k: &str| b.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64()).unwrap_or(0.0);
                g("Width") * g("Height")
            })
            .unwrap_or(0.0);
        if best.map_or(true, |(_, a)| area > a) {
            best = Some((id as u32, area));
        }
    }
    best.map(|(id, _)| id)
}

impl UiBridge for AppBridge {
    fn screenshot(&self) -> anyhow::Result<Vec<u8>> {
        let id = own_window_id().ok_or_else(|| anyhow::anyhow!("the app window is not on screen"))?;
        let path = bambu_core::paths::work_dir().join(format!("window-{}.png", std::process::id()));
        let st = std::process::Command::new("/usr/sbin/screencapture").args(["-x", "-o", "-l", &id.to_string()]).arg(&path).status()?;
        anyhow::ensure!(st.success(), "screencapture failed");
        let bytes = std::fs::read(&path)?;
        let _ = std::fs::remove_file(&path);
        Ok(bytes)
    }
}
