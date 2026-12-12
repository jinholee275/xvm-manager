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
use gpui_component::{ActiveTheme, Sizable, h_flex, v_flex};
use xc_core::Location;
use xvm_app::messages;

use xvm_app::row_text::{
    NULL_TEXT, inherited_text, macro_text, ref_source_text, row_label, usages_text,
};
use xvm_app::tree_model::{FileView, Row, RowKind, localized_rows};

use super::MainView;

/// 트리 행 높이. 편집기와 그 아래 오류 문구가 들어가는 높이다.
pub const ROW_HEIGHT: f32 = 44.;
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
        let (Some(session), Some(file)) = (&self.state.session, &self.state.selected_file) else {
            self.tree = None;
            self.shown_file = None;
            return;
        };
        let state = self.state.trees.get(file).cloned().unwrap_or_default();
        let filter = Some(self.state.filter.as_str()).filter(|f| !f.is_empty());
        let view = Rc::new(localized_rows(
            self.state.cat(),
            session,
            file,
            &state,
            filter,
        ));
        let file_changed = self.shown_file.as_deref() != Some(file.as_str());
        self.shown_file = Some(file.clone());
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

        let Some(file) = self.state.selected_file.clone() else {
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
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(file));
        if let Some(desc) = self.state.file_description() {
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

        let body = match self.tree.as_deref() {
            Some(FileView::ParseFailed { message }) => div()
                .p_4()
                .text_color(danger)
                .child(message.clone())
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

        let base = h_flex()
            .id(ElementId::NamedInteger(
                SharedString::from("tree-row"),
                ix as u64,
            ))
            .h(px(ROW_HEIGHT))
            .w_full()
            .overflow_hidden()
            .gap_2()
            .pr_3()
            .pl(px(8. + INDENT * row.depth as f32))
            .hover(move |s| s.bg(hover_bg));
        let label = |text: String| {
            div()
                .w(px(LABEL_WIDTH))
                .flex_none()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text)
        };
        let description = row.description.clone().map(|d| {
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_sm()
                .text_color(muted)
                .child(first_line(&d))
        });

        match &row.kind {
            RowKind::Object { expanded, len } | RowKind::Array { expanded, len } => {
                let shape = if matches!(row.kind, RowKind::Object { .. }) {
                    "{…}"
                } else {
                    "[…]"
                };
                let chevron = if *expanded { "▾" } else { "▸" };
                let path = row.path.clone();
                base.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.state.toggle(&path);
                        this.after_change(window, cx);
                    }))
                    .child(label(format!("{chevron} {}", row.label)))
                    .child(
                        div()
                            .w(px(EDITOR_WIDTH))
                            .flex_none()
                            .text_color(muted)
                            .child(messages::container_preview(self.state.cat(), shape, *len)),
                    )
                    .children(description)
                    .into_any_element()
            }
            RowKind::Editable { ty, text, dirty } => {
                let editor = self.render_editor(file, row, *ty, text, window, cx);
                let usages = (row.usages > 0).then(|| {
                    div()
                        .flex_none()
                        .text_sm()
                        .text_color(muted)
                        .child(usages_text(self.state.cat(), row.usages))
                });
                base.child(label(row_label(&row.label, *dirty)))
                    .child(div().w(px(EDITOR_WIDTH)).flex_none().child(editor))
                    .children(usages)
                    .children(description)
                    .into_any_element()
            }
            RowKind::Null => base
                .child(label(row.label.clone()))
                .child(
                    div()
                        .w(px(EDITOR_WIDTH))
                        .flex_none()
                        .text_color(muted)
                        .child(NULL_TEXT),
                )
                .children(description)
                .into_any_element(),
            RowKind::Macro {
                target,
                preview,
                error,
            } => {
                let mut line = base.text_color(muted).child(
                    div()
                        .flex_none()
                        .max_w(px(LABEL_WIDTH + EDITOR_WIDTH))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(macro_text(&row.label, preview)),
                );
                if let Some(target) = target.clone() {
                    line = line.child(go_to_button(
                        ix,
                        target,
                        self.state.cat().ui("button_go_to_source"),
                        cx,
                    ));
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
                line.children(description).into_any_element()
            }
            RowKind::Inherited { source, preview } => base
                .text_color(muted)
                .child(label(row.label.clone()))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(format!("{preview}  {}", inherited_text(source))),
                )
                .into_any_element(),
            RowKind::RefSource { file, path } => base
                .text_color(muted)
                .child(label(row.label.clone()))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(ref_source_text(file.as_deref(), path)),
                )
                .into_any_element(),
        }
    }
}

/// 매크로 행의 [원본으로 이동] 버튼.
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
        this.state.go_to(&target);
        this.after_change(window, cx);
    }))
}

/// 설명의 첫 줄. 행 높이가 고정이라 여러 줄 설명은 첫 줄만 보인다.
fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}
