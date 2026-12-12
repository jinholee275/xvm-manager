//! 왼쪽 사이드바: 검색창과 파일 목록.

use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, v_flex};

use super::MainView;

/// 사이드바 너비.
const SIDEBAR_WIDTH: f32 = 260.;

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let theme = cx.theme();
    let border = theme.border;
    let active_bg = theme.list_active;
    let hover_bg = theme.list_hover;
    let selected = view.state.selected_file.clone();

    let items = view.state.file_entries().into_iter().map(|entry| {
        let is_selected = selected.as_deref() == Some(entry.name.as_str());
        let name = entry.name.clone();
        let mut item = div()
            .id(ElementId::Name(SharedString::from(format!(
                "file-{}",
                entry.name
            ))))
            .px_2()
            .py_1()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .child(entry.label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.state.select_file(&name);
                this.after_change(window, cx);
            }));
        if is_selected {
            item = item.bg(active_bg);
        }
        item
    });

    v_flex()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .border_r_1()
        .border_color(border)
        .child(div().p_2().child(Input::new(&view.search)))
        .child(
            div()
                .id("file-list")
                .flex_1()
                .overflow_y_scroll()
                .children(items),
        )
}
