use gpui_kit::*;
use gpui_kit::component::{h_flex, v_flex, TitleBar};

struct Hello;
impl Render for Hello {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(TitleBar::new().child("Bambu Agent Studio")).child(h_flex().child("hello"))
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1200.), px(800.)), cx))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, |_w, cx| cx.new(|_| Hello)).unwrap();
    });
}
