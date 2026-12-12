//! GPUI 한국어 IME 스파이크.
//!
//! 실행: `cargo run -p xvm-app --example ime_spike`
//!
//! 사람이 Microsoft 한국어 IME로 다음을 확인하려는 창이다(파일은 열지 않는다).
//! - 텍스트 입력의 조합 표시, 조합 확정, 자모 단위 백스페이스
//! - Enter 또는 포커스 이탈로 값 확정(조합 중에는 확정하지 않는다)
//! - 창 수준 Enter/Esc 단축키가 조합 중 키 입력을 가로채지 않는지
//! - 체크박스, 색상 선택기, 10,000행 가상 리스트

use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Render, ScrollStrategy, SharedString, Styled, Subscription, TaskExt, TitlebarOptions,
    UniformListScrollHandle, Window, WindowOptions, actions, div, px, uniform_list,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Root, Theme};

/// 창 수준 단축키가 걸리는 키 문맥 이름.
const KEY_CONTEXT: &str = "ImeSpike";
/// 가상 리스트의 행 수.
const ROW_COUNT: usize = 10_000;

actions!(ime_spike, [WindowEnter, WindowEscape, JumpToMiddle]);

struct ImeSpike {
    input: Entity<InputState>,
    color: Entity<ColorPickerState>,
    committed: SharedString,
    shortcut_log: SharedString,
    checked: bool,
    color_text: SharedString,
    list_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl ImeSpike {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("여기에 한글을 입력"));
        let color = cx.new(|cx| ColorPickerState::new(window, cx));

        let subscriptions = vec![
            cx.subscribe_in(&input, window, Self::on_input_event),
            cx.subscribe_in(&color, window, Self::on_color_event),
        ];

        Self {
            input,
            color,
            committed: SharedString::default(),
            shortcut_log: SharedString::from("(아직 없음)"),
            checked: false,
            color_text: SharedString::from("(선택 안 함)"),
            list_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_input_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // 확정은 Enter 또는 포커스 이탈. 조합 중이면 확정하지 않는다.
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                let input = state.read(cx);
                if !input.is_composing() {
                    self.committed = input.value();
                    cx.notify();
                }
            }
            InputEvent::Change | InputEvent::Focus => {}
        }
    }

    fn on_color_event(
        &mut self,
        _state: &Entity<ColorPickerState>,
        event: &ColorPickerEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ColorPickerEvent::Change(color) = event;
        self.color_text = match color {
            Some(color) => SharedString::from(format!("{color:?}")),
            None => SharedString::from("(선택 안 함)"),
        };
        cx.notify();
    }

    fn on_window_enter(&mut self, _: &WindowEnter, _: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_log = SharedString::from("단축키 실행: Enter");
        cx.notify();
    }

    fn on_window_escape(&mut self, _: &WindowEscape, _: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_log = SharedString::from("단축키 실행: Esc");
        cx.notify();
    }

    fn on_jump_to_middle(&mut self, _: &JumpToMiddle, _: &mut Window, cx: &mut Context<Self>) {
        self.list_scroll
            .scroll_to_item(ROW_COUNT / 2, ScrollStrategy::Top);
        cx.notify();
    }
}

impl Render for ImeSpike {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;

        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::on_window_enter))
            .on_action(cx.listener(Self::on_window_escape))
            .on_action(cx.listener(Self::on_jump_to_middle))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(div().text_lg().child("XVM IME 스파이크"))
            .child(Input::new(&self.input))
            .child(div().child(format!("확정된 값: {}", self.committed)))
            .child(div().child(format!("단축키: {}", self.shortcut_log)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(
                        Checkbox::new("spike-checkbox")
                            .label("체크박스")
                            .checked(self.checked)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.checked = *checked;
                                cx.notify();
                            })),
                    )
                    .child(div().child(format!("체크 상태: {}", self.checked)))
                    .child(ColorPicker::new(&self.color).label("색상"))
                    .child(div().child(format!("색상: {}", self.color_text))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Ctrl+G: 리스트 가운데(행 5000)로 이동"),
            )
            .child(
                uniform_list("spike-rows", ROW_COUNT, |range, _window, _cx| {
                    range
                        .map(|i| div().h(px(24.)).px_2().child(format!("행 {i} — 한글 설명")))
                        .collect()
                })
                .track_scroll(&self.list_scroll)
                .flex_1()
                .border_1()
                .border_color(border),
            )
    }
}

fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);
            Theme::update(cx, |theme| {
                theme.font_family = SharedString::from("Malgun Gothic");
            });
            cx.bind_keys([
                KeyBinding::new("enter", WindowEnter, Some(KEY_CONTEXT)),
                KeyBinding::new("escape", WindowEscape, Some(KEY_CONTEXT)),
                KeyBinding::new("ctrl-g", JumpToMiddle, Some(KEY_CONTEXT)),
            ]);

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("XVM IME 스파이크")),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                let view = cx.new(|cx| ImeSpike::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
