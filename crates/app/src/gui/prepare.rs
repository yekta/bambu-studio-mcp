//! The Prepare page: the sidebar (printer, plate, filaments, process settings) and the
//! 3D canvas with its toolbars.
use super::{theme::*, widgets::*, workspace::h_row};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub const SIDEBAR_W: f32 = 420.;

pub struct PreparePage {
    pub ctx: bambu_ops::Ctx,
    pub process_tab: usize,
}

/// What the sidebar shows, read from the session on each render.
struct SidebarVm {
    printer_model: String,
    cover: Option<std::path::PathBuf>,
    plate_type: String,
    bed_size: f32,
    nozzle: String,
    filaments: Vec<(String, Rgba, bool)>,
    process: String,
    advanced: bool,
    objects: usize,
    groups: Vec<(String, String, Vec<OptRow>)>,
    pages: Vec<String>,
}

struct OptRow {
    key: String,
    label: String,
    value: String,
    unit: Option<String>,
    kind: OptKind,
    modified: bool,
}

enum OptKind {
    Bool(bool),
    Enum,
    Text,
}

fn bed_image_base(bed: &str) -> &'static str {
    match bed {
        "Cool Plate" => "bed_cool",
        "Engineering Plate" => "bed_engineering",
        "High Temp Plate" => "bed_high_templ",
        "Supertack Plate" => "bed_cool_supertack",
        _ => "bed_texture",
    }
}

fn short_bed_name(bed: &str) -> String {
    bed.replace(" Plate", "").replace("Textured PEI", "Textured PEI Plate")
}

impl PreparePage {
    pub fn new(ctx: bambu_ops::Ctx, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { ctx, process_tab: 0 }
    }

    pub fn has_objects(&self) -> bool {
        !self.ctx.session.state.read().prep.project.objects.is_empty()
    }

    fn vm(&self) -> SidebarVm {
        use bambu_slicer::options::{self, OptionMode, OptionType};
        use bambu_slicer::presets::PresetKind;
        let s = self.ctx.session.state.read();
        let p = &s.prep.project;
        let bundle = s.prep.bundle.clone();
        let model = bundle.as_ref().and_then(|b| b.model_of(&p.printer).cloned());
        let printer_model = model.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| p.printer.replace(" 0.4 nozzle", ""));
        let pcfg = bundle.as_ref().and_then(|b| b.get(PresetKind::Machine, &p.printer)).map(|x| x.config.clone());
        let nozzle = pcfg.as_ref().and_then(|c| c.str_at("nozzle_diameter", 0)).unwrap_or("0.4").to_string();
        let bed_size = p.bed.size().x as f32;
        let filaments = p
            .filaments
            .iter()
            .map(|f| {
                let alias = bundle.as_ref().and_then(|b| b.get(PresetKind::Filament, &f.preset)).map(|x| x.alias.clone()).unwrap_or_else(|| f.preset.clone());
                let bambu = alias.starts_with("Bambu ");
                (alias.trim_start_matches("Bambu ").to_string(), super::theme::hex(&f.colour), bambu)
            })
            .collect();
        let advanced = s.ui.advanced_settings;
        let layout = options::layout();
        let pages_l = layout.tab("process");
        let reg = options::registry();
        // Like the official sidebar, hide pages with nothing to show in the current mode.
        let visible: Vec<&options::LayoutPage> = pages_l
            .iter()
            .filter(|pg| pg.groups.iter().flat_map(|g| g.lines.iter()).flat_map(|l| l.options.iter()).any(|o| reg.get(&o.key).is_some_and(|d| advanced || d.mode == OptionMode::Simple)))
            .collect();
        let pages: Vec<String> = visible.iter().map(|p| p.title.clone()).collect();
        let mut groups = Vec::new();
        if let (Some(pg), Ok((cfg, ov))) = (visible.get(self.process_tab.min(visible.len().saturating_sub(1))), bambu_ops::ops::prep::effective_config(&s.prep, PresetKind::Process, 1)) {
            for g in &pg.groups {
                let mut rows = Vec::new();
                for line in &g.lines {
                    for o in &line.options {
                        let Some(d) = reg.get(&o.key) else { continue };
                        if !(advanced || d.mode == OptionMode::Simple) {
                            continue;
                        }
                        let raw = cfg.get(&o.key).and_then(|v| v.first().map(String::from)).unwrap_or_default();
                        let kind = match d.ty.scalar() {
                            OptionType::Bool => OptKind::Bool(raw == "1" || raw == "true"),
                            OptionType::Enum => OptKind::Enum,
                            _ => OptKind::Text,
                        };
                        let value = match kind {
                            OptKind::Enum => d.enum_label(&raw).unwrap_or(&raw).to_string(),
                            _ => raw,
                        };
                        rows.push(OptRow {
                            key: o.key.clone(),
                            label: o.label.clone().or(d.label.clone()).unwrap_or_else(|| o.key.clone()),
                            value,
                            unit: o.sidetext.clone().or(d.sidetext.clone()).filter(|u| !u.is_empty()),
                            kind,
                            modified: ov.has(&o.key),
                        });
                    }
                }
                if !rows.is_empty() {
                    groups.push((g.title.clone().unwrap_or_default(), g.icon.clone().unwrap_or_default(), rows));
                }
            }
        }
        SidebarVm {
            printer_model,
            cover: model.as_ref().and_then(|m| m.cover_image.clone()),
            plate_type: p.project_config.str("curr_bed_type").unwrap_or("Textured PEI Plate").to_string(),
            bed_size,
            nozzle,
            filaments,
            process: p.process.clone(),
            advanced,
            objects: p.objects.len(),
            groups,
            pages,
        }
    }

    fn render_printer_section(&self, vm: &SidebarVm, _cx: &mut Context<Self>) -> impl IntoElement {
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
                            .child(img(vm.cover.clone().unwrap_or_else(|| super::res::printer_cover(&vm.printer_model))).size(px(46.)))
                            .child(h_row().gap(px(6.)).child(chevron_down()).child(div().text_size(px(13.)).text_color(TEXT).child(vm.printer_model.clone()))),
                    )
                    .child(
                        card("plate-card")
                            .w(px(95.))
                            .gap(px(8.))
                            .relative()
                            .child(img(super::res::bed_image(bed_image_base(&vm.plate_type), vm.bed_size)).size(px(46.)))
                            .child(
                                h_row()
                                    .w_full()
                                    .gap(px(4.))
                                    .px(px(8.))
                                    .child(chevron_down())
                                    .child(div().flex_1().min_w_0().overflow_hidden().text_size(px(13.)).text_color(TEXT).text_ellipsis().whitespace_nowrap().child(short_bed_name(&vm.plate_type))),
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
                            .child(combo_box("nozzle-dia", vm.nozzle.clone(), Some(122.)))
                            .child(div().w(px(4.)))
                            .child(div().text_size(px(13.)).text_color(TEXT).child("Flow"))
                            .child(combo_box("nozzle-flow", "Standard", Some(140.))),
                    ),
            )
    }

    fn render_filament_section(&self, vm: &SidebarVm, _cx: &mut Context<Self>) -> impl IntoElement {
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
            .children(vm.filaments.iter().enumerate().map(|(i, (name, color, bambu))| {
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
                            .when(*bambu, |d| d.child(icon("bambu_mark", 1.).hidden())),
                    )
                    .child(icon("dot", 18.))
            }))
            .child(div().h(px(8.)))
    }

    fn render_process_section(&self, vm: &SidebarVm, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = vm.pages.clone();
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
                            .child(switch_look(vm.advanced))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let on = !this.ctx.session.state.read().ui.advanced_settings;
                                run_op(&this.ctx, "ui_advanced", serde_json::json!({ "on": on }));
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
                    .child(combo_box("process-preset", vm.process.clone(), None).flex_1().h(px(26.)))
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
                    .child(self.render_option_page(vm)),
            )
    }

    fn render_option_page(&self, vm: &SidebarVm) -> impl IntoElement {
        v_col().px(px(10.)).pb(px(20.)).children(vm.groups.iter().map(|(title, ic, rows)| {
            v_col()
                .child(
                    h_row()
                        .h(px(30.))
                        .mt(px(8.))
                        .gap(px(6.))
                        .child(icon(ic, 16.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(title.clone()))
                        .child(div().flex_1().h(px(1.)).bg(LINE).ml(px(4.))),
                )
                .children(rows.iter().map(|r| {
                    let id = SharedString::from(format!("opt-{}", r.key));
                    h_row()
                        .h(px(28.))
                        .pl(px(21.))
                        .child(
                            div()
                                .w(px(220.))
                                .text_size(px(14.))
                                .text_color(if r.modified { c(0xF5A623) } else { TEXT_LABEL })
                                .truncate()
                                .child(r.label.clone()),
                        )
                        .child(match r.kind {
                            OptKind::Bool(b) => div().child(checkbox_box(b)).into_any_element(),
                            OptKind::Enum => combo_box(id, r.value.clone(), Some(120.)).into_any_element(),
                            OptKind::Text => field(id, r.value.clone(), r.unit.as_deref()).into_any_element(),
                        })
                }))
        }))
    }

    fn render_canvas(&self, _vm: &SidebarVm, _cx: &mut Context<Self>) -> impl IntoElement {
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

pub fn run_op(ctx: &bambu_ops::Ctx, tool: &str, args: serde_json::Value) {
    let ctx = ctx.clone();
    let tool = tool.to_string();
    std::thread::spawn(move || {
        if let Some(op) = bambu_ops::registry::by_tool_name(&tool) {
            if let Err(e) = bambu_ops::registry::run(&ctx, op, &args) {
                ctx.session.notice("error", e.message.clone());
            }
        }
    });
}

impl Render for PreparePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vm = self.vm();
        h_row()
            .size_full()
            .items_start()
            .child(
                v_col()
                    .w(px(SIDEBAR_W))
                    .h_full()
                    .flex_none()
                    .bg(SIDEBAR_BG)
                    .child(self.render_printer_section(&vm, cx))
                    .child(self.render_filament_section(&vm, cx))
                    .child(self.render_process_section(&vm, cx)),
            )
            .child(div().w(px(6.)).h_full().bg(SPLITTER))
            .child(self.render_canvas(&vm, cx))
    }
}
