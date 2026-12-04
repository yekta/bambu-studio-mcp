//! The Prepare page: the sidebar (printer, plate, filaments, process settings) and the
//! 3D canvas with its toolbars.
use super::{theme::*, widgets::*, workspace::h_row};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub const SIDEBAR_W: f32 = 420.;

pub struct PreparePage {
    pub printer_name: SharedString,
    pub plate_type: SharedString,
    pub nozzle: SharedString,
    pub flow: SharedString,
    pub filaments: Vec<(SharedString, Rgba)>,
    pub process: SharedString,
    pub process_tab: usize,
    pub advanced: bool,
    pub objects: usize,
}

impl PreparePage {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            printer_name: "Bambu Lab A1".into(),
            plate_type: "Textured PEI Plate".into(),
            nozzle: "0.4".into(),
            flow: "Standard".into(),
            filaments: vec![("PLA Basic".into(), c(0x00AE42))],
            process: "0.20mm Standard @BBL A1".into(),
            process_tab: 0,
            advanced: false,
            objects: 0,
        }
    }

    pub fn has_objects(&self) -> bool {
        self.objects > 0
    }

    fn render_printer_section(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let card = |id: &'static str| {
            div()
                .id(id)
                .h(px(98.))
                .rounded(px(5.))
                .border_1()
                .border_color(CARD_BORDER)
                .bg(SIDEBAR_BG)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.border_color(GREEN))
        };
        v_col()
            .child(
                section_header("hdr-printer", "Printer")
                    .child(div().flex_1())
                    .child(icon("settings", 18.)),
            )
            .child(
                h_row()
                    .gap(px(5.))
                    .px(px(5.))
                    .pt(px(5.))
                    .child(
                        card("printer-card")
                            .w(px(211.))
                            .gap(px(10.))
                            .child(img(super::res::printer_cover(&self.printer_name)).size(px(46.)))
                            .child(h_row().gap(px(6.)).child(chevron_down()).child(div().text_size(px(13.)).text_color(TEXT).child(self.printer_name.clone()))),
                    )
                    .child(
                        card("plate-card")
                            .w(px(95.))
                            .gap(px(8.))
                            .relative()
                            .child(img(super::res::bed_image("bed_texture", 256.)).size(px(46.)))
                            .child(
                                h_row()
                                    .w_full()
                                    .gap(px(4.))
                                    .px(px(8.))
                                    .child(chevron_down())
                                    .child(div().flex_1().min_w_0().overflow_hidden().text_size(px(13.)).text_color(TEXT).text_ellipsis().whitespace_nowrap().child(self.plate_type.clone())),
                            )
                            .child(div().absolute().top(px(5.)).right(px(5.)).child(icon("help", 14.))),
                    )
                    .child(
                        card("sync-card")
                            .w(px(95.))
                            .border_color(GREEN)
                            .bg(GREEN_DIM)
                            .gap(px(8.))
                            .child(svg().path("icons/refresh-cw.svg").size(px(26.)).text_color(GREEN_BRIGHT))
                            .child(div().text_size(px(13.)).text_color(TEXT).child("Sync info")),
                    ),
            )
            .child(
                div()
                    .mx(px(5.))
                    .mt(px(14.))
                    .mb(px(12.))
                    .rounded(px(8.))
                    .bg(BOX_BG)
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().text_size(px(12.)).text_color(TEXT_MUTED).child("Nozzle"))
                    .child(
                        h_row()
                            .gap(px(6.))
                            .child(div().text_size(px(13.)).text_color(TEXT).child("Diameter"))
                            .child(combo_box("nozzle-dia", self.nozzle.clone(), Some(122.)))
                            .child(div().w(px(4.)))
                            .child(div().text_size(px(13.)).text_color(TEXT).child("Flow"))
                            .child(combo_box("nozzle-flow", self.flow.clone(), Some(140.))),
                    ),
            )
    }

    fn render_filament_section(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        v_col()
            .child(
                section_header("hdr-filaments", "Project Filaments")
                    .child(div().flex_1())
                    .child(icon("ams_fila_sync", 18.))
                    .child(icon("settings", 18.)),
            )
            .child(
                h_row()
                    .h(px(36.))
                    .px(px(13.))
                    .gap(px(10.))
                    .child(div().text_size(px(13.)).text_color(TEXT_MUTED).child("Filament"))
                    .child(div().flex_1().h(px(1.)).bg(LINE))
                    .child(icon("add_filament", 16.))
                    .child(icon("delete_filament", 16.)),
            )
            .children(self.filaments.iter().enumerate().map(|(i, (name, color))| {
                h_row()
                    .h(px(36.))
                    .px(px(11.))
                    .gap(px(6.))
                    .child(
                        div()
                            .size(px(20.))
                            .bg(*color)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(0xFFFFFF))
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        combo_box(SharedString::from(format!("fil-{i}")), name.clone(), Some(136.))
                            .h(px(28.))
                            .child(icon("menu_filament", 1.).hidden()),
                    )
                    .child(icon("dot", 18.))
            }))
            .child(div().h(px(8.)))
    }

    fn render_process_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = ["Quality", "Strength", "Support", "Others"];
        let sel = self.process_tab;
        v_col()
            .flex_1()
            .min_h_0()
            .child(
                section_header("hdr-process", "Process")
                    .child(
                        h_row()
                            .h(px(20.))
                            .rounded(px(10.))
                            .bg(c(0x3E3D43))
                            .text_size(px(12.))
                            .child(div().px(px(10.)).h_full().flex().items_center().rounded(px(10.)).bg(GREEN).text_color(c(0xFFFFFF)).child("Global"))
                            .child(div().px(px(6.)).text_color(TEXT_MUTED).child("Objects")),
                    )
                    .child(div().flex_1())
                    .child(div().text_size(px(14.)).text_color(TEXT).child("Advanced"))
                    .child(
                        div()
                            .id("advanced-switch")
                            .cursor_pointer()
                            .child(switch_look(self.advanced))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced = !this.advanced;
                                cx.notify();
                            })),
                    )
                    .child(icon("compare", 18.)),
            )
            .child(
                h_row()
                    .h(px(44.))
                    .px(px(37.))
                    .gap(px(14.))
                    .child(combo_box("process-preset", self.process.clone(), None).flex_1().h(px(26.)))
                    .child(icon("save", 18.))
                    .child(icon("search", 18.)),
            )
            .child(
                h_row()
                    .h(px(30.))
                    .px(px(14.))
                    .gap(px(30.))
                    .border_b_1()
                    .border_color(LINE)
                    .children(tabs.iter().enumerate().map(|(i, t)| {
                        div()
                            .id(SharedString::from(format!("ptab-{i}")))
                            .h_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(14.))
                            .when(i == sel, |d| d.border_b_2().border_color(GREEN).font_weight(FontWeight::BOLD).text_color(TEXT))
                            .when(i != sel, |d| d.text_color(TEXT_LABEL))
                            .child(t.to_string())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.process_tab = i;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("process-options")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.render_option_page()),
            )
    }

    fn render_option_page(&self) -> impl IntoElement {
        // Placeholder until bambu-slicer's generated Tab layout lands.
        let groups: &[(&str, &str, &[(&str, &str, Option<&str>)])] = &[
            ("Layer height", "param_layer_height", &[("Layer height", "0.2", Some("mm")), ("Initial layer height", "0.2", Some("mm")), ("Mixed color sublayer", "☐", None)]),
            ("Seam", "param_seam", &[("Seam position", "Aligned", None)]),
            ("Advanced", "param_advanced", &[("Only one wall on top surfaces", "Top surfaces", None), ("Only one wall on first layer", "☐", None)]),
        ];
        v_col().px(px(10.)).children(groups.iter().map(|(title, ic, rows)| {
            v_col()
                .child(
                    h_row()
                        .h(px(30.))
                        .mt(px(8.))
                        .gap(px(6.))
                        .child(icon(ic, 16.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(title.to_string()))
                        .child(div().flex_1().h(px(1.)).bg(LINE).ml(px(4.))),
                )
                .children(rows.iter().map(|(label, value, unit)| {
                    h_row()
                        .h(px(28.))
                        .pl(px(21.))
                        .child(div().w(px(220.)).text_size(px(14.)).text_color(TEXT_LABEL).child(label.to_string()))
                        .child(if *value == "☐" {
                            div().child(checkbox_box(false)).into_any_element()
                        } else if unit.is_some() {
                            field(SharedString::from(format!("opt-{label}")), value.to_string(), *unit).into_any_element()
                        } else {
                            combo_box(SharedString::from(format!("opt-{label}")), value.to_string(), Some(120.)).into_any_element()
                        })
                }))
        }))
    }

    fn render_canvas(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let main_tools = ["toolbar_open", "toolbar_add_plate", "toolbar_orient", "toolbar_arrange", "toolbar_variable_layer_height"];
        let gizmos = [
            "toolbar_move",
            "toolbar_rotate",
            "toolbar_scale",
            "toolbar_flatten",
            "toolbar_cut",
            "toolbar_meshboolean",
            "toolbar_assembly",
            "mmu_segmentation",
            "toolbar_text",
            "toolbar_support",
            "toolbar_seam",
            "toolbar_brimears",
            "toolbar_fuzzyskin",
        ];
        let disabled = ["toolbar_variable_layer_height", "toolbar_move", "toolbar_rotate", "toolbar_scale", "toolbar_flatten", "toolbar_cut", "toolbar_meshboolean", "toolbar_assembly", "mmu_segmentation", "toolbar_support", "toolbar_seam", "toolbar_brimears", "toolbar_fuzzyskin", "toolbar_orient", "toolbar_arrange"];
        let has = self.has_objects();
        let tool = |name: &str| {
            let enabled = has || !disabled.contains(&name);
            div().size(px(40.)).flex().items_center().justify_center().rounded(px(4.)).hover(|s| s.bg(c(0x3C3C41))).child(toolbar_icon(name, 36., enabled))
        };
        div()
            .relative()
            .flex_1()
            .h_full()
            .bg(CANVAS_BG)
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(px(2.))
                    .w(px(18.))
                    .h(px(20.))
                    .bg(c(0x3A3B3F))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("sidebar_collapse", 14.)),
            )
            .child(
                h_row()
                    .absolute()
                    .top(px(0.))
                    .left(px(58.))
                    .right(px(8.))
                    .h(px(50.))
                    .px(px(4.))
                    .gap(px(4.))
                    .bg(TOOLBAR_BG)
                    .children(main_tools.iter().map(|n| tool(n)))
                    .child(div().w(px(1.)).h(px(32.)).mx(px(8.)).bg(c(0x6A6A6E)))
                    .children(gizmos.iter().map(|n| tool(n)))
                    .child(tool("more"))
                    .child(div().flex_1())
                    .child(div().w(px(1.)).h(px(32.)).mx(px(8.)).bg(c(0x6A6A6E)))
                    .child(tool("toolbar_assemble")),
            )
    }
}

pub fn v_col() -> Div {
    div().flex().flex_col()
}

impl Render for PreparePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_row()
            .size_full()
            .items_start()
            .child(
                v_col()
                    .w(px(SIDEBAR_W))
                    .h_full()
                    .flex_none()
                    .bg(SIDEBAR_BG)
                    .child(self.render_printer_section(cx))
                    .child(self.render_filament_section(cx))
                    .child(self.render_process_section(cx)),
            )
            .child(div().w(px(6.)).h_full().bg(SPLITTER))
            .child(self.render_canvas(cx))
    }
}
