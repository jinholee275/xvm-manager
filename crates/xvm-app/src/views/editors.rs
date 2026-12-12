//! 값 편집기: 체크박스(bool), 입력창(숫자·문자열), 색상 선택기.
//!
//! 입력창과 색상 선택기 상태는 보이는 행에서 처음 그릴 때 만들고 (파일, 경로)로 보관한다.
//! 값 확정은 IME 조합이 끝난 뒤의 Enter나 포커스 이탈에서만 하며, 확정한 뒤 입력창에는
//! 입력 버퍼가 아니라 모델(pending) 값을 다시 보인다.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AppContext, Context, ElementId, Entity, Focusable, Hsla, IntoElement,
    ParentElement, SharedString, Styled, Subscription, Window, div, rgb,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Sizable, h_flex, v_flex};
use xc_core::{NewValue, NodePath, ValueType};
use xvm_app::input_rules::{EditorEvent, commit_decision};
use xvm_app::row_text::{color_rgb, display_value, is_single_line, rgb_hex};
use xvm_app::tree_model::Row;

use super::MainView;

/// (파일, 경로)
pub type EditorKey = (String, NodePath);

/// 편집기 상태를 이보다 많이 들고 있으면 지금 보이지 않는 것부터 버린다.
const MAX_EDITORS: usize = 200;

enum Editor {
    Input(InputEditor),
    Color(ColorEditor),
}

struct InputEditor {
    state: Entity<InputState>,
    ty: ValueType,
    /// 마지막으로 입력창에 넣은 모델 값.
    model: String,
    /// 그때 입력창에 실제로 들어간 글자. 사용자가 고치지 않았으면 확정하지 않는다.
    buffer: SharedString,
    /// 조합 중에 포커스를 잃어 확정을 미뤘다. 조합이 끝나며 오는 Change에서 확정한다.
    commit_after_compose: bool,
    _subscription: Subscription,
}

struct ColorEditor {
    state: Entity<ColorPickerState>,
    /// 마지막으로 선택기에 넣은 모델 값(표시 글자).
    model: String,
    /// 선택기가 열린 동안 고른 색. 선택기가 닫힐 때 확정한다.
    pending: Option<Hsla>,
    _subscriptions: Vec<Subscription>,
}

/// 보이는 행의 편집기 상태 모음.
#[derive(Default)]
pub struct Editors {
    map: HashMap<EditorKey, Editor>,
}

impl MainView {
    /// Editable 행의 편집기를 그린다.
    pub(super) fn render_editor(
        &mut self,
        file: &str,
        row: &Row,
        ty: ValueType,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key: EditorKey = (file.to_string(), row.path.clone());
        let display = display_value(token);
        let error = self
            .state
            .input_errors
            .get(&key)
            .cloned()
            .map(|e| div().text_xs().text_color(cx.theme().danger).child(e));
        match ty {
            ValueType::Bool => {
                let path = row.path.clone();
                let file = file.to_string();
                Checkbox::new(ElementId::Name(SharedString::from(format!(
                    "bool:{file}:{path}"
                ))))
                .checked(token == "true")
                .on_click(cx.listener(move |this, checked: &bool, window, cx| {
                    this.state
                        .set_value_at(&file, &path, NewValue::Bool(*checked));
                    this.after_change(window, cx);
                }))
                .into_any_element()
            }
            ValueType::Number { .. } | ValueType::Text => {
                if !is_single_line(&display) {
                    // 한 줄 입력창은 줄바꿈과 탭을 지우므로 여러 줄 값은 원문만 보인다.
                    return div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(cx.theme().muted_foreground)
                        .child(token.to_string())
                        .into_any_element();
                }
                let state = self.input_editor(&key, ty, &display, window, cx);
                v_flex()
                    .child(Input::new(&state).small())
                    .children(error)
                    .into_any_element()
            }
            ValueType::Color => {
                let state = self.color_editor(&key, &display, window, cx);
                v_flex()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(ColorPicker::new(&state).small())
                            .child(div().child(display)),
                    )
                    .children(error)
                    .into_any_element()
            }
            ValueType::Null | ValueType::Macro | ValueType::Container => div().into_any_element(),
        }
    }

    /// 입력창 상태를 꺼내거나 처음 보일 때 만든다. 모델 값이 바뀌었으면(되돌리기 등)
    /// 포커스가 없을 때 입력창을 모델 값으로 맞춘다.
    fn input_editor(
        &mut self,
        key: &EditorKey,
        ty: ValueType,
        display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(Editor::Input(ed)) = self.editors.map.get_mut(key) {
            if ed.model != display && !ed.state.focus_handle(cx).is_focused(window) {
                let value = display.to_string();
                ed.state.update(cx, |s, cx| s.set_value(value, window, cx));
                ed.model = display.to_string();
                ed.buffer = ed.state.read(cx).value();
            }
            return ed.state.clone();
        }
        let initial = display.to_string();
        let state = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let k = key.clone();
        let subscription = cx.subscribe_in(&state, window, move |this, state, ev, window, cx| {
            this.on_input_event(&k, ty, state, ev, window, cx)
        });
        let buffer = state.read(cx).value();
        self.editors.map.insert(
            key.clone(),
            Editor::Input(InputEditor {
                state: state.clone(),
                ty,
                model: display.to_string(),
                buffer,
                commit_after_compose: false,
                _subscription: subscription,
            }),
        );
        state
    }

    fn on_input_event(
        &mut self,
        key: &EditorKey,
        ty: ValueType,
        state: &Entity<InputState>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = match ev {
            InputEvent::Change => EditorEvent::Change,
            InputEvent::PressEnter { .. } => EditorEvent::Enter,
            InputEvent::Focus => EditorEvent::Focus,
            InputEvent::Blur => EditorEvent::Blur,
        };
        // 오류 문구는 다음 편집까지만 보인다.
        if kind == EditorEvent::Change && self.state.input_errors.remove(key).is_some() {
            cx.notify();
        }
        let Some(Editor::Input(ed)) = self.editors.map.get_mut(key) else {
            return;
        };
        let input = state.read(cx);
        let value = input.value();
        // 한국어 IME는 조합 중 Enter를 받으면 먼저 확정하고 Enter를 넘긴다(그 Enter는 일반 확정).
        // 조합 중 포커스 이탈은 건너뛰었다가, 조합이 끝나며 오는 Change에서 확정한다.
        let decision = commit_decision(
            kind,
            input.is_composing(),
            state.focus_handle(cx).is_focused(window),
            ed.commit_after_compose,
            ed.buffer != value,
        );
        ed.commit_after_compose = decision.pending;
        if !decision.commit {
            return;
        }
        self.state.commit_input_at(&key.0, &key.1, ty, &value);
        if !self.state.input_errors.contains_key(key) {
            self.show_model_value(key, state, window, cx);
        }
        self.after_change(window, cx);
    }

    /// 확정한 뒤 입력창에 모델 값을 다시 넣는다(예: `" 55 "` → `"55"`).
    fn show_model_value(
        &mut self,
        key: &EditorKey,
        state: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(display) = self.state.current_display(&key.0, &key.1) else {
            return;
        };
        let value = display.clone();
        state.update(cx, |s, cx| s.set_value(value, window, cx));
        let buffer = state.read(cx).value();
        if let Some(Editor::Input(ed)) = self.editors.map.get_mut(key) {
            ed.model = display;
            ed.buffer = buffer;
        }
    }

    /// 색상 선택기 상태를 꺼내거나 처음 보일 때 만든다. 모델 값이 바뀌었고 선택기가
    /// 닫혀 있으면 선택기를 모델 값으로 맞춘다.
    fn color_editor(
        &mut self,
        key: &EditorKey,
        display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ColorPickerState> {
        let model_color = color_rgb(display).map(|c| Hsla::from(rgb(c)));
        if let Some(Editor::Color(ed)) = self.editors.map.get_mut(key) {
            if ed.model != display && !ed.state.read(cx).is_open() {
                if let Some(color) = model_color {
                    ed.state.update(cx, |s, cx| s.set_value(color, window, cx));
                }
                ed.model = display.to_string();
            }
            return ed.state.clone();
        }
        let state = cx.new(|cx| {
            let st = ColorPickerState::new(window, cx);
            match model_color {
                Some(c) => st.default_value(c),
                None => st,
            }
        });
        let k = key.clone();
        let changed = cx.subscribe_in(
            &state,
            window,
            move |this, picker, ev: &ColorPickerEvent, window, cx| {
                let ColorPickerEvent::Change(Some(color)) = ev else {
                    return;
                };
                if picker.read(cx).is_open() {
                    // 슬라이더를 끄는 동안에는 모아 두었다가 닫힐 때 한 번만 확정한다.
                    if let Some(Editor::Color(ed)) = this.editors.map.get_mut(&k) {
                        ed.pending = Some(*color);
                    }
                } else {
                    this.commit_color(&k, *color, window, cx);
                }
            },
        );
        let k = key.clone();
        let closed = cx.observe_in(&state, window, move |this, picker, window, cx| {
            if picker.read(cx).is_open() {
                return;
            }
            let pending = match this.editors.map.get_mut(&k) {
                Some(Editor::Color(ed)) => ed.pending.take(),
                _ => None,
            };
            if let Some(color) = pending {
                this.commit_color(&k, color, window, cx);
            }
        });
        self.editors.map.insert(
            key.clone(),
            Editor::Color(ColorEditor {
                state: state.clone(),
                model: display.to_string(),
                pending: None,
                _subscriptions: vec![changed, closed],
            }),
        );
        state
    }

    /// 고른 색을 `RRGGBB`로 바꿔 확정한다. 접두사(`0x`/`#`)는 코어가 원래 표기대로 붙인다.
    fn commit_color(
        &mut self,
        key: &EditorKey,
        color: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = color.to_rgb();
        let hex = rgb_hex(c.r, c.g, c.b);
        self.state
            .commit_input_at(&key.0, &key.1, ValueType::Color, &hex);
        if let (Some(Editor::Color(ed)), Some(display)) = (
            self.editors.map.get_mut(key),
            self.state.current_display(&key.0, &key.1),
        ) {
            ed.model = display;
            ed.pending = None;
        }
        self.after_change(window, cx);
    }

    /// 포커스가 있는 입력창에 확정하지 않은 글자가 있으면 지금 확정한다. 변경 내역 대화상자를
    /// 열기 전에 불러, 미리보기가 입력 중이던 값까지 담게 한다. 조합 중이면 건드리지 않는다.
    pub(super) fn commit_focused_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.editors.map.iter().find_map(|(k, ed)| match ed {
            Editor::Input(i) if i.state.focus_handle(cx).is_focused(window) => {
                Some((k.clone(), i.ty, i.state.clone(), i.buffer.clone()))
            }
            _ => None,
        });
        let Some((key, ty, state, buffer)) = focused else {
            return;
        };
        let input = state.read(cx);
        if input.is_composing() {
            return;
        }
        let value = input.value();
        if value == buffer {
            return;
        }
        self.state.commit_input_at(&key.0, &key.1, ty, &value);
        if !self.state.input_errors.contains_key(&key) {
            self.show_model_value(&key, &state, window, cx);
        }
    }

    /// 세션 내용이 통째로 바뀌었을 때(다시 불러오기, 프로필 전환) 편집기 상태를 모두 버린다.
    pub(super) fn clear_editors(&mut self) {
        self.editors.map.clear();
    }

    /// 편집기가 너무 많아지면 지금 보이는 행과 포커스가 있는 입력창만 남긴다.
    pub(super) fn prune_editors(
        &mut self,
        file: &str,
        visible: &[Row],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.map.len() <= MAX_EDITORS {
            return;
        }
        let keep: HashSet<EditorKey> = visible
            .iter()
            .map(|r| (file.to_string(), r.path.clone()))
            .collect();
        self.editors.map.retain(|k, ed| {
            keep.contains(k)
                || match ed {
                    Editor::Input(i) => i.state.focus_handle(cx).is_focused(window),
                    Editor::Color(c) => c.state.read(cx).is_open() || c.pending.is_some(),
                }
        });
    }
}
