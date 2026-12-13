//! 앱 화면 상태. GPUI에 의존하지 않으므로 화면 없이 테스트한다.
//!
//! GPUI 뷰(`main.rs`, `views/`)는 이 상태를 감싸서 그리기만 한다. 대화상자(`Dialog`)를 열지,
//! 확인했을 때 무엇을 할지(저장, 다시 불러오기, 프로필 전환, 닫기)도 여기서 정한다.
//! XVM 파일은 세션이 쓰고, 앱 설정 파일은 `prefs`가 저장한다.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDateTime};
use similar::{ChangeTag, TextDiff};
use xc_core::{Location, NewValue, NodePath, Seg, ValueType, classify};
use xvm_session::{LoadedFile, RestoreCandidate, Session, SessionError};
use xvm_store::{BackupInfo, BackupKind, BackupStore, XvmRoot, list_profiles};

use crate::describe::Descriptions;
use crate::env::{AppConfig, AppPaths, EnvError, RunMode, check_base_outside_root, resolve_root};
use crate::i18n::{Catalog, Lang, detect_system_lang};
use crate::input_rules::{InputError, normalize_color_input, parse_number_input};
use crate::messages;
use crate::prefs::{ThemePref, save_prefs};
use crate::row_text::{display_value, multiline_editable, same_color};
use crate::tree_model::{FileHelp, FileView, TreeState, file_matches, rows_with_help, scalar_type};

/// 창 제목의 앱 이름.
const APP_NAME: &str = "XVM Manager";
/// 변경된 파일 표시.
const DIRTY_MARK: &str = "●";
/// 파싱에 실패한(읽기 전용) 파일 표시.
const PARSE_FAILED_MARK: &str = "⚠";

/// 화면 위에 띄울 대화상자 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    DiffPreview,
    Restore,
    SaveResult(String),
    Conflict,
    SwitchProfile(String),
    CloseConfirm,
    Settings,
    MultiLine {
        file: String,
        path: NodePath,
    },
    AddKey {
        file: String,
        object: NodePath,
        keys: Vec<String>,
    },
}

#[derive(Default)]
pub struct RestoreView {
    pub backups: Vec<BackupInfo>,
    pub selected: Option<usize>,
    pub candidates: Vec<RestoreCandidate>,
    pub checked: BTreeSet<String>,
    pub focused: Option<String>,
    preview_lines: Vec<String>,
    preview_remaining: usize,
}

impl RestoreView {
    fn focus_file(&mut self, rel: &str) {
        if self.focused.as_deref() == Some(rel) {
            return;
        }
        if let Some(file) = self.candidates.iter().find(|file| file.rel == rel) {
            (self.preview_lines, self.preview_remaining) = restore_diff(file);
            self.focused = Some(rel.to_string());
        }
    }
}

/// 창 닫기 요청에 대한 결정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseDecision {
    CloseNow,
    AskConfirm,
    /// 여러 줄 편집 창이 열려 있어 닫지 않는다. 그 창을 덮어쓰지 않고 안내만 띄운다.
    FinishMultiLine,
}

/// 저장하지 않은 변경이 있으면 닫기 전에 묻는다.
pub fn close_guard(pending_count: usize) -> CloseDecision {
    if pending_count == 0 {
        CloseDecision::CloseNow
    } else {
        CloseDecision::AskConfirm
    }
}

/// 값 하나를 바꾼 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutcome {
    Applied,
    /// 대화상자가 열려 있어 바꾸지 않았다. 닫은 뒤 다시 확정해야 한다.
    BlockedByDialog,
    /// 세션이 거절했다(알림을 띄웠다).
    Failed,
}

/// 편집기 입력을 확정한 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitOutcome {
    /// 지금 값과 같아 바꿀 것이 없다.
    Unchanged,
    Applied,
    /// 형식이 틀려 `input_errors`에 문구를 남겼다.
    Invalid,
    /// 대화상자가 열려 있어 미뤘다. 입력창 글자는 그대로 둔다.
    Blocked,
    /// 세션이 거절했다(알림을 띄웠다).
    Failed,
}

impl CommitOutcome {
    /// 입력창 글자가 모델에 반영되었거나 반영할 것이 없으면 true.
    pub fn ok(self) -> bool {
        matches!(self, CommitOutcome::Unchanged | CommitOutcome::Applied)
    }
}

/// 대화상자를 열거나 창을 닫기 직전의 편집기 상태. 뷰가 포커스된 입력을 확정한 뒤 만든다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorSnapshot {
    /// 포커스된 입력창이 IME 조합 중이다.
    pub composing: bool,
    /// 포커스된 입력(과 열린 색상 선택기)을 확정했거나 확정할 것이 없었다.
    pub commit_ok: bool,
    /// 모델과 다른(아직 반영하지 않은) 입력이 남아 있다.
    pub uncommitted: bool,
}

/// 무엇을 하려는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateRequest {
    /// 변경 내역, 프로필 전환 같은 대화상자를 연다.
    OpenDialog,
    /// 창을 닫는다.
    Close,
}

/// 대화상자를 열거나 창을 닫아도 되는지에 대한 결정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDecision {
    OpenDialog,
    /// 조합 중이라 열지(닫지) 않는다. 조합 중인 글자를 지키기 위해서다.
    RefuseComposing,
    /// 입력 형식이 틀려 열지 않는다. 입력 오류 문구가 남아 있다.
    RefuseInvalid,
    /// 여러 줄 편집 창이 열려 있어 창을 닫지 않는다. 창의 입력을 지키기 위해서다.
    RefuseMultiLine,
    CloseNow,
    AskConfirm,
}

/// 대화상자 열기·창 닫기 직전의 판단. 조합 중이면 언제나 거절한다.
/// 닫기는 변경이 있거나 반영하지 않은 입력이 남아 있으면(형식이 틀린 입력 포함) 묻는다.
pub fn gate(req: GateRequest, s: EditorSnapshot, pending_count: usize) -> GateDecision {
    if s.composing {
        return GateDecision::RefuseComposing;
    }
    match req {
        GateRequest::OpenDialog if !s.commit_ok => GateDecision::RefuseInvalid,
        GateRequest::OpenDialog => GateDecision::OpenDialog,
        GateRequest::Close if pending_count > 0 || s.uncommitted || !s.commit_ok => {
            GateDecision::AskConfirm
        }
        GateRequest::Close => GateDecision::CloseNow,
    }
}

/// 왼쪽 파일 목록의 한 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub title: String,
    pub subtitle: Option<String>,
    /// 제목 뒤에 변경(`●`)이나 파싱 실패(`⚠`) 표시를 붙인 글자.
    pub label: String,
    pub dirty: bool,
    pub parse_failed: bool,
}

/// 창 제목에 프로필과 현재 실행 모드를 표시한다.
pub fn window_title(cat: &Catalog, profile: Option<&str>, mode: RunMode) -> String {
    let title = match profile {
        Some(p) => format!("{APP_NAME} — {p}"),
        None => APP_NAME.to_string(),
    };
    let mode = cat.ui(match mode {
        RunMode::Sandbox => "title_sandbox",
        RunMode::Real => "title_real",
    });
    format!("{title} ({mode})")
}

/// [저장] 버튼을 누를 수 있는지. 변경이 있거나, 아직 확정하지 않은 입력이 있으면 누를 수 있다.
/// 확정하지 않은 입력은 누를 때 먼저 확정하며, 그래도 변경이 없으면 알림만 띄운다.
pub fn save_button_enabled(pending_count: usize, uncommitted: bool) -> bool {
    pending_count > 0 || uncommitted
}

/// 파일 목록에 보일 글자. 변경되면 `●`, 파싱에 실패하면 `⚠`를 붙인다.
pub fn file_label(name: &str, dirty: bool, parse_failed: bool) -> String {
    let mut label = name.to_string();
    if dirty {
        label.push(' ');
        label.push_str(DIRTY_MARK);
    }
    if parse_failed {
        label.push(' ');
        label.push_str(PARSE_FAILED_MARK);
    }
    label
}

struct SidebarMatches {
    query: String,
    scope: (Lang, u64, u64),
    by_file: HashMap<String, bool>,
}

impl SidebarMatches {
    fn update(&mut self, scope: (Lang, u64, u64), query: &str) {
        if self.scope != scope || !query.contains(&self.query) {
            self.by_file.clear();
        } else if self.query != query {
            self.by_file.retain(|_, matched| !*matched);
        }
        self.scope = scope;
        query.clone_into(&mut self.query);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_cache_reuses_only_when_narrowing() {
        let scope = (Lang::Ko, 1, 2);
        let matches = HashMap::from([("miss.xc".to_owned(), false), ("hit.xc".to_owned(), true)]);
        let mut cache = SidebarMatches {
            query: "hang".into(),
            scope,
            by_file: matches.clone(),
        };
        cache.update(scope, "hanga");
        assert_eq!(
            cache.by_file,
            HashMap::from([("miss.xc".to_owned(), false)])
        );

        for (query, next_scope) in [
            ("hang", scope),
            ("", scope),
            ("garage", scope),
            ("hangar", (Lang::Ko, 1, 3)),
        ] {
            cache.update(scope, "hanga");
            cache.by_file = matches.clone();
            cache.update(next_scope, query);
            assert!(cache.by_file.is_empty());
        }
    }
}

pub struct AppState {
    pub session: Option<Session>,
    /// 세션을 열지 못한 원인. 이때 `session`은 `None`이다. 문구는 `open_error_message`가
    /// 지금 언어로 만든다.
    pub open_error: Option<OpenError>,
    pub mode: RunMode,
    pub paths: AppPaths,
    pub config_path: PathBuf,
    prefs_writable: bool,
    pub lang: Lang,
    language_is_explicit: bool,
    pub theme: ThemePref,
    /// 열린 XVM 루트(샌드박스면 샌드박스 경로). 프로필 목록을 읽을 때 쓴다.
    pub root: Option<PathBuf>,
    /// 선택 가능한 프로필 이름(이름순).
    pub profiles: Vec<String>,
    pub selected_file: Option<String>,
    pub trees: HashMap<String, TreeState>,
    /// 파일 목록과 트리를 거르는 검색어.
    pub filter: String,
    pub game_running: bool,
    /// 다음 화면 갱신 때 한 번 보여 줄 알림.
    pub toast: Option<String>,
    pub dialog: Option<Dialog>,
    pub restore: Option<RestoreView>,
    restore_reload_failed: bool,
    /// 다음 화면 갱신 때 트리가 이 경로의 행으로 스크롤한다(`go_to`가 요청).
    pub scroll_to: Option<NodePath>,
    /// 편집기 입력 오류(파일, 경로별). 다음 편집까지 입력창 아래에 보인다.
    pub input_errors: HashMap<(String, NodePath), InputError>,
    /// 마지막 저장 결과 글(요약 + 파일별 결과). 충돌 대화상자도 이 글을 보여 준다.
    pub last_save_text: Option<String>,
    /// 세션 내용을 통째로 바꾼 횟수(다시 불러오기, 프로필 전환). 뷰는 이 값이 바뀌면
    /// 들고 있던 편집기 상태를 버린다.
    pub view_generation: u64,
    /// 같은 언어와 세션에서 연 파일의 설명을 재사용한다.
    help_scope: (Lang, u64),
    file_help: HashMap<String, FileHelp>,
    /// 현재 검색어, 언어, 화면 세대, 세션 리비전에서 파일 내용이 일치하는지 저장한다.
    sidebar_matches: SidebarMatches,
    /// 닫기 확인을 띄울 때 아직 반영하지 않은 입력이 있었다.
    pub close_uncommitted: bool,
    /// 대화상자에 막혀 미룬 드롭다운 선택(파일, 경로별). 대화상자가 닫히면 확정한다.
    deferred_choices: HashMap<(String, NodePath), String>,
}

impl AppState {
    /// 설정을 읽고 루트를 정해 세션을 연다. 실패하면 `open_error`에 메시지를 담는다.
    pub fn open(paths: AppPaths, args: &[String], debug_build: bool) -> AppState {
        let config = AppConfig::load(&paths.config_file);
        if let Ok(config) = &config
            && let Err(error) = check_base_outside_root(&paths.base, &config.root)
        {
            return AppState::failed(error, paths, expected_mode(args, debug_build));
        }
        Self::open_with_config(paths, config, args, debug_build)
    }

    /// 위치 검사를 마친 뒤, 검사에 사용한 설정으로 세션을 연다.
    pub fn open_with_config(
        paths: AppPaths,
        config: Result<AppConfig, EnvError>,
        args: &[String],
        debug_build: bool,
    ) -> AppState {
        let lang = config
            .as_ref()
            .ok()
            .and_then(|config| config.language)
            .unwrap_or_else(|| detect_system_lang(sys_locale::get_locale().as_deref()));
        let mut app = AppState::empty(paths, expected_mode(args, debug_build), lang);
        match config.map_err(OpenError::from).and_then(|config| {
            app.theme = config.theme;
            app.language_is_explicit = config.language.is_some();
            open_session(&app.paths, &config, args, debug_build)
        }) {
            Ok((root, mode, session)) => {
                app.mode = mode;
                app.profiles = read_profiles(&root);
                app.root = Some(root);
                app.session = Some(session);
            }
            Err(error) => {
                if let OpenError::Env(e) = &error {
                    app.prefs_writable =
                        !matches!(e, EnvError::BadConfig { .. } | EnvError::BadRoot { .. });
                }
                app.open_error = Some(error);
            }
        }
        if let Some(e) = app.open_error_message() {
            tracing::error!("Could not open session: {e}");
        }
        app
    }

    /// 세션을 열지 못한 원인을 지금 언어로 만든다. 오류 화면은 그릴 때마다 부른다.
    pub fn open_error_message(&self) -> Option<String> {
        Some(match self.open_error.as_ref()? {
            OpenError::Env(e) => messages::env_error(self.cat(), e),
            OpenError::Session(e) => messages::session_error(self.cat(), e),
        })
    }

    /// 세션을 열기 전 단계(경로 계산 등)에서 실패했을 때의 상태. 오류 창만 보여 준다.
    pub fn failed(error: EnvError, paths: AppPaths, mode: RunMode) -> AppState {
        let lang = detect_system_lang(sys_locale::get_locale().as_deref());
        let mut app = AppState::empty(paths, mode, lang);
        app.prefs_writable = !matches!(
            error,
            EnvError::BaseInsideRoot { .. }
                | EnvError::BadConfig { .. }
                | EnvError::BadRoot { .. }
                | EnvError::NoAppData
                | EnvError::Io { .. }
        );
        app.open_error = Some(OpenError::Env(error));
        app
    }

    fn empty(paths: AppPaths, mode: RunMode, lang: Lang) -> AppState {
        AppState {
            session: None,
            open_error: None,
            mode,
            config_path: paths.config_file.clone(),
            prefs_writable: true,
            paths,
            lang,
            language_is_explicit: false,
            theme: ThemePref::default(),
            root: None,
            profiles: Vec::new(),
            selected_file: None,
            trees: HashMap::new(),
            filter: String::new(),
            game_running: false,
            toast: None,
            dialog: None,
            restore: None,
            restore_reload_failed: false,
            scroll_to: None,
            input_errors: HashMap::new(),
            last_save_text: None,
            view_generation: 0,
            help_scope: (lang, 0),
            file_help: HashMap::new(),
            sidebar_matches: SidebarMatches {
                query: String::new(),
                scope: (lang, 0, 0),
                by_file: HashMap::new(),
            },
            close_uncommitted: false,
            deferred_choices: HashMap::new(),
        }
    }

    pub fn title(&self) -> String {
        window_title(
            self.cat(),
            self.session.as_ref().map(Session::profile),
            self.mode,
        )
    }

    pub fn cat(&self) -> &'static Catalog {
        Catalog::get(self.lang)
    }

    pub fn set_language(&mut self, lang: Lang) {
        self.lang = lang;
        self.language_is_explicit = true;
        self.persist_preferences();
    }

    pub fn set_theme(&mut self, theme: ThemePref) {
        self.theme = theme;
        self.persist_preferences();
    }

    fn persist_preferences(&mut self) {
        if !self.prefs_writable {
            let cat = self.cat();
            self.toast = Some(cat.fmt(
                "prefs_save_failed",
                &[("detail", cat.ui("prefs_write_disabled"))],
            ));
            return;
        }
        let language = self.language_is_explicit.then_some(self.lang);
        if let Err(error) = save_prefs(&self.config_path, self.theme, language) {
            self.toast = Some(messages::prefs_save_failed(self.cat(), &error));
        }
    }

    pub fn gate_request(&mut self, request: GateRequest, snapshot: EditorSnapshot) -> GateDecision {
        // 여러 줄 창의 입력은 편집기 스냅샷에 들어 있지 않다. 창이 열려 있으면 닫지 않는다.
        if request == GateRequest::Close && self.multiline_open() {
            self.toast = Some(self.cat().ui("close_finish_multiline_first").to_string());
            return GateDecision::RefuseMultiLine;
        }
        let decision = gate(request, snapshot, self.pending_count());
        if decision == GateDecision::RefuseComposing {
            self.toast = Some(self.cat().ui("finish_input_first").to_string());
        }
        decision
    }

    pub fn request_settings(&mut self, snapshot: EditorSnapshot) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
        {
            self.dialog = Some(Dialog::Settings);
        }
    }

    // 호출하는 request_detach_macro에서 대화상자와 조합 입력을 먼저 확인한다.
    pub(crate) fn detach_macro_at(&mut self, file: &str, path: &NodePath) {
        if let Some(session) = &mut self.session
            && let Err(error) = session.detach_macro(file, path)
        {
            self.toast = Some(messages::detach_error(self.cat(), &error));
        }
    }

    pub fn request_detach_macro(&mut self, file: &str, path: &NodePath, snapshot: EditorSnapshot) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
        {
            self.detach_macro_at(file, path);
        }
    }

    pub(crate) fn override_inherited_at(&mut self, file: &str, object: &NodePath, key: &str) {
        if self.dialog.is_none()
            && let Some(session) = &mut self.session
            && let Err(error) = session.override_inherited(file, object, key)
        {
            self.toast = Some(messages::override_error(self.cat(), &error));
        }
    }

    pub fn request_override_inherited(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
        snapshot: EditorSnapshot,
    ) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
        {
            self.override_inherited_at(file, object, key);
        }
    }

    pub fn request_revert_override(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
        snapshot: EditorSnapshot,
    ) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
            && let Some(session) = &mut self.session
            && let Err(error) = session.revert_override(file, object, key)
        {
            self.toast = Some(messages::revert_error(self.cat(), &error));
        }
    }

    pub fn request_add_key(&mut self, file: &str, object: &NodePath, snapshot: EditorSnapshot) {
        if self.dialog.is_some()
            || self.gate_request(GateRequest::OpenDialog, snapshot) != GateDecision::OpenDialog
        {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let candidates = Descriptions::get(self.lang).child_keys(file, object);
        let keys = session.addable_keys(file, object, &candidates);
        if keys.is_empty() {
            let error = SessionError::NotEditable(Location {
                file: file.to_owned(),
                path: object.clone(),
            });
            self.toast = Some(messages::key_edit_error(self.cat(), &error));
        } else {
            self.dialog = Some(Dialog::AddKey {
                file: file.to_owned(),
                object: object.clone(),
                keys,
            });
        }
    }

    pub fn confirm_add_key(&mut self, key: &str) {
        let Some(Dialog::AddKey { file, object, keys }) = self.dialog.as_ref() else {
            return;
        };
        if !keys.iter().any(|candidate| candidate == key) {
            return;
        }
        let (file, object) = (file.clone(), object.clone());
        self.dialog = None;
        if let Some(session) = &mut self.session {
            match session.add_key(&file, &object, key) {
                Ok(()) => {
                    let path = object.child(Seg::Key(key.to_owned()));
                    self.trees.entry(file).or_default().reveal(&path);
                }
                Err(error) => self.toast = Some(messages::key_edit_error(self.cat(), &error)),
            }
        }
    }

    pub fn request_remove_key(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
        snapshot: EditorSnapshot,
    ) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
            && let Some(session) = &mut self.session
            && let Err(error) = session.remove_key(file, object, key)
        {
            self.toast = Some(messages::key_edit_error(self.cat(), &error));
        }
    }

    pub fn request_remove_element(
        &mut self,
        file: &str,
        array: &NodePath,
        index: usize,
        snapshot: EditorSnapshot,
    ) {
        self.request_element_edit(file, array, index, snapshot, Session::remove_element);
    }

    pub fn request_duplicate_element(
        &mut self,
        file: &str,
        array: &NodePath,
        index: usize,
        snapshot: EditorSnapshot,
    ) {
        self.request_element_edit(file, array, index, snapshot, Session::duplicate_element);
    }

    fn request_element_edit(
        &mut self,
        file: &str,
        array: &NodePath,
        index: usize,
        snapshot: EditorSnapshot,
        edit: fn(&mut Session, &str, &NodePath, usize) -> Result<(), SessionError>,
    ) {
        if self.dialog.is_none()
            && self.gate_request(GateRequest::OpenDialog, snapshot) == GateDecision::OpenDialog
            && let Some(session) = &mut self.session
            && let Err(error) = edit(session, file, array, index)
        {
            self.toast = Some(messages::element_edit_error(self.cat(), &error));
        }
    }

    pub fn open_multiline(&mut self, file: &str, path: &NodePath, snapshot: EditorSnapshot) {
        if self.dialog.is_some()
            || self.gate_request(GateRequest::OpenDialog, snapshot) != GateDecision::OpenDialog
        {
            return;
        }
        if self.editable_type(file, path) == Some(ValueType::Text)
            && self
                .current_display(file, path)
                .is_some_and(|display| multiline_editable(&display))
        {
            self.dialog = Some(Dialog::MultiLine {
                file: file.to_string(),
                path: path.clone(),
            });
        }
    }

    fn editable_type(&self, file: &str, path: &NodePath) -> Option<ValueType> {
        let session = self.session.as_ref()?;
        if session.is_within_pending_array(file, path) {
            return None;
        }
        let workspace = session.workspace();
        if session.is_detached(file, path) || session.is_overridden(file, path) {
            let location = Location {
                file: file.to_owned(),
                path: path.clone(),
            };
            let (target, node) = workspace.resolve(&location).ok()?;
            return scalar_type(workspace, &target, node);
        }
        let doc = workspace.docs.get(file)?;
        doc.get(path).map(|node| classify(doc, node))
    }

    pub fn confirm_multiline(&mut self, text: &str) {
        let Some(Dialog::MultiLine { file, path }) = self.dialog.clone() else {
            return;
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.cancel_multiline();
        if self.current_display(&file, &path).as_deref() != Some(text.as_str()) {
            let _ = self.set_value_at(&file, &path, NewValue::Text(text));
        }
    }

    pub fn cancel_multiline(&mut self) {
        if matches!(self.dialog, Some(Dialog::MultiLine { .. })) {
            self.cancel_dialog();
        }
    }

    /// 세션의 파일 순서(이름순) 그대로 목록 항목을 만든다.
    pub fn file_entries(&self) -> Vec<FileEntry> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let dirty = session.dirty_files();
        let descriptions = Descriptions::get(self.lang);
        session
            .files()
            .map(|f| {
                let is_dirty = dirty.contains(&f.name);
                let parse_failed = f.doc.is_err();
                let localized_title = descriptions.file_title(&f.name);
                let title = localized_title.unwrap_or(&f.name);
                FileEntry {
                    name: f.name.clone(),
                    title: title.to_owned(),
                    subtitle: localized_title.map(|_| f.name.clone()),
                    label: file_label(title, is_dirty, parse_failed),
                    dirty: is_dirty,
                    parse_failed,
                }
            })
            .collect()
    }

    pub fn sidebar_entries(&mut self) -> Vec<FileEntry> {
        let mut entries = self.file_entries();
        if self.filter.is_empty() {
            self.sidebar_matches.update(self.sidebar_matches.scope, "");
            return entries;
        }
        self.sync_help_scope();
        let Some(session) = &self.session else {
            return entries;
        };
        let scope = (self.lang, self.view_generation, session.revision());
        let cache = &mut self.sidebar_matches;
        let query = self.filter.to_lowercase();
        cache.update(scope, &query);
        let selected = self.selected_file.as_deref();
        let cat = Catalog::get(self.lang);
        let descriptions = Descriptions::get(self.lang);
        let file_help = &mut self.file_help;
        let files: HashMap<&str, &LoadedFile> = session
            .files()
            .map(|file| (file.name.as_str(), file))
            .collect();
        entries.retain(|entry| {
            if selected == Some(entry.name.as_str())
                || entry.title.to_lowercase().contains(&query)
                || entry.name.to_lowercase().contains(&query)
            {
                return true;
            }
            if let Some(&matched) = cache.by_file.get(&entry.name) {
                return matched;
            }
            let matched = files.get(entry.name.as_str()).is_some_and(|loaded| {
                let help = file_help
                    .entry(entry.name.clone())
                    .or_insert_with(|| FileHelp::new(session, loaded, descriptions));
                file_matches(session, loaded, cat, help, &files, &self.filter)
            });
            cache.by_file.insert(entry.name.clone(), matched);
            matched
        });
        entries
    }

    fn sync_help_scope(&mut self) {
        let scope = (self.lang, self.view_generation);
        if self.help_scope != scope {
            self.file_help.clear();
            self.help_scope = scope;
        }
    }

    pub fn file_view(&mut self) -> Option<FileView> {
        self.sync_help_scope();
        let session = self.session.as_ref()?;
        let file = self.selected_file.as_deref()?;
        let loaded = session.files().find(|loaded| loaded.name == file)?;
        let collapsed = TreeState::default();
        let state = self.trees.get(file).unwrap_or(&collapsed);
        let help = self
            .file_help
            .entry(file.to_owned())
            .or_insert_with(|| FileHelp::new(session, loaded, Descriptions::get(self.lang)));
        Some(rows_with_help(
            session,
            loaded,
            state,
            Some(&self.filter),
            Descriptions::get(self.lang),
            help,
        ))
    }

    pub fn file_heading(&self) -> Option<String> {
        let file = self.selected_file.as_deref()?;
        Some(match Descriptions::get(self.lang).file_title(file) {
            Some(title) => format!("{title} · {file}"),
            None => file.to_owned(),
        })
    }

    pub fn file_summary(&self) -> Option<String> {
        Descriptions::get(self.lang)
            .file_summary(self.selected_file.as_deref()?)
            .map(str::to_owned)
    }

    pub fn pending_count(&self) -> usize {
        self.session.as_ref().map_or(0, Session::pending_count)
    }

    pub fn can_save(&self) -> bool {
        self.pending_count() > 0
    }

    pub fn can_undo(&self) -> bool {
        self.session.as_ref().is_some_and(Session::can_undo)
    }

    pub fn can_redo(&self) -> bool {
        self.session.as_ref().is_some_and(Session::can_redo)
    }

    pub fn banner(&self) -> Option<&'static str> {
        self.game_running
            .then_some(self.cat().ui("game_running_banner"))
    }

    /// 세션에 있는 파일이면 선택하고 펼침 상태를 준비한다. 없는 이름은 무시한다.
    pub fn select_file(&mut self, name: &str) {
        let exists = self
            .session
            .as_ref()
            .is_some_and(|s| s.files().any(|f| f.name == name));
        if !exists {
            return;
        }
        self.trees.entry(name.to_string()).or_default();
        self.selected_file = Some(name.to_string());
    }

    /// 선택한 파일의 `path` 값을 바꾼다. 실패하면 `toast`에 한국어 메시지를 넣는다.
    pub fn set_value(&mut self, path: &NodePath, v: NewValue) {
        if let Some(file) = self.selected_file.clone() {
            let _ = self.set_value_at(&file, path, v);
        }
    }

    /// `file`의 `path` 값을 바꾼다. 실패하면 `toast`에 한국어 메시지를 넣는다.
    /// 대화상자가 열려 있으면 바꾸지 않고(미리보기와 다른 내용을 저장하지 않게 한다)
    /// 닫은 뒤 반영된다는 알림을 띄운다. 호출한 쪽은 결과를 보고 입력을 되돌리지 않는다.
    pub fn set_value_at(&mut self, file: &str, path: &NodePath, v: NewValue) -> EditOutcome {
        if self.dialog.is_some() {
            self.toast = Some(self.cat().ui("applied_after_dialog").to_string());
            return EditOutcome::BlockedByDialog;
        }
        let Some(session) = self.session.as_mut() else {
            return EditOutcome::Failed;
        };
        match session.set_value(file, path, v) {
            Ok(_) => EditOutcome::Applied,
            Err(e) => {
                self.toast = Some(messages::session_error(self.cat(), &e));
                EditOutcome::Failed
            }
        }
    }

    /// 선택한 파일 트리에서 컨테이너 `path`를 펼치거나 접는다.
    pub fn toggle(&mut self, path: &NodePath) {
        if let Some(file) = &self.selected_file {
            self.trees.entry(file.clone()).or_default().toggle(path);
        }
    }

    /// `target` 파일을 선택하고 검색을 지운 뒤, 경로가 보이도록 조상을 펼치고 스크롤을 요청한다.
    /// 세션에 없는 파일이면 아무것도 하지 않는다.
    pub fn go_to(&mut self, target: &Location) {
        self.select_file(&target.file);
        if self.selected_file.as_deref() != Some(target.file.as_str()) {
            return;
        }
        self.filter.clear();
        self.trees
            .entry(target.file.clone())
            .or_default()
            .reveal(&target.path);
        self.scroll_to = Some(target.path.clone());
    }

    /// 스크롤 요청을 꺼내고 비운다.
    pub fn take_scroll_to(&mut self) -> Option<NodePath> {
        self.scroll_to.take()
    }

    /// 선택한 파일의 머리 설명.
    pub fn file_description(&self) -> Option<String> {
        let file = self.selected_file.as_deref()?;
        self.session
            .as_ref()?
            .files()
            .find(|f| f.name == file)?
            .descriptions
            .file
            .clone()
    }

    /// `file`의 `path` 값을 편집기에 보일 글자로 돌려준다(pending 편집이 있으면 그 값).
    pub fn current_display(&self, file: &str, path: &NodePath) -> Option<String> {
        let session = self.session.as_ref()?;
        if let Some(t) = session.pending_text(file, path) {
            return Some(display_value(t));
        }
        let loaded = session.files().find(|f| f.name == file)?;
        let doc = loaded.doc.as_ref().ok()?;
        doc.get(path).map(|n| display_value(doc.text(n.span)))
    }

    /// 선택한 파일에서 편집기 입력을 확정한다. `commit_input_at` 참고.
    pub fn commit_input(&mut self, path: &NodePath, ty: ValueType, input: &str) {
        if let Some(file) = self.selected_file.clone() {
            let _ = self.commit_input_at(&file, path, ty, input);
        }
    }

    /// 편집기 입력을 확정한다. 지금 보이는 값과 같으면 아무것도 하지 않는다.
    /// 숫자·색상 입력이 틀리면 값을 바꾸지 않고 `input_errors`에 문구를 남긴다.
    /// 포커스 이탈은 파일을 바꾼 뒤에 올 수 있으므로 파일을 직접 받는다.
    pub fn commit_input_at(
        &mut self,
        file: &str,
        path: &NodePath,
        ty: ValueType,
        input: &str,
    ) -> CommitOutcome {
        let key = (file.to_string(), path.clone());
        if self.current_display(file, path).is_some_and(|display| {
            display == input || (ty == ValueType::Color && same_color(&display, input))
        }) {
            self.input_errors.remove(&key);
            return CommitOutcome::Unchanged;
        }
        let value = match ty {
            ValueType::Number { .. } => parse_number_input(input).map(NewValue::Number),
            ValueType::Color => normalize_color_input(input).map(NewValue::Color),
            ValueType::Text => Ok(NewValue::Text(input.to_string())),
            ValueType::Bool | ValueType::Null | ValueType::Macro | ValueType::Container => {
                return CommitOutcome::Unchanged;
            }
        };
        match value {
            Ok(v) => {
                self.input_errors.remove(&key);
                match self.set_value_at(file, path, v) {
                    EditOutcome::Applied => CommitOutcome::Applied,
                    EditOutcome::BlockedByDialog => CommitOutcome::Blocked,
                    EditOutcome::Failed => CommitOutcome::Failed,
                }
            }
            Err(msg) => {
                self.input_errors.insert(key, msg);
                CommitOutcome::Invalid
            }
        }
    }

    /// 드롭다운 선택을 확정한다. 대화상자에 막히면 고른 값을 보류해 두고,
    /// 보류 중에는 `choice_display`가 그 값을 보인다.
    pub fn commit_choice_at(&mut self, file: &str, path: &NodePath, value: &str) -> CommitOutcome {
        let outcome = self.commit_input_at(file, path, ValueType::Text, value);
        let key = (file.to_string(), path.clone());
        if outcome == CommitOutcome::Blocked {
            self.deferred_choices.insert(key, value.to_string());
        } else {
            self.deferred_choices.remove(&key);
        }
        outcome
    }

    /// 드롭다운에 보일 값. 보류한 선택이 있으면 그 값, 없으면 `current_display`다.
    pub fn choice_display(&self, file: &str, path: &NodePath) -> Option<String> {
        self.deferred_choices
            .get(&(file.to_string(), path.clone()))
            .cloned()
            .or_else(|| self.current_display(file, path))
    }

    pub fn has_deferred_choices(&self) -> bool {
        !self.deferred_choices.is_empty()
    }

    /// 보류한 드롭다운 선택을 모두 확정한다. 모두 반영했으면(또는 반영할 것이 없으면) true.
    /// 여전히 막힌 선택은 보류로 남는다.
    pub fn commit_deferred_choices(&mut self) -> bool {
        let pending: Vec<_> = self.deferred_choices.drain().collect();
        let mut ok = true;
        for ((file, path), value) in pending {
            ok &= self.commit_choice_at(&file, &path, &value).ok();
        }
        ok
    }

    /// 선택한 파일 `path`의 입력 오류 문구.
    pub fn input_error(&self, path: &NodePath) -> Option<&str> {
        let file = self.selected_file.clone()?;
        self.input_errors
            .get(&(file, path.clone()))
            .map(|error| error.message(self.cat()))
    }

    /// 입력창 내용이 바뀌면 오류 문구를 지운다.
    pub fn clear_input_error(&mut self, path: &NodePath) {
        if let Some(file) = self.selected_file.clone() {
            self.input_errors.remove(&(file, path.clone()));
        }
    }

    /// 대화상자가 열려 있으면 되돌리지 않는다. 미리보기와 다른 내용을 저장하지 않게 한다.
    /// 세션이 바뀌었으면 true를 돌려준다.
    pub fn undo(&mut self) -> bool {
        self.dialog.is_none() && self.session.as_mut().is_some_and(Session::undo)
    }

    /// 대화상자가 열려 있으면 다시 실행하지 않는다.
    /// 세션이 바뀌었으면 true를 돌려준다.
    pub fn redo(&mut self) -> bool {
        self.dialog.is_none() && self.session.as_mut().is_some_and(Session::redo)
    }

    /// 다른 프로필로 바꾸려는 요청. 변경이 남아 있으면 바꿀 수 없다는 알림만 띄운다.
    pub fn request_profile_switch(&mut self, name: &str, snapshot: EditorSnapshot) {
        if self.dialog.is_some()
            || self.gate_request(GateRequest::OpenDialog, snapshot) != GateDecision::OpenDialog
        {
            return;
        }
        if self.restore_reload_failed {
            self.toast = Some(self.cat().ui("restore_reload_failed").into());
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if session.profile() == name {
            return;
        }
        if session.pending_count() > 0 {
            self.toast = Some(messages::session_error(self.cat(), &SessionError::Dirty));
            return;
        }
        self.dialog = Some(Dialog::SwitchProfile(name.to_string()));
    }

    /// 프로필 전환 대화상자에서 확인을 눌렀을 때. 결과 처리는 `finish_switch`가 한다.
    pub fn confirm_switch(&mut self) {
        let Some(Dialog::SwitchProfile(name)) = self.dialog.clone() else {
            return;
        };
        let Some(session) = self.session.as_mut() else {
            self.dialog = None;
            return;
        };
        let result = session.switch_profile(&name);
        self.finish_switch(result);
    }

    /// 전환 결과를 화면 상태에 반영한다. 백업 마무리만 실패했으면 전환은 유지하고 경고를 띄운다.
    pub fn finish_switch(&mut self, result: Result<(), SessionError>) {
        self.dialog = None;
        match result {
            Ok(()) => self.refresh_after_profile_change(),
            Err(e @ SessionError::SwitchedBackupIncomplete(_)) => {
                tracing::warn!("Could not finalize the profile switch backup: {e}");
                self.refresh_after_profile_change();
                self.toast = Some(messages::session_error(self.cat(), &e));
            }
            Err(e) => {
                tracing::warn!("Could not switch profiles: {e}");
                self.toast = Some(messages::session_error(self.cat(), &e));
            }
        }
    }

    /// 변경 내역(저장 전 미리보기) 대화상자를 연다. 변경이 없으면 알림만 띄우고,
    /// 다른 대화상자가 열려 있으면 아무것도 하지 않는다.
    pub fn open_diff_preview(&mut self) {
        if self.session.is_none() || self.dialog.is_some() {
            return;
        }
        if self.pending_count() == 0 {
            self.toast = Some(self.cat().ui("no_changes").to_string());
            return;
        }
        if self.restore_reload_failed {
            self.last_save_text = Some(messages::restore_save_blocked(self.cat()));
            self.dialog = Some(Dialog::Conflict);
            return;
        }
        self.dialog = Some(Dialog::DiffPreview);
    }

    /// 변경 내역을 파일별로 묶는다. 각 줄은 `"{path}: {old} → {new}"`다.
    pub fn diff_sections(&self) -> Vec<(String, Vec<String>)> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let cat = self.cat();
        session
            .diff_preview()
            .into_iter()
            .map(|d| {
                let lines = d
                    .changes
                    .iter()
                    .map(|c| messages::diff_line(cat, &c.path, &c.old_text, &c.new_text))
                    .collect();
                (d.file, lines)
            })
            .collect()
    }

    /// 변경 내역 대화상자에서 [저장]을 눌렀을 때. 세션이 백업한 뒤 쓴다.
    /// 충돌한 파일이 있으면 충돌 대화상자를, 아니면 결과 대화상자를 띄운다.
    pub fn confirm_save(&mut self) {
        if self.dialog != Some(Dialog::DiffPreview) {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            self.dialog = None;
            return;
        };
        let report = session.save();
        // 덮어쓰기를 저장하면 직접 키가 바뀌므로 경로별 도움말을 다시 만든다.
        self.file_help.clear();
        let cat = self.cat();
        let mut text = messages::save_summary(cat, &report);
        for (file, r) in &report.results {
            text.push('\n');
            text.push_str(&messages::save_result(cat, file, r));
        }
        tracing::info!("Save result: {text}");
        self.dialog = Some(if report.has_conflict() {
            Dialog::Conflict
        } else {
            Dialog::SaveResult(text.clone())
        });
        self.last_save_text = Some(text);
    }

    /// 충돌 대화상자에서 [다시 불러오기(편집 버림)]를 눌렀을 때. 편집을 모두 버리고
    /// 디스크에서 다시 읽는다. 읽지 못하면 세션은 그대로이고 알림을 띄운다.
    /// 충돌 대화상자가 열려 있지 않으면 아무것도 하지 않는다.
    pub fn reload_after_conflict(&mut self, snapshot: EditorSnapshot) {
        if self.dialog != Some(Dialog::Conflict) {
            return;
        }
        match self.gate_request(GateRequest::OpenDialog, snapshot) {
            // 조합 중이면 gate_request가 이미 알림을 띄웠다.
            GateDecision::RefuseComposing => return,
            GateDecision::OpenDialog if !snapshot.uncommitted => {}
            // 형식이 틀린 입력이나 아직 반영하지 않은 입력이 있으면 반응 없이 끝나지 않도록 알린다.
            _ => {
                self.toast = Some(self.cat().ui("finish_input_first").to_string());
                return;
            }
        }
        self.dialog = None;
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.reload_discarding() {
            Ok(()) => {
                self.restore_reload_failed = false;
                self.reset_view();
            }
            Err(e) => {
                tracing::warn!("Could not reload the session: {e}");
                self.toast = Some(messages::session_error(self.cat(), &e));
            }
        }
    }

    pub fn conflict_body(&self) -> Option<&'static str> {
        (!self.restore_reload_failed).then(|| self.cat().ui("dialog_conflict_body"))
    }

    /// 창 닫기 요청. 변경이 남아 있거나 아직 반영하지 않은 입력(`uncommitted`)이 있으면
    /// 확인 대화상자를 띄운다.
    pub fn request_close(&mut self, uncommitted: bool) -> CloseDecision {
        // 확인 대화상자로 여러 줄 창을 덮어쓰면 창의 입력이 사라진다.
        if self.multiline_open() {
            self.toast = Some(self.cat().ui("close_finish_multiline_first").to_string());
            return CloseDecision::FinishMultiLine;
        }
        let decision = if uncommitted {
            CloseDecision::AskConfirm
        } else {
            close_guard(self.pending_count())
        };
        if decision == CloseDecision::AskConfirm {
            self.close_uncommitted = uncommitted;
            self.dialog = Some(Dialog::CloseConfirm);
        }
        decision
    }

    fn multiline_open(&self) -> bool {
        matches!(self.dialog, Some(Dialog::MultiLine { .. }))
    }

    /// 닫기 확인 대화상자 본문.
    pub fn close_confirm_text(&self) -> String {
        messages::close_confirm_body(self.cat(), self.pending_count(), self.close_uncommitted)
    }

    /// 열린 대화상자를 취소로 닫는다(Esc, [취소], 결과 대화상자의 [확인]).
    pub fn cancel_dialog(&mut self) {
        self.dialog = None;
        self.restore = None;
    }

    pub fn open_restore(&mut self, snapshot: EditorSnapshot) {
        if self.dialog.is_some()
            || self.gate_request(GateRequest::OpenDialog, snapshot) != GateDecision::OpenDialog
        {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if self.restore_reload_failed {
            self.toast = Some(self.cat().ui("restore_reload_failed").into());
            return;
        }
        if session.pending_count() > 0 || snapshot.uncommitted {
            self.toast = Some(self.cat().ui("restore_dirty").into());
            return;
        }
        match session.backup_list() {
            Ok(backups) => {
                self.restore = Some(RestoreView {
                    backups,
                    ..RestoreView::default()
                });
                self.dialog = Some(Dialog::Restore);
                let first = self.restore.as_ref().and_then(|view| {
                    view.backups
                        .iter()
                        .position(|info| self.backup_unavailable(info).is_none())
                });
                if let Some(first) = first {
                    self.select_backup(first);
                }
            }
            Err(error) => self.toast = Some(messages::session_error(self.cat(), &error)),
        }
    }

    pub fn backup_unavailable(&self, info: &BackupInfo) -> Option<&'static str> {
        let key = if info.error.is_some() {
            "restore_backup_unreadable"
        } else if !self
            .session
            .as_ref()
            .is_some_and(|session| session.backup_root_matches(info))
        {
            "restore_state_other_root"
        } else {
            return None;
        };
        Some(self.cat().ui(key))
    }

    pub fn select_backup(&mut self, index: usize) {
        let Some(info) = self
            .restore
            .as_ref()
            .and_then(|view| view.backups.get(index))
        else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        if self.dialog != Some(Dialog::Restore) || self.backup_unavailable(info).is_some() {
            return;
        }
        let mut candidates = session.restore_candidates(info);
        let mut seen = BTreeSet::new();
        candidates.retain(|file| seen.insert(file.rel.clone()));
        // 바뀐 파일(고를 수 있는 파일)을 먼저 보여 준다. 안정 정렬이라 그 안의 순서는 유지된다.
        candidates.sort_by_key(|file| !file.selectable());
        let Some(view) = &mut self.restore else {
            return;
        };
        view.selected = Some(index);
        view.checked = candidates
            .iter()
            .filter(|file| file.selectable())
            .map(|file| file.rel.clone())
            .collect();
        view.focused = None;
        view.preview_lines.clear();
        view.preview_remaining = 0;
        view.candidates = candidates;
        if let Some(rel) = view
            .candidates
            .iter()
            .find(|file| file.selectable())
            .map(|file| file.rel.clone())
        {
            view.focus_file(&rel);
        }
    }

    pub fn toggle_restore_file(&mut self, rel: &str) {
        let Some(view) = &mut self.restore else {
            return;
        };
        if view
            .candidates
            .iter()
            .any(|file| file.rel == rel && file.selectable())
            && !view.checked.remove(rel)
        {
            view.checked.insert(rel.to_string());
        }
    }

    pub fn focus_restore_file(&mut self, rel: &str) {
        if let Some(view) = &mut self.restore {
            view.focus_file(rel);
        }
    }

    pub fn restore_preview_lines(&self) -> Vec<String> {
        let Some(view) = &self.restore else {
            return Vec::new();
        };
        let mut lines = view.preview_lines.clone();
        if view.preview_remaining > 0 {
            lines.push(self.cat().fmt(
                "restore_more_lines",
                &[("n", &view.preview_remaining.to_string())],
            ));
        }
        lines
    }

    pub fn backup_label(&self, info: &BackupInfo) -> String {
        let cat = self.cat();
        let time = if info.kind == BackupKind::Initial {
            cat.ui("restore_initial_label").to_string()
        } else {
            let stamp = info
                .name
                .get(..19)
                .and_then(|stem| NaiveDateTime::parse_from_str(stem, "%Y%m%d-%H%M%S-%3f").ok());
            let time = stamp.map_or_else(
                || info.name.clone(),
                |utc| {
                    utc.and_utc()
                        .with_timezone(&Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                },
            );
            if matches!(info.kind, BackupKind::Restore { .. }) {
                format!("{} {time}", cat.ui("restore_pre_restore_tag"))
            } else {
                time
            }
        };
        let count = cat.fmt(
            "restore_files_count",
            &[("n", &info.entries.len().to_string())],
        );
        if info.entries.is_empty() {
            return format!("{time} · {count}");
        }
        let profiles: BTreeSet<_> = info
            .entries
            .iter()
            .filter_map(|entry| {
                entry
                    .rel
                    .split_once(['/', '\\'])
                    .map(|(profile, _)| profile)
            })
            .collect();
        let profile = match profiles.len() {
            0 => cat.ui("restore_profile_common"),
            1 => profiles.first().copied().unwrap_or_default(),
            _ => cat.ui("restore_profile_mixed"),
        };
        format!("{time} · {profile} · {count}")
    }

    pub fn restore_profile_notice(&self) -> Option<String> {
        let view = self.restore.as_ref()?;
        let name = view
            .candidates
            .iter()
            .filter(|file| view.checked.contains(&file.rel))
            .find_map(|file| file.profile_change.as_deref())?;
        Some(self.cat().fmt("restore_profile_notice", &[("name", name)]))
    }

    pub fn confirm_restore(&mut self) {
        if self.dialog != Some(Dialog::Restore) {
            return;
        }
        let Some(view) = &self.restore else {
            return;
        };
        let Some(info) = view.selected.and_then(|index| view.backups.get(index)) else {
            return;
        };
        let picks: Vec<_> = view
            .candidates
            .iter()
            .filter(|file| view.checked.contains(&file.rel))
            .cloned()
            .collect();
        if picks.is_empty() {
            return;
        }
        let Some(session) = &mut self.session else {
            return;
        };
        let result = session.restore(info, &picks);
        self.cancel_dialog();
        match result {
            Ok(report) => {
                self.toast = Some(messages::restore_result(self.cat(), &report));
                if let Err(error) = report.reloaded {
                    tracing::warn!("Could not reload after restoring a backup: {error}");
                    self.restore_reload_failed = true;
                }
                self.refresh_after_profile_change();
            }
            Err(error) => self.toast = Some(messages::session_error(self.cat(), &error)),
        }
    }

    /// 지금 실행 모드의 백업 폴더(`AppPaths::backups_dir_for`). 세션도 이 폴더에 백업한다.
    pub fn backups_dir(&self) -> PathBuf {
        self.paths.backups_dir_for(self.mode)
    }

    /// [백업 폴더 열기]로 열 폴더. 폴더가 없으면 알림 문구를 돌려준다
    /// (없는 경로를 탐색기에 넘기면 엉뚱하게 문서 폴더가 열린다).
    pub fn backup_folder_target(&self) -> Result<PathBuf, String> {
        let dir = self.backups_dir();
        if dir.is_dir() {
            Ok(dir)
        } else {
            Err(messages::backups_folder_missing(self.cat(), &dir))
        }
    }

    /// 탐색기로 백업 폴더를 연다. 폴더가 없거나 열지 못하면 `toast`에 넣는다.
    pub fn open_backup_folder(&mut self) {
        let dir = match self.backup_folder_target() {
            Ok(dir) => dir,
            Err(msg) => {
                self.toast = Some(msg);
                return;
            }
        };
        if let Err(e) = std::process::Command::new("explorer.exe").arg(&dir).spawn() {
            self.toast = Some(messages::open_backups_failed(self.cat(), &e.to_string()));
        }
    }

    /// 프로필이 바뀐 뒤 목록과 선택을 다시 맞춘다.
    pub fn refresh_after_profile_change(&mut self) {
        if let Some(root) = &self.root {
            self.profiles = read_profiles(root);
        }
        self.reset_view();
    }

    /// 세션 내용이 통째로 바뀐 뒤 선택, 펼침, 입력 오류를 비우고 뷰에 편집기를 버리라고 알린다.
    fn reset_view(&mut self) {
        self.selected_file = None;
        self.trees.clear();
        self.scroll_to = None;
        self.input_errors.clear();
        self.deferred_choices.clear();
        self.view_generation += 1;
    }

    /// 알림을 꺼내고 비운다. 화면이 한 번 보여 준 뒤 다시 띄우지 않는다.
    pub fn take_toast(&mut self) -> Option<String> {
        self.toast.take()
    }
}

fn restore_diff(file: &RestoreCandidate) -> (Vec<String>, usize) {
    const LIMIT: usize = 200;
    let (Some(current), Some(backup)) = (&file.current_bytes, &file.backup_bytes) else {
        return (Vec::new(), 0);
    };
    let current = String::from_utf8_lossy(current.strip_prefix(b"\xef\xbb\xbf").unwrap_or(current));
    let backup = String::from_utf8_lossy(backup.strip_prefix(b"\xef\xbb\xbf").unwrap_or(backup));
    let diff = TextDiff::from_lines(&current[..], &backup[..]);
    let mut lines = Vec::new();
    let mut remaining = 0;
    for change in diff.iter_all_changes() {
        let prefix = match change.tag() {
            ChangeTag::Equal => continue,
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
        };
        if lines.len() < LIMIT {
            lines.push(format!(
                "{prefix} {}",
                change.value().trim_end_matches(['\r', '\n'])
            ));
        } else {
            remaining += 1;
        }
    }
    (lines, remaining)
}

/// `resolve_root`와 같은 규칙으로 정한 실행 모드. 루트를 정하기 전에 실패해도 제목에 쓴다.
pub fn expected_mode(args: &[String], debug_build: bool) -> RunMode {
    if debug_build && !args.iter().any(|a| a == "--real") {
        RunMode::Sandbox
    } else {
        RunMode::Real
    }
}

/// 세션을 열지 못한 원인. 문구로 바꾸지 않고 구조로 보관해 언어가 바뀌어도 다시 만든다.
#[derive(Debug)]
pub enum OpenError {
    Env(EnvError),
    Session(SessionError),
}

impl From<EnvError> for OpenError {
    fn from(e: EnvError) -> Self {
        OpenError::Env(e)
    }
}

impl From<SessionError> for OpenError {
    fn from(e: SessionError) -> Self {
        OpenError::Session(e)
    }
}

fn open_session(
    paths: &AppPaths,
    config: &AppConfig,
    args: &[String],
    debug_build: bool,
) -> Result<(PathBuf, RunMode, Session), OpenError> {
    let (root, mode) = resolve_root(args, paths, config, debug_build)?;
    let xvm_root = XvmRoot::open(&root).map_err(SessionError::from)?;
    let session = Session::open(xvm_root, BackupStore::new(paths.backups_dir_for(mode)))?;
    Ok((root, mode, session))
}

/// 프로필 목록. 읽지 못하면 비워 두고 로그만 남긴다(편집에는 지장이 없다).
fn read_profiles(root: &Path) -> Vec<String> {
    let listed = XvmRoot::open(root).and_then(|r| list_profiles(&r));
    match listed {
        Ok(list) => list.into_iter().map(|p| p.name).collect(),
        Err(e) => {
            tracing::warn!("Could not list profiles: {e}");
            Vec::new()
        }
    }
}
