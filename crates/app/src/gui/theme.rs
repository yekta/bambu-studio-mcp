//! Bambu Studio's dark theme, sampled from the official app (docs/reference-screens)
//! and its colour map (reference/BambuStudio/src/slic3r/GUI/Widgets/StateColor.cpp).
use gpui_kit::*;

pub const fn c(hex: u32) -> Rgba {
    Rgba { r: ((hex >> 16) & 0xff) as f32 / 255.0, g: ((hex >> 8) & 0xff) as f32 / 255.0, b: (hex & 0xff) as f32 / 255.0, a: 1.0 }
}

pub const TITLE_BG: Rgba = c(0x28282A);
pub const TAB_ACTIVE: Rgba = c(0x1F9A49);
pub const TAB_HOVER: Rgba = c(0x36363B);
pub const SIDEBAR_BG: Rgba = c(0x28272C);
pub const SECTION_HDR: Rgba = c(0x37363C);
pub const BOX_BG: Rgba = c(0x2D2C31);
pub const CARD_BORDER: Rgba = c(0x3E3D43);
pub const FIELD_BORDER: Rgba = c(0x434247);
pub const FIELD_BG: Rgba = c(0x28272C);
pub const COMBO_BG: Rgba = c(0x26252A);
pub const SPLITTER: Rgba = c(0x21292B);
pub const CANVAS_BG: Rgba = c(0x55545A);
pub const TOOLBAR_BG: Rgba = c(0x3A3B3F);
pub const GREEN: Rgba = c(0x1F9A49);
pub const GREEN_BRIGHT: Rgba = c(0x00AE42);
pub const GREEN_HOVER: Rgba = c(0x37B865);
pub const GREEN_DIM: Rgba = c(0x263731);
pub const TEXT: Rgba = c(0xEFEFF0);
pub const TEXT_LABEL: Rgba = c(0xB9B8BD);
pub const TEXT_MUTED: Rgba = c(0x818183);
pub const TEXT_DISABLED: Rgba = c(0x5A5A5A);
pub const DISABLED_BTN: Rgba = c(0x4A4A50);
pub const LINE: Rgba = c(0x4B4A50);
pub const HOME_NAV_BG: Rgba = c(0x2D2D31);
pub const HOME_BG: Rgba = c(0x242428);
pub const DANGER: Rgba = c(0xBB2A3A);
pub const WARNING: Rgba = c(0xD15B00);
pub const LINK: Rgba = c(0x479EF5);
pub const POPUP_BG: Rgba = c(0x36363C);
pub const HOVER_BG: Rgba = c(0x3E3E45);

pub fn hex(s: &str) -> Rgba {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(&s[..s.len().min(6)], 16).unwrap_or(0x808080);
    c(v)
}
