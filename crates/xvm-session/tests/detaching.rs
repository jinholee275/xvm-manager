#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{NewValue, NodePath, Scalar, Value};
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
