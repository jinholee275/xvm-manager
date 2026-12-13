//! 대화상자: 변경 내역(저장 전 미리보기), 저장 결과, 저장 충돌, 프로필 전환, 닫기 확인.
//!
//! `AppState::dialog`를 그대로 그리는 모달 층이다. 무엇을 할지는 `AppState`의 메서드
//! (`confirm_save`, `reload_after_conflict`, `confirm_switch` 등)가 정하고, 여기서는 버튼을
//! 그 메서드에 연결만 한다. 이 모듈은 파일을 쓰지 않는다.

use gpui::{
    AnyElement, AppContext, Context, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::radio::{Radio, RadioGroup};
use gpui_component::scroll::ScrollableElement;
use gpui_component::select::Select;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, FocusTrapElement, h_flex, v_flex};
use xc_core::{NodePath, Seg};
use xvm_app::app_state::{Dialog, EditorSnapshot, GateDecision, GateRequest};
use xvm_app::describe::Descriptions;
use xvm_app::i18n::Catalog;
use xvm_app::messages;
use xvm_app::prefs::ThemePref;
use xvm_session::RestoreState;

use super::MainView;
use crate::apply_theme;

/// 대화상자 상자 너비.
const DIALOG_WIDTH: f32 = 640.;
const SETTINGS_WIDTH: f32 = 420.;
const RESTORE_WIDTH: f32 = 820.;
const RESTORE_FILE_ROW_HEIGHT: f32 = 28.;
/// 파일이 많을 때 10줄 남짓 보이게 한다. 반 줄을 더 보여 아래로 더 있음을 알린다.
const RESTORE_FILES_MAX_HEIGHT: f32 = RESTORE_FILE_ROW_HEIGHT * 10.5;
/// 복원 대화상자 본문 높이. 파일 목록 아래 남는 높이를 미리보기가 쓴다.
const RESTORE_BODY_HEIGHT: f32 = 540.;
/// 내용이 길 때 스크롤되는 본문 영역의 최대 높이.
const BODY_MAX_HEIGHT: f32 = 380.;
const MULTILINE_INPUT_HEIGHT: f32 = 208.;
/// 대화상자 단축키 문맥 이름(Esc로 취소).
pub const DIALOG_KEY_CONTEXT: &str = "XvmDialog";

impl MainView {
    pub(super) fn show_multiline(
        &mut self,
        file: &str,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.dialog.is_some() {
            return;
        }
        let snapshot = self.commit_before_dialog(window, cx);
        self.state.open_multiline(file, path, snapshot);
        if matches!(self.state.dialog, Some(Dialog::MultiLine { .. }))
            && let Some(value) = self.state.current_display(file, path)
        {
            let input = cx.new(|cx| TextareaState::new(window, cx).default_value(value));
            let subscription = cx.observe(&input, |_, _, cx| cx.notify());
            self.multiline_input = Some((input.clone(), subscription));
            self.after_change(window, cx);
            input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.after_change(window, cx);
        }
    }

    fn apply_multiline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.multiline_input else {
            return;
        };
        let input = input.read(cx);
        let value = input.value();
        let snapshot = EditorSnapshot {
            composing: input.is_composing(),
            commit_ok: true,
            uncommitted: false,
        };
        if self.state.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog {
            self.state.confirm_multiline(&value);
        }
        self.after_change(window, cx);
    }

    /// 열린 대화상자가 있으면 창 전체를 덮는 모달 층을 돌려준다.
    pub(super) fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.state.dialog.clone()?;
        let cat = self.state.cat();
        let (title, body, footer): (SharedString, _, _) = match &dialog {
            Dialog::MultiLine { file, path } => {
                let (input, _) = self.multiline_input.as_ref()?;
                let key = match path.0.last() {
                    Some(Seg::Key(key)) => key.clone(),
                    Some(Seg::Index(index)) => format!("[{index}]"),
                    None => path.to_string(),
                };
                let title = cat.fmt("multiline_title", &[("key", &key)]);
                (
                    title.clone().into(),
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{file} · {path}")),
                        )
                        .child(
                            Textarea::new(input)
                                .h(px(MULTILINE_INPUT_HEIGHT))
                                .aria_label(title),
                        )
                        .into_any_element(),
                    h_flex()
                        .gap_2()
                        .child(cancel_button(cat, cx))
                        .child(
                            Button::new("dialog-multiline-confirm")
                                .primary()
                                .label(cat.ui("button_ok"))
                                .disabled(input.read(cx).is_composing())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_multiline(window, cx);
                                })),
                        )
                        .into_any_element(),
                )
            }
            Dialog::AddKey { file, object, keys } => (
                cat.ui("add_key_title").into(),
                self.add_key_body(file, object, keys, cx),
                cancel_button(cat, cx).into_any_element(),
            ),
            Dialog::DiffPreview => (
                cat.ui("dialog_diff_title").into(),
                self.diff_body(cx),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cat, cx))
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
                cat.ui("dialog_save_result_title").into(),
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
                cat.ui("dialog_conflict_title").into(),
                v_flex()
                    .gap_2()
                    .children(self.state.conflict_body().map(|body| div().child(body)))
                    .children(self.state.last_save_text.as_deref().map(text_lines))
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cat, cx))
                    .child(
                        Button::new("dialog-reload")
                            .danger()
                            .label(cat.ui("button_reload_discard"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.state.dialog != Some(Dialog::Conflict) {
                                    return;
                                }
                                // 대화상자에 막혀 미뤘던 편집도 다시 읽기 전에 확정한다.
                                let dialog = this.state.dialog.take();
                                let snapshot = this.commit_before_dialog(window, cx);
                                this.state.dialog = dialog;
                                this.state.reload_after_conflict(snapshot);
                                this.after_change(window, cx);
                            })),
                    )
                    .into_any_element(),
            ),
            Dialog::SwitchProfile(name) => (
                cat.ui("dialog_switch_title").into(),
                div()
                    .child(messages::switch_profile_prompt(cat, name))
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cat, cx))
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
                cat.ui("dialog_close_title").into(),
                div()
                    .child(self.state.close_confirm_text())
                    .into_any_element(),
                h_flex()
                    .gap_2()
                    .child(cancel_button(cat, cx))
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
            Dialog::Settings => (
                cat.ui("settings_title").into(),
                self.settings_body(cx),
                dialog_close_button("settings-close", cat.ui("button_close"), cx)
                    .into_any_element(),
            ),
            Dialog::Restore => (
                cat.ui("restore_title").into(),
                self.restore_body(cx),
                self.restore_footer(cx),
            ),
        };

        let theme = cx.theme();
        let card = v_flex()
            .w(px(match dialog {
                Dialog::Settings => SETTINGS_WIDTH,
                Dialog::Restore => RESTORE_WIDTH,
                _ => DIALOG_WIDTH,
            }))
            .max_w_full()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .text_color(theme.secondary_foreground)
            .shadow_lg()
            .child(div().text_lg().child(title))
            .child(
                if matches!(dialog, Dialog::Restore | Dialog::MultiLine { .. }) {
                    body
                } else {
                    div()
                        .id("dialog-body")
                        .max_h(px(BODY_MAX_HEIGHT))
                        .child(body)
                        .overflow_y_scrollbar()
                        .into_any_element()
                },
            )
            .child(h_flex().w_full().justify_end().child(footer));

        let overlay = div()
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
            .px_3()
            .child(card);
        Some(match dialog {
            Dialog::MultiLine { .. } => overlay
                .focus_trap("multiline-dialog", &self.dialog_focus)
                .into_any_element(),
            Dialog::AddKey { .. } => overlay
                .focus_trap("add-key-dialog", &self.dialog_focus)
                .into_any_element(),
            _ => overlay.into_any_element(),
        })
    }

    fn add_key_body(
        &self,
        file: &str,
        object: &NodePath,
        keys: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let catalog = Descriptions::get(self.state.lang);
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .children(keys.iter().enumerate().map(|(index, key)| {
                let path = object.child(Seg::Key(key.clone()));
                let description = catalog
                    .describe(file, &path)
                    .map(|(text, _)| text.to_owned());
                let key = key.clone();
                h_flex()
                    .gap_3()
                    .child(
                        Button::new(ElementId::NamedInteger("pick-key".into(), index as u64))
                            .label(key.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.state.confirm_add_key(&key);
                                this.after_change(window, cx);
                            })),
                    )
                    .children(
                        description
                            .map(|text| div().flex_1().text_sm().text_color(muted).child(text)),
                    )
            }))
            .into_any_element()
    }

    fn restore_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = &self.state.restore else {
            return div().into_any_element();
        };
        let cat = self.state.cat();
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let foreground = cx.theme().secondary_foreground;
        let hover = cx.theme().list_hover;
        let removed = foreground.blend(cx.theme().danger.opacity(0.55));
        let added = foreground.blend(cx.theme().success.opacity(0.55));
        let history = v_flex()
            .w(px(252.))
            .flex_none()
            .gap_2()
            .pr_3()
            .border_r_1()
            .border_color(border)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(cat.ui("restore_history")),
            )
            .child(
                div()
                    .id("restore-history-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .gap_1()
                            .children(
                                view.backups.is_empty().then(|| {
                                    div().text_color(muted).child(cat.ui("restore_empty"))
                                }),
                            )
                            .children(view.backups.iter().enumerate().map(|(index, info)| {
                                let reason = self.state.backup_unavailable(info);
                                let mut row = h_flex()
                                    .id(("restore-history", index))
                                    .w_full()
                                    .min_h(px(28.))
                                    .px_2()
                                    .rounded_sm()
                                    .text_sm()
                                    .child(div().min_w_0().child(self.state.backup_label(info)));
                                if view.selected == Some(index) {
                                    row = row.font_weight(FontWeight::BOLD);
                                }
                                if let Some(reason) = reason {
                                    row.text_color(muted).tooltip(move |window, cx| {
                                        Tooltip::new(reason).build(window, cx)
                                    })
                                } else {
                                    row.cursor_pointer()
                                        .hover(move |style| style.bg(hover))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.state.select_backup(index);
                                            this.after_change(window, cx);
                                        }))
                                }
                            })),
                    ),
            );
        let mut details = v_flex().flex_1().min_w_0().gap_2();
        if let Some(info) = view.selected.and_then(|index| view.backups.get(index)) {
            let files_height = (RESTORE_FILE_ROW_HEIGHT * view.candidates.len() as f32)
                .min(RESTORE_FILES_MAX_HEIGHT);
            details = details
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(self.state.backup_label(info)),
                )
                .child(
                    div()
                        .id("restore-files-scroll")
                        .h(px(files_height))
                        .flex_none()
                        .overflow_y_scrollbar()
                        .child(v_flex().children(view.candidates.iter().enumerate().map(
                            |(index, file)| {
                                let rel = file.rel.clone();
                                let focus_rel = rel.clone();
                                let color = if file.selectable() { foreground } else { muted };
                                let state_label = messages::restore_state(cat, &file.state);
                                let tooltip = match &file.state {
                                    RestoreState::Missing => cat.ui("restore_missing_help"),
                                    RestoreState::ProfileBlocked(_) => {
                                        cat.ui("restore_profile_blocked_help")
                                    }
                                    _ => state_label,
                                };
                                let mut name = h_flex()
                                    .id(("restore-file", index))
                                    .flex_1()
                                    .min_w_0()
                                    .cursor_pointer()
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tooltip).build(window, cx)
                                    })
                                    .child(div().truncate().child(file.rel.clone()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.state.focus_restore_file(&focus_rel);
                                        this.after_change(window, cx);
                                    }));
                                if view.focused.as_ref() == Some(&file.rel) {
                                    name = name.font_weight(FontWeight::BOLD);
                                }
                                h_flex()
                                    .w_full()
                                    .h(px(RESTORE_FILE_ROW_HEIGHT))
                                    .flex_none()
                                    .gap_2()
                                    .pr_2()
                                    .text_sm()
                                    .text_color(color)
                                    .child(
                                        Checkbox::new(("restore-check", index))
                                            .checked(view.checked.contains(&rel))
                                            .disabled(!file.selectable())
                                            .tooltip(format!("{rel} · {tooltip}"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.state.toggle_restore_file(&rel);
                                                this.state.focus_restore_file(&rel);
                                                this.after_change(window, cx);
                                            })),
                                    )
                                    .child(name)
                                    .child(div().flex_none().whitespace_nowrap().child(state_label))
                            },
                        ))),
                )
                .children(view.focused.as_deref().map(|file| {
                    let lines = self.state.restore_preview_lines();
                    let empty = lines.is_empty();
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_1()
                        .pt_2()
                        .border_t_1()
                        .border_color(border)
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child(cat.fmt("restore_preview_title", &[("file", file)])),
                        )
                        .child(
                            div()
                                .id("restore-preview-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .text_sm()
                                        .children(empty.then(|| {
                                            div()
                                                .text_color(muted)
                                                .child(cat.ui("restore_preview_empty"))
                                        }))
                                        .children(lines.into_iter().map(|line| {
                                            let color = if line.starts_with("- ") {
                                                removed
                                            } else if line.starts_with("+ ") {
                                                added
                                            } else {
                                                muted
                                            };
                                            div().text_color(color).child(line)
                                        })),
                                ),
                        )
                }));
        }
        h_flex()
            .h(px(RESTORE_BODY_HEIGHT))
            .gap_3()
            .items_stretch()
            .child(history)
            .child(details)
            .into_any_element()
    }

    fn restore_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let cat = self.state.cat();
        let count = self
            .state
            .restore
            .as_ref()
            .map_or(0, |view| view.checked.len());
        h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .children(self.state.restore_profile_notice()),
            )
            .child(cancel_button(cat, cx))
            .child(
                Button::new("restore-confirm")
                    .primary()
                    .label(cat.fmt("restore_confirm_button", &[("n", &count.to_string())]))
                    .disabled(count == 0)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.state.confirm_restore();
                        this.after_change(window, cx);
                    })),
            )
            .into_any_element()
    }

    fn settings_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let cat = self.state.cat();
        let themes = [
            (ThemePref::System, "theme_system"),
            (ThemePref::Light, "theme_light"),
            (ThemePref::Dark, "theme_dark"),
        ];
        let theme_radio = RadioGroup::horizontal("settings-theme")
            .gap_3()
            .selected_index(
                themes
                    .iter()
                    .position(|(theme, _)| *theme == self.state.theme),
            )
            .children(themes.map(|(theme, key)| Radio::new(theme.code()).label(cat.ui(key))))
            .on_change(cx.listener(move |this, &index, window, cx| {
                if let Some(&(theme, _)) = themes.get(index) {
                    this.state.set_theme(theme);
                    apply_theme(theme, window, cx);
                    this.after_change(window, cx);
                }
            }));

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(cat.ui("settings_theme"))
                    .child(theme_radio),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(cat.ui("settings_language"))
                    .child(Select::new(&self.language_select)),
            )
            .into_any_element()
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

fn cancel_button(cat: &'static Catalog, cx: &mut Context<MainView>) -> Button {
    dialog_close_button("dialog-cancel", cat.ui("button_cancel"), cx)
}

fn dialog_close_button(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<MainView>,
) -> Button {
    Button::new(id)
        .label(label)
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
