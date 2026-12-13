#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath, ValueType};
use xvm_app::app_state::{
    AppState, CloseDecision, CommitOutcome, Dialog, EditOutcome, EditorSnapshot, FileEntry,
    GateDecision, GateRequest, close_guard, file_label, gate, save_button_enabled, window_title,
};
use xvm_app::env::{AppConfig, AppPaths, EnvError, RunMode};
use xvm_app::i18n::{Catalog, Lang, detect_system_lang};
use xvm_app::input_rules::parse_number_input;
use xvm_app::messages;
use xvm_app::prefs::ThemePref;
use xvm_app::tree_model::{FileView, RowKind};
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
    fs::write(
        &paths.config_file,
        format!("root = '{}'\nlanguage = 'ko'\n", src.display()),
    )
    .unwrap();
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
fn file_entries_title_and_subtitle() {
    let (_tmp, _src, mut app) = open_app();
    let entries = app.file_entries();
    let hit_log = entry(&entries, "hitLog.xc");
    assert_eq!(hit_log.title, "준 피해 기록");
    assert_eq!(hit_log.subtitle.as_deref(), Some("hitLog.xc"));
    app.select_file("hitLog.xc");
    assert_eq!(
        app.file_summary().as_deref(),
        Some("전투에서 내가 준 피해를 기록하는 목록을 설정합니다.")
    );
}

#[test]
fn file_entries_unknown_file_title_is_name() {
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(src.join("default/myCustom.xc"), "{}").unwrap();
    });
    let app = AppState::open(paths, &[], true);
    let entries = app.file_entries();
    let custom = entry(&entries, "myCustom.xc");
    assert_eq!(custom.title, "myCustom.xc");
    assert_eq!(custom.subtitle, None);
}

#[test]
fn sidebar_filter_by_title() {
    let (_tmp, _src, mut app) = open_app();
    app.filter = "준 피해 기록".into();
    let entries = app.sidebar_entries();
    assert!(entries.iter().any(|entry| entry.name == "hitLog.xc"));
}

#[test]
fn sidebar_filter_matches_file_content() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    app.filter = "showselfdamage".into();
    let entries = app.sidebar_entries();
    assert!(entries.iter().any(|entry| entry.name == "hitLog.xc"));
}

#[test]
fn sidebar_filter_matches_inherited_rows() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    app.filter = "hitLogBackground.width".into();
    let entries = app.sidebar_entries();
    assert!(
        entries
            .iter()
            .any(|entry| entry.name == "battleLabelsTemplates.xc")
    );
}

#[test]
fn sidebar_content_match_follows_edits() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hitLog.xc");
    app.filter = "98765".into();
    let hangar_matches = |app: &mut AppState| {
        app.sidebar_entries()
            .iter()
            .any(|entry| entry.name == "hangar.xc")
    };
    assert!(!hangar_matches(&mut app));

    let path = p("hangar.lowAmmoPercentage");
    app.select_file("hangar.xc");
    app.set_value(&path, NewValue::Number("98765".into()));
    assert_eq!(app.pending_count(), 1);
    app.select_file("hitLog.xc");
    assert!(hangar_matches(&mut app));

    assert!(app.undo());
    app.select_file("hitLog.xc");
    assert!(!hangar_matches(&mut app));

    assert!(app.redo());
    app.select_file("hitLog.xc");
    assert!(hangar_matches(&mut app));
    app.open_diff_preview();
    app.confirm_save();
    assert_eq!(app.pending_count(), 0);
    assert!(!entry(&app.sidebar_entries(), "hangar.xc").dirty);
}

#[test]
fn sidebar_content_match_follows_language() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    app.filter = "스스로 입힌 피해".into();
    let entries = app.sidebar_entries();
    assert!(entries.iter().any(|entry| entry.name == "hitLog.xc"));

    app.set_language(Lang::En);
    let entries = app.sidebar_entries();
    assert!(!entries.iter().any(|entry| entry.name == "hitLog.xc"));
}

#[test]
fn sidebar_parse_failed_file_only_matches_its_name() {
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(src.join("default/broken.xc"), r#"{"uniquebrokenkey":"#).unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    app.select_file("hangar.xc");
    app.filter = "uniquebrokenkey".into();
    assert!(
        !app.sidebar_entries()
            .iter()
            .any(|entry| entry.name == "broken.xc")
    );

    app.filter = "broken.xc".into();
    assert!(entry(&app.sidebar_entries(), "broken.xc").parse_failed);
}

#[test]
fn sidebar_keeps_selected_file_without_matching_rows() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hitLog.xc");
    app.filter = "매치되지 않는 검색어".into();
    let view = app.file_view().unwrap();
    assert!(matches!(&view, FileView::Rows(rows) if rows.is_empty()));
    let entries = app.sidebar_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "hitLog.xc");
}

#[test]
fn row_help_is_reused_until_language_or_session_changes() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hitLog.xc");
    let path = p("hitLog.showSelfDamage");
    let help = |app: &mut AppState| -> Arc<str> {
        let Some(FileView::Rows(rows)) = app.file_view() else {
            panic!("expected rows");
        };
        rows.into_iter()
            .find(|row| row.path == path)
            .unwrap()
            .help
            .unwrap()
    };
    app.filter = "showsel".into();
    let first = help(&mut app);
    app.filter.push_str("fDamage");
    assert!(Arc::ptr_eq(&first, &help(&mut app)));
    assert_eq!(&*first, "내 전차가 스스로 입힌 피해를 기록에 표시합니다.");

    app.set_language(Lang::En);
    let english = help(&mut app);
    assert_eq!(&*english, "Shows damage dealt to your own vehicle.");
    app.dialog = Some(Dialog::Conflict);
    app.reload_after_conflict(snap(false, true, false));
    app.select_file("hitLog.xc");
    let reloaded = help(&mut app);
    assert_eq!(reloaded, english);
    assert!(!Arc::ptr_eq(&reloaded, &english));
}

#[test]
fn fully_expanded_vehicle_names_filter_timing() {
    let (_tmp, _src, mut app) = open_app();
    let file = "vehicleNames.xc";
    app.select_file(file);
    app.trees
        .get_mut(file)
        .unwrap()
        .expand_all(app.session.as_ref().unwrap(), file);
    let Some(FileView::Rows(all)) = app.file_view() else {
        panic!("expected vehicle rows");
    };
    assert!(all.len() > 1_000);

    app.filter = "type59".into();
    let start = Instant::now();
    let filtered = app.file_view();
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(500),
        "vehicleNames.xc 필터에 {elapsed:?} 걸렸습니다"
    );
    let Some(FileView::Rows(matches)) = filtered else {
        panic!("expected filtered rows");
    };
    assert!(matches.iter().any(|row| row.label == "china-Ch01_Type59"));
    eprintln!(
        "vehicleNames.xc: {}행에서 {}행을 표시, 캐시 준비 후 필터 1회 {elapsed:?}",
        all.len(),
        matches.len()
    );
}

#[test]
fn language_switch_changes_titles() {
    let (_tmp, _src, mut app) = open_app();
    app.set_language(Lang::En);
    assert_eq!(entry(&app.file_entries(), "hitLog.xc").title, "Hit log");
}

#[test]
fn title_has_profile_and_sandbox_suffix() {
    assert_eq!(
        window_title(Catalog::get(Lang::Ko), Some("default"), RunMode::Sandbox),
        "XVM Manager — default (샌드박스)"
    );
    assert_eq!(
        window_title(Catalog::get(Lang::Ko), Some("default"), RunMode::Real),
        "XVM Manager — default (실제 폴더)"
    );
    assert_eq!(
        window_title(Catalog::get(Lang::Ko), None, RunMode::Sandbox),
        "XVM Manager (샌드박스)"
    );
    assert_eq!(
        window_title(Catalog::get(Lang::Ko), None, RunMode::Real),
        "XVM Manager (실제 폴더)"
    );
}

#[test]
fn file_label_markers() {
    assert_eq!(file_label("a.xc", false, false), "a.xc");
    assert_eq!(file_label("a.xc", true, false), "a.xc ●");
    assert_eq!(file_label("a.xc", false, true), "a.xc ⚠");
}

#[test]
fn pending_status_text() {
    assert_eq!(
        messages::pending_status(Catalog::get(Lang::Ko), 0),
        "변경 0건"
    );
    assert_eq!(
        messages::pending_status(Catalog::get(Lang::Ko), 12),
        "변경 12건"
    );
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
    assert!(entries.iter().all(|e| e.label == e.title));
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
    let msg = app.open_error_message().unwrap();
    assert!(
        msg.starts_with(app.cat().ui("env_bad_config").split('{').next().unwrap()),
        "{msg}"
    );
    assert!(!paths.sandbox_root.exists());
    assert!(!paths.backups_dir.exists());
    assert_eq!(app.title(), window_title(app.cat(), None, RunMode::Sandbox));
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
        format!("root = '{}'\nlanguage = 'ko'\n", empty.display()),
    )
    .unwrap();
    let app = AppState::open(paths.clone(), &[], true);
    assert!(app.session.is_none());
    assert!(
        app.open_error_message()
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
    let entries = app.file_entries();
    let hangar = entry(&entries, "hangar.xc");
    assert_eq!(hangar.label, format!("{} ●", hangar.title));
    assert!(app.can_undo());
    assert!(app.undo());
    assert_eq!(app.pending_count(), 0);
    assert!(!app.undo());
    assert!(app.can_redo());
    assert!(app.redo());
    assert_eq!(app.pending_count(), 1);
    assert!(!app.redo());
}

#[test]
fn set_language_keeps_session_state() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let selected_file = app.selected_file.clone();

    app.set_language(Lang::En);

    assert_eq!(app.pending_count(), 1);
    assert!(app.can_undo());
    assert_eq!(app.selected_file, selected_file);
    assert_eq!(app.title(), "XVM Manager — default (Sandbox)");
}

#[test]
fn set_language_persists() {
    let (_tmp, _src, mut app) = open_app();
    app.set_language(Lang::Ja);
    let config = AppConfig::load(&app.paths.config_file).unwrap();
    assert_eq!(config.language, Some(Lang::Ja));
}

#[test]
fn set_theme_persists() {
    let (_tmp, _src, mut app) = open_app();
    app.set_theme(ThemePref::Dark);
    let config = AppConfig::load(&app.paths.config_file).unwrap();
    assert_eq!(config.theme, ThemePref::Dark);
    assert_eq!(config.language, Some(Lang::Ko));
}

#[test]
fn set_theme_does_not_pin_detected_language() {
    let (_tmp, src, paths) = home_with(|_| {});
    fs::write(&paths.config_file, format!("root = '{}'\n", src.display())).unwrap();
    let mut app = AppState::open(paths.clone(), &[], true);
    let detected = detect_system_lang(sys_locale::get_locale().as_deref());
    assert_eq!(app.lang, detected);

    app.set_theme(ThemePref::Dark);

    let config = AppConfig::load(&paths.config_file).unwrap();
    assert_eq!(config.theme, ThemePref::Dark);
    assert_eq!(config.language, None);
    let saved = fs::read_to_string(&paths.config_file).unwrap();
    let document = saved.parse::<toml_edit::DocumentMut>().unwrap();
    assert!(!document.contains_key("language"));

    app.set_language(detected);
    assert_eq!(
        AppConfig::load(&paths.config_file).unwrap().language,
        Some(detected)
    );
}

#[cfg(windows)]
#[test]
fn prefs_save_failure_shows_toast_and_applies() {
    let (_tmp, _src, mut app) = open_app();
    app.set_language(Lang::En);
    let path = app.paths.config_file.clone();
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut readonly = writable.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();

    app.set_theme(ThemePref::Light);

    fs::set_permissions(&path, writable).unwrap();
    assert_eq!(app.theme, ThemePref::Light);
    let toast = app.take_toast().unwrap();
    assert!(toast.starts_with("Could not save settings:"), "{toast}");
    assert!(
        toast.contains("Changes apply only for this session."),
        "{toast}"
    );
    assert!(
        toast.contains("The settings file was not changed."),
        "{toast}"
    );
    assert!(
        !toast.contains(Catalog::get(Lang::En).ui("untouched")),
        "{toast}"
    );
    assert_eq!(AppConfig::load(&path).unwrap().theme, ThemePref::System);
}

#[test]
fn settings_dialog_goes_through_gate() {
    let (_tmp, _src, mut app) = open_app();
    app.set_language(Lang::En);
    app.request_settings(snap(true, true, true));
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.take_toast().as_deref(),
        Some(Catalog::get(Lang::En).ui("finish_input_first"))
    );

    app.request_settings(snap(false, false, true));
    assert_eq!(app.dialog, None);
    app.request_settings(snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::Settings));
}

#[test]
fn language_from_config_or_system() {
    let (_tmp, _src, paths) = home_with(|_| {});
    let original = fs::read_to_string(&paths.config_file).unwrap();
    fs::write(
        &paths.config_file,
        original.replace("language = 'ko'", "language = 'ru'"),
    )
    .unwrap();
    assert_eq!(AppState::open(paths.clone(), &[], true).lang, Lang::Ru);

    fs::write(
        &paths.config_file,
        original.replace("language = 'ko'\n", ""),
    )
    .unwrap();
    let system = detect_system_lang(sys_locale::get_locale().as_deref());
    assert_eq!(AppState::open(paths, &[], true).lang, system);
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
    let expected = messages::session_error(
        Catalog::get(Lang::Ko),
        &SessionError::NoSuchPath(Location {
            file: "hangar.xc".into(),
            path,
        }),
    );
    assert_eq!(app.toast.as_deref(), Some(expected.as_str()));
    assert_eq!(app.pending_count(), 0);
}

#[test]
fn profile_switch_request() {
    let (_tmp, _src, mut app) = open_app();
    app.request_profile_switch("default", snap(false, true, false));
    assert_eq!(app.dialog, None);
    app.request_profile_switch("other", snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::SwitchProfile("other".into())));

    app.dialog = None;
    app.select_file("hangar.xc");
    app.set_value(&p("hangar.showBuyPremiumButton"), NewValue::Bool(false));
    app.request_profile_switch("other", snap(false, true, false));
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.toast.as_deref(),
        Some(messages::session_error(Catalog::get(Lang::Ko), &SessionError::Dirty).as_str())
    );
}

#[test]
fn diff_preview_request_and_banner() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hangar.xc");
    app.set_value(&p("hangar.showBuyPremiumButton"), NewValue::Bool(false));
    app.open_diff_preview();
    assert_eq!(app.dialog, Some(Dialog::DiffPreview));
    assert_eq!(app.banner(), None);
    app.game_running = true;
    assert_eq!(
        app.banner(),
        Some(Catalog::get(Lang::Ko).ui("game_running_banner"))
    );
    assert_eq!(
        Catalog::get(Lang::Ko).ui("game_running_banner"),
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
        EnvError::NoAppData,
        AppPaths::new(PathBuf::from("h")),
        RunMode::Sandbox,
    );
    assert!(app.session.is_none());
    assert_eq!(
        app.open_error_message().as_deref(),
        Some(app.cat().ui("env_no_app_data"))
    );
    assert_eq!(app.title(), window_title(app.cat(), None, RunMode::Sandbox));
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
    app.filter = "source-only search".into();
    let target = Location {
        file: "hangar.xc".into(),
        path: p("hangar.showBuyPremiumButton"),
    };
    app.go_to(&target);
    assert_eq!(app.selected_file.as_deref(), Some("hangar.xc"));
    assert!(app.filter.is_empty());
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
        Some(parse_number_input("abc").unwrap_err().message(app.cat()))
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

// ---- Task 9: 저장 흐름과 대화상자 ----

const PREMIUM: &str = "hangar.showBuyPremiumButton";

/// `alt` 프로필(default 사본)이 있는 루트로 앱을 연다.
fn open_app_with_alt() -> (TempDir, PathBuf, AppState) {
    let (tmp, src, paths) = home_with(|src| copy_dir(&src.join("default"), &src.join("alt")));
    let app = AppState::open(paths, &[], true);
    assert!(app.open_error.is_none(), "{:?}", app.open_error);
    (tmp, src, app)
}

fn edit_premium(app: &mut AppState) {
    app.select_file("hangar.xc");
    app.set_value(&p(PREMIUM), NewValue::Bool(false));
    assert_eq!(app.pending_count(), 1);
}

fn backup_dirs(app: &AppState) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(app.backups_dir()) else {
        return Vec::new();
    };
    rd.map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect()
}

fn sandbox_file(app: &AppState, rel: &str) -> PathBuf {
    app.paths.sandbox_root.join(rel)
}

#[test]
fn close_guard_by_pending_count() {
    assert_eq!(close_guard(0), CloseDecision::CloseNow);
    assert_eq!(close_guard(3), CloseDecision::AskConfirm);
}

#[test]
fn request_close_asks_only_with_changes() {
    let (_tmp, _src, mut app) = open_app();
    assert_eq!(app.request_close(false), CloseDecision::CloseNow);
    assert_eq!(app.dialog, None);
    edit_premium(&mut app);
    assert_eq!(app.request_close(false), CloseDecision::AskConfirm);
    assert_eq!(app.dialog, Some(Dialog::CloseConfirm));
    app.cancel_dialog();
    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn diff_preview_without_changes_shows_toast() {
    let (_tmp, _src, mut app) = open_app();
    app.open_diff_preview();
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.toast.as_deref(),
        Some(Catalog::get(Lang::Ko).ui("no_changes"))
    );
    assert_eq!(
        Catalog::get(Lang::Ko).ui("no_changes"),
        "저장할 변경이 없습니다."
    );
}

#[test]
fn diff_sections_group_by_file() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&alpha, ValueType::Number { quoted: false }, "55");
    let sections = app.diff_sections();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].0, "hangar.xc");
    assert_eq!(sections[0].1.len(), 2);
    assert!(
        sections[0].1.contains(&format!("{PREMIUM}: true → false")),
        "{:?}",
        sections[0].1
    );
    assert!(sections[0].1.contains(&format!("{alpha}: 70 → 55")));
}

#[test]
fn diff_line_format() {
    assert_eq!(
        messages::diff_line(Catalog::get(Lang::Ko), &p("a.b"), "1", "2"),
        "a.b: 1 → 2"
    );
}

#[test]
fn open_diff_preview_does_not_replace_open_dialog() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    app.dialog = Some(Dialog::Conflict);
    app.open_diff_preview();
    assert_eq!(app.dialog, Some(Dialog::Conflict));
}

#[test]
fn undo_redo_blocked_while_dialog_open() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    app.open_diff_preview();
    assert!(!app.undo());
    assert_eq!(app.pending_count(), 1);
    app.cancel_dialog();
    app.undo();
    assert_eq!(app.pending_count(), 0);
    app.dialog = Some(Dialog::CloseConfirm);
    assert!(!app.redo());
    assert_eq!(app.pending_count(), 0);
    app.cancel_dialog();
    app.redo();
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn confirm_save_writes_only_sandbox_and_backs_up() {
    let (_tmp, src, mut app) = open_app();
    let src_before = fs::read(src.join("default/hangar.xc")).unwrap();
    let sandbox = sandbox_file(&app, "default/hangar.xc");
    let sandbox_before = fs::read(&sandbox).unwrap();
    assert_eq!(src_before, sandbox_before);
    let backups_before = backup_dirs(&app).len();

    edit_premium(&mut app);
    app.open_diff_preview();
    app.confirm_save();

    let expected = "1개 파일 저장, 0개 실패\nhangar.xc: 저장했습니다.";
    assert_eq!(app.dialog, Some(Dialog::SaveResult(expected.into())));
    assert_eq!(app.pending_count(), 0);
    let entries = app.file_entries();
    let hangar = entry(&entries, "hangar.xc");
    assert_eq!(hangar.label, hangar.title);
    assert_eq!(
        messages::pending_status(Catalog::get(Lang::Ko), app.pending_count()),
        "변경 0건"
    );

    let sandbox_after = fs::read(&sandbox).unwrap();
    assert_ne!(sandbox_after, sandbox_before);
    assert_eq!(fs::read(src.join("default/hangar.xc")).unwrap(), src_before);
    assert_eq!(backup_dirs(&app).len(), backups_before + 1);
    assert_eq!(
        app.current_display("hangar.xc", &p(PREMIUM)).as_deref(),
        Some("false")
    );
}

#[test]
fn confirm_save_conflict_leaves_file_untouched() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let sandbox = sandbox_file(&app, "default/hangar.xc");
    let mut bytes = fs::read(&sandbox).unwrap();
    bytes.push(b' ');
    fs::write(&sandbox, &bytes).unwrap();

    app.open_diff_preview();
    app.confirm_save();

    assert_eq!(app.dialog, Some(Dialog::Conflict));
    assert_eq!(fs::read(&sandbox).unwrap(), bytes);
    assert_eq!(app.pending_count(), 1);
    let text = app.last_save_text.clone().unwrap();
    assert!(text.starts_with("0개 파일 저장, 1개 실패"), "{text}");
    assert!(
        text.contains("hangar.xc: 다른 프로그램이 파일을 바꿨습니다"),
        "{text}"
    );
}

#[test]
fn reload_after_conflict_discards_edits_and_resets_view() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&alpha, ValueType::Number { quoted: false }, "x");
    assert!(!app.input_errors.is_empty());
    let sandbox = sandbox_file(&app, "default/hangar.xc");
    let mut bytes = fs::read(&sandbox).unwrap();
    bytes.push(b' ');
    fs::write(&sandbox, &bytes).unwrap();
    app.open_diff_preview();
    app.confirm_save();
    assert_eq!(app.dialog, Some(Dialog::Conflict));
    let generation = app.view_generation;

    app.reload_after_conflict(snap(false, true, false));

    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 0);
    assert!(!app.can_undo());
    assert_eq!(app.selected_file, None);
    assert!(app.trees.is_empty());
    assert!(app.input_errors.is_empty());
    assert!(app.view_generation > generation);
    assert_eq!(fs::read(&sandbox).unwrap(), bytes);
    // 다시 불러온 뒤에는 바뀐 디스크 내용 기준으로 저장할 수 있다.
    edit_premium(&mut app);
    app.open_diff_preview();
    app.confirm_save();
    assert!(matches!(app.dialog, Some(Dialog::SaveResult(_))));
}

#[test]
fn switch_prompt_text() {
    assert_eq!(
        messages::switch_profile_prompt(Catalog::get(Lang::Ko), "alt"),
        "'alt' 프로필로 전환합니다. xvm.xc를 바꾸기 전에 백업합니다."
    );
}

#[test]
fn switch_dirty_shows_toast_without_dialog() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    edit_premium(&mut app);
    app.request_profile_switch("alt", snap(false, true, false));
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.toast.as_deref(),
        Some(messages::session_error(Catalog::get(Lang::Ko), &SessionError::Dirty).as_str())
    );
}

#[test]
fn switch_clean_confirms_and_changes_profile() {
    let (_tmp, src, mut app) = open_app_with_alt();
    assert_eq!(app.profiles, vec!["alt".to_string(), "default".to_string()]);
    let src_boot = fs::read(src.join("xvm.xc")).unwrap();
    app.select_file("hangar.xc");
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&alpha, ValueType::Number { quoted: false }, "x");
    let generation = app.view_generation;
    let backups_before = backup_dirs(&app).len();

    app.request_profile_switch("alt", snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::SwitchProfile("alt".into())));
    app.confirm_switch();

    assert_eq!(app.dialog, None);
    assert!(app.toast.is_none(), "{:?}", app.toast);
    assert_eq!(app.session.as_ref().unwrap().profile(), "alt");
    assert_eq!(app.title(), "XVM Manager — alt (샌드박스)");
    assert_eq!(app.selected_file, None);
    assert!(app.trees.is_empty());
    assert!(app.input_errors.is_empty());
    assert!(app.view_generation > generation);
    assert_eq!(backup_dirs(&app).len(), backups_before + 1);
    let boot = fs::read_to_string(sandbox_file(&app, "xvm.xc")).unwrap();
    assert!(boot.contains("alt/@xvm.xc"), "{boot}");
    assert_eq!(fs::read(src.join("xvm.xc")).unwrap(), src_boot);
}

#[test]
fn profile_switch_rebuilds_row_help_cache() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    let help = |app: &mut AppState| {
        app.select_file("hitLog.xc");
        app.filter = "showSelfDamage".into();
        let Some(FileView::Rows(rows)) = app.file_view() else {
            panic!("expected rows");
        };
        rows.into_iter()
            .find(|row| row.path == p("hitLog.showSelfDamage"))
            .unwrap()
            .help
            .unwrap()
    };
    let before = help(&mut app);

    app.request_profile_switch("alt", snap(false, true, false));
    app.confirm_switch();

    assert_eq!(app.session.as_ref().unwrap().profile(), "alt");
    let after = help(&mut app);
    assert_eq!(before, after);
    assert!(!Arc::ptr_eq(&before, &after));
    assert!(Arc::ptr_eq(&after, &help(&mut app)));
}

#[test]
fn switch_unknown_profile_keeps_session() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    app.request_profile_switch("nope", snap(false, true, false));
    app.confirm_switch();
    assert_eq!(app.dialog, None);
    assert_eq!(app.session.as_ref().unwrap().profile(), "default");
    assert!(app.toast.is_some());
}

#[test]
fn switch_backup_incomplete_keeps_switch_and_warns() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    app.select_file("hangar.xc");
    app.dialog = Some(Dialog::SwitchProfile("alt".into()));
    let generation = app.view_generation;
    let err = SessionError::SwitchedBackupIncomplete(xvm_store::StoreError::OutsideRoot(
        "manifest.json".into(),
    ));
    let expected = messages::session_error(Catalog::get(Lang::Ko), &err);
    app.finish_switch(Err(err));
    assert_eq!(app.dialog, None);
    assert_eq!(app.toast.as_deref(), Some(expected.as_str()));
    assert_eq!(app.selected_file, None);
    assert!(app.view_generation > generation);
}

#[test]
fn cancel_switch_keeps_profile() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    app.request_profile_switch("alt", snap(false, true, false));
    app.cancel_dialog();
    assert_eq!(app.dialog, None);
    assert_eq!(app.session.as_ref().unwrap().profile(), "default");
}

#[test]
fn edits_blocked_while_dialog_open() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    app.open_diff_preview();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    app.commit_input(&alpha, ValueType::Number { quoted: false }, "55");
    assert_eq!(app.pending_count(), 1);
    app.set_value(&p(PREMIUM), NewValue::Bool(true));
    assert_eq!(
        app.diff_sections(),
        vec![(
            "hangar.xc".to_string(),
            vec![format!("{PREMIUM}: true → false")]
        )]
    );
}

// ---- Task 9 fix 1: 대화상자 열기 전 입력 확정, 조합 중 입력 보호 ----

fn snap(composing: bool, commit_ok: bool, uncommitted: bool) -> EditorSnapshot {
    EditorSnapshot {
        composing,
        commit_ok,
        uncommitted,
    }
}

const MULTILINE_FILE: &str = "markersAliveNormal.xc";
const MULTILINE_KEY: &str = "def.damageText.blowupMessage";

const DETACH_FILE: &str = "colors.xc";
const DETACH_KEY: &str = "colors.system.enemy_alive";

#[test]
fn request_override_blocked_while_composing() {
    let (_tmp, _src, mut app) = open_app();
    app.request_override_inherited(
        "battleLabelsTemplates.xc",
        &p("def.hitLogBackground"),
        "width",
        snap(true, true, false),
    );
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.take_toast().as_deref(),
        Some(app.cat().ui("finish_input_first"))
    );
}

#[test]
fn override_with_dialog_open_is_ignored() {
    let (_tmp, _src, mut app) = open_app();
    app.dialog = Some(Dialog::Settings);
    app.request_override_inherited(
        "battleLabelsTemplates.xc",
        &p("def.hitLogBackground"),
        "width",
        snap(false, true, false),
    );
    assert_eq!(app.dialog, Some(Dialog::Settings));
    assert_eq!(app.pending_count(), 0);
    assert_eq!(app.take_toast(), None);
}

#[test]
fn override_multiline_value_opens_editor() {
    let file = "override.xc";
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(
            src.join("default").join(file),
            r#"{"base":{"text":"a\nb"},"direct":{"$ref":{"path":"base"}}}"#,
        )
        .unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    let snapshot = snap(false, true, false);
    let path = p("direct.text");
    app.request_override_inherited(file, &p("direct"), "text", snapshot);
    app.open_multiline(file, &path, snapshot);
    assert!(matches!(app.dialog, Some(Dialog::MultiLine { .. })));
    app.confirm_multiline("edited\ntext");
    assert_eq!(
        app.current_display(file, &path).as_deref(),
        Some("edited\ntext")
    );
}

#[test]
fn override_uses_local_choices_and_commits_selection() {
    let file = "carousel.xc";
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(
            src.join("default").join(file),
            r#"{"source":{"cellType":"normal"},"carousel":{"$ref":{"path":"source"}}}"#,
        )
        .unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    let path = p("carousel.cellType");
    app.go_to(&Location {
        file: file.into(),
        path: path.clone(),
    });

    let Some(FileView::Rows(before)) = app.file_view() else {
        panic!("덮어쓰기 전 트리를 읽지 못했습니다");
    };
    let inherited = before.iter().find(|row| row.path == path).unwrap();
    assert!(matches!(inherited.kind, RowKind::Inherited { .. }));
    assert!(inherited.choices.is_none());

    app.request_override_inherited(file, &p("carousel"), "cellType", snap(false, true, false));

    let Some(FileView::Rows(after)) = app.file_view() else {
        panic!("덮어쓴 트리를 읽지 못했습니다");
    };
    let overridden = after.iter().find(|row| row.path == path).unwrap();
    assert!(matches!(
        overridden.kind,
        RowKind::Editable {
            ty: ValueType::Text,
            overridden: Some(_),
            ..
        }
    ));
    assert_eq!(overridden.choices.unwrap(), ["default", "normal", "small"]);
    assert_eq!(app.choice_display(file, &path).as_deref(), Some("normal"));

    assert_eq!(
        app.commit_choice_at(file, &path, "small"),
        CommitOutcome::Applied
    );
    assert_eq!(app.choice_display(file, &path).as_deref(), Some("small"));
    let Some(FileView::Rows(edited)) = app.file_view() else {
        panic!("선택을 적용한 트리를 읽지 못했습니다");
    };
    let edited = edited.iter().find(|row| row.path == path).unwrap();
    assert!(matches!(
        &edited.kind,
        RowKind::Editable { text, overridden: Some(_), .. } if text == r#""small""#
    ));
    assert_eq!(
        app.current_display(file, &p("source.cellType")).as_deref(),
        Some("normal")
    );
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn override_failure_reports_untouched_file() {
    let (_tmp, _src, mut app) = open_app();
    app.request_override_inherited(
        "battleLabelsTemplates.xc",
        &p("def.hitLogBackground"),
        "enabled",
        snap(false, true, false),
    );
    assert_eq!(app.pending_count(), 0);
    assert!(
        app.take_toast()
            .unwrap()
            .contains(app.cat().ui("untouched"))
    );
}

fn detach_row(app: &mut AppState) -> RowKind {
    let Some(FileView::Rows(rows)) = app.file_view() else {
        panic!("색상 행을 읽지 못했습니다");
    };
    rows.into_iter()
        .find(|row| row.path == p(DETACH_KEY))
        .unwrap()
        .kind
}

#[test]
fn detach_turns_row_into_editable_with_origin() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(DETACH_KEY);
    app.go_to(&Location {
        file: DETACH_FILE.into(),
        path: path.clone(),
    });
    app.set_value_at(DETACH_FILE, &p("def.en"), NewValue::Color("123456".into()));
    let RowKind::Macro { preview, .. } = detach_row(&mut app) else {
        panic!("매크로 행이 아닙니다");
    };
    app.request_detach_macro(DETACH_FILE, &path, snap(false, true, false));
    assert_eq!(
        detach_row(&mut app),
        RowKind::Editable {
            ty: ValueType::Color,
            text: "\"0x123456\"".into(),
            dirty: true,
            detached_from: Some("${\"def.en\"}".into()),
            overridden: None,
        },
    );
    assert_eq!(preview, "\"0x123456\"");
    assert_eq!(app.pending_count(), 2);
}

#[test]
fn detach_refused_while_composing() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(DETACH_KEY);
    app.request_detach_macro(DETACH_FILE, &path, snap(true, true, false));
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.take_toast().as_deref(),
        Some(app.cat().ui("finish_input_first"))
    );
}

#[test]
fn request_detach_with_dialog_open_is_ignored() {
    let (_tmp, _src, mut app) = open_app();
    app.dialog = Some(Dialog::Settings);

    app.request_detach_macro(DETACH_FILE, &p(DETACH_KEY), snap(true, true, false));

    assert_eq!(app.dialog, Some(Dialog::Settings));
    assert_eq!(app.pending_count(), 0);
    assert_eq!(app.take_toast(), None);
}

#[test]
fn detached_row_usage_count() {
    let file = "chain.xc";
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(
            src.join("default").join(file),
            r#"{"a": ${"b"}, "b": ${"c"}, "c": 1, "d": ${"c"}}"#,
        )
        .unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    let b = p("b");
    app.go_to(&Location {
        file: file.into(),
        path: b.clone(),
    });
    app.request_detach_macro(file, &b, snap(false, true, false));

    let Some(FileView::Rows(rows)) = app.file_view() else {
        panic!("매크로 체인 행을 읽지 못했습니다");
    };
    let detached = rows.iter().find(|row| row.path == b).unwrap();
    assert!(matches!(detached.kind, RowKind::Editable { .. }));
    assert_eq!(detached.usages, 1);
    assert_eq!(
        rows.iter().find(|row| row.path == p("c")).unwrap().usages,
        1
    );
}

#[test]
fn undo_after_detach_returns_macro_row() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(DETACH_KEY);
    app.go_to(&Location {
        file: DETACH_FILE.into(),
        path: path.clone(),
    });
    let original = detach_row(&mut app);
    app.request_detach_macro(DETACH_FILE, &path, snap(false, true, false));
    assert_eq!(app.pending_count(), 1);
    app.undo();
    assert_eq!(detach_row(&mut app), original);
    assert_eq!(app.pending_count(), 0);
}

#[test]
fn detached_multiline_value_opens_editor() {
    let (_tmp, _src, paths) = home_with(|src| {
        let file = src.join("default").join("extra.xc");
        fs::write(file, r#"{ "text": "a\nb", "copy": ${"text"} }"#).unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    let path = p("copy");
    app.request_detach_macro("extra.xc", &path, snap(false, true, false));
    app.open_multiline("extra.xc", &path, snap(false, true, false));
    assert!(matches!(app.dialog, Some(Dialog::MultiLine { .. })));
    app.confirm_multiline("c\nd");
    assert_eq!(
        app.current_display("extra.xc", &path).as_deref(),
        Some("c\nd")
    );
}

#[test]
fn multiline_confirm_records_one_change() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(MULTILINE_KEY);
    app.open_multiline(MULTILINE_FILE, &path, snap(false, true, false));
    assert_eq!(
        app.dialog,
        Some(Dialog::MultiLine {
            file: MULTILINE_FILE.into(),
            path: path.clone(),
        })
    );
    app.confirm_multiline("{{dmg}}\n{{l10n:blownUp}}");
    assert_eq!(app.pending_count(), 1);
    let session = app.session.as_ref().unwrap();
    let raw = session.pending_text(MULTILINE_FILE, &path).unwrap();
    assert!(raw.contains("\\n"));
    assert!(!raw.contains('\n'));
    assert_eq!(app.dialog, None);
    app.undo();
    assert_eq!(app.pending_count(), 0);
    app.redo();
    assert_eq!(app.pending_count(), 1);
}

#[test]
fn multiline_confirm_normalizes_crlf() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(MULTILINE_KEY);
    app.open_multiline(MULTILINE_FILE, &path, snap(false, true, false));
    app.confirm_multiline("x\r\ny");
    let session = app.session.as_ref().unwrap();
    assert_eq!(
        session.pending_text(MULTILINE_FILE, &path),
        Some("\"x\\ny\"")
    );
}

#[test]
fn multiline_cancel_records_nothing() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(MULTILINE_KEY);
    app.open_multiline(MULTILINE_FILE, &path, snap(false, true, false));
    assert_eq!(
        app.set_value_at(MULTILINE_FILE, &path, NewValue::Text("ignored".into())),
        EditOutcome::BlockedByDialog
    );
    app.cancel_multiline();
    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 0);
    assert!(!app.can_undo());
}

#[test]
fn multiline_same_value_records_nothing() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(MULTILINE_KEY);
    app.open_multiline(MULTILINE_FILE, &path, snap(false, true, false));
    assert!(matches!(app.dialog, Some(Dialog::MultiLine { .. })));
    app.confirm_multiline("{{l10n:blownUp}}\n{{dmg}}");
    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 0);
    assert!(!app.can_undo());
}

#[test]
fn value_with_cr_stays_read_only() {
    let (_tmp, _src, paths) = home_with(|src| {
        let file = src.join("default").join(MULTILINE_FILE);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"{{l10n:blownUp}}\\n{{dmg}}\""));
        fs::write(
            file,
            text.replace("\"{{l10n:blownUp}}\\n{{dmg}}\"", "\"a\\rb\""),
        )
        .unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    let path = p(MULTILINE_KEY);
    assert_eq!(
        app.current_display(MULTILINE_FILE, &path).as_deref(),
        Some("a\rb")
    );
    app.open_multiline(MULTILINE_FILE, &path, snap(false, true, false));
    assert_eq!(app.dialog, None);
}

#[test]
fn multiline_open_refused_while_composing() {
    let (_tmp, _src, mut app) = open_app();
    app.open_multiline(MULTILINE_FILE, &p(MULTILINE_KEY), snap(true, true, false));
    assert_eq!(app.dialog, None);
    assert!(app.take_toast().is_some());
}

#[test]
fn prefs_not_written_when_base_inside_root() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().to_path_buf();
    let base = root.join("home");
    let paths = AppPaths::new(base.clone());
    let error = EnvError::BaseInsideRoot { base, root };
    let mut app = AppState::failed(error, paths.clone(), RunMode::Sandbox);

    app.set_language(Lang::En);
    assert_eq!(app.lang, Lang::En);
    assert!(!paths.config_file.exists());
    assert!(
        app.take_toast()
            .unwrap()
            .contains("Changes apply only for this session.")
    );
    app.set_theme(ThemePref::Dark);
    assert_eq!(app.theme, ThemePref::Dark);
    assert!(!paths.base.exists());
    assert!(app.take_toast().is_some());
}

#[test]
fn prefs_not_written_when_config_cannot_be_read() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().to_path_buf());
    // TOML 자체는 유효하지만 앱 설정으로는 해석할 수 없다.
    let original = "root = false\n";
    fs::write(&paths.config_file, original).unwrap();
    let mut app = AppState::open(paths.clone(), &[], true);

    app.set_language(Lang::En);
    assert_eq!(fs::read_to_string(paths.config_file).unwrap(), original);
    assert!(
        app.take_toast()
            .unwrap()
            .contains("Changes apply only for this session.")
    );
}

#[test]
fn prefs_not_written_when_config_root_is_invalid() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().to_path_buf());
    let original = b"root = 'relative/xvm'\r\n";
    fs::write(&paths.config_file, original).unwrap();
    assert!(matches!(
        AppConfig::load(&paths.config_file),
        Err(EnvError::BadRoot { .. })
    ));
    let mut app = AppState::open(paths.clone(), &[], true);

    app.set_language(Lang::En);
    app.set_theme(ThemePref::Dark);
    assert_eq!(fs::read(paths.config_file).unwrap(), original);
    assert!(
        app.take_toast()
            .unwrap()
            .contains("Changes apply only for this session.")
    );
}

#[test]
fn pending_input_committed_before_profile_switch() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let ty = ValueType::Number { quoted: false };
    app.request_profile_switch("alt", snap(true, true, true));
    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 0);

    // 뷰는 입력을 확정한 결과를 스냅샷으로 전한다.
    let outcome = app.commit_input_at("hangar.xc", &alpha, ty, "55");
    app.request_profile_switch("alt", snap(false, outcome.ok(), false));

    assert_eq!(
        app.current_display("hangar.xc", &alpha).as_deref(),
        Some("55")
    );
    assert_eq!(app.pending_count(), 1);
    assert_eq!(app.dialog, None);
    assert_eq!(
        app.take_toast(),
        Some(messages::session_error(
            Catalog::get(Lang::Ko),
            &SessionError::Dirty
        ))
    );
}

#[test]
fn pending_input_committed_before_reload() {
    let (_tmp, _src, mut app) = open_app();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let ty = ValueType::Number { quoted: false };
    app.dialog = Some(Dialog::Conflict);
    app.reload_after_conflict(snap(true, true, true));
    assert_eq!(app.dialog, Some(Dialog::Conflict));
    app.reload_after_conflict(snap(false, false, true));
    assert_eq!(app.dialog, Some(Dialog::Conflict));

    // 뷰는 충돌 대화상자 상태를 잠시 꺼내 입력을 확정한다.
    let dialog = app.dialog.take();
    let outcome = app.commit_input_at("hangar.xc", &alpha, ty, "55");
    app.dialog = dialog;
    assert_eq!(app.pending_count(), 1);
    app.reload_after_conflict(snap(false, outcome.ok(), false));
    assert_eq!(app.dialog, None);
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.current_display("hangar.xc", &alpha).as_deref(),
        Some("70")
    );
}

#[test]
fn gate_open_dialog_branches() {
    let open = GateRequest::OpenDialog;
    assert_eq!(
        gate(open, snap(false, true, false), 0),
        GateDecision::OpenDialog
    );
    assert_eq!(
        gate(open, snap(false, true, false), 2),
        GateDecision::OpenDialog
    );
    assert_eq!(
        gate(open, snap(true, true, true), 2),
        GateDecision::RefuseComposing
    );
    assert_eq!(
        gate(open, snap(false, false, true), 2),
        GateDecision::RefuseInvalid
    );
    // 조합 중이 우선한다.
    assert_eq!(
        gate(open, snap(true, false, true), 0),
        GateDecision::RefuseComposing
    );
}

#[test]
fn gate_close_branches() {
    let close = GateRequest::Close;
    assert_eq!(
        gate(close, snap(false, true, false), 0),
        GateDecision::CloseNow
    );
    assert_eq!(
        gate(close, snap(false, true, false), 3),
        GateDecision::AskConfirm
    );
    // 변경 0건이어도 확정하지 않은 입력이 있으면 묻는다.
    assert_eq!(
        gate(close, snap(false, true, true), 0),
        GateDecision::AskConfirm
    );
    // 확정에 실패한(형식이 틀린) 입력은 남아 있으므로 묻는다.
    assert_eq!(
        gate(close, snap(false, false, true), 0),
        GateDecision::AskConfirm
    );
    // 조합 중이면 닫지 않는다.
    assert_eq!(
        gate(close, snap(true, true, true), 0),
        GateDecision::RefuseComposing
    );
}

#[test]
fn gate_messages() {
    assert_eq!(
        Catalog::get(Lang::Ko).ui("finish_input_first"),
        "입력을 마친 뒤 다시 시도하세요."
    );
    assert_eq!(
        Catalog::get(Lang::Ko).ui("applied_after_dialog"),
        "대화상자를 닫은 뒤 반영됩니다."
    );
}

#[test]
fn set_value_at_reports_blocked_while_dialog_open() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    app.open_diff_preview();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let r = app.set_value_at("hangar.xc", &alpha, NewValue::Number("55".into()));
    assert_eq!(r, EditOutcome::BlockedByDialog);
    assert_eq!(
        app.toast.as_deref(),
        Some(Catalog::get(Lang::Ko).ui("applied_after_dialog"))
    );
    assert_eq!(app.pending_count(), 1);
    assert_eq!(
        app.current_display("hangar.xc", &alpha).as_deref(),
        Some("70")
    );
    app.cancel_dialog();
    let r = app.set_value_at("hangar.xc", &alpha, NewValue::Number("55".into()));
    assert_eq!(r, EditOutcome::Applied);
    assert_eq!(app.pending_count(), 2);
}

#[test]
fn commit_input_at_outcomes() {
    let (_tmp, _src, mut app) = open_app();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let num = ValueType::Number { quoted: false };
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "70"),
        CommitOutcome::Unchanged
    );
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "x"),
        CommitOutcome::Invalid
    );
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "55"),
        CommitOutcome::Applied
    );
    app.open_diff_preview();
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "56"),
        CommitOutcome::Blocked
    );
    assert_eq!(
        app.current_display("hangar.xc", &alpha).as_deref(),
        Some("55")
    );
    assert!(CommitOutcome::Applied.ok() && CommitOutcome::Unchanged.ok());
    assert!(!CommitOutcome::Invalid.ok() && !CommitOutcome::Blocked.ok());
}

#[test]
fn close_with_uncommitted_buffer_asks_even_without_pending() {
    let (_tmp, _src, mut app) = open_app();
    assert_eq!(app.pending_count(), 0);
    assert_eq!(app.request_close(true), CloseDecision::AskConfirm);
    assert_eq!(app.dialog, Some(Dialog::CloseConfirm));
    assert_eq!(
        app.close_confirm_text(),
        messages::close_confirm_body(Catalog::get(Lang::Ko), 0, true)
    );
    app.cancel_dialog();
    assert_eq!(app.request_close(false), CloseDecision::CloseNow);
    assert_eq!(app.dialog, None);
}

#[test]
fn close_confirm_body_mentions_uncommitted_input() {
    assert_eq!(
        messages::close_confirm_body(Catalog::get(Lang::Ko), 2, false),
        "저장하지 않은 변경 2건이 있습니다. 저장하지 않고 닫으면 변경 내용을 잃습니다."
    );
    assert!(
        messages::close_confirm_body(Catalog::get(Lang::Ko), 0, true)
            .contains("아직 반영하지 않은 입력")
    );
    assert_eq!(
        messages::close_confirm_body(Catalog::get(Lang::Ko), 0, true),
        "아직 반영하지 않은 입력이 있습니다. 저장하지 않고 닫으면 입력 내용을 잃습니다."
    );
}

#[test]
fn sandbox_backups_are_separate_from_real_backups() {
    let (_tmp, _src, app) = open_app();
    assert!(app.open_error.is_none(), "{:?}", app.open_error);
    let sandbox_backups = app.paths.base.join("sandbox").join("backups");
    assert_eq!(app.backups_dir(), sandbox_backups);
    assert!(sandbox_backups.join("initial").is_dir());
    assert!(!app.paths.backups_dir.exists());
}

#[test]
fn real_mode_uses_app_backups_dir() {
    let (_tmp, src, paths) = home_with(|_| {});
    let args = vec!["app.exe".to_string(), "--real".to_string()];
    let app = AppState::open(paths.clone(), &args, true);
    assert!(app.open_error.is_none(), "{:?}", app.open_error);
    assert_eq!(app.mode, RunMode::Real);
    assert_eq!(app.root.as_deref(), Some(src.as_path()));
    assert_eq!(app.backups_dir(), paths.backups_dir);
    assert!(paths.backups_dir.join("initial").is_dir());
    assert!(!paths.base.join("sandbox").exists());
}

#[test]
fn reload_after_conflict_ignored_without_conflict_dialog() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let generation = app.view_generation;

    app.reload_after_conflict(snap(false, true, false));
    assert_eq!(app.pending_count(), 1);
    assert_eq!(app.view_generation, generation);

    app.open_diff_preview();
    assert_eq!(app.dialog, Some(Dialog::DiffPreview));
    app.reload_after_conflict(snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::DiffPreview));
    assert_eq!(app.pending_count(), 1);
    assert_eq!(app.view_generation, generation);
}

#[test]
fn reload_after_conflict_refused_with_toast_when_input_unfinished() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    let sandbox = sandbox_file(&app, "default/hangar.xc");
    let mut bytes = fs::read(&sandbox).unwrap();
    bytes.push(b' ');
    fs::write(&sandbox, &bytes).unwrap();
    app.open_diff_preview();
    app.confirm_save();
    assert_eq!(app.dialog, Some(Dialog::Conflict));
    let finish = app.cat().ui("finish_input_first");

    for snapshot in [snap(false, false, false), snap(false, true, true)] {
        app.reload_after_conflict(snapshot);
        assert_eq!(app.dialog, Some(Dialog::Conflict));
        assert_eq!(app.pending_count(), 1);
        assert_eq!(app.take_toast().as_deref(), Some(finish));
    }
}

#[test]
fn backup_folder_target_existing_and_missing() {
    let (_tmp, _src, app) = open_app();
    assert_eq!(app.backup_folder_target(), Ok(app.backups_dir()));

    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().join("home"));
    let failed = AppState::failed(EnvError::NoAppData, paths.clone(), RunMode::Sandbox);
    let msg = failed.backup_folder_target().unwrap_err();
    assert!(msg.contains("백업 폴더가 아직 없습니다"), "{msg}");
    assert!(!paths.base.exists());
}

#[test]
fn save_button_enabled_with_pending_or_uncommitted_input() {
    assert!(!save_button_enabled(0, false));
    assert!(save_button_enabled(0, true));
    assert!(save_button_enabled(1, false));
    assert!(save_button_enabled(3, true));
}

const HANGAR_REL: &str = "default/hangar.xc";

fn save_premium_change(app: &mut AppState) {
    edit_premium(app);
    app.open_diff_preview();
    app.confirm_save();
    assert!(matches!(app.dialog, Some(Dialog::SaveResult(_))));
    app.cancel_dialog();
}

fn select_initial_backup(app: &mut AppState) {
    app.open_restore(snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::Restore));
    let initial = app
        .restore
        .as_ref()
        .unwrap()
        .backups
        .iter()
        .position(|info| info.name == "initial")
        .unwrap();
    app.select_backup(initial);
}

#[test]
fn open_restore_refused_while_dirty() {
    let (_tmp, _src, mut app) = open_app();
    edit_premium(&mut app);
    app.open_restore(snap(false, true, false));
    assert_eq!(app.dialog, None);
    assert!(app.restore.is_none());
    assert_eq!(
        app.toast.as_deref(),
        Some("저장하지 않은 변경이 있어 백업을 복원할 수 없습니다. 먼저 저장하거나 되돌리세요.")
    );
}

#[test]
fn open_restore_refused_when_dialog_open_or_composing_or_invalid() {
    let (_tmp, _src, mut app) = open_app();
    app.request_settings(snap(false, true, false));
    app.open_restore(snap(false, true, false));
    assert_eq!(app.dialog, Some(Dialog::Settings));
    assert!(app.restore.is_none());
    app.cancel_dialog();

    app.open_restore(snap(true, false, true));
    assert_eq!(app.dialog, None);
    assert!(app.restore.is_none());
    assert_eq!(
        app.toast.as_deref(),
        Some(app.cat().ui("finish_input_first"))
    );
    app.take_toast();

    app.open_restore(snap(false, false, true));
    assert_eq!(app.dialog, None);
    assert!(app.restore.is_none());
    assert!(app.toast.is_none());
}

#[test]
fn select_backup_checks_only_selectable() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let view = app.restore.as_ref().unwrap();
    assert_eq!(
        view.checked.iter().map(String::as_str).collect::<Vec<_>>(),
        [HANGAR_REL]
    );
    assert!(view.candidates.iter().any(|file| !file.selectable()));
}

#[test]
fn select_backup_lists_changed_files_first() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let view = app.restore.as_ref().unwrap();
    let info = &view.backups[view.selected.unwrap()];
    let mut expected = app.session.as_ref().unwrap().restore_candidates(info);
    // 원래 순서에서 Changed가 맨 앞이 아니어야 정렬을 검증할 수 있다.
    assert!(expected.first().is_some_and(|file| !file.selectable()));
    expected.sort_by_key(|file| !file.selectable());
    let rels = |files: &[xvm_session::RestoreCandidate]| {
        files
            .iter()
            .map(|file| file.rel.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(rels(&view.candidates), rels(&expected));
    assert_eq!(view.candidates[0].rel, HANGAR_REL);
    assert!(view.candidates[0].selectable());
}

#[test]
fn toggle_ignores_unselectable() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    app.toggle_restore_file("xvm.xc");
    app.toggle_restore_file("unknown.xc");
    let view = app.restore.as_ref().unwrap();
    assert_eq!(
        view.checked.iter().map(String::as_str).collect::<Vec<_>>(),
        [HANGAR_REL]
    );
    app.toggle_restore_file(HANGAR_REL);
    assert!(app.restore.as_ref().unwrap().checked.is_empty());
}

#[test]
fn confirm_restore_restores_and_reloads() {
    let (_tmp, src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let generation = app.view_generation;
    app.confirm_restore();
    assert_eq!(
        app.current_display("hangar.xc", &p(PREMIUM)).as_deref(),
        Some("true")
    );
    assert_eq!(app.dialog, None);
    assert!(app.restore.is_none());
    assert!(app.view_generation > generation);
    assert_eq!(
        fs::read(sandbox_file(&app, HANGAR_REL)).unwrap(),
        fs::read(src.join(HANGAR_REL)).unwrap()
    );
    assert!(
        app.toast
            .as_deref()
            .unwrap()
            .starts_with("1개 파일 복원, 0개 실패")
    );
}

#[test]
fn normal_restore_does_not_block_save() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    app.confirm_restore();
    save_premium_change(&mut app);
    assert_eq!(app.pending_count(), 0);
}

#[test]
fn restore_results_count_equals_picks() {
    let (_tmp, src, mut app) = open_app();
    for rel in [HANGAR_REL, "default/hitLog.xc"] {
        let mut bytes = fs::read(src.join(rel)).unwrap();
        bytes.extend(b" ");
        fs::write(sandbox_file(&app, rel), bytes).unwrap();
    }
    select_initial_backup(&mut app);
    let view = app.restore.as_mut().unwrap();
    assert_eq!(view.checked.len(), 2);
    let repeated = view
        .candidates
        .iter()
        .find(|file| file.rel == HANGAR_REL)
        .unwrap()
        .clone();
    view.candidates.push(repeated);
    let mut bytes = fs::read(src.join(HANGAR_REL)).unwrap();
    bytes.extend(b"  ");
    fs::write(sandbox_file(&app, HANGAR_REL), bytes).unwrap();

    app.confirm_restore();

    let toast = app.toast.as_deref().unwrap();
    assert!(toast.starts_with("1개 파일 복원, 1개 실패"), "{toast}");
    assert_eq!(toast.matches(HANGAR_REL).count(), 1);
}

#[test]
fn confirm_restore_reports_conflict_with_untouched_once() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let path = sandbox_file(&app, HANGAR_REL);
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b' ');
    fs::write(&path, &bytes).unwrap();
    app.confirm_restore();
    let toast = app.toast.as_deref().unwrap();
    assert!(toast.starts_with("0개 파일 복원, 1개 실패"), "{toast}");
    assert!(toast.contains(HANGAR_REL), "{toast}");
    assert_eq!(toast.matches(app.cat().ui("untouched")).count(), 1);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn restore_profile_notice_when_xvm_xc_changes_profile() {
    let (_tmp, _src, mut app) = open_app_with_alt();
    app.request_profile_switch("alt", snap(false, true, false));
    app.confirm_switch();
    select_initial_backup(&mut app);
    assert_eq!(
        app.restore_profile_notice().as_deref(),
        Some("프로필이 default(으)로 바뀝니다.")
    );
    app.toggle_restore_file("xvm.xc");
    assert_eq!(app.restore_profile_notice(), None);
    app.toggle_restore_file("xvm.xc");
    app.confirm_restore();
    assert_eq!(app.session.as_ref().unwrap().profile(), "default");
}

#[test]
fn backup_label_marks_restore_and_initial() {
    let (_tmp, _src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let view = app.restore.as_ref().unwrap();
    let label = app.backup_label(&view.backups[view.selected.unwrap()]);
    assert!(
        label.contains(app.cat().ui("restore_initial_label")),
        "{label}"
    );
    app.confirm_restore();
    app.open_restore(snap(false, true, false));
    let backup = &app.restore.as_ref().unwrap().backups[0];
    let label = app.backup_label(backup);
    assert!(
        label.contains(app.cat().ui("restore_pre_restore_tag")),
        "{label}"
    );
    assert!(label.ends_with("default · 1개"), "{label}");
    let mut empty = backup.clone();
    empty.entries.clear();
    let label = app.backup_label(&empty);
    assert!(!label.contains("공통"), "{label}");
    assert!(label.ends_with(" · 0개"), "{label}");
}

#[test]
fn restore_preview_strips_bom() {
    let (_tmp, src, mut app) = open_app();
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(fs::read(src.join(HANGAR_REL)).unwrap());
    fs::write(sandbox_file(&app, HANGAR_REL), bytes).unwrap();
    select_initial_backup(&mut app);
    assert!(app.restore.as_ref().unwrap().checked.contains(HANGAR_REL));
    assert!(app.restore_preview_lines().is_empty());

    app.focus_restore_file("default/hitLog.xc");
    assert!(app.restore_preview_lines().is_empty());
    app.focus_restore_file(HANGAR_REL);
    assert!(app.restore_preview_lines().is_empty());
}

#[test]
fn preview_lines_truncate_with_more_notice() {
    let (_tmp, _src, mut app) = open_app();
    let path = sandbox_file(&app, HANGAR_REL);
    let mut bytes = fs::read(&path).unwrap();
    assert!(bytes.ends_with(b"\r\n"));
    bytes.extend("// 새 줄\r\n".repeat(205).as_bytes());
    fs::write(path, bytes).unwrap();
    select_initial_backup(&mut app);
    app.focus_restore_file(HANGAR_REL);
    let lines = app.restore_preview_lines();
    assert_eq!(lines.len(), 201);
    assert_eq!(lines[0], "- // 새 줄");
    assert_eq!(lines[200], "5줄 더");
}

#[test]
fn confirm_restore_reports_reload_failure() {
    let (_tmp, src, mut app) = open_app();
    save_premium_change(&mut app);
    select_initial_backup(&mut app);
    let boot = sandbox_file(&app, "xvm.xc");
    fs::write(&boot, b"broken").unwrap();
    app.confirm_restore();
    let toast = app.toast.as_deref().unwrap();
    assert!(toast.starts_with("1개 파일 복원, 0개 실패"), "{toast}");
    assert!(toast.contains("앱을 다시 시작하세요"), "{toast}");
    let restored = fs::read(src.join(HANGAR_REL)).unwrap();
    assert_eq!(fs::read(sandbox_file(&app, HANGAR_REL)).unwrap(), restored);
    assert_eq!(
        app.current_display("hangar.xc", &p(PREMIUM)).as_deref(),
        Some("false")
    );

    // 복원하지 않은 파일도 이전 세션의 상태로 저장할 수 없어야 한다.
    let other = sandbox_file(&app, "default/hitLog.xc");
    let other_before = fs::read(&other).unwrap();
    app.select_file("hitLog.xc");
    let other_value = p("hitLog.showSelfDamage");
    let new_value = app.current_display("hitLog.xc", &other_value).as_deref() == Some("false");
    app.set_value(&other_value, NewValue::Bool(new_value));
    assert_eq!(app.pending_count(), 1);
    app.open_diff_preview();
    app.confirm_save();
    assert_eq!(app.dialog, Some(Dialog::Conflict));
    assert_eq!(app.conflict_body(), None);
    assert_eq!(
        app.last_save_text,
        Some(messages::restore_save_blocked(app.cat()))
    );
    assert_eq!(fs::read(other).unwrap(), other_before);
    assert_eq!(fs::read(sandbox_file(&app, HANGAR_REL)).unwrap(), restored);
}

const CHOICE_FILE: &str = "carousel.xc";
const CHOICE_KEY: &str = "carousel.cellType";

#[test]
fn error_screen_message_follows_language() {
    let tmp = TempDir::new().unwrap();
    let paths = AppPaths::new(tmp.path().join("home"));
    fs::create_dir_all(&paths.base).unwrap();
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    fs::write(
        &paths.config_file,
        format!("root = '{}'\nlanguage = 'ko'\n", empty.display()),
    )
    .unwrap();
    let mut app = AppState::open(paths, &[], true);
    assert!(app.open_error.is_some());
    let ko = app.open_error_message().unwrap();
    assert!(ko.contains("xvm.xc를 찾을 수 없습니다"), "{ko}");

    app.set_language(Lang::En);
    let en = app.open_error_message().unwrap();
    assert_ne!(en, ko);
    let expected = Catalog::get(Lang::En)
        .ui("env_missing_root")
        .split('{')
        .next()
        .unwrap()
        .to_string();
    assert!(en.starts_with(&expected), "{en}");
}

#[test]
fn blocked_choice_shows_deferred_value() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(CHOICE_KEY);
    assert_eq!(
        app.choice_display(CHOICE_FILE, &path).as_deref(),
        Some("default")
    );
    app.request_settings(EditorSnapshot {
        composing: false,
        commit_ok: true,
        uncommitted: false,
    });
    assert!(app.dialog.is_some());
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "small"),
        CommitOutcome::Blocked
    );
    assert_eq!(
        app.current_display(CHOICE_FILE, &path).as_deref(),
        Some("default")
    );
    assert_eq!(
        app.choice_display(CHOICE_FILE, &path).as_deref(),
        Some("small")
    );
    assert!(app.has_deferred_choices());
}

#[test]
fn commit_before_dialog_commits_deferred_choice() {
    let (_tmp, _src, mut app) = open_app();
    let path = p(CHOICE_KEY);
    app.request_settings(EditorSnapshot {
        composing: false,
        commit_ok: true,
        uncommitted: false,
    });
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "small"),
        CommitOutcome::Blocked
    );
    // 대화상자가 열린 동안에는 다시 막힌다.
    assert!(!app.commit_deferred_choices());
    assert!(app.has_deferred_choices());
    assert_eq!(app.pending_count(), 0);

    app.cancel_dialog();
    assert!(app.commit_deferred_choices());
    assert!(!app.has_deferred_choices());
    assert_eq!(app.pending_count(), 1);
    assert_eq!(
        app.current_display(CHOICE_FILE, &path).as_deref(),
        Some("small")
    );
    assert_eq!(
        app.choice_display(CHOICE_FILE, &path).as_deref(),
        Some("small")
    );
}

#[test]
fn choosing_same_or_unknown_value_keeps_bytes() {
    let (_tmp, _src, paths) = home_with(|src| {
        let file = src.join("default").join(CHOICE_FILE);
        let text = fs::read(&file).unwrap();
        let from = b"\"cellType\": \"default\"";
        let at = text.windows(from.len()).position(|w| w == from).unwrap();
        let mut patched = text[..at].to_vec();
        patched.extend_from_slice(b"\"cellType\": \"weird\"");
        patched.extend_from_slice(&text[at + from.len()..]);
        fs::write(&file, patched).unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    assert!(app.open_error.is_none(), "{:?}", app.open_error);
    let disk = app.paths.sandbox_root.join("default").join(CHOICE_FILE);
    let before = fs::read(&disk).unwrap();
    let path = p(CHOICE_KEY);

    // 목록에 없는 지금 값을 다시 고른다.
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "weird"),
        CommitOutcome::Unchanged
    );
    assert_eq!(app.pending_count(), 0);
    // 목록의 값을 고르면 변경 1건이다.
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "small"),
        CommitOutcome::Applied
    );
    assert_eq!(app.pending_count(), 1);
    // 목록 안의 같은 값을 다시 고르면 아무것도 바뀌지 않는다.
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "small"),
        CommitOutcome::Unchanged
    );
    assert_eq!(app.pending_count(), 1);
    // 되돌리기 없이 원래의 목록 밖 값을 다시 고르면 변경이 남지 않는다.
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "weird"),
        CommitOutcome::Applied
    );
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.current_display(CHOICE_FILE, &path).as_deref(),
        Some("weird")
    );
    app.open_diff_preview();
    assert_eq!(app.dialog, None);
    assert_eq!(fs::read(&disk).unwrap(), before);

    // 다른 파일을 저장해도 이 파일 바이트는 그대로다.
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let num = ValueType::Number { quoted: false };
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "55"),
        CommitOutcome::Applied
    );
    assert_eq!(
        app.commit_choice_at(CHOICE_FILE, &path, "weird"),
        CommitOutcome::Unchanged
    );
    app.open_diff_preview();
    app.confirm_save();
    assert!(matches!(app.dialog, Some(Dialog::SaveResult(_))));
    assert_eq!(fs::read(&disk).unwrap(), before);
}

#[test]
fn close_request_while_multiline_open_keeps_dialog() {
    let (_tmp, _src, mut app) = open_app();
    let alpha = find_path(&app, "hangar.xc", "shadow.alpha");
    let num = ValueType::Number { quoted: false };
    assert_eq!(
        app.commit_input_at("hangar.xc", &alpha, num, "55"),
        CommitOutcome::Applied
    );
    app.open_multiline(MULTILINE_FILE, &p(MULTILINE_KEY), snap(false, true, false));
    let opened = app.dialog.clone();
    assert!(matches!(opened, Some(Dialog::MultiLine { .. })));

    // 변경이 있든 없든, 반영하지 않은 입력이 있든 없든 닫지 않고 창을 지킨다.
    for uncommitted in [false, true] {
        let decision = app.gate_request(GateRequest::Close, snap(false, true, uncommitted));
        assert_ne!(decision, GateDecision::CloseNow);
        assert_ne!(decision, GateDecision::AskConfirm);
        assert_eq!(app.dialog, opened);
        assert_eq!(
            app.take_toast().as_deref(),
            Some(app.cat().ui("close_finish_multiline_first"))
        );

        assert_ne!(app.request_close(uncommitted), CloseDecision::CloseNow);
        assert_eq!(app.dialog, opened);
        assert_eq!(app.pending_count(), 1);
        assert_eq!(
            app.take_toast().as_deref(),
            Some(app.cat().ui("close_finish_multiline_first"))
        );
    }
    assert_eq!(
        Catalog::get(Lang::Ko).ui("close_finish_multiline_first"),
        "여러 줄 편집 창을 먼저 확인하거나 취소하세요"
    );
}

#[test]
fn row_help_is_rebuilt_after_save() {
    let (_tmp, _src, mut app) = open_app();
    app.select_file("hitLog.xc");
    let path = p("hitLog.showSelfDamage");
    let help = |app: &mut AppState| -> Arc<str> {
        let Some(FileView::Rows(rows)) = app.file_view() else {
            panic!("expected rows");
        };
        rows.into_iter()
            .find(|row| row.path == path)
            .unwrap()
            .help
            .unwrap()
    };
    app.filter = "showselfdamage".into();
    let before = help(&mut app);
    app.set_value(&path, NewValue::Bool(false));
    app.open_diff_preview();
    app.confirm_save();
    assert_eq!(app.pending_count(), 0);
    let after = help(&mut app);
    // 저장으로 직접 키가 바뀔 수 있으므로(덮어쓰기) 도움말을 다시 만든다.
    assert_eq!(after, before);
    assert!(!Arc::ptr_eq(&after, &before));
}

#[test]
fn diff_dialog_shows_removed() {
    let file = "revert.xc";
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(
            src.join("default").join(file),
            r#"{"base":{"k":1},"child":{"$ref":{"path":"base"},"k":5}}"#,
        )
        .unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    app.request_revert_override(file, &p("child"), "k", snap(false, true, false));
    app.open_diff_preview();
    assert!(app.dialog.is_some());
    assert_eq!(
        app.diff_sections(),
        [(file.into(), vec!["child.k: 5 → (삭제)".to_string()])]
    );
}

#[test]
fn element_edit_failure_shows_message() {
    let file = "array.xc";
    let (_tmp, _src, paths) = home_with(|src| {
        fs::write(src.join("default").join(file), r#"{"a": [1]}"#).unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    app.request_remove_element(file, &p("a"), 9, snap(false, true, false));
    let toast = app.toast.as_deref().unwrap();
    assert!(toast.contains("배열 항목을 바꿀 수 없습니다."));
    assert!(toast.contains("원본 파일은 변경되지 않았습니다"));
}

#[test]
fn key_edit_failure_shows_message() {
    let (_tmp, _src, mut app) = open_app();
    app.request_remove_key(
        "hitLog.xc",
        &p("hitLog"),
        "missing",
        snap(false, true, false),
    );
    let toast = app.take_toast().unwrap();
    assert!(toast.contains("키를 바꿀 수 없습니다."));
    assert!(toast.contains("원본 파일은 변경되지 않았습니다"));
}

#[test]
fn add_key_dialog_selects_default_value_and_can_cancel() {
    let (_tmp, _src, paths) = home_with(|src| {
        fs::create_dir(src.join("mine")).unwrap();
        fs::write(src.join("xvm.xc"), r#"${"mine/@xvm.xc":"."}"#).unwrap();
        fs::write(
            src.join("default/hitLog.xc"),
            r#"{"hitLog":{"showSelfDamage":true}}"#,
        )
        .unwrap();
        fs::write(src.join("mine/hitLog.xc"), r#"{"hitLog":{}}"#).unwrap();
    });
    let mut app = AppState::open(paths, &[], true);
    app.select_file("hitLog.xc");
    let object = p("hitLog");
    app.request_add_key("hitLog.xc", &object, snap(false, true, false));
    assert!(
        matches!(&app.dialog, Some(Dialog::AddKey { keys, .. }) if keys == &["showSelfDamage"])
    );
    app.cancel_dialog();
    assert_eq!(app.pending_count(), 0);

    app.request_add_key("hitLog.xc", &object, snap(false, true, false));
    app.confirm_add_key("showSelfDamage");
    assert!(app.dialog.is_none());
    let FileView::Rows(rows) = app.file_view().unwrap() else {
        panic!("추가한 키를 미리 볼 수 없습니다");
    };
    let row = rows
        .iter()
        .find(|row| row.path == p("hitLog.showSelfDamage"))
        .unwrap();
    assert!(matches!(&row.kind, RowKind::ReadOnly { text } if text == "true"));
}
