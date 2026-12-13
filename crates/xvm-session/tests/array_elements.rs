#![allow(clippy::unwrap_used)]

mod common;

use std::{fs, path::PathBuf};
use tempfile::TempDir;
use xc_core::{NewValue, NodePath, Seg};
use xvm_session::{Session, SessionError};
use xvm_store::{BackupStore, XvmRoot};

const FILE: &str = "array.xc";
const SRC: &str = r#"{"a": [1, 2, 3, 4]}"#;

fn open(src: &str) -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join("default").join(FILE);
    fs::write(&disk, src).unwrap();
    let session = Session::open(
        XvmRoot::open(&xvm).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap();
    (tmp, disk, session)
}

fn array() -> NodePath {
    NodePath::from_dotted("a")
}

#[test]
fn duplicate_element_previews_and_saves() {
    let (_tmp, disk, mut session) = open(SRC);
    session.duplicate_element(FILE, &array(), 1).unwrap();
    let expected = r#"{"a": [1, 2, 2, 3, 4]}"#;
    assert_eq!(session.preview_workspace().docs[FILE].src, expected);
    let diff = session.diff_preview();
    assert_eq!(diff[0].changes[0].path, array().child(Seg::Index(2)));
    assert_eq!(diff[0].changes[0].old_text, "");
    assert_eq!(diff[0].changes[0].new_text, "2");
    assert!(session.save().all_saved());
    assert_eq!(fs::read(&disk).unwrap(), expected.as_bytes());
}

#[test]
fn remove_element_previews_and_saves() {
    let (_tmp, disk, mut session) = open(SRC);
    session.remove_element(FILE, &array(), 1).unwrap();
    let expected = r#"{"a": [1, 3, 4]}"#;
    assert_eq!(session.preview_workspace().docs[FILE].src, expected);
    let diff = session.diff_preview();
    assert_eq!(diff[0].changes[0].path, array().child(Seg::Index(1)));
    assert_eq!(diff[0].changes[0].old_text, "2");
    assert_eq!(diff[0].changes[0].new_text, "");
    assert!(session.save().all_saved());
    assert_eq!(fs::read(&disk).unwrap(), expected.as_bytes());
}

#[test]
fn element_edit_undo_redo() {
    let (_tmp, _, mut session) = open(SRC);
    session.remove_element(FILE, &array(), 1).unwrap();
    assert!(session.array_pending(FILE, &array()));
    assert!(session.undo());
    assert!(!session.array_pending(FILE, &array()));
    assert_eq!(session.preview_workspace().docs[FILE].src, SRC);
    assert!(session.redo());
    assert!(session.array_pending(FILE, &array()));
    assert_eq!(
        session.preview_workspace().docs[FILE].src,
        r#"{"a": [1, 3, 4]}"#
    );
}

#[test]
fn array_pending_blocks_inner_edits_until_undo() {
    let (_tmp, _, mut session) = open(SRC);
    session.duplicate_element(FILE, &array(), 1).unwrap();
    let item = array().child(Seg::Index(0));
    let value = NewValue::Number("9".into());
    assert!(matches!(
        session.set_value(FILE, &item, value.clone()),
        Err(SessionError::NotEditable(_))
    ));
    assert!(session.undo());
    session.set_value(FILE, &item, value).unwrap();
}

#[test]
fn element_edit_rejected_with_pending_inner_edit() {
    let (_tmp, _, mut session) = open(SRC);
    session
        .set_value(
            FILE,
            &array().child(Seg::Index(0)),
            NewValue::Number("9".into()),
        )
        .unwrap();
    assert!(matches!(
        session.remove_element(FILE, &array(), 1),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn element_edit_rejected_twice_same_array() {
    let (_tmp, _, mut session) = open(SRC);
    session.remove_element(FILE, &array(), 1).unwrap();
    assert!(matches!(
        session.duplicate_element(FILE, &array(), 1),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn element_edit_rejected_when_later_item_referenced() {
    let (_tmp, _, mut session) = open(r#"{"a": [1, 2, 3, 4], "alias": ${"a[2]"}}"#);
    assert!(matches!(
        session.remove_element(FILE, &array(), 1),
        Err(SessionError::NotEditable(_))
    ));
    assert!(matches!(
        session.duplicate_element(FILE, &array(), 1),
        Err(SessionError::NotEditable(_))
    ));
    session.remove_element(FILE, &array(), 3).unwrap();
}

#[test]
fn element_edit_protects_inheritance_through_indexed_macro_value() {
    let (_tmp, _, mut session) =
        open(r#"{"value": 1, "a": [{}, {"k": ${"value"}}], "child": {"$ref": {"path": "a[1]"}}}"#);
    assert!(matches!(
        session.remove_element(FILE, &array(), 0),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn failed_cross_file_detach_keeps_array_unchanged() {
    let (tmp, disk, _) = open(SRC);
    let xvm = tmp.path().join("xvm");
    let alias = "zz-array-alias.xc";
    let alias_disk = xvm.join("default").join(alias);
    let reference = r#"{"alias": ${"array.xc":"a[2]"}}"#;
    fs::write(&alias_disk, reference).unwrap();
    let mut session = Session::open(
        XvmRoot::open(&xvm).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap();
    session
        .detach_macro(alias, &NodePath::from_dotted("alias"))
        .unwrap();
    session.remove_element(FILE, &array(), 1).unwrap();
    fs::write(&alias_disk, format!("{reference}\n")).unwrap();
    let report = session.save();
    assert!(report.has_conflict());
    assert_eq!(fs::read_to_string(disk).unwrap(), SRC);
    assert!(session.array_pending(FILE, &array()));
}
