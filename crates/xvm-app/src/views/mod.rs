//! 앱 창의 GPUI 뷰. 상태와 규칙은 `xvm_app::app_state`에 있고, 여기서는 그리기와 입력 연결만 한다.

mod dialogs;
mod editors;
mod sidebar;
mod status;
mod tree_view;

use std::rc::Rc;
use std::time::Duration;

use crate::{apply_locale, apply_theme};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, Render, SharedString, Styled, Subscription, Task, UniformListScrollHandle,
    Window, actions, div, px,
};
use gpui_component::button::Button;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use gpui_component::notification::Notification;
use gpui_component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_component::{ActiveTheme, IndexPath, WindowExt, h_flex, v_flex};
use xvm_app::app_state::{
    AppState, CloseDecision, Dialog, EditorSnapshot, GateDecision, GateRequest,
};
use xvm_app::game::{SysinfoProbe, game_running};
use xvm_app::i18n::Lang;
use xvm_app::messages;
use xvm_app::prefs::ThemePref;
use xvm_app::tree_model::FileView;

/// 창 수준 단축키 문맥 이름.
const KEY_CONTEXT: &str = "XvmManager";
/// 게임 실행 여부를 다시 확인하는 간격.
const GAME_POLL_INTERVAL: Duration = Duration::from_secs(5);

actions!(
    xvm_manager,
    [Undo, Redo, ShowChanges, FocusSearch, CancelDialog]
);

type TextSelect = SelectState<SearchableVec<SharedString>>;

/// 창 수준 키 바인딩을 등록한다. IME 확정 뒤 오는 Enter/Esc와 겹치지 않도록 창 문맥에는
/// 둘을 묶지 않는다. Esc는 대화상자 문맥에서 취소로 쓴다. 여러 줄 편집 창도 이 문맥 안에
/// 있어 Esc로 취소된다.
/// IME 조합 중 Esc는 조합 취소와 함께 여러 줄 창까지 닫을 수 있다(닫혀도 값은 바뀌지 않는다).
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-z", Undo, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-y", Redo, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-s", ShowChanges, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CancelDialog, Some(dialogs::DIALOG_KEY_CONTEXT)),
    ]);
}

pub struct MainView {
    pub(crate) state: AppState,
    pub(crate) search: Entity<InputState>,
    profile_select: Entity<TextSelect>,
    language_select: Entity<TextSelect>,
    focus: FocusHandle,
    /// 대화상자 층의 포커스. 대화상자가 열려 있는 동안 Esc를 받는다.
    dialog_focus: FocusHandle,
    multiline_input: Option<(Entity<TextareaState>, Subscription)>,
    /// 마지막으로 반영한 `AppState::view_generation`. 바뀌면 편집기 상태를 버린다.
    seen_generation: u64,
    /// 닫기 확인에서 [저장하지 않고 닫기]를 눌렀다. 이때는 다시 묻지 않는다.
    close_confirmed: bool,
    /// 지난 `after_change` 때 대화상자가 열려 있었다. 닫히는 순간 막혔던 확정을 한다.
    dialog_was_open: bool,
    /// 마지막으로 창에 적용한 제목. 바뀔 때만 다시 적용한다.
    applied_title: String,
    /// 선택한 파일의 행. 상태가 바뀐 뒤(`tree_dirty`) 한 번만 다시 만든다.
    tree: Option<Rc<FileView>>,
    tree_dirty: bool,
    /// 지금 `tree`가 보이는 파일. 파일이 바뀌면 맨 위로 스크롤한다.
    shown_file: Option<String>,
    file_comment_expanded: bool,
    tree_scroll: UniformListScrollHandle,
    editors: editors::Editors,
    force_sync_inputs: bool,
    _subscriptions: Vec<Subscription>,
    _game_poll: Task<()>,
}

impl MainView {
    pub fn new(state: AppState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        apply_theme(state.theme, window, cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(state.cat().ui("search_placeholder"))
        });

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
        let language_select = cx.new(|cx| {
            let names = Lang::ALL.map(|lang| SharedString::from(lang.native_name()));
            SelectState::new(
                SearchableVec::new(names.to_vec()),
                Lang::ALL
                    .iter()
                    .position(|&lang| lang == state.lang)
                    .map(|index| IndexPath::default().row(index)),
                window,
                cx,
            )
            .searchable(false)
        });

        let subscriptions = vec![
            cx.subscribe_in(&search, window, Self::on_search_event),
            cx.subscribe_in(&profile_select, window, Self::on_profile_event),
            cx.subscribe_in(&language_select, window, Self::on_language_event),
            Self::intercept_color_escape(window, cx),
            cx.observe_window_appearance(window, |this, window, cx| {
                if this.state.theme == ThemePref::System {
                    apply_theme(this.state.theme, window, cx);
                }
            }),
        ];

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let dialog_focus = cx.focus_handle();

        // 창 닫기 요청을 가로채 저장하지 않은 변경이 있으면 확인 대화상자를 띄운다.
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |view, cx| view.on_should_close(window, cx))
                .unwrap_or(true)
        });

        let game_poll = if state.session.is_some() {
            Self::spawn_game_poll(cx)
        } else {
            Task::ready(())
        };

        Self {
            applied_title: state.title(),
            seen_generation: state.view_generation,
            state,
            search,
            profile_select,
            language_select,
            focus,
            dialog_focus,
            multiline_input: None,
            close_confirmed: false,
            dialog_was_open: false,
            tree: None,
            tree_dirty: true,
            shown_file: None,
            file_comment_expanded: false,
            tree_scroll: UniformListScrollHandle::new(),
            editors: editors::Editors::default(),
            force_sync_inputs: false,
            _subscriptions: subscriptions,
            _game_poll: game_poll,
        }
    }

    /// 상태가 바뀐 뒤 공통 처리: 세션이 통째로 바뀌었으면 편집기와 프로필 선택을 맞추고,
    /// 대화상자 포커스를 맞추고, 알림을 한 번 띄우고, 제목을 맞추고, 다시 그린다.
    pub(crate) fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_dirty = true;
        if self.state.view_generation != self.seen_generation {
            self.seen_generation = self.state.view_generation;
            self.clear_editors();
            self.tree = None;
            self.shown_file = None;
            self.sync_profile_select(window, cx);
        }
        let dialog_open = self.state.dialog.is_some();
        if self.dialog_was_open && !dialog_open {
            self.commit_deferred(window, cx);
        }
        self.dialog_was_open = dialog_open;
        self.sync_dialog_focus(window, cx);
        if !matches!(self.state.dialog, Some(Dialog::MultiLine { .. })) {
            self.multiline_input = None;
        }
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

    /// 대화상자가 열리면 대화상자 층에 포커스를 주어 Esc를 받고, 닫히면 창 루트로 돌려준다.
    fn sync_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.dialog.is_some() {
            if !self.dialog_focus.contains_focused(window, cx) {
                window.focus(&self.dialog_focus, cx);
            }
        } else if self.dialog_focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    /// 프로필 목록과 선택을 세션의 현재 프로필에 맞춘다.
    fn sync_profile_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<SharedString> = self
            .state
            .profiles
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        let current = self
            .state
            .session
            .as_ref()
            .map(|s| SharedString::from(s.profile().to_string()));
        self.profile_select.update(cx, |s, cx| {
            s.set_items(SearchableVec::new(items), window, cx);
            if let Some(current) = current {
                s.set_selected_value(&current, window, cx);
            }
        });
    }

    /// 대화상자를 열거나 창을 닫기 직전의 관문. 포커스된 입력과 열린 색상 선택기를 먼저
    /// 확정하고 `gate`로 판단한다. 조합 중이면 알림을 넣는다(화면 갱신은 부른 쪽이 한다).
    fn gate_editors(
        &mut self,
        req: GateRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (GateDecision, EditorSnapshot) {
        let snap = self.commit_before_dialog(window, cx);
        let decision = self.state.gate_request(req, snap);
        (decision, snap)
    }

    /// 창 닫기 요청. `true`면 닫는다. 변경이나 반영하지 않은 입력이 남아 있으면 확인
    /// 대화상자를 띄우고 막는다. 조합 중이거나 여러 줄 편집 창이 열려 있으면 알림만 띄우고 막는다.
    fn on_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_confirmed {
            return true;
        }
        let (decision, snap) = self.gate_editors(GateRequest::Close, window, cx);
        let close = match decision {
            GateDecision::CloseNow => true,
            GateDecision::AskConfirm => {
                let uncommitted = snap.uncommitted || !snap.commit_ok;
                self.state.request_close(uncommitted) == CloseDecision::CloseNow
            }
            _ => false,
        };
        if !close {
            self.after_change(window, cx);
        }
        close
    }

    /// 변경 내역 대화상자를 연다. 입력 중이던 값을 먼저 확정해 미리보기에 담는다.
    /// 조합 중이거나 입력 형식이 틀리면 열지 않는다.
    pub(crate) fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.dialog.is_none()
            && self.gate_editors(GateRequest::OpenDialog, window, cx).0 == GateDecision::OpenDialog
        {
            self.state.open_diff_preview();
        }
        self.after_change(window, cx);
    }

    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.dialog.is_none() {
            let snapshot = self.commit_before_dialog(window, cx);
            self.state.request_settings(snapshot);
        }
        self.after_change(window, cx);
    }

    fn on_language_event(
        &mut self,
        _: &Entity<TextSelect>,
        event: &SelectEvent<SearchableVec<SharedString>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.dialog != Some(Dialog::Settings) {
            return;
        }
        let SelectEvent::Confirm(Some(name)) = event else {
            return;
        };
        let Some(lang) = Lang::ALL
            .into_iter()
            .find(|lang| lang.native_name() == name.as_ref())
        else {
            return;
        };
        self.state.set_language(lang);
        apply_locale(lang);
        self.search.update(cx, |input, cx| {
            input.set_placeholder(self.state.cat().ui("search_placeholder"), window, cx);
        });
        self.after_change(window, cx);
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
        select: &Entity<TextSelect>,
        event: &SelectEvent<SearchableVec<SharedString>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SelectEvent::Confirm(Some(name)) = event else {
            return;
        };
        if self.state.dialog.is_none() {
            let snapshot = self.commit_before_dialog(window, cx);
            self.state.request_profile_switch(name, snapshot);
        }
        // 실제 전환은 대화상자에서 확인한 뒤에 한다. 그 전까지 선택은 현재 프로필로 되돌린다.
        if let Some(current) = self.state.session.as_ref().map(|s| s.profile().to_string()) {
            select.update(cx, |s, cx| {
                s.set_selected_value(&SharedString::from(current), window, cx)
            });
        }
        self.after_change(window, cx);
    }

    fn on_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.undo(window, cx);
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.force_sync_inputs |= self.state.undo();
        self.after_change(window, cx);
    }

    fn on_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.redo(window, cx);
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.force_sync_inputs |= self.state.redo();
        self.after_change(window, cx);
    }

    fn on_show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.show_changes(window, cx);
    }

    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.dialog.is_some() {
            return;
        }
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn render_error(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme();
        // 언어를 바꾸면 본문도 바뀌도록 그릴 때마다 만든다.
        let message = self.state.open_error_message().unwrap_or_default();
        v_flex()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_cancel_dialog))
            .relative()
            .size_full()
            .gap_3()
            .p_6()
            .child(
                div()
                    .text_lg()
                    .text_color(theme.danger)
                    .child(self.state.cat().ui("open_failed_title")),
            )
            .child(div().child(message))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(messages::config_file_line(
                        self.state.cat(),
                        &self.state.paths.config_file,
                    )),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(self.state.cat().ui("nothing_written")),
            )
            .child(h_flex().child(self.settings_button(cx)))
            .children(self.render_dialog(cx))
            .into_any_element()
    }

    fn settings_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("open-settings")
            .label(self.state.cat().ui("button_settings"))
            .on_click(cx.listener(|this, _, window, cx| this.show_settings(window, cx)))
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
            .child(div().child(self.state.cat().ui("profile_label")))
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
        top.child(div().flex_1()).child(self.settings_button(cx))
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state.session.is_none() {
            return self.render_error(cx);
        }
        if self.force_sync_inputs {
            // 조합 중이던 입력창은 조합이 끝난 뒤 렌더에서 다시 맞춘다.
            self.force_sync_inputs = self.sync_inputs_after_history(window, cx);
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
            .on_action(cx.listener(Self::on_cancel_dialog))
            .relative()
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
            .children(self.render_dialog(cx))
            .into_any_element()
    }
}
