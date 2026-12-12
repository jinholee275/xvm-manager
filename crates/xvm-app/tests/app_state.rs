#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath};
use xvm_app::app_state::{AppState, Dialog, FileEntry, file_label, window_title};
use xvm_app::env::{AppPaths, RunMode};
use xvm_app::messages::{self, GAME_RUNNING_BANNER};
use xvm_session::SessionError;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for ent in fs::read_dir(from).unwrap() {
        let ent = ent.unwrap();
        let dest = to.join(ent.file_name());
        if ent.file_type().unwrap().is_dir() {
            copy_dir(&ent.path(), &dest);
        } else {
            fs::copy(ent.path(), dest).unwrap();
        }
    }
}

/// fixture를 TempDir의 `src`로 복사하고, `home/config.toml`이 그 사본을 가리키게 한다.
/// `prepare`로 앱을 열기 전에 사본을 바꿀 수 있다.
fn home_with(prepare: impl FnOnce(&Path)) -> (TempDir, PathBuf, AppPaths) {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    copy_dir(&fixtures().join("xvm"), &src);
    prepare(&src);
    let paths = AppPaths::new(tmp.path().join("home"));
    fs::create_dir_all(&paths.base).unwrap();
    fs::write(&paths.config_file, format!("root = '{}'\n", src.display())).unwrap();
    (tmp, src, paths)
}

fn open_app() -> (TempDir, PathBuf, AppState) {
    let (tmp, src, paths) = home_with(|_| {});
    let app = AppState::open(paths, &[], true);
    (tmp, src, app)
}

fn p(s: &str) -> NodePath {
    NodePath::from_dotted(s)
}

fn entry<'a>(entries: &'a [FileEntry], name: &str) -> &'a FileEntry {
    entries.iter().find(|e| e.name == name).unwrap()
}

#[test]
fn title_has_profile_and_sandbox_suffix() {
    assert_eq!(
        window_title(Some("default"), RunMode::Sandbox),
        "XVM Manager — default (샌드박스)"
    );
    assert_eq!(
        window_title(Some("default"), RunMode::Real),
        "XVM Manager — default"
    );
    assert_eq!(
        window_title(None, RunMode::Sandbox),
        "XVM Manager (샌드박스)"
    );
    assert_eq!(window_title(None, RunMode::Real), "XVM Manager");
}

#[test]
fn file_label_markers() {
    assert_eq!(file_label("a.xc", false, false), "a.xc");
    assert_eq!(file_label("a.xc", true, false), "a.xc ●");
    assert_eq!(file_label("a.xc", false, true), "a.xc ⚠");
}

#[test]
fn pending_status_text() {
    assert_eq!(messages::pending_status(0), "변경 0건");
    assert_eq!(messages::pending_status(12), "변경 12건");
}

#[test]
fn open_debug_uses_sandbox_and_lists_files() {
    let (_tmp, src, app) = open_app();
    let before = fs::metadata(src.join("xvm.xc"))
        .unwrap()
        .modified()
        .unwrap();
    assert!(app.open_error.is_none(), "{:?}", app.open_error);
    assert_eq!(app.mode, RunMode::Sandbox);
    assert!(app.paths.sandbox_root.join("xvm.xc").exists());
    assert_eq!(app.title(), "XVM Manager — default (샌드박스)");
    let entries = app.file_entries();
    assert_eq!(entries.len(), 46);
    assert!(entries.iter().all(|e| e.label == e.name));
    assert_eq!(app.profiles, vec!["default".to_string()]);
    assert_eq!(app.pending_count(), 0);
    assert!(!app.can_save());
    assert!(!app.can_undo());
    assert!(!app.can_redo());
    let after = fs::metadata(src.join("xvm.xc"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(before, after);
}

#[test]
fn open_bad_config_shows_error_and_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().join("home"));
    fs::create_dir_all(&paths.base).unwrap();
    fs::write(&paths.config_file, "root = ").unwrap();
    let app = AppState::open(paths.clone(), &[], true);
    assert!(app.session.is_none());
    let msg = app.open_error.clone().unwrap();
    assert!(msg.contains("설정 파일 형식이 올바르지 않습니다"), "{msg}");
    assert!(!paths.sandbox_root.exists());
    assert!(!paths.backups_dir.exists());
    assert_eq!(app.title(), "XVM Manager (샌드박스)");
    assert!(app.file_entries().is_empty());
}

#[test]
fn open_missing_root_shows_error() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().join("home"));
    fs::create_dir_all(&paths.base).unwrap();
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    fs::write(
        &paths.config_file,
        format!("root = '{}'\n", empty.display()),
    )
    .unwrap();
    let app = AppState::open(paths.clone(), &[], true);
    assert!(app.session.is_none());
    assert!(
        app.open_error
            .unwrap()
            .contains("xvm.xc를 찾을 수 없습니다")
    );
    assert!(!paths.sandbox_root.exists());
}

#[test]
fn parse_failed_file_is_marked() {
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(src.join("default").join("zz_broken.xc"), "{ \"a\": ").unwrap();
    });
    let app = AppState::open(paths, &[], true);
    let entries = app.file_entries();
    let e = entry(&entries, "zz_broken.xc");
    assert_eq!(e.label, "zz_broken.xc ⚠");
    assert!(e.parse_failed);
}

#[test]
fn edit_marks_file_dirty_and_undo_redo() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    assert_eq!(app.selected_file.as_deref(), Some("hangar.xc"));
    app.set_value(&p("hangar.showBuyPremiumButton"), NewValue::Bool(false));
    assert!(app.toast.is_none(), "{:?}", app.toast);
    assert_eq!(app.pending_count(), 1);
    assert!(app.can_save());
    assert_eq!(entry(&app.file_entries(), "hangar.xc").label, "hangar.xc ●");
    assert!(app.can_undo());
    app.undo();
    assert_eq!(app.pending_count(), 0);
    assert!(app.can_redo());
    app.redo();
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn select_file_creates_tree_state() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    assert!(app.trees.contains_key("hangar.xc"));
    app.select_file("no_such_file.xc");
    assert_eq!(app.selected_file.as_deref(), Some("hangar.xc"));
}

#[test]
fn set_value_error_goes_to_toast() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    let path = p("hangar.noSuchKey");
    app.set_value(&path, NewValue::Bool(false));
    let expected = messages::session_error(&SessionError::NoSuchPath(Location {
        file: "hangar.xc".into(),
        path,
    }));
    assert_eq!(app.toast.as_deref(), Some(expected.as_str()));
    assert_eq!(app.pending_count(), 0);
}

#[test]
fn profile_switch_request() {
    let (_tmp, _src, mut app) = open_app();
    app.request_profile_switch("default");
    assert_eq!(app.dialog, None);
    app.request_profile_switch("other");
    assert_eq!(app.dialog, Some(Dialog::SwitchProfile("other".into())));

    app.dialog = None;
    app.select_file("hangar.xc");
    app.set_value(&p("hangar.showBuyPremiumButton"), NewValue::Bool(false));
    app.request_profile_switch("other");
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.toast.as_deref(),
        Some(messages::session_error(&SessionError::Dirty).as_str())
    );
}

#[test]
fn diff_preview_request_and_banner() {
    let (_tmp, _src, mut app) = open_app();
    app.open_diff_preview();
    assert_eq!(app.dialog, Some(Dialog::DiffPreview));
    assert_eq!(app.banner(), None);
    app.game_running = true;
    assert_eq!(app.banner(), Some(GAME_RUNNING_BANNER));
    assert_eq!(
        GAME_RUNNING_BANNER,
        "⚠ 게임 실행 중: 저장하면 게임이 설정을 바로 다시 읽습니다"
    );
}

#[test]
fn take_toast_clears() {
    let (_tmp, _src, mut app) = open_app();
    app.toast = Some("x".into());
    assert_eq!(app.take_toast().as_deref(), Some("x"));
    assert!(app.toast.is_none());
}

#[test]
fn failed_state_has_no_session() {
    let app = AppState::failed(
        "오류".into(),
        AppPaths::new(PathBuf::from("h")),
        RunMode::Sandbox,
    );
    assert!(app.session.is_none());
    assert_eq!(app.open_error.as_deref(), Some("오류"));
    assert_eq!(app.title(), "XVM Manager (샌드박스)");
}
