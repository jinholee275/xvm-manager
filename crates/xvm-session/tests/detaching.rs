#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath, Scalar, Value};
use xvm_session::{FileSaveResult, Session, SessionError};
use xvm_store::{BackupKind, BackupStore, XvmRoot};

const FILE: &str = "colors.xc";
const REL: &str = "default/colors.xc";
const MACRO_KEY: &str = "colors.system.enemy_alive";
const TARGET_KEY: &str = "def.en";
const TARGET_TOKEN: &str = "\"0xF50800\"";
const EDITED_TOKEN: &str = "\"0x123456\"";

fn open_at(xvm: &Path, tmp: &TempDir) -> Session {
    let root = XvmRoot::open(xvm).unwrap();
    let backups = BackupStore::new(tmp.path().join("backups"));
    Session::open(root, backups).unwrap()
}

fn open() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let session = open_at(&xvm, &tmp);
    (tmp, xvm, session)
}

#[test]
fn detach_puts_target_token_as_pending() {
    let (_tmp, xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    let disk = xvm.join(REL);
    let before = fs::read(&disk).unwrap();

    session.detach_macro(FILE, &path).unwrap();

    assert_eq!(session.pending_text(FILE, &path), Some(TARGET_TOKEN));
    assert_eq!(session.pending_count(), 1);
    assert!(session.is_detached(FILE, &path));
    assert_eq!(fs::read(&disk).unwrap(), before);
}

#[test]
fn detach_rejects_container_and_null_targets() {
    let (tmp, xvm) = common::temp_xvm();
    fs::write(
        xvm.join("default/detachTargets.xc"),
        r#"{"null_value": null, "array": [], "null_ref": ${"null_value"}, "array_ref": ${"array"}}"#,
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);

    for (file, key) in [
        ("@xvm.xc", "hangar"),
        ("detachTargets.xc", "null_ref"),
        ("detachTargets.xc", "array_ref"),
    ] {
        let path = NodePath::from_dotted(key);
        assert!(matches!(
            session.workspace().docs[file].get(&path).unwrap().value,
            Value::Macro(_)
        ));
        assert!(matches!(
            session.detach_macro(file, &path),
            Err(SessionError::NotEditable(loc)) if loc.file == file && loc.path == path
        ));
    }
    assert_eq!(session.pending_count(), 0);
    assert!(!session.can_undo());
}

#[test]
fn detach_twice_rejected() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    session.detach_macro(FILE, &path).unwrap();

    assert!(matches!(
        session.detach_macro(FILE, &path),
        Err(SessionError::NotEditable(loc)) if loc.file == FILE && loc.path == path
    ));
    assert_eq!(session.pending_count(), 1);
    assert!(session.undo());
    assert!(!session.can_undo());
}

#[test]
fn detach_follows_macro_chain() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "detachChain.xc";
    fs::write(
        xvm.join("default").join(file),
        r#"{"a": ${"b"}, "b": ${"c"}, "c": "x"}"#,
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);
    let path = NodePath::from_dotted("a");

    session.detach_macro(file, &path).unwrap();

    assert_eq!(session.pending_text(file, &path), Some("\"x\""));
}

#[test]
fn detach_after_intermediate_copies_pending_token() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "chain.xc";
    fs::write(
        xvm.join("default").join(file),
        r#"{"a": ${"b"}, "b": ${"c"}, "c": "original"}"#,
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);
    let a = NodePath::from_dotted("a");
    let b = NodePath::from_dotted("b");
    session.detach_macro(file, &b).unwrap();
    session
        .set_value(file, &b, NewValue::Text("pending".into()))
        .unwrap();

    session.detach_macro(file, &a).unwrap();

    assert_eq!(session.pending_text(file, &a), Some(r#""pending""#));
}

#[test]
fn preview_workspace_reuses_document_until_an_edit() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    let location = Location {
        file: FILE.into(),
        path: path.clone(),
    };
    session.detach_macro(FILE, &path).unwrap();
    {
        let first = session.preview_workspace();
        let second = session.preview_workspace();
        let (_, first_node) = first.resolve(&location).unwrap();
        let (_, second_node) = second.resolve(&location).unwrap();
        assert!(std::ptr::eq(first_node, second_node));
    }
    let check_color = |session: &Session, expected: &str| {
        let preview = session.preview_workspace();
        let (target, node) = preview.resolve(&location).unwrap();
        assert_eq!(target, location);
        assert_eq!(node.value, Value::Scalar(Scalar::String(expected.into())));
    };
    session
        .set_value(FILE, &path, NewValue::Color("123456".into()))
        .unwrap();
    check_color(&session, "0x123456");
    assert!(session.undo());
    check_color(&session, "0xF50800");
    assert!(session.redo());
    check_color(&session, "0x123456");

    session.reload_discarding().unwrap();
    let original_target = session.preview_workspace().resolve(&location).unwrap().0;
    assert_eq!(original_target.path, NodePath::from_dotted(TARGET_KEY));

    session.detach_macro(FILE, &path).unwrap();
    check_color(&session, "0xF50800");
    assert!(matches!(
        &session.save().results[..],
        [(_, FileSaveResult::Saved)]
    ));
    let saved = session.workspace().resolve(&location).unwrap().1;
    let preview = session.preview_workspace();
    assert!(std::ptr::eq(saved, preview.resolve(&location).unwrap().1));
}

#[test]
fn detach_copies_pending_target_text() {
    let (_tmp, _xvm, mut session) = open();
    let target = NodePath::from_dotted(TARGET_KEY);
    let path = NodePath::from_dotted(MACRO_KEY);
    session
        .set_value(FILE, &target, NewValue::Color("123456".into()))
        .unwrap();

    session.detach_macro(FILE, &path).unwrap();
    assert_eq!(session.pending_text(FILE, &path), Some(EDITED_TOKEN));
    session
        .set_value(FILE, &target, NewValue::Color("654321".into()))
        .unwrap();
    assert_eq!(session.pending_text(FILE, &path), Some(EDITED_TOKEN));
}

#[test]
fn detach_target_in_other_file() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "external.xc";
    fs::write(
        xvm.join("default").join(file),
        r#"{"alias": ${"colors.xc":"def.en"}}"#,
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);
    let alias = NodePath::from_dotted("alias");

    session.detach_macro(file, &alias).unwrap();

    assert_eq!(session.pending_text(file, &alias), Some(TARGET_TOKEN));
    assert!(matches!(
        &session.save().results[..],
        [(saved, FileSaveResult::Saved)] if saved == file
    ));
    assert_eq!(
        fs::read_to_string(xvm.join("default").join(file)).unwrap(),
        r#"{"alias": "0xF50800"}"#
    );
}

#[test]
fn detach_save_on_bom_file_keeps_bom() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "bom.xc";
    let disk = xvm.join("default").join(file);
    fs::write(
        &disk,
        "\u{feff}{\r\n  \"a\": 1,\r\n  \"b\": ${\"a\"}\r\n}\r\n",
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);

    session
        .detach_macro(file, &NodePath::from_dotted("b"))
        .unwrap();

    assert!(matches!(
        &session.save().results[..],
        [(saved, FileSaveResult::Saved)] if saved == file
    ));
    assert_eq!(
        fs::read(disk).unwrap(),
        b"\xef\xbb\xbf{\r\n  \"a\": 1,\r\n  \"b\": 1\r\n}\r\n"
    );
}

#[test]
fn undo_redo_false_right_after_save() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    session.detach_macro(FILE, &path).unwrap();
    session
        .set_value(FILE, &path, NewValue::Color("123456".into()))
        .unwrap();
    assert!(session.undo());
    assert!(session.can_undo());
    assert!(session.can_redo());

    assert!(matches!(
        &session.save().results[..],
        [(_, FileSaveResult::Saved)]
    ));

    assert!(!session.can_undo());
    assert!(!session.can_redo());
}

#[test]
fn detached_value_kept_after_target_edit_undone() {
    let (_tmp, _xvm, mut session) = open();
    let target = NodePath::from_dotted(TARGET_KEY);
    let path = NodePath::from_dotted(MACRO_KEY);
    session.detach_macro(FILE, &path).unwrap();
    session
        .set_value(FILE, &target, NewValue::Color("123456".into()))
        .unwrap();
    assert_eq!(session.pending_text(FILE, &target), Some(EDITED_TOKEN));

    assert!(session.undo());

    assert_eq!(session.pending_text(FILE, &target), None);
    assert_eq!(session.pending_text(FILE, &path), Some(TARGET_TOKEN));
    assert!(session.is_detached(FILE, &path));
}

#[test]
fn detached_path_accepts_set_value_and_keeps_quote_style() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    session.detach_macro(FILE, &path).unwrap();

    session
        .set_value(FILE, &path, NewValue::Color("123456".into()))
        .unwrap();

    assert_eq!(session.pending_text(FILE, &path), Some(EDITED_TOKEN));
    assert_eq!(session.pending_count(), 1);
}

#[test]
fn detach_edit_then_undo_twice_restores_macro() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted(MACRO_KEY);
    session.detach_macro(FILE, &path).unwrap();
    session
        .set_value(FILE, &path, NewValue::Color("123456".into()))
        .unwrap();

    assert!(session.undo());
    assert_eq!(session.pending_text(FILE, &path), Some(TARGET_TOKEN));
    assert!(session.is_detached(FILE, &path));
    assert!(session.undo());
    assert_eq!(session.pending_count(), 0);
    assert!(!session.is_detached(FILE, &path));
    assert!(session.redo());
    assert_eq!(session.pending_text(FILE, &path), Some(TARGET_TOKEN));
    assert!(session.redo());
    assert_eq!(session.pending_text(FILE, &path), Some(EDITED_TOKEN));
    assert!(session.is_detached(FILE, &path));
}

#[test]
fn detach_save_changes_only_macro_token() {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join(REL);
    let fixture = fs::read_to_string(&disk).unwrap();
    let line = r#""enemy_alive":         ${"def.en"},"#;
    assert_eq!(fixture.matches(line).count(), 1);
    let commented = format!("{line} // c");
    let original = fixture.replacen(line, &commented, 1);
    fs::write(&disk, &original).unwrap();
    let mut session = open_at(&xvm, &tmp);
    let path = NodePath::from_dotted(MACRO_KEY);

    session.detach_macro(FILE, &path).unwrap();
    let report = session.save();

    assert!(matches!(&report.results[..], [(file, FileSaveResult::Saved)] if file == FILE));
    assert!(report.backup_error.is_none(), "{report:?}");
    let expected = original.replacen(
        &commented,
        &commented.replace(r#"${"def.en"}"#, TARGET_TOKEN),
        1,
    );
    assert_eq!(fs::read(&disk).unwrap(), expected.as_bytes());
    let backups = BackupStore::new(tmp.path().join("backups"));
    let saved: Vec<_> = backups
        .list()
        .unwrap()
        .into_iter()
        .filter(|info| info.kind == BackupKind::Save)
        .collect();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].entries.len(), 1);
    assert_eq!(
        backups.read_entry(&saved[0], REL).unwrap(),
        original.as_bytes()
    );
    session.reload_discarding().unwrap();
    let node = session.workspace().docs[FILE].get(&path).unwrap();
    assert_eq!(node.value, Value::Scalar(Scalar::String("0xF50800".into())));
    assert_eq!(session.pending_count(), 0);
    assert!(!session.is_detached(FILE, &path));
}
