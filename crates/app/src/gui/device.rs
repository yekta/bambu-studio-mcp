//! The Device tab (official MonitorPanel/StatusPanel): printer selector and sub-tabs,
//! camera, printing progress, controls (temperatures, fans, speed, lamp, axes,
//! extruder) and the AMS.
use super::{theme::*, widgets::*, workspace::h_row};
use crate::gui::prepare::v_col;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// What the Device tab shows about one printer (filled from bambu-net's state).
#[derive(Clone, Debug, Default)]
pub struct PrinterVm {
    pub serial: String,
    pub name: String,
    pub model: String,
    pub online: bool,
    pub stage: String,
    pub task: String,
    pub progress: f32,
    pub layer: Option<(u32, u32)>,
    pub remaining_min: Option<u32>,
    pub nozzle: (f32, f32),
    pub bed: (f32, f32),
    pub chamber: Option<f32>,
    pub speed_pct: u32,
    pub lamp_on: bool,
    pub part_fan_pct: u32,
    pub wifi: String,
    pub trays: Vec<TrayVm>,
    pub external: Option<TrayVm>,
    pub hms: Vec<String>,
    pub camera_jpeg: Option<std::sync::Arc<Image>>,
    pub thumbnail: Option<std::sync::Arc<Image>>,
}

#[derive(Clone, Debug, Default)]
pub struct TrayVm {
    pub kind: String,
    pub color: Option<Rgba>,
    pub remain_pct: Option<i32>,
    pub active: bool,
}

pub struct DevicePage {
    pub printers: Vec<PrinterVm>,
    pub selected: usize,
    pub sub_tab: usize,
}

impl DevicePage {
    pub fn new() -> Self {
        Self { printers: Vec::new(), selected: 0, sub_tab: 0 }
    }

    fn current(&self) -> Option<&PrinterVm> {
        self.printers.get(self.selected)
    }

    fn title_bar(title: &str) -> Div {
        h_row()
            .h(px(36.))
            .px(px(16.))
            .gap(px(10.))
            .bg(SECTION_HDR)
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(TEXT).child(title.to_string()))
    }

    fn green_btn(id: &'static str, label: &str) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(24.))
            .px(px(10.))
            .rounded(px(12.))
            .bg(GREEN)
            .flex()
            .items_center()
            .text_size(px(13.))
            .text_color(c(0xFFFFFF))
            .cursor_pointer()
            .hover(|s| s.bg(GREEN_HOVER))
            .child(label.to_string())
    }

    fn render_top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.current();
        let name = p.map(|p| p.name.clone()).unwrap_or_else(|| "No printer".into());
        let online = p.is_some_and(|p| p.online);
        h_row()
            .h(px(44.))
            .w_full()
            .bg(BOX_BG)
            .border_b_1()
            .border_color(c(0x1E1E21))
            .child(
                h_row()
                    .id("printer-selector")
                    .w(px(260.))
                    .h_full()
                    .px(px(14.))
                    .gap(px(10.))
                    .border_r_1()
                    .border_color(c(0x1E1E21))
                    .cursor_pointer()
                    .child(icon("printer_thumbnail", 28.))
                    .child(
                        v_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(TEXT).truncate().child(name))
                            .child(
                                h_row()
                                    .gap(px(5.))
                                    .child(div().size(px(7.)).rounded_full().bg(if online { GREEN_BRIGHT } else { TEXT_MUTED }))
                                    .child(div().text_size(px(11.)).text_color(TEXT_MUTED).child(if online { "Online" } else { "Offline" })),
                            ),
                    )
                    .child(chevron_down()),
            )
            .children(["Status", "Media", "Update", "HMS"].iter().enumerate().map(|(i, t)| {
                let sel = i == self.sub_tab;
                div()
                    .id(SharedString::from(format!("dev-tab-{i}")))
                    .h_full()
                    .px(px(22.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(14.))
                    .when(sel, |d| d.text_color(GREEN_BRIGHT).border_b_2().border_color(GREEN_BRIGHT).font_weight(FontWeight::MEDIUM))
                    .when(!sel, |d| d.text_color(TEXT_LABEL))
                    .child(t.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sub_tab = i;
                        cx.notify();
                    }))
            }))
    }

    fn render_camera(&self) -> impl IntoElement {
        let p = self.current();
        v_col()
            .child(
                Self::title_bar("Camera")
                    .child(div().flex_1())
                    .child(div().text_size(px(13.)).text_color(TEXT_LABEL).child("Timelapse"))
                    .child(icon("monitor_camera", 20.)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(330.))
                    .bg(c(0x000000))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .map(|d| match p.and_then(|p| p.camera_jpeg.clone()) {
                        Some(img_data) => d.child(img(ImageSource::Image(img_data)).h_full().object_fit(ObjectFit::Contain)),
                        None => d.child(icon("monitor_brokenimg", 60.)),
                    }),
            )
    }

    fn render_progress(&self) -> impl IntoElement {
        let p = self.current();
        let task = p.map(|p| if p.task.is_empty() { "N/A".to_string() } else { p.task.clone() }).unwrap_or_else(|| "N/A".into());
        let progress = p.map(|p| p.progress).unwrap_or(0.);
        let layer = p.and_then(|p| p.layer).map(|(a, b)| format!("Layer: {a}/{b}")).unwrap_or_else(|| "Layer: N/A".into());
        let remaining = p
            .and_then(|p| p.remaining_min)
            .map(|m| if m >= 60 { format!("-{}h{}m", m / 60, m % 60) } else { format!("-{m}m") })
            .unwrap_or_default();
        v_col()
            .child(Self::title_bar("Printing Progress"))
            .child(
                h_row()
                    .items_start()
                    .p(px(16.))
                    .gap(px(16.))
                    .bg(BOX_BG)
                    .child(
                        div()
                            .size(px(110.))
                            .rounded(px(4.))
                            .bg(c(0x3A3A40))
                            .flex()
                            .items_center()
                            .justify_center()
                            .map(|d| match p.and_then(|p| p.thumbnail.clone()) {
                                Some(t) => d.child(img(ImageSource::Image(t)).size_full()),
                                None => d.child(icon("monitor_placeholder", 80.)),
                            }),
                    )
                    .child(
                        v_col()
                            .flex_1()
                            .gap(px(10.))
                            .child(
                                h_row()
                                    .child(div().flex_1().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(TEXT).truncate().child(task))
                                    .child(icon("print_control_pause", 30.))
                                    .child(icon("print_control_stop", 30.)),
                            )
                            .child(div().text_size(px(13.)).text_color(TEXT_LABEL).child(p.map(|p| p.stage.clone()).unwrap_or_default()))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded(px(3.))
                                    .bg(c(0x4A4A50))
                                    .child(div().h_full().rounded(px(3.)).bg(GREEN_BRIGHT).w(relative(progress.clamp(0., 1.)))),
                            )
                            .child(
                                h_row()
                                    .gap(px(16.))
                                    .text_size(px(13.))
                                    .child(div().text_color(TEXT).child(layer))
                                    .child(div().flex_1())
                                    .child(div().text_color(GREEN_BRIGHT).font_weight(FontWeight::BOLD).child(format!("{:.0}%", progress * 100.)))
                                    .child(div().text_color(TEXT).child(remaining)),
                            ),
                    ),
            )
    }

    fn temp_row(icon_name: &str, cur: f32, target: Option<f32>) -> Div {
        h_row()
            .h(px(44.))
            .gap(px(10.))
            .child(icon(icon_name, 22.))
            .child(div().text_size(px(17.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(format!("{:.0}", cur)))
            .child(div().text_size(px(13.)).text_color(TEXT_LABEL).child(match target {
                Some(t) => format!("/{:.0}", t),
                None => "/_".into(),
            }))
            .child(div().text_size(px(15.)).text_color(TEXT_LABEL).child("℃"))
    }

    fn render_control(&self) -> impl IntoElement {
        let p = self.current().cloned().unwrap_or_default();
        let jog = div()
            .relative()
            .size(px(190.))
            .rounded_full()
            .bg(c(0x3D3D43))
            .flex()
            .items_center()
            .justify_center()
            .child(div().absolute().top(px(12.)).text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("Y"))
            .child(div().absolute().bottom(px(12.)).text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("-Y"))
            .child(div().absolute().left(px(12.)).text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("-X"))
            .child(div().absolute().right(px(16.)).text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("X"))
            .child(
                div()
                    .size(px(104.))
                    .rounded_full()
                    .bg(c(0x4A4A50))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(44.)).rounded_full().bg(c(0x5A5A60)).flex().items_center().justify_center().child(icon("monitor_axis_home", 24.))),
            );
        let bed_btn = |label: &str| div().h(px(30.)).px(px(10.)).bg(c(0x3D3D43)).flex().items_center().text_size(px(12.)).text_color(TEXT).child(label.to_string());
        v_col()
            .child(
                Self::title_bar("Control")
                    .child(div().flex_1())
                    .child(Self::green_btn("parts", "Printer Parts"))
                    .child(Self::green_btn("options", "Print Options"))
                    .child(Self::green_btn("calib", "Calibration")),
            )
            .child(
                h_row()
                    .items_start()
                    .bg(BOX_BG)
                    .p(px(12.))
                    .gap(px(12.))
                    .child(
                        v_col()
                            .w(px(130.))
                            .child(Self::temp_row("monitor_nozzle_temp", p.nozzle.0, Some(p.nozzle.1)))
                            .child(Self::temp_row("monitor_bed_temp", p.bed.0, Some(p.bed.1)))
                            .child(Self::temp_row("monitor_frame_temp", p.chamber.unwrap_or(0.), None))
                            .child(h_row().h(px(44.)).gap(px(10.)).child(icon(if p.part_fan_pct > 0 { "monitor_fan_on" } else { "monitor_fan_off" }, 22.)).child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("Fan")))
                            .child(
                                h_row()
                                    .h(px(56.))
                                    .gap(px(22.))
                                    .child(v_col().items_center().child(icon("monitor_speed", 22.)).child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(format!("{}%", p.speed_pct.max(100)))))
                                    .child(v_col().items_center().child(icon(if p.lamp_on { "monitor_lamp_on" } else { "monitor_lamp_off" }, 22.)).child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("Lamp"))),
                            ),
                    )
                    .child(
                        v_col()
                            .flex_1()
                            .items_center()
                            .gap(px(14.))
                            .child(jog)
                            .child(h_row().gap(px(2.)).child(bed_btn("↑ 10")).child(bed_btn("↑ 1")).child(div().px(px(6.)).text_size(px(12.)).text_color(TEXT_LABEL).child("Bed")).child(bed_btn("↓ 1")).child(bed_btn("↓ 10"))),
                    )
                    .child(
                        v_col()
                            .w(px(110.))
                            .items_center()
                            .gap(px(12.))
                            .pt(px(30.))
                            .child(icon("monitor_extruder_up", 36.))
                            .child(icon("monitor_extruder_empty_load", 60.))
                            .child(icon("monitor_extruder_down", 36.))
                            .child(div().text_size(px(13.)).text_color(TEXT_LABEL).child("Extruder")),
                    ),
            )
            .child(self.render_ams(&p))
    }

    fn render_ams(&self, p: &PrinterVm) -> impl IntoElement {
        let slot = |i: usize, t: &TrayVm| {
            let color = t.color.unwrap_or(c(0x55545A));
            v_col()
                .items_center()
                .gap(px(6.))
                .child(div().text_size(px(12.)).text_color(TEXT_LABEL).child(format!("A{}", i + 1)))
                .child(
                    div()
                        .w(px(52.))
                        .h(px(78.))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(if t.active { GREEN_BRIGHT } else { c(0x55545A) })
                        .bg(color)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(if is_light(color) { c(0x262626) } else { c(0xFFFFFF) }).child(if t.kind.is_empty() { "?".to_string() } else { t.kind.clone() })),
                )
                .child(div().text_size(px(11.)).text_color(TEXT_MUTED).child(t.remain_pct.filter(|r| *r >= 0).map(|r| format!("{r}%")).unwrap_or_default()))
        };
        v_col()
            .mt(px(10.))
            .bg(BOX_BG)
            .p(px(14.))
            .gap(px(14.))
            .child(
                h_row()
                    .gap(px(18.))
                    .justify_center()
                    .children(p.trays.iter().enumerate().map(|(i, t)| slot(i, t)))
                    .when_some(p.external.as_ref(), |d, t| d.child(div().w(px(1.)).h(px(80.)).bg(LINE)).child(slot(99, t).child(div().text_size(px(11.)).text_color(TEXT_MUTED).child("Ext")))),
            )
            .child(
                h_row()
                    .justify_end()
                    .gap(px(10.))
                    .child(div().h(px(28.)).px(px(18.)).rounded(px(14.)).bg(DISABLED_BTN).flex().items_center().text_size(px(13.)).text_color(c(0xB0B0B4)).child("Unload"))
                    .child(div().h(px(28.)).px(px(18.)).rounded(px(14.)).bg(DISABLED_BTN).flex().items_center().text_size(px(13.)).text_color(c(0xB0B0B4)).child("Load")),
            )
    }
}

fn is_light(c: Rgba) -> bool {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b > 0.6
}

impl Render for DevicePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_col()
            .size_full()
            .bg(SIDEBAR_BG)
            .child(self.render_top_bar(cx))
            .child(
                h_row()
                    .id("device-body")
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .p(px(14.))
                    .gap(px(14.))
                    .overflow_y_scroll()
                    .child(v_col().flex_1().min_w(px(574.)).gap(px(14.)).child(self.render_camera()).child(self.render_progress()))
                    .child(v_col().w(px(586.)).flex_none().child(self.render_control())),
            )
    }
}
