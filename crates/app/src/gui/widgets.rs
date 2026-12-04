//! Small Bambu-Studio-styled building blocks.
use super::{res, theme::*};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// An official icon (by name) at a square size.
pub fn icon(name: &str, size: f32) -> Img {
    img(res::dark_icon_image(name)).size(px(size)).flex_none()
}

/// A canvas toolbar icon, drawn as the official GLToolbar does in dark mode: every
/// opaque pixel in one colour (#B6B6B6 normal, #4C4C55 disabled).
pub fn toolbar_icon(name: &str, size: f32, enabled: bool) -> Svg {
    svg()
        .path(SharedString::from(format!("bbl/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(if enabled { c(0xB6B6B6) } else { c(0x4C4C55) })
}

pub fn icon_light(name: &str, size: f32) -> Img {
    img(res::icon_light(name)).size(px(size)).flex_none()
}

/// A sidebar section header ("Printer", "Project Filaments", "Process").
pub fn section_header(id: &'static str, title: &str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .h(px(32.))
        .px(px(10.))
        .gap(px(10.))
        .bg(SECTION_HDR)
        .border_b_1()
        .border_color(c(0x2F2E33))
        .child(icon("sidebar_menu_up", 18.))
        .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(TEXT).child(title.to_string()))
}

/// A combo-box look: chevron, then text, with a 1px border.
pub fn combo_box(id: impl Into<ElementId>, text: impl Into<SharedString>, width: Option<f32>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(7.))
        .when_some(width, |d, w| d.w(px(w)))
        .border_1()
        .border_color(FIELD_BORDER)
        .rounded(px(3.))
        .bg(FIELD_BG)
        .cursor_pointer()
        .hover(|s| s.border_color(GREEN))
        .child(chevron_down())
        .child(div().text_size(px(13.)).text_color(TEXT).truncate().child(text.into()))
}

pub fn chevron_down() -> Svg {
    svg().path("icons/chevron-down.svg").size(px(11.)).text_color(TEXT_LABEL).flex_none()
}

/// The pill buttons in the top bar ("Slice plate", "Print plate").
pub fn pill_button(id: &'static str, label: &str, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.))
        .px(px(14.))
        .min_w(px(104.))
        .rounded(px(11.))
        .text_size(px(14.))
        .when(enabled, |d| d.bg(GREEN).text_color(c(0xFFFFFF)).cursor_pointer().hover(|s| s.bg(GREEN_HOVER)))
        .when(!enabled, |d| d.bg(DISABLED_BTN).text_color(c(0x77767B)))
        .child(label.to_string())
}

/// The little round green dropdown button left of each pill.
pub fn pill_drop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded_full()
        .bg(GREEN)
        .cursor_pointer()
        .hover(|s| s.bg(GREEN_HOVER))
        .child(svg().path("icons/chevron-down.svg").size(px(11.)).text_color(c(0xFFFFFF)))
}

/// A numeric/text field look with a unit suffix ("0.2 mm").
pub fn field(id: impl Into<ElementId>, value: impl Into<SharedString>, unit: Option<&str>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .h(px(24.))
        .w(px(120.))
        .px(px(7.))
        .border_1()
        .border_color(FIELD_BORDER)
        .rounded(px(3.))
        .bg(FIELD_BG)
        .child(div().flex_1().text_size(px(13.)).text_color(TEXT).truncate().child(value.into()))
        .when_some(unit, |d, u| d.child(div().text_size(px(11.)).text_color(TEXT_MUTED).child(u.to_string())))
}

pub fn checkbox_box(checked: bool) -> Div {
    div()
        .size(px(16.))
        .rounded(px(2.))
        .border_1()
        .border_color(if checked { GREEN } else { c(0x939296) })
        .when(checked, |d| d.bg(GREEN))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| d.child(svg().path("icons/check.svg").size(px(12.)).text_color(c(0xFFFFFF))))
}

/// A switch like the "Advanced" toggle.
pub fn switch_look(on: bool) -> Div {
    div()
        .w(px(28.))
        .h(px(16.))
        .rounded(px(8.))
        .bg(if on { GREEN } else { c(0x939296) })
        .p(px(2.))
        .flex()
        .when(on, |d| d.justify_end())
        .child(div().size(px(12.)).rounded_full().bg(c(0xFFFFFF)))
}
