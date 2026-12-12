#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath, ValueType};
use xvm_app::app_state::{AppState, Dialog, FileEntry, file_label, window_title};
use xvm_app::env::{AppPaths, RunMode};
use xvm_app::input_rules::parse_number_input;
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

fn find_path(app: &AppState, file: &str, key: &str) -> NodePath {
    app.session
        .as_ref()
        .unwrap()
        .search(key)
        .into_iter()
        .find(|l| l.file == file && l.path.to_string().ends_with(key))
        .unwrap()
        .path
}

#[test]
fn go_to_selects_reveals_and_requests_scroll() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("@xvm.xc");
    let target = Location {
        file: "hangar.xc".into(),
        path: p("hangar.showBuyPremiumButton"),
    };
    app.go_to(&target);
    assert_eq!(app.selected_file.as_deref(), Some("hangar.xc"));
    assert!(app.trees["hangar.xc"].is_expanded(&p("hangar")));
    assert_eq!(app.take_scroll_to(), Some(target.path.clone()));
    assert_eq!(app.take_scroll_to(), None);
}

#[test]
fn go_to_unknown_file_is_ignored() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    app.go_to(&Location {
        file: "nope.xc".into(),
        path: p("a"),
    });
    assert_eq!(app.selected_file.as_deref(), Some("hangar.xc"));
    assert_eq!(app.take_scroll_to(), None);
}

#[test]
fn toggle_flips_selected_file_tree() {
    let (_tmp, _src, mut app) = open_app();
    app.toggle(&p("hangar"));
    app.select_file("hangar.xc");
    app.toggle(&p("hangar"));
    assert!(app.trees["hangar.xc"].is_expanded(&p("hangar")));
    app.toggle(&p("hangar"));
    assert!(!app.trees["hangar.xc"].is_expanded(&p("hangar")));
}

#[test]
fn file_description_of_selected_file() {
    let (_tmp, _src, mut app) = open_app();
    assert_eq!(app.file_description(), None);
    app.select_file("hangar.xc");
    let expected = app
        .session
        .as_ref()
        .unwrap()
        .files()
        .find(|f| f.name == "hangar.xc")
        .unwrap()
        .descriptions
        .file
        .clone();
    assert!(expected.is_some());
    assert_eq!(app.file_description(), expected);
}

#[test]
fn commit_number_valid_and_invalid() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    let path = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&path, ValueType::Number { quoted: false }, "abc");
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.input_error(&path),
        Some(parse_number_input("abc").unwrap_err().as_str())
    );
    app.commit_input(&path, ValueType::Number { quoted: false }, " 55 ");
    assert_eq!(app.pending_count(), 1);
    assert_eq!(app.input_error(&path), None);
    let s = app.session.as_ref().unwrap();
    assert_eq!(s.pending_text("hangar.xc", &path), Some("55"));
}

#[test]
fn clear_input_error_on_edit() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    let path = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&path, ValueType::Number { quoted: false }, "x");
    assert!(app.input_error(&path).is_some());
    app.clear_input_error(&path);
    assert_eq!(app.input_error(&path), None);
}

#[test]
fn commit_unchanged_text_makes_no_edit() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    let path = find_path(&app, "hangar.xc", "lockerIconsFolder");
    app.commit_input(&path, ValueType::Text, "xvm://res/locker/");
    assert_eq!(app.pending_count(), 0);
    assert!(!app.can_undo());
    app.commit_input(&path, ValueType::Text, "a\"b");
    let s = app.session.as_ref().unwrap();
    assert_eq!(s.pending_text("hangar.xc", &path), Some("\"a\\\"b\""));
}

#[test]
fn commit_color_keeps_prefix() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    let path = find_path(&app, "hangar.xc", "shadow.color");
    app.commit_input(&path, ValueType::Color, "#ff6655");
    let s = app.session.as_ref().unwrap();
    assert_eq!(s.pending_text("hangar.xc", &path), Some("\"0xFF6655\""));
    app.commit_input(&path, ValueType::Color, "zz");
    assert!(app.input_error(&path).is_some());
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn commit_input_at_other_file_and_current_display() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("@xvm.xc");
    let path = find_path(&app, "hangar.xc", "shadow.alpha");
    assert_eq!(
        app.current_display("hangar.xc", &path).as_deref(),
        Some("70")
    );
    app.commit_input_at(
        "hangar.xc",
        &path,
        ValueType::Number { quoted: false },
        "abc",
    );
    assert!(
        app.input_errors
            .contains_key(&("hangar.xc".to_string(), path.clone()))
    );
    app.commit_input_at(
        "hangar.xc",
        &path,
        ValueType::Number { quoted: false },
        "71",
    );
    assert_eq!(
        app.current_display("hangar.xc", &path).as_deref(),
        Some("71")
    );
    assert_eq!(app.pending_count(), 1);
    assert!(app.input_errors.is_empty());
}
