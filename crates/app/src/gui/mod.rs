//! The GPUI app: Bambu Studio's look and feel.
pub mod assets;
pub mod bridge;
pub mod device;
pub mod home;
pub mod prepare;
pub mod res;
pub mod theme;
pub mod widgets;
pub mod workspace;

use gpui_kit::*;
use workspace::Workspace;

pub fn run() {
    gpui_kit::application().with_assets(assets::AppAssets).run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(100.), px(60.)), size(px(1440.), px(900.))))),
            window_min_size: Some(size(px(1000.), px(600.))),
            titlebar: Some(TitlebarOptions { title: Some("Bambu Studio".into()), appears_transparent: true, traffic_light_position: Some(point(px(9.), px(9.))) }),
            app_id: Some("com.bambu-agent-studio".into()),
            ..Default::default()
        };
        let session = bambu_ops::Session::new();
        let ctx = bambu_ops::Ctx::new(session, Some(std::sync::Arc::new(bridge::AppBridge)));
        bambu_ops::ops::init(&ctx);
        if let Err(e) = bambu_ops::live::serve(ctx.clone()) {
            log::error!("live bridge: {e:#}");
        }
        cx.on_app_quit(|_cx| async { bambu_ops::live::remove_discovery() }).detach();
        gpui_kit::open_window(options, cx, move |window, cx| {
            let ws = cx.new(|cx| Workspace::new(ctx, window, cx));
            let fh = ws.read(cx).focus_handle(cx);
            window.defer(cx, move |window, cx| fh.focus(window, cx));
            ws
        })
        .expect("open window");
        cx.activate(true);
    });
}
