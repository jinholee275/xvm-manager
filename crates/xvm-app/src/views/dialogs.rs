//! 대화상자: 변경 내역(저장 전 미리보기), 저장 결과, 저장 충돌, 프로필 전환, 닫기 확인.
//!
//! `AppState::dialog`를 그대로 그리는 모달 층이다. 무엇을 할지는 `AppState`의 메서드
//! (`confirm_save`, `reload_after_conflict`, `confirm_switch` 등)가 정하고, 여기서는 버튼을
//! 그 메서드에 연결만 한다. 이 모듈은 파일을 쓰지 않는다.

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, h_flex, v_flex};
use xvm_app::app_state::Dialog;
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::messages;

use super::MainView;

/// 대화상자 상자 너비.
const DIALOG_WIDTH: f32 = 640.;
/// 내용이 길 때 스크롤되는 본문 영역의 최대 높이.
const BODY_MAX_HEIGHT: f32 = 380.;
/// 대화상자 단축키 문맥 이름(Esc로 취소).
pub const DIALOG_KEY_CONTEXT: &str = "XvmDialog";

impl MainView {
    /// 열린 대화상자가 있으면 창 전체를 덮는 모달 층을 돌려준다.
    pub(super) fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.state.dialog.clone()?;
        let cat = Catalog::get(Lang::Ko);
        let (title, body, footer) = match &dialog {
            Dialog::DiffPreview => (
                cat.ui("dialog_diff_title"),
                self.diff_body(cx),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cx))
                    .child(
                        Button::new("dialog-save")
                            .primary()
                            .label(cat.ui("button_save"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.confirm_save();
                                this.after_change(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            Dialog::SaveResult(text) => (
                cat.ui("dialog_save_result_title"),
                text_lines(text),
                h_flex()
                    .child(
                        Button::new("dialog-ok")
                            .primary()
                            .label(cat.ui("button_ok"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.cancel_dialog();
                                this.after_change(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            Dialog::Conflict => (
                cat.ui("dialog_conflict_title"),
                v_flex()
                    .gap_2()
                    .child(div().child(cat.ui("dialog_conflict_body")))
                    .children(self.state.last_save_text.as_deref().map(text_lines))
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cx))
                    .child(
                        Button::new("dialog-reload")
                            .danger()
                            .label(cat.ui("button_reload_discard"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.reload_after_conflict();
                                this.after_change(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            Dialog::SwitchProfile(name) => (
                cat.ui("dialog_switch_title"),
                div()
                    .child(messages::switch_profile_prompt(cat, name))
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cx))
                    .child(
                        Button::new("dialog-switch")
                            .primary()
                            .label(cat.ui("button_switch"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.confirm_switch();
                                this.after_change(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            Dialog::CloseConfirm => (
                cat.ui("dialog_close_title"),
                div()
                    .child(self.state.close_confirm_text())
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cx))
                    .child(
                        Button::new("dialog-close-without-save")
                            .danger()
                            .label(cat.ui("button_close_without_save"))
                            .on_click(cx.listener(|this, _, window, _cx| {
                                this.close_confirmed = true;
                                window.remove_window();
                            })),
                    )
                    .into_any_element(),
            ),
        };

        let theme = cx.theme();
        let card = v_flex()
            .w(px(DIALOG_WIDTH))
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            .child(div().text_lg().child(title))
            .child(
                div()
                    .id("dialog-body")
                    .max_h(px(BODY_MAX_HEIGHT))
                    .child(body)
                    .overflow_y_scrollbar(),
            )
            .child(h_flex().w_full().justify_end().child(footer));

        Some(
            div()
                .id("dialog-overlay")
                .key_context(DIALOG_KEY_CONTEXT)
                .track_focus(&self.dialog_focus)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(theme.overlay)
                .flex()
                .items_center()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }

    /// 변경 내역 본문: 게임 실행 중 배너, 그리고 파일별 `path: old → new` 줄.
    fn diff_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let mut body = v_flex().gap_3();
        if let Some(banner) = self.state.banner() {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(theme.warning)
                    .text_color(theme.warning_foreground)
                    .child(banner),
            );
        }
        for (file, lines) in self.state.diff_sections() {
            body = body.child(
                v_flex()
                    .gap_1()
                    .child(div().font_weight(gpui::FontWeight::BOLD).child(file))
                    .children(
                        lines
                            .into_iter()
                            .map(|l| div().pl_3().child(SharedString::from(l))),
                    ),
            );
        }
        body.into_any_element()
    }

    /// Esc: 열린 대화상자를 취소로 닫는다. 닫기 확인에서는 창을 닫지 않는다.
    pub(super) fn on_cancel_dialog(
        &mut self,
        _: &super::CancelDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.cancel_dialog();
        self.after_change(window, cx);
    }
}

fn cancel_button(cx: &mut Context<MainView>) -> Button {
    Button::new("dialog-cancel")
        .label(Catalog::get(Lang::Ko).ui("button_cancel"))
        .on_click(cx.listener(|this, _, window, cx| {
            this.state.cancel_dialog();
            this.after_change(window, cx);
        }))
}

/// 여러 줄 글을 줄마다 나눠 보인다.
fn text_lines(text: &str) -> AnyElement {
    v_flex()
        .gap_1()
        .children(
            text.lines()
                .map(|l| div().child(SharedString::from(l.to_string()))),
        )
        .into_any_element()
}
