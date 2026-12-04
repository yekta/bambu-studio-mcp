//! The main window: title bar, the tab bar (Home, Prepare, Preview, Device,
//! Project, Calibration) and the page of the selected tab.
use super::{device::DevicePage, home::HomePage, prepare::PreparePage, theme::*, widgets::*};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub use bambu_ops::Tab;

pub struct TabInfo;
impl TabInfo {
    pub const BAR: [(Tab, &'static str, &'static str); 5] = [
        (Tab::Prepare, "Prepare", "tab_3d_active"),
        (Tab::Preview, "Preview", "tab_preview_active"),
        (Tab::Device, "Device", "tab_monitor_active"),
        (Tab::Project, "Project", "tab_auxiliary_avtice"),
        (Tab::Calibration, "Calibration", "tab_calibration_active"),
    ];
}

pub struct Workspace {
    pub ctx: bambu_ops::Ctx,
    pub tab: Tab,
    _watch: Task<()>,
    pub title: SharedString,
    pub prepare: Entity<PreparePage>,
    pub device: Entity<DevicePage>,
    pub home: Entity<HomePage>,
    focus: FocusHandle,
}

impl Workspace {
    pub fn new(ctx: bambu_ops::Ctx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prepare = cx.new(|cx| PreparePage::new(ctx.clone(), window, cx));
        let device = cx.new(|_| DevicePage::new());
        let home = cx.new(|_| HomePage::new(ctx.clone()));
        // Re-render whenever the session changes (an op ran, here or over the live bridge).
        let mut rx = ctx.session.subscribe();
        let watch = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while rx.changed().await.is_ok() {
                if this.update(cx, |this, cx| this.sync_from_session(cx)).is_err() {
                    break;
                }
            }
        });
        let tab = ctx.session.state.read().ui.tab;
        Self { ctx, tab, _watch: watch, title: "Untitled".into(), prepare, device, home, focus: cx.focus_handle() }
    }

    fn sync_from_session(&mut self, cx: &mut Context<Self>) {
        self.tab = self.ctx.session.state.read().ui.tab;
        self.prepare.update(cx, |_, cx| cx.notify());
        self.device.update(cx, |_, cx| cx.notify());
        self.home.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Run an op from a UI action (the same path agents use), reporting failures.
    pub fn run_op(&self, tool: &str, args: serde_json::Value) {
        let ctx = self.ctx.clone();
        let tool = tool.to_string();
        std::thread::spawn(move || {
            if let Some(op) = bambu_ops::registry::by_tool_name(&tool) {
                if let Err(e) = bambu_ops::registry::run(&ctx, op, &args) {
                    ctx.session.notice("error", e.message.clone());
                }
            }
        });
    }

    pub fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.run_op("ui_tab", serde_json::json!({ "tab": tab }));
        cx.notify();
    }

    fn render_title_bar(&self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("titlebar")
            .h(px(32.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .bg(TITLE_BG)
            .pl(px(84.))
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(self.title.clone()))
    }

    fn render_tab_bar(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        let can_slice = self.prepare.read(cx).has_objects();
        h_row()
            .h(px(36.))
            .w_full()
            .flex_none()
            .bg(TITLE_BG)
            .child(
                div()
                    .id("tab-home")
                    .w(px(46.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(tab == Tab::Home, |d| d.bg(TAB_ACTIVE))
                    .when(tab != Tab::Home, |d| d.hover(|s| s.bg(TAB_HOVER)))
                    .child(icon_light("tab_home_active", 22.))
                    .on_click(cx.listener(|this, _, _, cx| this.select_tab(Tab::Home, cx))),
            )
            .children(TabInfo::BAR.iter().map(|&(t, label, icon_name)| {
                let active = t == tab;
                div()
                    .id(SharedString::from(format!("tab-{label}")))
                    .w(px(136.))
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(28.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(TAB_ACTIVE))
                    .when(!active, |d| d.hover(|s| s.bg(TAB_HOVER)))
                    .child(icon_light(icon_name, 18.))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(c(0xFFFFFF)).child(label))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_tab(t, cx)))
            }))
            .child(div().flex_1())
            .child(icon("sidebar_switch", 18.).mr(px(28.)))
            .child(pill_drop("slice-drop").mr(px(-8.)))
            .child(pill_button("slice", "Slice plate", can_slice))
            .child(div().w(px(10.)))
            .child(pill_drop("print-drop").mr(px(-8.)))
            .child(pill_button("print", "Print plate", false))
            .child(div().w(px(6.)))
    }
}

pub fn h_row() -> Div {
    div().flex().flex_row().items_center()
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = match self.tab {
            Tab::Prepare | Tab::Preview => self.prepare.clone().into_any_element(),
            Tab::Device => self.device.clone().into_any_element(),
            Tab::Home => self.home.clone().into_any_element(),
            other => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(SIDEBAR_BG)
                .text_color(TEXT_MUTED)
                .child(format!("{other:?}"))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(SIDEBAR_BG)
            .font_family(".SystemUIFont")
            .track_focus(&self.focus)
            .key_context("Workspace")
            .child(self.render_title_bar(window, cx))
            .child(self.render_tab_bar(window, cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
