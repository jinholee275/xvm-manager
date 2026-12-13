//! 가운데 트리: 파일 설명 머리와 가상 리스트로 그린 행.
//!
//! 행 목록은 `tree_model::rows`가 만들고, 여기서는 상태가 바뀐 뒤 한 번만 다시 만들어
//! 보관했다가 보이는 범위만 그린다. 행 높이는 모두 같다(`ROW_HEIGHT`).

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
    uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Disableable, Sizable, h_flex, v_flex};
use xc_core::{Location, NodePath, Seg};
use xvm_app::messages;

use xvm_app::row_text::{
    NULL_TEXT, display_value, inherited_text, is_single_line, macro_text, multiline_first_line,
    ref_source_text, row_label, usages_text,
};
use xvm_app::tree_model::{FileView, Row, RowKind};

use super::MainView;

/// 트리 행 높이. 편집기, 오류 문구와 설명 한 줄을 담는다.
pub const ROW_HEIGHT: f32 = 64.;
/// 깊이 한 단계의 들여쓰기.
const INDENT: f32 = 16.;
/// 이름 칸 너비.
const LABEL_WIDTH: f32 = 280.;
/// 편집기 칸 너비.
const EDITOR_WIDTH: f32 = 260.;
/// 파일 설명 머리의 최대 높이.
const HEADER_MAX_HEIGHT: f32 = 96.;

impl MainView {
    /// 상태가 바뀌었으면 행을 다시 만들고, `go_to`가 남긴 스크롤 요청을 처리한다.
    pub(super) fn refresh_tree(&mut self) {
        if !self.tree_dirty {
            return;
        }
        self.tree_dirty = false;
        let view = self.state.file_view();
        let (Some(file), Some(view)) = (&self.state.selected_file, view) else {
            self.tree = None;
            self.shown_file = None;
            self.file_comment_expanded = false;
            return;
        };
        let view = Rc::new(view);
        let file_changed = self.shown_file.as_deref() != Some(file.as_str());
        self.shown_file = Some(file.clone());
        if file_changed {
            self.file_comment_expanded = false;
        }
        let target = self.state.take_scroll_to();
        let index = match (&*view, &target) {
            (FileView::Rows(rows), Some(path)) => rows.iter().position(|r| &r.path == path),
            _ => None,
        };
        if let Some(ix) = index {
            self.tree_scroll.scroll_to_item(ix, ScrollStrategy::Center);
        } else if file_changed {
            self.tree_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.tree = Some(view);
    }

    /// 트리를 누르기 직전에 포커스를 창 루트로 옮긴다. 캡처 단계에서 실행되므로 입력창은
    /// 그 뒤에 자기 포커스를 다시 가져가고, 나머지 행을 누르면 포커스가 루트에 남아
    /// 창 단축키(Ctrl+Z 등)가 계속 동작한다. 입력창에서 다른 곳을 누르면 Blur로 값이 확정된다.
    pub(super) fn focus_root_on_mouse_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    pub(super) fn render_tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let border = theme.border;
        let danger = theme.danger;

        let Some(heading) = self.state.file_heading() else {
            return div()
                .flex_1()
                .h_full()
                .p_4()
                .text_color(muted)
                .child(self.state.cat().ui("tree_placeholder"))
                .into_any_element();
        };

        let mut header = v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .w_full()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(heading),
            );
        if let Some(summary) = self.state.file_summary() {
            header = header.child(div().w_full().truncate().text_sm().child(summary));
        }
        if let Some(desc) = self.state.file_description() {
            let chevron = if self.file_comment_expanded {
                "▾"
            } else {
                "▸"
            };
            header = header.child(
                div()
                    .id("toggle-file-description")
                    .cursor_pointer()
                    .text_sm()
                    .text_color(muted)
                    .child(format!(
                        "{chevron} {}",
                        self.state.cat().ui("file_original_comment")
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_comment_expanded = !this.file_comment_expanded;
                        cx.notify();
                    })),
            );
            if self.file_comment_expanded {
                header = header.child(
                    div()
                        .id("file-description")
                        .max_h(px(HEADER_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .text_sm()
                        .text_color(muted)
                        .child(desc),
                );
            }
        }

        let body = match self.tree.as_deref() {
            Some(FileView::ParseFailed { message }) => div()
                .p_4()
                .text_color(danger)
                .child(message.clone())
                .into_any_element(),
            Some(FileView::Rows(rows)) if rows.is_empty() && !self.state.filter.is_empty() => div()
                .p_4()
                .text_color(muted)
                .child(self.state.cat().ui("tree_no_matches"))
                .into_any_element(),
            Some(FileView::Rows(rows)) => {
                let count = rows.len();
                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        uniform_list(
                            "tree-rows",
                            count,
                            cx.processor(|this, range: Range<usize>, window, cx| {
                                this.render_rows(range, window, cx)
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.tree_scroll),
                    )
                    .vertical_scrollbar(&self.tree_scroll)
                    .into_any_element()
            }
            None => div().into_any_element(),
        };

        v_flex()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                if ev.button == MouseButton::Left {
                    this.focus_root_on_mouse_down(window, cx);
                }
            }))
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(view) = self.tree.clone() else {
            return Vec::new();
        };
        let FileView::Rows(rows) = &*view else {
            return Vec::new();
        };
        let Some(file) = self.shown_file.clone() else {
            return Vec::new();
        };
        let end = range.end.min(rows.len());
        let visible = &rows[range.start.min(end)..end];
        let out = visible
            .iter()
            .enumerate()
            .map(|(i, row)| self.render_row(&file, range.start + i, row, window, cx))
            .collect();
        self.prune_editors(&file, visible, window, cx);
        out
    }

    fn render_row(
        &mut self,
        file: &str,
        ix: usize,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let danger = theme.danger;
        let hover_bg = theme.list_hover;

        let reverted = match &row.kind {
            RowKind::Inherited { source, .. } if row.reverted => {
                Some(messages::reverted_pending(self.state.cat(), source))
            }
            _ => None,
        };
        let inherited_from = match &row.kind {
            RowKind::Inherited { source, .. } => Some(inherited_text(self.state.cat(), source)),
            _ => None,
        };
        let overridden = match &row.kind {
            RowKind::Editable {
                overridden: Some(source),
                ..
            } => Some(self.state.cat().fmt(
                "overridden_from",
                &[("file", &source.file), ("path", &source.path.to_string())],
            )),
            _ => None,
        };
        let detached_from = match &row.kind {
            RowKind::Editable {
                detached_from: Some(source),
                ..
            } => Some(self.state.cat().fmt("detached_from", &[("macro", source)])),
            _ => None,
        };
        let help = row.help.as_deref();
        let original = row.description.as_deref();
        let array_pending = row
            .array_pending
            .then(|| self.state.cat().ui("array_pending"));
        let key_pending = row.key_pending_text(self.state.cat());
        let second_line = key_pending
            .or(array_pending)
            .or(detached_from.as_deref())
            .or(overridden.as_deref())
            .or(reverted.as_deref())
            .or(help)
            .or(inherited_from.as_deref())
            .or(original);
        let mut base = v_flex()
            .id(ElementId::NamedInteger(
                SharedString::from("tree-row"),
                ix as u64,
            ))
            .h(px(ROW_HEIGHT))
            .w_full()
            .overflow_hidden()
            .justify_center()
            .pr_3()
            .pl(px(8. + INDENT * row.depth as f32))
            .hover(move |s| s.bg(hover_bg));
        if second_line.is_some() {
            let tooltip = [
                key_pending,
                array_pending,
                detached_from.as_deref(),
                overridden.as_deref(),
                reverted.as_deref(),
                help,
                inherited_from.as_deref(),
                original,
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n");
            base = base.tooltip(move |window, cx| {
                let tooltip = tooltip.clone();
                Tooltip::element(move |_, _| div().max_w(px(430.)).child(tooltip.clone()))
                    .build(window, cx)
            });
        }
        let label = |text: String| {
            div()
                .w(px(LABEL_WIDTH))
                .flex_none()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text)
        };
        let description = second_line.map(|text| {
            div()
                .w_full()
                .truncate()
                .text_sm()
                .text_color(muted)
                .child(first_line(text))
        });

        let line = h_flex().w_full().min_h(px(30.)).gap_2();
        let line = match &row.kind {
            RowKind::Object { expanded, len } | RowKind::Array { expanded, len } => {
                let shape = if matches!(row.kind, RowKind::Object { .. }) {
                    "{…}"
                } else {
                    "[…]"
                };
                let chevron = if *expanded { "▾" } else { "▸" };
                let path = row.path.clone();
                if !path.0.is_empty() {
                    base =
                        base.cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.state.toggle(&path);
                                this.after_change(window, cx);
                            }));
                }
                line.child(label(format!("{chevron} {}", row.label))).child(
                    div()
                        .w(px(EDITOR_WIDTH))
                        .flex_none()
                        .text_color(muted)
                        .child(messages::container_preview(self.state.cat(), shape, *len)),
                )
            }
            RowKind::Editable {
                ty,
                text,
                dirty,
                overridden,
                ..
            } => {
                let editor = self.render_editor(file, row, *ty, text, window, cx);
                let usages = (row.usages > 0).then(|| {
                    div()
                        .flex_none()
                        .text_sm()
                        .text_color(muted)
                        .child(usages_text(self.state.cat(), row.usages))
                });
                let go_to = overridden.as_ref().map(|source| {
                    go_to_button(
                        ix,
                        source.clone(),
                        self.state.cat().ui("button_go_to_source"),
                        cx,
                    )
                });
                line.child(label(row_label(&row.label, *dirty)))
                    .child(div().w(px(EDITOR_WIDTH)).flex_none().child(editor))
                    .children(go_to)
                    .children(usages)
            }
            RowKind::Null => line.child(label(row.label.clone())).child(
                div()
                    .w(px(EDITOR_WIDTH))
                    .flex_none()
                    .text_color(muted)
                    .child(NULL_TEXT),
            ),
            RowKind::ReadOnly { text } => line.child(label(row.label.clone())).child(
                div()
                    .w(px(EDITOR_WIDTH))
                    .truncate()
                    .text_color(muted)
                    .child(first_line(text)),
            ),
            RowKind::Macro {
                target,
                preview,
                error,
                detachable,
            } => {
                let visible_value = if *detachable {
                    let display = display_value(preview);
                    if is_single_line(&display) {
                        display
                    } else {
                        multiline_first_line(preview)
                    }
                } else {
                    preview.clone()
                };
                let mut line = line.text_color(muted).child(
                    div()
                        .min_w_0()
                        .max_w(px(LABEL_WIDTH + EDITOR_WIDTH))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(macro_text(&row.label, &visible_value)),
                );
                if let Some(target) = target.clone() {
                    line = line.child(go_to_button(
                        ix,
                        target,
                        self.state.cat().ui("button_go_to_source"),
                        cx,
                    ));
                }
                if *detachable {
                    let file = file.to_owned();
                    let path = row.path.clone();
                    line = line.child(
                        Button::new(ElementId::NamedInteger("detach-macro".into(), ix as u64))
                            .xsmall()
                            .label(self.state.cat().ui("button_detach_macro"))
                            .disabled(self.state.dialog.is_some())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.state.dialog.is_none() {
                                    let snapshot = this.commit_before_dialog(window, cx);
                                    this.state.request_detach_macro(&file, &path, snapshot);
                                    this.after_change(window, cx);
                                }
                            })),
                    );
                }
                if let Some(error) = error {
                    line = line.child(
                        div()
                            .flex_none()
                            .text_sm()
                            .text_color(danger)
                            .child(error.clone()),
                    );
                }
                line
            }
            RowKind::Inherited {
                source,
                preview,
                overridable,
            } => {
                let mut line = line
                    .text_color(muted)
                    .child(label(row_label(&row.label, row.reverted)))
                    .child(
                        div()
                            .max_w(px(EDITOR_WIDTH))
                            .w(px(EDITOR_WIDTH))
                            .min_w_0()
                            .truncate()
                            .child(first_line(preview)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .child(self.state.cat().ui("inherited_tag")),
                    )
                    .child(go_to_button(
                        ix,
                        source.clone(),
                        self.state.cat().ui("button_go_to_source"),
                        cx,
                    ));
                if *overridable && let Some((_, parent)) = row.path.0.split_last() {
                    let object = NodePath(parent.to_vec());
                    let key = row.label.clone();
                    let file = file.to_owned();
                    line = line.child(
                        Button::new(ElementId::NamedInteger(
                            "override-inherited".into(),
                            ix as u64,
                        ))
                        .xsmall()
                        .label(self.state.cat().ui("button_override_inherited"))
                        .disabled(self.state.dialog.is_some())
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if this.state.dialog.is_none() {
                                    let snapshot = this.commit_before_dialog(window, cx);
                                    this.state
                                        .request_override_inherited(&file, &object, &key, snapshot);
                                    this.after_change(window, cx);
                                }
                            },
                        )),
                    );
                }
                line
            }
            RowKind::RefSource { file, path } => line
                .text_color(muted)
                .child(label(row.label.clone()))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(ref_source_text(self.state.cat(), file.as_deref(), path)),
                ),
        };
        let remove = if (row.revertible || row.key_removable)
            && let Some((Seg::Key(key), parent)) = row.path.0.split_last()
        {
            let object = NodePath(parent.to_vec());
            let key = key.clone();
            let file = file.to_owned();
            let revert = row.revertible;
            let button = if revert {
                "button_revert_override"
            } else {
                "button_remove_key"
            };
            Some(
                Button::new(ElementId::NamedInteger(button.into(), ix as u64))
                    .xsmall()
                    .label(self.state.cat().ui(button))
                    .disabled(self.state.dialog.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.state.dialog.is_none() {
                            let snapshot = this.commit_before_dialog(window, cx);
                            if revert {
                                this.state
                                    .request_revert_override(&file, &object, &key, snapshot);
                            } else {
                                this.state
                                    .request_remove_key(&file, &object, &key, snapshot);
                            }
                            this.after_change(window, cx);
                        }
                    })),
            )
        } else {
            None
        };
        let mut line = line.children(remove);
        if row.key_addable {
            let file = file.to_owned();
            let object = row.path.clone();
            line = line.child(
                Button::new(ElementId::NamedInteger("add-key".into(), ix as u64))
                    .xsmall()
                    .label(self.state.cat().ui("button_add_key"))
                    .disabled(self.state.dialog.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.state.dialog.is_none() {
                            let snapshot = this.commit_before_dialog(window, cx);
                            this.state.request_add_key(&file, &object, snapshot);
                            this.after_change(window, cx);
                        }
                    })),
            );
        }
        if row.element_editable
            && let Some((Seg::Index(index), parent)) = row.path.0.split_last()
        {
            let index = *index;
            for (key, duplicate) in [
                ("button_duplicate_element", true),
                ("button_remove_element", false),
            ] {
                let file = file.to_owned();
                let array = NodePath(parent.to_vec());
                line = line.child(
                    Button::new(ElementId::NamedInteger(key.into(), ix as u64))
                        .xsmall()
                        .label(self.state.cat().ui(key))
                        .disabled(self.state.dialog.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if this.state.dialog.is_none() {
                                let snapshot = this.commit_before_dialog(window, cx);
                                if duplicate {
                                    this.state
                                        .request_duplicate_element(&file, &array, index, snapshot);
                                } else {
                                    this.state
                                        .request_remove_element(&file, &array, index, snapshot);
                                }
                                this.after_change(window, cx);
                            }
                        })),
                );
            }
        }
        base.child(line).children(description).into_any_element()
    }
}

/// 매크로와 상속 행의 [원본으로 이동] 버튼.
fn go_to_button(
    ix: usize,
    target: Location,
    label: &'static str,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    Button::new(ElementId::NamedInteger(
        SharedString::from("go-to"),
        ix as u64,
    ))
    .ghost()
    .xsmall()
    .label(label)
    .on_click(cx.listener(move |this, _, window, cx| {
        let was_filtered = !this.state.filter.is_empty();
        this.state.go_to(&target);
        if was_filtered && this.state.filter.is_empty() {
            this.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
        this.after_change(window, cx);
    }))
}

/// 설명의 첫 줄. 행 높이가 고정이라 여러 줄 설명은 첫 줄만 보인다.
fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}
