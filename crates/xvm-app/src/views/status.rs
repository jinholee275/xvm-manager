//! 아래 상태 표시줄: 변경 건수와 되돌리기·다시 실행·변경 내역·저장·백업 폴더 버튼.

use gpui::{Context, IntoElement, ParentElement, Styled, div};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, h_flex};

use super::MainView;
use xvm_app::app_state::save_button_enabled;
use xvm_app::messages;

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    // 입력만 하고 확정하지 않은 값도 [저장]으로 확정해 저장할 수 있게 한다.
    let save_enabled = save_button_enabled(view.state.pending_count(), view.has_uncommitted(cx));
    let theme = cx.theme();
    let border = theme.border;
    let bg = theme.status_bar;
    let state = &view.state;
    let cat = state.cat();

    h_flex()
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .border_t_1()
        .border_color(border)
        .bg(bg)
        .child(div().child(messages::pending_status(cat, state.pending_count())))
        .child(div().flex_1())
        .child(
            Button::new("undo")
                .label(cat.ui("button_undo"))
                .disabled(!state.can_undo())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.state.undo();
                    this.after_change(window, cx);
                })),
        )
        .child(
            Button::new("redo")
                .label(cat.ui("button_redo"))
                .disabled(!state.can_redo())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.state.redo();
                    this.after_change(window, cx);
                })),
        )
        .child(
            Button::new("show-changes")
                .label(cat.ui("button_show_changes"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_changes(window, cx);
                })),
        )
        .child(
            Button::new("save")
                .primary()
                .label(cat.ui("button_save"))
                .disabled(!save_enabled)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_changes(window, cx);
                })),
        )
        .child(
            Button::new("open-backups")
                .label(cat.ui("button_open_backups"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.state.open_backup_folder();
                    this.after_change(window, cx);
                })),
        )
        .child(
            Button::new("restore-backup")
                .label(cat.ui("button_restore"))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.state.dialog.is_none() {
                        let snapshot = this.commit_before_dialog(window, cx);
                        this.state.open_restore(snapshot);
                    }
                    this.after_change(window, cx);
                })),
        )
}
