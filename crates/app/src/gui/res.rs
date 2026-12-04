//! Read-only resources of the installed official app (icons, printer images, bed
//! textures). We show the very same artwork the official app shows.
use std::path::PathBuf;

pub fn images_dir() -> PathBuf {
    bambu_core::paths::bambu_studio_resources().join("images")
}

/// The path of an icon by its official name, preferring the dark-mode variant as
/// `create_scaled_bitmap` does when the app runs in dark mode.
pub fn icon(name: &str) -> PathBuf {
    let dir = images_dir();
    for cand in [format!("{name}_dark.svg"), format!("{name}.svg"), format!("{name}_dark.png"), format!("{name}.png")] {
        let p = dir.join(&cand);
        if p.exists() {
            return p;
        }
    }
    dir.join(format!("{name}.svg"))
}

/// Same as [`icon`] but never the dark variant (for icons drawn on green etc.).
pub fn icon_light(name: &str) -> PathBuf {
    let dir = images_dir();
    for cand in [format!("{name}.svg"), format!("{name}.png")] {
        let p = dir.join(&cand);
        if p.exists() {
            return p;
        }
    }
    dir.join(format!("{name}.svg"))
}

/// A printer model's cover image ("Bambu Lab A1_cover.png") from the BBL profile folder.
pub fn printer_cover(model_name: &str) -> PathBuf {
    bambu_core::paths::bambu_studio_resources().join("profiles/BBL").join(format!("{model_name}_cover.png"))
}

/// The plate-type picture shown on the sidebar's plate card ("bed_texture_256.png").
pub fn bed_image(base: &str, bed_size: f32) -> PathBuf {
    let dir = images_dir();
    let sized = dir.join(format!("{base}_{}.png", bed_size as i32));
    if sized.exists() { sized } else { dir.join(format!("{base}.png")) }
}

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Dark-mode colour replacements the official BitmapCache applies to light SVGs that
/// have no `_dark` variant (BitmapCache.cpp `load_svg`).
const DARK_REPLACES: &[(&str, &str)] = &[
    ("\"#262E30\"", "\"#EFEFF0\""),
    ("\"#323A3D\"", "\"#B3B3B5\""),
    ("\"#808080\"", "\"#818183\""),
    ("\"#CECECE\"", "\"#54545B\""),
    ("\"#6B6B6B\"", "\"#818182\""),
    ("\"#909090\"", "\"#FFFFFF\""),
    ("\"#00FF00\"", "\"#FF0000\""),
    ("\"#F1F1F1\"", "\"#36363B\""),
    ("\"#DBDBDB\"", "\"#4A4A51\""),
];

/// An official icon as the dark-mode app draws it: its `_dark` file, or the light
/// SVG with the dark colour replacements (case-insensitive), as an image GPUI can show.
pub fn dark_icon_image(name: &str) -> gpui_kit::ImageSource {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<gpui_kit::Image>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(i) = cache.lock().unwrap().get(name) {
        return gpui_kit::ImageSource::Image(i.clone());
    }
    let dir = images_dir();
    let dark = dir.join(format!("{name}_dark.svg"));
    let light = dir.join(format!("{name}.svg"));
    let image = if dark.exists() {
        std::fs::read(&dark).ok().map(|b| gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Svg, b))
    } else if let Ok(mut text) = std::fs::read_to_string(&light) {
        for (from, to) in DARK_REPLACES {
            text = replace_ci(&text, from, to);
        }
        Some(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Svg, text.into_bytes()))
    } else {
        None
    };
    match image {
        Some(img) => {
            let arc = Arc::new(img);
            cache.lock().unwrap().insert(name.to_string(), arc.clone());
            gpui_kit::ImageSource::Image(arc)
        }
        None => gpui_kit::ImageSource::from(icon(name)),
    }
}

fn replace_ci(text: &str, from: &str, to: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let f = from.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(pos) = lower[i..].find(&f) {
        out.push_str(&text[i..i + pos]);
        out.push_str(to);
        i += pos + f.len();
    }
    out.push_str(&text[i..]);
    out
}
