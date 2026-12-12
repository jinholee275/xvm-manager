#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{NewValue, NodePath};
use xvm_session::{Session, SessionError};
use xvm_store::{BackupStore, XvmRoot};

/// 설명이 달린 hangar.xc의 bool 키(원래 값 `true`).
const BOOL_KEY: &str = "hangar.showBuyPremiumButton";

/// 임시 XVM 사본과 백업 폴더로 세션을 연다. TempDir은 테스트 동안 살아 있어야 한다.
fn open_at(xvm: &Path, tmp: &TempDir) -> Session {
    let root = XvmRoot::open(xvm).unwrap();
    let backups = BackupStore::new(tmp.path().join("backups"));
    Session::open(root, backups).unwrap()
}

fn open() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let s = open_at(&xvm, &tmp);
    (tmp, xvm, s)
}

fn key() -> NodePath {
    NodePath::from_dotted(BOOL_KEY)
}

#[test]
fn opens_default_profile_with_all_files() {
    let (tmp, _xvm, s) = open();
    assert_eq!(s.profile(), "default");
    assert_eq!(s.files().count(), 46);
    assert!(s.files().all(|f| f.doc.is_ok()));
    let names: Vec<_> = s.files().map(|f| f.name.clone()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert!(names.contains(&"@xvm.xc".to_string()));
    // 루트의 xvm.xc는 프로필 파일이 아니므로 Workspace에 없다.
    assert_eq!(s.workspace().docs.len(), 46);
    assert!(!s.workspace().docs.contains_key("xvm.xc"));
    // 첫 스냅샷이 만들어졌다.
    assert!(
        tmp.path()
            .join("backups/initial/default/hangar.xc")
            .is_file()
    );
    // 기본 프로필의 매크로 참조가 간선으로 해석되었다.
    assert!(!s.semantic().edges.is_empty());
}

#[test]
fn edit_marks_dirty_and_disk_untouched() {
    let (_tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let before = fs::read(&disk).unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();

    assert_eq!(
        s.dirty_files().into_iter().collect::<Vec<_>>(),
        ["hangar.xc"]
    );
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.pending_text("hangar.xc", &key()), Some("false"));
    assert_eq!(fs::read(&disk).unwrap(), before);
    // 원문(LoadedFile.text)도 저장 전까지 그대로다.
    let f = s.files().find(|f| f.name == "hangar.xc").unwrap();
    assert_eq!(f.text.as_bytes(), before.as_slice());
}

#[test]
fn undo_redo_cycle() {
    let (_tmp, _xvm, mut s) = open();
    assert!(!s.undo());
    assert!(!s.redo());

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    assert!(s.undo());
    assert_eq!(s.pending_count(), 0);
    assert!(s.dirty_files().is_empty());
    assert_eq!(s.pending_text("hangar.xc", &key()), None);

    assert!(s.redo());
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.pending_text("hangar.xc", &key()), Some("false"));

    // undo 뒤 새 편집은 redo 스택을 비운다.
    assert!(s.undo());
    let other = NodePath::from_dotted("hangar.showPremiumShopButton");
    s.set_value("hangar.xc", &other, NewValue::Bool(false))
        .unwrap();
    assert!(!s.redo());
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.pending_text("hangar.xc", &key()), None);
}

#[test]
fn setting_original_value_clears_dirty() {
    let (_tmp, _xvm, mut s) = open();
    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    s.set_value("hangar.xc", &key(), NewValue::Bool(true))
        .unwrap();
    assert_eq!(s.pending_count(), 0);
    assert!(s.dirty_files().is_empty());

    assert!(s.undo());
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.pending_text("hangar.xc", &key()), Some("false"));
}

#[test]
fn same_value_records_no_change() {
    let (_tmp, _xvm, mut s) = open();
    // 이미 true인 값을 true로 설정해도 undo할 변경이 생기지 않는다.
    s.set_value("hangar.xc", &key(), NewValue::Bool(true))
        .unwrap();
    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo());
}

#[test]
fn macro_and_container_not_editable() {
    let (_tmp, _xvm, mut s) = open();
    let hangar = NodePath::from_dotted("hangar");

    let e = s
        .set_value("@xvm.xc", &hangar, NewValue::Bool(true))
        .unwrap_err();
    assert!(
        matches!(&e, SessionError::NotEditable(loc) if loc.file == "@xvm.xc" && loc.path == hangar),
        "{e:?}"
    );

    let e = s
        .set_value("hangar.xc", &hangar, NewValue::Bool(true))
        .unwrap_err();
    assert!(
        matches!(&e, SessionError::NotEditable(loc) if loc.file == "hangar.xc"),
        "{e:?}"
    );

    let missing = NodePath::from_dotted("hangar.noSuchKey");
    let e = s
        .set_value("hangar.xc", &missing, NewValue::Bool(true))
        .unwrap_err();
    assert!(matches!(e, SessionError::NoSuchPath(_)), "{e:?}");

    let e = s
        .set_value("hangar.xc", &key(), NewValue::Text("x".into()))
        .unwrap_err();
    assert!(matches!(e, SessionError::Encode(_)), "{e:?}");

    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo());
}

#[test]
fn parse_failed_file_is_read_only_others_load() {
    let (tmp, xvm) = common::temp_xvm();
    let bad = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/synthetic/parse_fail_truncated.xc");
    fs::copy(bad, xvm.join("default/parse_fail_truncated.xc")).unwrap();

    let mut s = open_at(&xvm, &tmp);
    assert_eq!(s.files().count(), 47);
    let f = s
        .files()
        .find(|f| f.name == "parse_fail_truncated.xc")
        .unwrap();
    assert!(f.doc.is_err());
    assert!(!s.workspace().docs.contains_key("parse_fail_truncated.xc"));

    let e = s
        .set_value(
            "parse_fail_truncated.xc",
            &NodePath::from_dotted("a.b"),
            NewValue::Number("2".into()),
        )
        .unwrap_err();
    assert!(
        matches!(&e, SessionError::ReadOnlyFile(name) if name == "parse_fail_truncated.xc"),
        "{e:?}"
    );

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    assert_eq!(s.pending_count(), 1);
}

#[test]
fn non_utf8_file_is_read_only() {
    let (tmp, xvm) = common::temp_xvm();
    fs::write(xvm.join("default/broken.xc"), [0xff, 0xfe, b'{', b'}']).unwrap();
    let s = open_at(&xvm, &tmp);
    let f = s.files().find(|f| f.name == "broken.xc").unwrap();
    assert_eq!(f.text, "");
    assert_eq!(f.doc.as_ref().unwrap_err().message, "UTF-8이 아닙니다");
}

#[test]
fn search_by_key_and_description() {
    let (_tmp, _xvm, s) = open();

    // 키 이름 일부(대소문자 무시).
    let hits = s.search("buypremiumbutton");
    assert!(
        hits.iter()
            .any(|l| l.file == "hangar.xc" && l.path == key()),
        "{hits:?}"
    );

    // 경로에는 없고 설명에만 있는 단어.
    assert!(!BOOL_KEY.to_lowercase().contains("buy premium"));
    let hits = s.search("Buy Premium");
    assert!(
        hits.iter()
            .any(|l| l.file == "hangar.xc" && l.path == key()),
        "{hits:?}"
    );

    // 결과는 파일 이름순이다.
    let hits = s.search("enabled");
    assert!(hits.len() > 1);
    assert!(hits.windows(2).all(|w| w[0].file <= w[1].file));
    // 루트 경로는 결과에 없다.
    assert!(hits.iter().all(|l| !l.path.0.is_empty()));
}

#[test]
fn diff_preview_lists_old_and_new_tokens() {
    let (_tmp, _xvm, mut s) = open();
    assert!(s.diff_preview().is_empty());

    let other = NodePath::from_dotted("hangar.showPremiumShopButton");
    s.set_value("hangar.xc", &other, NewValue::Bool(false))
        .unwrap();
    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();

    let diff = s.diff_preview();
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].file, "hangar.xc");
    // 원문 위치(span) 순서: showBuyPremiumButton이 showPremiumShopButton보다 앞이다.
    let paths: Vec<_> = diff[0].changes.iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [key(), other]);
    let c = &diff[0].changes[0];
    assert_eq!(c.old_text, "true");
    assert_eq!(c.new_text, "false");
}

#[test]
fn can_undo_redo_follow_stacks() {
    let (_tmp, _xvm, mut s) = open();
    assert!(!s.can_undo() && !s.can_redo());
    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    assert!(s.can_undo() && !s.can_redo());
    assert!(s.undo());
    assert!(!s.can_undo() && s.can_redo());
}
