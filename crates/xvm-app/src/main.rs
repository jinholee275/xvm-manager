//! XVM Manager 앱 진입점. 지금은 빈 창만 띄우는 최소본이다.

use gpui::{
    App, AppContext, Context, IntoElement, Render, SharedString, Styled, TaskExt, TitlebarOptions,
    Window, WindowOptions, div,
};
use gpui_component::Root;

struct MainView;

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("XVM Manager")),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                let view = cx.new(|_cx| MainView);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
