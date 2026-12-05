//! Optional GPUI shell behind `--gui`. P0 kept its smoke window; P1 does not depend on it.
use gpui::*;

struct Root;

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("osdrive — P1 browse/download via CLI (list, download, auth login)")
    }
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |_window, cx| cx.new(|_| Root))
            .expect("failed to open window");
    });
}
