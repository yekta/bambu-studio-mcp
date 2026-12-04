//! The Home tab (official web/homepage3): account, Library / Recently Opened / Online
//! Models / MakerLab / Print History, search, Open Project and Create new project.
use super::{theme::*, workspace::h_row};
use crate::gui::prepare::{run_op, v_col};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;

fn web_img(name: &str) -> PathBuf {
    bambu_core::paths::bambu_studio_resources().join("web/homepage3/img").join(name)
}

const NAV_BG: Rgba = c(0x212025);
const NAV_SEL: Rgba = c(0x20362A);
const NAV_TEXT: Rgba = c(0xACABB0);
const NAV_LINE: Rgba = c(0x36353A);

pub struct HomePage {
    pub ctx: bambu_ops::Ctx,
    pub menu: usize,
    pub on_login: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl HomePage {
    pub fn new(ctx: bambu_ops::Ctx) -> Self {
        Self { ctx, menu: 0, on_login: None }
    }

    fn nav_item(&self, ix: usize, icon: &str, label: &str, badge: bool, external: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let sel = self.menu == ix;
        h_row()
            .id(SharedString::from(format!("home-nav-{ix}")))
            .h(px(50.))
            .px(px(20.))
            .gap(px(10.))
            .cursor_pointer()
            .when(sel, |d| d.bg(NAV_SEL))
            .hover(|s| s.bg(NAV_SEL))
            .child(img(web_img(icon)).size(px(22.)).when(!sel, |d| d.opacity(0.7)))
            .child(div().text_size(px(16.)).text_color(if sel { TEXT } else { NAV_TEXT }).child(label.to_string()))
            .child(div().flex_1())
            .when(badge, |d| d.child(div().px(px(4.)).py(px(1.)).bg(c(0x1A9F45)).text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(c(0xFFFFFF)).child("New")))
            .when(external, |d| d.child(img(web_img("left_link.svg")).size(px(16.)).opacity(0.7)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = ix;
                cx.notify();
            }))
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let account = self.ctx.session.state.read().account.clone();
        let login = self.on_login.clone();
        v_col()
            .w(px(224.))
            .h_full()
            .flex_none()
            .bg(NAV_BG)
            .border_r_1()
            .border_color(NAV_LINE)
            .child(
                h_row()
                    .id("home-account")
                    .h(px(90.))
                    .justify_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(NAV_LINE)
                    .cursor_pointer()
                    .map(|d| match &account {
                        Some(a) => d
                            .child(
                                img(a.avatar_path.clone().unwrap_or_else(|| web_img("left_home_account.svg")))
                                    .size(px(36.))
                                    .rounded(px(2.)),
                            )
                            .child(div().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(TEXT).max_w(px(110.)).truncate().child(a.name.clone()))
                            .child(svg().path("icons/chevron-down.svg").size(px(14.)).text_color(TEXT_LABEL)),
                        None => d
                            .child(img(web_img("left_home_account.svg")).size(px(36.)))
                            .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).text_color(TEXT).child("Login/Register"))
                            .when_some(login, |d, f| d.on_click(move |_, w, cx| f(w, cx))),
                    }),
            )
            .child(self.nav_item(0, "left_library.svg", "Library", false, false, cx))
            .child(self.nav_item(1, "left_recent.svg", "Recently Opened", false, false, cx))
            .child(self.nav_item(2, "left_online.svg", "Online Models", true, false, cx))
            .child(self.nav_item(3, "left_ml.svg", "MakerLab", true, false, cx))
            .child(div().h(px(1.)).bg(NAV_LINE))
            .child(self.nav_item(4, "left_ms.svg", "Maker's Supply", false, true, cx))
            .child(div().flex_1())
            .child(div().h(px(1.)).bg(NAV_LINE))
            .child(self.nav_item(5, "left_ph.svg", "Print History", false, false, cx))
            .child(self.nav_item(6, "left_manual.svg", "User Manual", false, true, cx))
    }

    fn section_title(icon: &str, title: &str) -> Div {
        h_row()
            .h(px(40.))
            .gap(px(14.))
            .child(img(web_img(icon)).size(px(22.)))
            .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_color(TEXT).child(title.to_string()))
            .child(div().flex_1())
            .child(div().text_size(px(15.)).text_color(TEXT).child("MORE >"))
    }

    fn render_main(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.ctx.session.state.read();
        let recent = s.recent.clone();
        let models = s.online_models.clone();
        drop(s);
        let ctx = self.ctx.clone();
        let ctx2 = self.ctx.clone();
        v_col()
            .id("home-main")
            .flex_1()
            .h_full()
            .bg(NAV_BG)
            .px(px(46.))
            .pt(px(32.))
            .overflow_y_scroll()
            .child(
                h_row()
                    .gap(px(16.))
                    .child(
                        h_row()
                            .w(px(472.))
                            .h(px(42.))
                            .px(px(20.))
                            .gap(px(16.))
                            .rounded(px(21.))
                            .border_1()
                            .border_color(c(0x4A4A50))
                            .child(svg().path("icons/search.svg").size(px(20.)).text_color(c(0xFFFFFF)))
                            .child(div().text_size(px(16.)).text_color(c(0x8C8B90)).child("Search online models")),
                    )
                    .child(div().flex_1())
                    .child(
                        h_row()
                            .id("open-project")
                            .h(px(50.))
                            .px(px(26.))
                            .gap(px(10.))
                            .rounded(px(6.))
                            .bg(c(0xE1E1E1))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(0xFFFFFF)))
                            .child(img(web_img("project_open.svg")).size(px(20.)))
                            .child(div().text_size(px(15.)).text_color(c(0x111111)).child("Open Project"))
                            .on_click(move |_, _, _| run_op(&ctx, "project_open_dialog", serde_json::json!({}))),
                    )
                    .child(
                        h_row()
                            .id("new-project")
                            .h(px(50.))
                            .px(px(26.))
                            .gap(px(10.))
                            .rounded(px(6.))
                            .bg(c(0x01A43B))
                            .cursor_pointer()
                            .hover(|s| s.bg(GREEN_HOVER))
                            .child(img(web_img("project_new.svg")).size(px(20.)))
                            .child(div().text_size(px(15.)).text_color(c(0xFFFFFF)).child("Create new project"))
                            .on_click(move |_, _, _| {
                                run_op(&ctx2, "project_new", serde_json::json!({}));
                                run_op(&ctx2, "ui_tab", serde_json::json!({"tab": "prepare"}));
                            }),
                    ),
            )
            .child(div().h(px(36.)))
            .child(Self::section_title("time.svg", "Recently Opened"))
            .child(
                h_row()
                    .min_h(px(60.))
                    .gap(px(20.))
                    .children(recent.iter().take(4).map(|r| {
                        v_col()
                            .w(px(180.))
                            .gap(px(6.))
                            .child(div().w_full().h(px(130.)).rounded(px(6.)).bg(c(0x575757)).overflow_hidden().when_some(r.thumbnail.clone(), |d, t| d.child(img(t).size_full())))
                            .child(div().text_size(px(13.)).text_color(TEXT).truncate().child(r.name.clone()))
                    })),
            )
            .child(div().h(px(36.)))
            .child(Self::section_title("online.svg", "Online Models"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(20.))
                    .pb(px(40.))
                    .children(models.iter().take(9).map(|m| {
                        v_col()
                            .w(px(274.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(c(0x3E3E45))
                            .child(div().w_full().h(px(206.)).bg(c(0x2A2A2E)).when_some(m.cover_path.clone(), |d, p| d.child(img(p).size_full().object_fit(ObjectFit::Cover))))
                            .child(
                                v_col()
                                    .p(px(8.))
                                    .gap(px(2.))
                                    .child(div().text_size(px(14.)).font_weight(FontWeight::BOLD).text_color(TEXT).truncate().child(m.title.clone()))
                                    .child(
                                        h_row()
                                            .child(div().flex_1().text_size(px(13.)).text_color(TEXT_LABEL).truncate().child(m.author.clone()))
                                            .child(div().text_size(px(12.)).text_color(TEXT_LABEL).child(format!("👍 {}  ⬇ {}", m.likes, m.downloads))),
                                    ),
                            )
                    })),
            )
            .when(models.is_empty(), |d| d.child(div().text_size(px(13.)).text_color(TEXT_MUTED).child("Sign in to see models from MakerWorld.")))
    }
}

impl Render for HomePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_row().size_full().items_start().child(self.render_nav(cx)).child(self.render_main(cx))
    }
}
