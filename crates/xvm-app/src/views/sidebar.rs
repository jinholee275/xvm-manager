//! 왼쪽 사이드바: 검색창과 파일 목록.

use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, v_flex};

use super::MainView;

/// 사이드바 너비.
const SIDEBAR_WIDTH: f32 = 260.;

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let theme = cx.theme();
    let border = theme.border;
    let active_bg = theme.list_active;
    let hover_bg = theme.list_hover;
    let muted = theme.muted_foreground;
    let selected = view.state.selected_file.clone();

    let items = view
        .state
        .sidebar_entries(view.tree.as_deref())
        .into_iter()
        .map(|entry| {
            let is_selected = selected.as_deref() == Some(entry.name.as_str());
            let name = entry.name.clone();
            let mut item = v_flex()
                .id(ElementId::Name(SharedString::from(format!(
                    "file-{}",
                    entry.name
                ))))
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .child(div().w_full().truncate().child(entry.label))
                .children(entry.subtitle.map(|subtitle| {
                    div()
                        .w_full()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(subtitle)
                }))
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
        // 목록은 휠로 스크롤하고 세로 스크롤바를 보인다. 목록을 누르기 직전에 포커스를
        // 창 루트로 옮겨 단축키가 계속 동작하게 한다.
        .child(
            div()
                .id("file-list")
                .flex_1()
                .min_h_0()
                .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.button == MouseButton::Left {
                        this.focus_root_on_mouse_down(window, cx);
                    }
                }))
                .children(items)
                .overflow_y_scrollbar(),
        )
}
