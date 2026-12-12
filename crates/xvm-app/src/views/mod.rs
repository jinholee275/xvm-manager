//! 앱 창의 GPUI 뷰. 상태와 규칙은 `xvm_app::app_state`에 있고, 여기서는 그리기와 입력 연결만 한다.

mod editors;
mod sidebar;
mod status;
mod tree_view;

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Render, SharedString, Styled, Subscription, Task, UniformListScrollHandle,
    Window, actions, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::notification::Notification;
use gpui_component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_component::{ActiveTheme, IndexPath, WindowExt, h_flex, v_flex};
use xvm_app::app_state::AppState;
use xvm_app::game::{SysinfoProbe, game_running};
use xvm_app::messages;
use xvm_app::tree_model::FileView;

/// 창 수준 단축키 문맥 이름.
const KEY_CONTEXT: &str = "XvmManager";
/// 게임 실행 여부를 다시 확인하는 간격.
const GAME_POLL_INTERVAL: Duration = Duration::from_secs(5);

actions!(xvm_manager, [Undo, Redo, ShowChanges, FocusSearch]);

type ProfileSelect = SelectState<SearchableVec<SharedString>>;

/// 창 수준 키 바인딩을 등록한다. IME 확정 뒤 오는 Enter/Esc와 겹치지 않도록 둘은 묶지 않는다.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-y", Redo, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-s", ShowChanges, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(KEY_CONTEXT)),
    ]);
}

pub struct MainView {
    pub(crate) state: AppState,
    pub(crate) search: Entity<InputState>,
    profile_select: Entity<ProfileSelect>,
    focus: FocusHandle,
    /// 마지막으로 창에 적용한 제목. 바뀔 때만 다시 적용한다.
    applied_title: String,
    /// 선택한 파일의 행. 상태가 바뀐 뒤(`tree_dirty`) 한 번만 다시 만든다.
    tree: Option<Rc<FileView>>,
    tree_dirty: bool,
    /// 지금 `tree`가 보이는 파일. 파일이 바뀌면 맨 위로 스크롤한다.
    shown_file: Option<String>,
    tree_scroll: UniformListScrollHandle,
    editors: editors::Editors,
    _subscriptions: Vec<Subscription>,
    _game_poll: Task<()>,
}

impl MainView {
    pub fn new(state: AppState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(messages::SEARCH_PLACEHOLDER));

        let profiles: Vec<SharedString> = state
            .profiles
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        let current = state
            .session
            .as_ref()
            .and_then(|s| profiles.iter().position(|p| p.as_ref() == s.profile()));
        let profile_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(profiles),
                current.map(|i| IndexPath::default().row(i)),
                window,
                cx,
            )
        });

        let subscriptions = vec![
            cx.subscribe_in(&search, window, Self::on_search_event),
            cx.subscribe_in(&profile_select, window, Self::on_profile_event),
        ];

        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        let game_poll = if state.session.is_some() {
            Self::spawn_game_poll(cx)
        } else {
            Task::ready(())
        };

        Self {
            applied_title: state.title(),
            state,
            search,
            profile_select,
            focus,
            tree: None,
            tree_dirty: true,
            shown_file: None,
            tree_scroll: UniformListScrollHandle::new(),
            editors: editors::Editors::default(),
            _subscriptions: subscriptions,
            _game_poll: game_poll,
        }
    }

    /// 상태가 바뀐 뒤 공통 처리: 알림을 한 번 띄우고, 제목을 맞추고, 다시 그린다.
    pub(crate) fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_dirty = true;
        if let Some(msg) = self.state.take_toast() {
            window.push_notification(Notification::warning(msg), cx);
        }
        let title = self.state.title();
        if title != self.applied_title {
            window.set_window_title(&title);
            self.applied_title = title;
        }
        cx.notify();
    }

    /// 프로세스 목록 읽기는 백그라운드 실행기에서 하고, 결과만 UI 스레드에서 반영한다.
    fn spawn_game_poll(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut probe = SysinfoProbe::new();
            loop {
                let (returned, running) = cx
                    .background_executor()
                    .spawn(async move {
                        let running = game_running(&mut probe);
                        (probe, running)
                    })
                    .await;
                probe = returned;
                let updated = this.update(cx, |view, cx| {
                    if view.state.game_running != running {
                        view.state.game_running = running;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
                cx.background_executor().timer(GAME_POLL_INTERVAL).await;
            }
        })
    }

    fn on_search_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::Change = event {
            self.state.filter = state.read(cx).value().to_string();
            self.tree_dirty = true;
            cx.notify();
        }
    }

    fn on_profile_event(
        &mut self,
        select: &Entity<ProfileSelect>,
        event: &SelectEvent<SearchableVec<SharedString>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SelectEvent::Confirm(Some(name)) = event else {
            return;
        };
        self.state.request_profile_switch(name);
        // 실제 전환은 대화상자에서 확인한 뒤에 한다. 그 전까지 선택은 현재 프로필로 되돌린다.
        if let Some(current) = self.state.session.as_ref().map(|s| s.profile().to_string()) {
            select.update(cx, |s, cx| {
                s.set_selected_value(&SharedString::from(current), window, cx)
            });
        }
        self.after_change(window, cx);
    }

    fn on_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.state.undo();
        self.after_change(window, cx);
    }

    fn on_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.state.redo();
        self.after_change(window, cx);
    }

    fn on_show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.state.open_diff_preview();
        self.after_change(window, cx);
    }

    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn render_error(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        let message = self.state.open_error.clone().unwrap_or_default();
        v_flex()
            .size_full()
            .gap_3()
            .p_6()
            .child(
                div()
                    .text_lg()
                    .text_color(theme.danger)
                    .child(messages::OPEN_FAILED_TITLE),
            )
            .child(div().child(message))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(messages::config_file_line(&self.state.paths.config_file)),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(messages::NOTHING_WRITTEN),
            )
            .into_any_element()
    }

    fn render_top(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut top = h_flex()
            .w_full()
            .gap_3()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().child(messages::PROFILE_LABEL))
            .child(div().w(px(200.)).child(Select::new(&self.profile_select)));
        if let Some(banner) = self.state.banner() {
            top = top.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(theme.warning)
                    .text_color(theme.warning_foreground)
                    .child(banner),
            );
        }
        top
    }
}

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.session.is_none() {
            return self.render_error(cx);
        }
        self.refresh_tree();
        let tree = self.render_tree(cx);
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_show_changes))
            .on_action(cx.listener(Self::on_focus_search))
            .size_full()
            .child(self.render_top(cx))
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(sidebar::render(self, cx))
                    .child(tree),
            )
            .child(status::render(self, cx))
            .into_any_element()
    }
}
