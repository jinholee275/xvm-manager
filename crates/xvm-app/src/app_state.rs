//! 앱 화면 상태. GPUI에 의존하지 않으므로 화면 없이 테스트한다.
//!
//! GPUI 뷰(`main.rs`, `views/`)는 이 상태를 감싸서 그리기만 한다. 대화상자(`Dialog`)는
//! 여기서 요청만 기록하고, 그리기와 처리는 대화상자 계층이 맡는다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use xc_core::{NewValue, NodePath};
use xvm_session::{Session, SessionError};
use xvm_store::{BackupStore, XvmRoot, list_profiles};

use crate::env::{AppConfig, AppPaths, EnvError, RunMode, resolve_root};
use crate::messages;
use crate::tree_model::TreeState;

/// 창 제목의 앱 이름.
const APP_NAME: &str = "XVM Manager";
/// 샌드박스로 실행할 때 제목 뒤에 붙는 표시.
const SANDBOX_SUFFIX: &str = " (샌드박스)";
/// 변경된 파일 표시.
const DIRTY_MARK: &str = "●";
/// 파싱에 실패한(읽기 전용) 파일 표시.
const PARSE_FAILED_MARK: &str = "⚠";

/// 화면 위에 띄울 대화상자 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    DiffPreview,
    SaveResult(String),
    Conflict,
    SwitchProfile(String),
    CloseConfirm,
}

/// 왼쪽 파일 목록의 한 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    /// 이름 뒤에 변경(`●`)이나 파싱 실패(`⚠`) 표시를 붙인 글자.
    pub label: String,
    pub dirty: bool,
    pub parse_failed: bool,
}

/// `"XVM Manager — {profile}"`, 샌드박스면 뒤에 `" (샌드박스)"`.
pub fn window_title(profile: Option<&str>, mode: RunMode) -> String {
    let mut title = match profile {
        Some(p) => format!("{APP_NAME} — {p}"),
        None => APP_NAME.to_string(),
    };
    if mode == RunMode::Sandbox {
        title.push_str(SANDBOX_SUFFIX);
    }
    title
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

pub struct AppState {
    pub session: Option<Session>,
    /// 세션을 열지 못했을 때의 한국어 메시지. 이때 `session`은 `None`이다.
    pub open_error: Option<String>,
    pub mode: RunMode,
    pub paths: AppPaths,
    /// 열린 XVM 루트(샌드박스면 샌드박스 경로). 프로필 목록을 읽을 때 쓴다.
    pub root: Option<PathBuf>,
    /// 선택 가능한 프로필 이름(이름순).
    pub profiles: Vec<String>,
    pub selected_file: Option<String>,
    pub trees: HashMap<String, TreeState>,
    /// 검색창 글자. 트리가 거른다.
    pub filter: String,
    pub game_running: bool,
    /// 다음 화면 갱신 때 한 번 보여 줄 알림.
    pub toast: Option<String>,
    pub dialog: Option<Dialog>,
}

impl AppState {
    /// 설정을 읽고 루트를 정해 세션을 연다. 실패하면 `open_error`에 한국어 메시지를 담는다.
    /// 로그 초기화는 호출하는 쪽(`main`)이 먼저 한다.
    pub fn open(paths: AppPaths, args: &[String], debug_build: bool) -> AppState {
        let mut app = AppState::empty(paths, expected_mode(args, debug_build));
        match open_session(&app.paths, args, debug_build) {
            Ok((root, mode, session)) => {
                app.mode = mode;
                app.profiles = read_profiles(&root);
                app.root = Some(root);
                app.session = Some(session);
            }
            Err(OpenError::Env(e)) => app.open_error = Some(messages::env_error(&e)),
            Err(OpenError::Session(e)) => app.open_error = Some(messages::session_error(&e)),
        }
        if let Some(e) = &app.open_error {
            tracing::error!("세션 열기 실패: {e}");
        }
        app
    }

    /// 세션을 열기 전 단계(경로 계산 등)에서 실패했을 때의 상태. 오류 창만 보여 준다.
    pub fn failed(message: String, paths: AppPaths, mode: RunMode) -> AppState {
        let mut app = AppState::empty(paths, mode);
        app.open_error = Some(message);
        app
    }

    fn empty(paths: AppPaths, mode: RunMode) -> AppState {
        AppState {
            session: None,
            open_error: None,
            mode,
            paths,
            root: None,
            profiles: Vec::new(),
            selected_file: None,
            trees: HashMap::new(),
            filter: String::new(),
            game_running: false,
            toast: None,
            dialog: None,
        }
    }

    pub fn title(&self) -> String {
        window_title(self.session.as_ref().map(Session::profile), self.mode)
    }

    /// 세션의 파일 순서(이름순) 그대로 목록 항목을 만든다.
    pub fn file_entries(&self) -> Vec<FileEntry> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let dirty = session.dirty_files();
        session
            .files()
            .map(|f| {
                let is_dirty = dirty.contains(&f.name);
                let parse_failed = f.doc.is_err();
                FileEntry {
                    name: f.name.clone(),
                    label: file_label(&f.name, is_dirty, parse_failed),
                    dirty: is_dirty,
                    parse_failed,
                }
            })
            .collect()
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
        self.game_running.then_some(messages::GAME_RUNNING_BANNER)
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
        let (Some(session), Some(file)) = (self.session.as_mut(), self.selected_file.as_deref())
        else {
            return;
        };
        if let Err(e) = session.set_value(file, path, v) {
            self.toast = Some(messages::session_error(&e));
        }
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.undo();
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.redo();
        }
    }

    /// 다른 프로필로 바꾸려는 요청. 변경이 남아 있으면 바꿀 수 없다는 알림만 띄운다.
    pub fn request_profile_switch(&mut self, name: &str) {
        let Some(session) = &self.session else {
            return;
        };
        if session.profile() == name {
            return;
        }
        if session.pending_count() > 0 {
            self.toast = Some(messages::session_error(&SessionError::Dirty));
            return;
        }
        self.dialog = Some(Dialog::SwitchProfile(name.to_string()));
    }

    /// 변경 내역(저장 전 미리보기) 대화상자를 요청한다.
    pub fn open_diff_preview(&mut self) {
        if self.session.is_some() {
            self.dialog = Some(Dialog::DiffPreview);
        }
    }

    /// 탐색기로 백업 폴더를 연다. 실패하면 `toast`에 넣는다.
    pub fn open_backup_folder(&mut self) {
        let dir = &self.paths.backups_dir;
        if let Err(e) = std::process::Command::new("explorer.exe").arg(dir).spawn() {
            self.toast = Some(messages::open_backups_failed(&e.to_string()));
        }
    }

    /// 프로필이 바뀐 뒤(대화상자 계층이 전환한 뒤) 목록과 선택을 다시 맞춘다.
    pub fn refresh_after_profile_change(&mut self) {
        if let Some(root) = &self.root {
            self.profiles = read_profiles(root);
        }
        self.selected_file = None;
        self.trees.clear();
    }

    /// 알림을 꺼내고 비운다. 화면이 한 번 보여 준 뒤 다시 띄우지 않는다.
    pub fn take_toast(&mut self) -> Option<String> {
        self.toast.take()
    }
}

/// `resolve_root`와 같은 규칙으로 정한 실행 모드. 루트를 정하기 전에 실패해도 제목에 쓴다.
pub fn expected_mode(args: &[String], debug_build: bool) -> RunMode {
    if debug_build && !args.iter().any(|a| a == "--real") {
        RunMode::Sandbox
    } else {
        RunMode::Real
    }
}

enum OpenError {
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
    args: &[String],
    debug_build: bool,
) -> Result<(PathBuf, RunMode, Session), OpenError> {
    let config = AppConfig::load(&paths.config_file)?;
    let (root, mode) = resolve_root(args, paths, &config, debug_build)?;
    let xvm_root = XvmRoot::open(&root).map_err(SessionError::from)?;
    let session = Session::open(xvm_root, BackupStore::new(paths.backups_dir.clone()))?;
    Ok((root, mode, session))
}

/// 프로필 목록. 읽지 못하면 비워 두고 로그만 남긴다(편집에는 지장이 없다).
fn read_profiles(root: &Path) -> Vec<String> {
    let listed = XvmRoot::open(root).and_then(|r| list_profiles(&r));
    match listed {
        Ok(list) => list.into_iter().map(|p| p.name).collect(),
        Err(e) => {
            tracing::warn!("프로필 목록을 읽지 못했습니다: {e}");
            Vec::new()
        }
    }
}
