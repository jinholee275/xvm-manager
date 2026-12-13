//! 값 편집기: 체크박스, 입력창, 문자열 드롭다운, 색상 선택기.
//!
//! 편집기 상태는 보이는 행에서 처음 그릴 때 만들고 (파일, 경로)로 보관한다.
//! 입력창은 IME 조합이 끝난 뒤의 Enter나 포커스 이탈에서 확정하고, 확정한 모델 값을 표시한다.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, AppContext, Context, ElementId, Entity, Focusable, Hsla, IntoElement,
    ParentElement, SharedString, Styled, Subscription, Window, div, rgb,
};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::{ActiveTheme, Disableable, IndexPath, Sizable, h_flex, v_flex};
use xc_core::{NewValue, NodePath, ValueType};
use xvm_app::app_state::{CommitOutcome, EditorSnapshot};
use xvm_app::choices::choice_items;
use xvm_app::input_rules::{EditorEvent, commit_decision};
use xvm_app::row_text::{
    color_rgb, display_value, is_single_line, multiline_editable, multiline_first_line, rgb_hex,
};
use xvm_app::tree_model::Row;

use super::MainView;

/// (파일, 경로)
pub type EditorKey = (String, NodePath);

/// 편집기 상태를 이보다 많이 들고 있으면 지금 보이지 않는 것부터 버린다.
const MAX_EDITORS: usize = 200;

enum Editor {
    Input(InputEditor),
    Color(ColorEditor),
    Choice(ChoiceEditor),
}

type ChoiceSelect = SelectState<SearchableVec<SelectChoice>>;

#[derive(Clone)]
struct SelectChoice {
    value: String,
    title: SharedString,
}

impl SearchableListItem for SelectChoice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

struct ChoiceEditor {
    state: Entity<ChoiceSelect>,
    model: String,
    unknown_label: &'static str,
    _subscription: Subscription,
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
    /// 대화상자가 열려 있어 확정이 막혔다. 입력창 글자는 그대로 두고 대화상자가 닫히면 확정한다.
    deferred: bool,
    _subscription: Subscription,
}

pub(crate) fn should_sync_input(
    model_changed: bool,
    focused: bool,
    composing: bool,
    force: bool,
) -> bool {
    model_changed && !composing && (!focused || force)
}

/// 조합 중이라 모델 값으로 맞추지 못한 입력창이 있으면 강제 동기화를 다음 렌더로 미룬다.
pub(crate) fn keep_force_sync(model_changed: bool, composing: bool) -> bool {
    model_changed && composing
}

impl InputEditor {
    /// 모델 값으로 맞춘다. 조합 중이라 맞추지 못했으면 true를 돌려준다.
    fn sync_model(
        &mut self,
        display: &str,
        force: bool,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> bool {
        let model_changed = self.model != display;
        let composing = self.state.read(cx).is_composing();
        if should_sync_input(
            model_changed,
            self.state.focus_handle(cx).is_focused(window),
            composing,
            force,
        ) {
            let value = display.to_string();
            self.state
                .update(cx, |s, cx| s.set_value(value, window, cx));
            self.model = display.to_string();
            self.buffer = self.state.read(cx).value();
        }
        keep_force_sync(model_changed, composing)
    }
}

struct ColorEditor {
    state: Entity<ColorPickerState>,
    /// 마지막으로 선택기에 넣은 모델 값(표시 글자).
    model: String,
    /// 선택기가 열린 동안 고른 색. 선택기가 닫힐 때 확정한다.
    pending: Option<Hsla>,
    /// 대화상자가 열려 있어 `pending` 확정이 막혔다. 대화상자가 닫히면 확정한다.
    deferred: bool,
    _subscriptions: Vec<Subscription>,
}

/// 보이는 행의 편집기 상태 모음.
#[derive(Default)]
pub struct Editors {
    map: HashMap<EditorKey, Editor>,
}

impl MainView {
    /// 가상 목록이 행을 측정하기 전에 이미 만들어진 입력창을 한 번 맞춘다.
    /// 조합 중이라 맞추지 못한 입력창이 남았으면 true를 돌려준다.
    pub(super) fn sync_inputs_after_history(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut pending = false;
        for ((file, path), editor) in &mut self.editors.map {
            if let Editor::Input(input) = editor
                && let Some(display) = self.state.current_display(file, path)
            {
                pending |= input.sync_model(&display, true, window, cx);
            }
        }
        pending
    }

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
        let cat = self.state.cat();
        let error = self.state.input_errors.get(&key).cloned().map(|error| {
            div()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(error.message(cat))
        });
        if let Some(values) = row.choices.filter(|_| is_single_line(&display)) {
            // 대화상자에 막혀 보류한 선택이 있으면 그 값을 보인다.
            let shown = self
                .state
                .choice_display(&key.0, &key.1)
                .unwrap_or_else(|| display.clone());
            let state = self.choice_editor(&key, values, &display, &shown, window, cx);
            return Select::new(&state)
                .small()
                .w_full()
                .accessibility_label(row.label.clone())
                .disabled(self.state.dialog.is_some())
                .into_any_element();
        }
        match ty {
            ValueType::Bool => {
                let path = row.path.clone();
                let file = file.to_string();
                Checkbox::new(ElementId::Name(SharedString::from(format!(
                    "bool:{file}:{path}"
                ))))
                .checked(token == "true")
                .on_click(cx.listener(move |this, checked: &bool, window, cx| {
                    let _ = this
                        .state
                        .set_value_at(&file, &path, NewValue::Bool(*checked));
                    this.after_change(window, cx);
                }))
                .into_any_element()
            }
            ValueType::Number { .. } | ValueType::Text => {
                if !is_single_line(&display) {
                    let action = if ty == ValueType::Text && multiline_editable(&display) {
                        Button::new(ElementId::Name(SharedString::from(format!(
                            "multiline:{file}:{}",
                            row.path
                        ))))
                        .small()
                        .label(cat.ui("button_edit_multiline"))
                        .disabled(self.state.dialog.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_multiline(&key.0, &key.1, window, cx);
                        }))
                        .into_any_element()
                    } else {
                        div()
                            .flex_none()
                            .text_xs()
                            .child(cat.ui("multiline_cr_readonly"))
                            .into_any_element()
                    };
                    return h_flex()
                        .w_full()
                        .gap_2()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(multiline_first_line(token)),
                        )
                        .child(action)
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
                            .child(
                                div()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .rounded_md()
                                    .child(ColorPicker::new(&state).small()),
                            )
                            .child(div().child(display)),
                    )
                    .children(error)
                    .into_any_element()
            }
            ValueType::Null | ValueType::Macro | ValueType::Container => div().into_any_element(),
        }
    }

    fn choice_editor(
        &mut self,
        key: &EditorKey,
        values: &[String],
        display: &str,
        shown: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChoiceSelect> {
        let unknown_label = self.state.cat().ui("choice_not_in_list");
        let items = || {
            SearchableVec::new(
                choice_items(values, display)
                    .into_iter()
                    .map(|item| {
                        let title = if item.unknown {
                            format!("{} {}", item.value, unknown_label).into()
                        } else {
                            SharedString::from(item.value.clone())
                        };
                        SelectChoice {
                            value: item.value,
                            title,
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        };
        if let Some(Editor::Choice(ed)) = self.editors.map.get_mut(key) {
            if ed.model != display || ed.unknown_label != unknown_label {
                ed.state.update(cx, |state, cx| {
                    state.set_items(items(), window, cx);
                    state.set_selected_value(&shown.to_string(), window, cx);
                });
                ed.model = display.to_string();
                ed.unknown_label = unknown_label;
            } else if ed
                .state
                .read(cx)
                .selected_value()
                .is_some_and(|value| value != shown)
            {
                ed.state.update(cx, |state, cx| {
                    state.set_selected_value(&shown.to_string(), window, cx);
                });
            }
            return ed.state.clone();
        }

        let index = values.iter().position(|value| value == shown).unwrap_or(0);
        let state = cx
            .new(|cx| SelectState::new(items(), Some(IndexPath::default().row(index)), window, cx));
        let k = key.clone();
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, _, event: &SelectEvent<SearchableVec<SelectChoice>>, window, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.commit_choice(&k, value);
                    this.after_change(window, cx);
                }
            },
        );
        self.editors.map.insert(
            key.clone(),
            Editor::Choice(ChoiceEditor {
                state: state.clone(),
                model: display.to_string(),
                unknown_label,
                _subscription: subscription,
            }),
        );
        state
    }

    /// 드롭다운 선택을 확정한다. 대화상자에 막히면 `AppState`가 보류해 두고 보인다.
    fn commit_choice(&mut self, key: &EditorKey, value: &str) {
        self.state.commit_choice_at(&key.0, &key.1, value);
    }

    /// 입력창 상태를 꺼내거나 처음 보일 때 만든다.
    fn input_editor(
        &mut self,
        key: &EditorKey,
        ty: ValueType,
        display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(Editor::Input(ed)) = self.editors.map.get_mut(key) {
            let _ = ed.sync_model(display, false, window, cx);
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
                deferred: false,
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
        let outcome = self.state.commit_input_at(&key.0, &key.1, ty, &value);
        self.after_input_commit(key, state, outcome, window, cx);
        self.after_change(window, cx);
    }

    /// 확정 결과에 따라 입력창을 맞춘다. 형식이 틀렸거나 대화상자에 막혔으면 사용자가 친 글자를
    /// 그대로 둔다(막힌 것은 대화상자가 닫힌 뒤 `commit_deferred`가 확정한다).
    fn after_input_commit(
        &mut self,
        key: &EditorKey,
        state: &Entity<InputState>,
        outcome: CommitOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommitOutcome::Invalid => {}
            CommitOutcome::Blocked => {
                if let Some(Editor::Input(ed)) = self.editors.map.get_mut(key) {
                    ed.deferred = true;
                }
            }
            CommitOutcome::Unchanged | CommitOutcome::Applied | CommitOutcome::Failed => {
                self.show_model_value(key, state, window, cx);
            }
        }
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
            ed.deferred = false;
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
                deferred: false,
                _subscriptions: vec![changed, closed],
            }),
        );
        state
    }

    /// GPUI가 일반 팝업 닫기 동작을 처리하기 전에 색상 선택기의 Esc를 받는다.
    pub(super) fn intercept_color_escape(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let view = cx.entity().downgrade();
        let window_id = window.window_handle().window_id();
        cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key != "escape"
                || event.keystroke.modifiers.modified()
                || window.window_handle().window_id() != window_id
            {
                return;
            }
            let _ = view.update(cx, |this, cx| {
                if this.cancel_open_color(window, cx) {
                    cx.stop_propagation();
                }
            });
        })
    }

    fn cancel_open_color(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.dialog.is_some() {
            return false;
        }
        let Some(editor) = self
            .editors
            .map
            .values_mut()
            .find_map(|editor| match editor {
                Editor::Color(color) if color.state.read(cx).is_open() => Some(color),
                _ => None,
            })
        else {
            return false;
        };
        editor.pending = None;
        editor.deferred = false;
        let model_color = color_rgb(&editor.model).map(|rgb_value| Hsla::from(rgb(rgb_value)));
        editor.state.update(cx, |state, cx| {
            if let Some(color) = model_color {
                state.set_value(color, window, cx);
            } else {
                state.clear_value(window, cx);
            }
            state.set_open(false, cx);
        });
        editor.state.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    /// 고른 색을 `RRGGBB`로 바꿔 확정한다. 접두사(`0x`/`#`)는 코어가 원래 표기대로 붙인다.
    fn commit_color(
        &mut self,
        key: &EditorKey,
        color: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_color_value(key, color);
        self.after_change(window, cx);
    }

    /// `commit_color`에서 화면 갱신을 뺀 부분. 대화상자에 막히면 고른 색을 버리지 않고
    /// 모아 두었다가 대화상자가 닫힌 뒤 확정한다.
    fn commit_color_value(&mut self, key: &EditorKey, color: Hsla) -> CommitOutcome {
        let c = color.to_rgb();
        let hex = rgb_hex(c.r, c.g, c.b);
        let outcome = self
            .state
            .commit_input_at(&key.0, &key.1, ValueType::Color, &hex);
        let display = self.state.current_display(&key.0, &key.1);
        if let Some(Editor::Color(ed)) = self.editors.map.get_mut(key) {
            if outcome == CommitOutcome::Blocked {
                ed.pending = Some(color);
                ed.deferred = true;
            } else {
                if let Some(display) = display {
                    ed.model = display;
                }
                ed.pending = None;
                ed.deferred = false;
            }
        }
        outcome
    }

    /// 대화상자나 창 상태를 바꾸기 전에 보류한 입력과 색을 확정한다. 조합 중인 입력은
    /// 건드리지 않고, 확정 후의 편집기 상태를 돌려준다.
    pub(super) fn commit_before_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EditorSnapshot {
        let mut composing = false;
        let mut commit_ok = true;

        let inputs: Vec<_> = self
            .editors
            .map
            .iter()
            .filter_map(|(k, ed)| match ed {
                Editor::Input(i) => {
                    let input = i.state.read(cx);
                    let needs_commit = i.deferred || input.value() != i.buffer;
                    let focused = i.state.focus_handle(cx).is_focused(window);
                    (needs_commit || focused)
                        .then(|| (k.clone(), i.ty, i.state.clone(), needs_commit))
                }
                _ => None,
            })
            .collect();
        for (key, ty, state, needs_commit) in inputs {
            let input = state.read(cx);
            let value = input.value();
            if input.is_composing() {
                composing = true;
            } else if needs_commit {
                let outcome = self.state.commit_input_at(&key.0, &key.1, ty, &value);
                commit_ok &= outcome.ok();
                self.after_input_commit(&key, &state, outcome, window, cx);
            }
        }

        let pending_colors: Vec<(EditorKey, Hsla)> = self
            .editors
            .map
            .iter()
            .filter_map(|(k, ed)| match ed {
                Editor::Color(c) => c.pending.map(|p| (k.clone(), p)),
                _ => None,
            })
            .collect();
        for (key, color) in pending_colors {
            commit_ok &= self.commit_color_value(&key, color).ok();
        }
        // 대화상자에 막혀 보류한 드롭다운 선택도 확정한다.
        commit_ok &= self.state.commit_deferred_choices();

        EditorSnapshot {
            composing,
            commit_ok,
            uncommitted: self.has_uncommitted(cx),
        }
    }

    /// 모델에 아직 반영하지 않은 입력(사용자가 고친 글자, 고른 값, 막힌 확정)이 남아 있으면 true.
    pub(super) fn has_uncommitted(&self, cx: &Context<Self>) -> bool {
        self.state.has_deferred_choices()
            || self.editors.map.values().any(|ed| match ed {
                Editor::Input(i) => i.deferred || i.state.read(cx).value() != i.buffer,
                Editor::Color(c) => c.deferred || c.pending.is_some(),
                Editor::Choice(_) => false,
            })
    }

    /// 대화상자가 닫힌 뒤 막혔던 값 확정을 처리한다. 화면 갱신은 부른 쪽이 한다.
    pub(super) fn commit_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inputs: Vec<(EditorKey, ValueType, Entity<InputState>)> = self
            .editors
            .map
            .iter()
            .filter_map(|(k, ed)| match ed {
                Editor::Input(i) if i.deferred => Some((k.clone(), i.ty, i.state.clone())),
                _ => None,
            })
            .collect();
        for (key, ty, state) in inputs {
            let value = state.read(cx).value();
            let outcome = self.state.commit_input_at(&key.0, &key.1, ty, &value);
            if outcome != CommitOutcome::Blocked
                && let Some(Editor::Input(ed)) = self.editors.map.get_mut(&key)
            {
                ed.deferred = false;
            }
            self.after_input_commit(&key, &state, outcome, window, cx);
        }
        let colors: Vec<(EditorKey, Hsla)> = self
            .editors
            .map
            .iter()
            .filter_map(|(k, ed)| match ed {
                Editor::Color(c) if c.deferred => c.pending.map(|p| (k.clone(), p)),
                _ => None,
            })
            .collect();
        for (key, color) in colors {
            self.commit_color_value(&key, color);
        }
        self.state.commit_deferred_choices();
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
                    Editor::Input(i) => i.deferred || i.state.focus_handle(cx).is_focused(window),
                    Editor::Color(c) => {
                        c.state.read(cx).is_open() || c.pending.is_some() || c.deferred
                    }
                    Editor::Choice(c) => c.state.focus_handle(cx).contains_focused(window, cx),
                }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::should_sync_input;

    #[test]
    fn force_sync_when_focused() {
        assert!(should_sync_input(true, true, false, true));
    }

    #[test]
    fn force_sync_kept_while_composing_changed_input() {
        assert!(super::keep_force_sync(true, true));
        assert!(!super::keep_force_sync(true, false));
        assert!(!super::keep_force_sync(false, true));
    }

    #[test]
    fn force_sync_skips_composing() {
        assert!(!should_sync_input(true, true, true, true));
    }

    #[test]
    fn no_sync_when_focused_without_force() {
        assert!(!should_sync_input(true, true, false, false));
    }
}
