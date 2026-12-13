#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath};
use xvm_session::{FileSaveResult, Session, SessionError};
use xvm_store::{BackupKind, BackupStore, XvmRoot};

const FILE: &str = "battleLabelsTemplates.xc";
const REL: &str = "default/battleLabelsTemplates.xc";
const OBJECT: &str = "def.hitLogBackground";
const REF_MEMBER: &str = r#""$ref": { "path":"def.hitLogBody" }"#;

fn open_at(xvm: &Path, tmp: &TempDir) -> Session {
    Session::open(
        XvmRoot::open(xvm).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap()
}

fn open() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let session = open_at(&xvm, &tmp);
    (tmp, xvm, session)
}

fn override_key(session: &mut Session, key: &str) {
    session
        .override_inherited(FILE, &NodePath::from_dotted(OBJECT), key)
        .unwrap();
}

#[test]
fn override_creates_editable_pending_with_source_text() {
    let (_tmp, xvm, mut session) = open();
    let path = NodePath::from_dotted("def.hitLogBackground.width");
    let original = fs::read(xvm.join(REL)).unwrap();

    override_key(&mut session, "width");

    assert_eq!(session.pending_text(FILE, &path), Some("400"));
    assert_eq!(session.pending_count(), 1);
    assert!(session.is_overridden(FILE, &path));
    assert_eq!(session.dirty_files(), [FILE.to_owned()].into());
    assert_eq!(fs::read(xvm.join(REL)).unwrap(), original);
    assert!(matches!(
        session.switch_profile("default"),
        Err(SessionError::Dirty)
    ));
    session.reload_discarding().unwrap();
    assert!(!session.is_overridden(FILE, &path));
    assert!(!session.can_undo());
}

#[test]
fn override_copies_pending_source_text() {
    let (_tmp, _xvm, mut session) = open();
    let source = NodePath::from_dotted("def.hitLogBody.width");
    let path = NodePath::from_dotted("def.hitLogBackground.width");
    session
        .set_value(FILE, &source, NewValue::Number("512".into()))
        .unwrap();

    override_key(&mut session, "width");
    session
        .set_value(FILE, &source, NewValue::Number("256".into()))
        .unwrap();

    assert_eq!(session.pending_text(FILE, &path), Some("512"));
}

#[test]
fn override_rejects_object_source_and_existing_key() {
    let (_tmp, _xvm, mut session) = open();
    let object = NodePath::from_dotted(OBJECT);

    for key in ["textFormat", "enabled", "missing"] {
        assert!(matches!(
            session.override_inherited(FILE, &object, key),
            Err(SessionError::NotEditable(loc))
                if loc.file == FILE && loc.path == NodePath::from_dotted(&format!("{OBJECT}.{key}"))
        ));
    }
    assert_eq!(session.pending_count(), 0);
    assert!(!session.can_undo());

    override_key(&mut session, "width");
    assert!(session.undo());
    assert!(matches!(
        session.override_inherited(FILE, &object, "enabled"),
        Err(SessionError::NotEditable(_))
    ));
    assert!(session.redo());
    assert!(matches!(
        session.override_inherited(FILE, &object, "width"),
        Err(SessionError::NotEditable(_))
    ));
    assert_eq!(session.pending_count(), 1);
    assert!(session.undo());
    assert!(!session.can_undo());
}

#[test]
fn override_rejects_null_source() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "nullSource.xc";
    fs::write(
        xvm.join("default").join(file),
        r#"{"base":{"value":null},"child":{"$ref":{"path":"base"}}}"#,
    )
    .unwrap();
    let mut session = open_at(&xvm, &tmp);

    assert!(matches!(
        session.override_inherited(file, &NodePath::from_dotted("child"), "value"),
        Err(SessionError::NotEditable(loc))
            if loc.file == file && loc.path == NodePath::from_dotted("child.value")
    ));
    assert_eq!(session.pending_count(), 0);
    assert!(!session.can_undo());
}

const CHAIN_FILE: &str = "overrideChain.xc";
const CHAIN_SRC: &str =
    r#"{"w":{"value":1},"x":{"$ref":{"path":"w"}},"y":{"$ref":{"path":"x"}},"alias":${"x.value"}}"#;

fn open_chain() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join("default").join(CHAIN_FILE);
    fs::write(&disk, CHAIN_SRC).unwrap();
    let session = open_at(&xvm, &tmp);
    (tmp, disk, session)
}

fn override_parent(session: &mut Session) {
    session
        .override_inherited(CHAIN_FILE, &NodePath::from_dotted("x"), "value")
        .unwrap();
}

fn edit_parent(session: &mut Session) {
    session
        .set_value(
            CHAIN_FILE,
            &NodePath::from_dotted("x.value"),
            NewValue::Number("2".into()),
        )
        .unwrap();
}

#[test]
fn preview_includes_pending_override() {
    let (_tmp, _disk, mut session) = open_chain();
    let at = Location {
        file: CHAIN_FILE.into(),
        path: NodePath::from_dotted("x.value"),
    };
    override_parent(&mut session);
    assert_eq!(session.preview_workspace().resolve(&at).unwrap().0, at);
    edit_parent(&mut session);

    let preview = session.preview_workspace();
    let (target, node) = preview.resolve(&at).unwrap();
    assert_eq!(target, at);
    assert_eq!(preview.docs[CHAIN_FILE].text(node.span), "2");
    assert!(session.workspace().docs[CHAIN_FILE].get(&at.path).is_none());
}

#[test]
fn preview_drops_override_after_undo() {
    let (_tmp, _disk, mut session) = open_chain();
    let path = NodePath::from_dotted("x.value");
    override_parent(&mut session);
    assert!(
        session.preview_workspace().docs[CHAIN_FILE]
            .get(&path)
            .is_some()
    );
    assert!(session.undo());
    assert_eq!(session.preview_workspace().docs[CHAIN_FILE].src, CHAIN_SRC);
}

#[test]
fn reinherited_value_follows_pending_override() {
    let (_tmp, _disk, mut session) = open_chain();
    override_parent(&mut session);
    edit_parent(&mut session);
    let at = Location {
        file: CHAIN_FILE.into(),
        path: NodePath::from_dotted("y.value"),
    };
    let preview = session.preview_workspace();
    let (target, node) = preview.resolve(&at).unwrap();
    assert_eq!(target.path, NodePath::from_dotted("x.value"));
    assert_eq!(preview.docs[CHAIN_FILE].text(node.span), "2");
}

#[test]
fn override_chain_copies_pending_parent() {
    let (_tmp, _disk, mut session) = open_chain();
    override_parent(&mut session);
    edit_parent(&mut session);
    session
        .override_inherited(CHAIN_FILE, &NodePath::from_dotted("y"), "value")
        .unwrap();
    assert_eq!(
        session.pending_text(CHAIN_FILE, &NodePath::from_dotted("y.value")),
        Some("2")
    );
}

#[test]
fn detach_macro_copies_pending_override() {
    let (_tmp, _disk, mut session) = open_chain();
    override_parent(&mut session);
    edit_parent(&mut session);
    let alias = NodePath::from_dotted("alias");
    session.detach_macro(CHAIN_FILE, &alias).unwrap();
    assert_eq!(session.pending_text(CHAIN_FILE, &alias), Some("2"));
}

#[test]
fn save_with_override_and_detach_unchanged() {
    let (_tmp, disk, mut session) = open_chain();
    let alias = NodePath::from_dotted("alias");
    session.detach_macro(CHAIN_FILE, &alias).unwrap();
    override_parent(&mut session);
    edit_parent(&mut session);
    let expected = br#"{"w":{"value":1},"x":{"$ref":{"path":"w"}, "value": 2},"y":{"$ref":{"path":"x"}},"alias":1}"#;
    assert_eq!(
        session.preview_workspace().docs[CHAIN_FILE].src.as_bytes(),
        expected
    );
    let report = session.save();
    assert!(
        matches!(&report.results[..], [(saved, FileSaveResult::Saved)] if saved == CHAIN_FILE),
        "{report:?}"
    );
    assert_eq!(fs::read(disk).unwrap(), expected);
}

#[test]
fn override_then_edit_then_undo_twice() {
    let (_tmp, _xvm, mut session) = open();
    let path = NodePath::from_dotted("def.hitLogBackground.width");
    override_key(&mut session, "width");
    session
        .set_value(FILE, &path, NewValue::Number("512".into()))
        .unwrap();
    session
        .set_value(FILE, &path, NewValue::Number("400".into()))
        .unwrap();
    assert_eq!(session.pending_count(), 1);
    assert!(session.is_overridden(FILE, &path));
    assert!(session.undo());
    assert_eq!(session.pending_text(FILE, &path), Some("512"));

    assert!(session.undo());
    assert_eq!(session.pending_text(FILE, &path), Some("400"));
    assert!(session.is_overridden(FILE, &path));
    assert!(session.undo());
    assert!(!session.is_overridden(FILE, &path));
    assert_eq!(session.pending_text(FILE, &path), None);
    assert_eq!(session.pending_count(), 0);
    assert!(session.redo());
    assert_eq!(session.pending_text(FILE, &path), Some("400"));
    assert!(session.redo());
    assert_eq!(session.pending_text(FILE, &path), Some("512"));
}

#[test]
fn two_overrides_undo_both_then_reapply_second_saves_second_only() {
    let (_tmp, xvm, mut session) = open();
    let disk = xvm.join(REL);
    let original = fs::read_to_string(&disk).unwrap();
    override_key(&mut session, "width");
    override_key(&mut session, "height");
    assert_eq!(session.pending_count(), 2);

    // 최근 변경부터 둘 다 되돌린 뒤 두 번째 키만 다시 덮어쓴다.
    assert!(session.undo());
    assert!(session.undo());
    override_key(&mut session, "height");

    let report = session.save();
    assert!(
        matches!(&report.results[..], [(file, FileSaveResult::Saved)] if file == FILE),
        "{report:?}"
    );
    let expected = original.replacen(
        REF_MEMBER,
        &format!("{REF_MEMBER},\r\n      \"height\": 400"),
        1,
    );
    assert_eq!(fs::read(disk).unwrap(), expected.as_bytes());
}

#[test]
fn two_overrides_undo_redo_roundtrip_saves_combined_crlf() {
    let (_tmp, xvm, mut session) = open();
    let disk = xvm.join(REL);
    let original = fs::read_to_string(&disk).unwrap();
    override_key(&mut session, "width");
    override_key(&mut session, "height");

    assert!(session.undo());
    assert_eq!(session.pending_count(), 1);
    assert!(session.undo());
    assert_eq!(session.pending_count(), 0);
    assert!(session.redo());
    assert!(session.redo());
    let report = session.save();

    assert!(
        matches!(&report.results[..], [(file, FileSaveResult::Saved)] if file == FILE),
        "{report:?}"
    );
    let expected = original.replacen(
        REF_MEMBER,
        &format!("{REF_MEMBER},\r\n      \"width\": 400,\r\n      \"height\": 400"),
        1,
    );
    assert_eq!(fs::read(disk).unwrap(), expected.as_bytes());
}

#[test]
fn override_save_on_crlf_fixture_preserves_bytes() {
    let (tmp, xvm, mut session) = open();
    let disk = xvm.join(REL);
    let original = fs::read_to_string(&disk).unwrap();
    let path = NodePath::from_dotted("def.hitLogBackground.width");
    override_key(&mut session, "width");

    let report = session.save();

    assert!(
        matches!(&report.results[..], [(file, FileSaveResult::Saved)] if file == FILE),
        "{report:?}"
    );
    let expected = original.replacen(
        REF_MEMBER,
        &format!("{REF_MEMBER},\r\n      \"width\": 400"),
        1,
    );
    assert_eq!(fs::read(disk).unwrap(), expected.as_bytes());
    assert_eq!(session.pending_count(), 0);
    assert!(!session.is_overridden(FILE, &path));
    assert!(!session.can_undo());
    let reopened = open_at(&xvm, &tmp);
    assert!(reopened.workspace().docs[FILE].get(&path).is_some());
    let object = Location {
        file: FILE.into(),
        path: NodePath::from_dotted(OBJECT),
    };
    assert!(
        !reopened
            .workspace()
            .inherited(&object)
            .iter()
            .any(|item| item.key == "width")
    );
}

#[test]
fn override_save_on_lf_and_bom_file() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "overrideBom.xc";
    let disk = xvm.join("default").join(file);
    let original = "\u{feff}{\n  \"base\": { \"a\": 1 },\n  \"child\": {\n    \"$ref\": { \"path\": \"base\" }\n  }\n}\n";
    fs::write(&disk, original).unwrap();
    let mut session = open_at(&xvm, &tmp);
    session
        .override_inherited(file, &NodePath::from_dotted("child"), "a")
        .unwrap();

    let report = session.save();

    assert!(
        matches!(&report.results[..], [(saved, FileSaveResult::Saved)] if saved == file),
        "{report:?}"
    );
    assert_eq!(fs::read(disk).unwrap(), b"\xef\xbb\xbf{\n  \"base\": { \"a\": 1 },\n  \"child\": {\n    \"$ref\": { \"path\": \"base\" },\n    \"a\": 1\n  }\n}\n");
}

#[test]
fn override_and_detach_and_edit_same_file_save_once() {
    let (tmp, xvm) = common::temp_xvm();
    let file = "mixed.xc";
    let rel = "default/mixed.xc";
    let disk = xvm.join(rel);
    let original = r#"{"base":{"a":1,"z":2},"child":{"$ref":{"path":"base"}},"other":{"$ref":{"path":"child"}},"alias":${"child.z"},"local":3}"#;
    fs::write(&disk, original).unwrap();
    let mut session = open_at(&xvm, &tmp);
    let object = NodePath::from_dotted("child");
    let path = NodePath::from_dotted("child.z");
    let other = NodePath::from_dotted("other");
    let alias = NodePath::from_dotted("alias");
    let alias_location = Location {
        file: file.into(),
        path: alias.clone(),
    };
    assert_eq!(
        session
            .preview_workspace()
            .resolve(&alias_location)
            .unwrap()
            .0
            .path,
        NodePath::from_dotted("base.z")
    );

    session.override_inherited(file, &object, "z").unwrap();
    session.override_inherited(file, &object, "a").unwrap();
    session
        .set_value(file, &path, NewValue::Number("20".into()))
        .unwrap();
    session.override_inherited(file, &other, "a").unwrap();
    assert_eq!(
        session
            .preview_workspace()
            .resolve(&alias_location)
            .unwrap()
            .0
            .path,
        path
    );
    session.detach_macro(file, &alias).unwrap();
    session
        .set_value(
            file,
            &NodePath::from_dotted("local"),
            NewValue::Number("30".into()),
        )
        .unwrap();
    let report = session.save();

    assert!(
        matches!(&report.results[..], [(saved, FileSaveResult::Saved)] if saved == file),
        "{report:?}"
    );
    assert_eq!(
        fs::read_to_string(disk).unwrap(),
        r#"{"base":{"a":1,"z":2},"child":{"$ref":{"path":"base"}, "z": 20, "a": 1},"other":{"$ref":{"path":"child"}, "a": 1},"alias":20,"local":30}"#
    );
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
        backups.read_entry(&saved[0], rel).unwrap(),
        original.as_bytes()
    );
}

#[test]
fn diff_preview_lists_override_with_empty_old_text() {
    let (_tmp, _xvm, mut session) = open();
    override_key(&mut session, "width");

    let diff = session.diff_preview();

    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].file, FILE);
    assert_eq!(diff[0].changes.len(), 1);
    assert_eq!(
        diff[0].changes[0].path,
        NodePath::from_dotted("def.hitLogBackground.width")
    );
    assert_eq!(diff[0].changes[0].old_text, "");
    assert_eq!(diff[0].changes[0].new_text, "400");
}

const REVERT_FILE: &str = "revert.xc";
const REVERT_SRC: &str = r#"{"base":{"k":1,"j":2,"obj":{"a":1}},"child":{"$ref":{"path":"base"},"k":5,"obj":{"a":6},"local":7}}"#;

fn open_revert() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join("default").join(REVERT_FILE);
    fs::write(&disk, REVERT_SRC).unwrap();
    let session = open_at(&xvm, &tmp);
    (tmp, disk, session)
}

fn revert_key(session: &mut Session) {
    session
        .revert_override(REVERT_FILE, &NodePath::from_dotted("child"), "k")
        .unwrap();
}

#[test]
fn revert_override_previews_inherited() {
    let (_tmp, disk, mut session) = open_revert();
    let path = NodePath::from_dotted("child.k");
    assert!(session.can_revert_override(REVERT_FILE, &path));
    revert_key(&mut session);
    let at = Location {
        file: REVERT_FILE.into(),
        path: path.clone(),
    };
    let preview = session.preview_workspace();
    let (source, node) = preview.resolve(&at).unwrap();
    assert_eq!(source.path, NodePath::from_dotted("base.k"));
    assert_eq!(preview.docs[REVERT_FILE].text(node.span), "1");
    let doc = &session.workspace().docs[REVERT_FILE];
    assert_eq!(doc.text(doc.get(&path).unwrap().span), "5");
    assert_eq!(fs::read_to_string(disk).unwrap(), REVERT_SRC);
    assert!(session.is_reverted(REVERT_FILE, &path));
}

#[test]
fn revert_override_undo_redo() {
    let (_tmp, _disk, mut session) = open_revert();
    let path = NodePath::from_dotted("child.k");
    revert_key(&mut session);
    assert_eq!(session.pending_count(), 1);
    assert!(session.undo());
    assert_eq!(session.pending_count(), 0);
    assert_eq!(
        session.preview_workspace().docs[REVERT_FILE].src,
        REVERT_SRC
    );
    assert!(!session.is_reverted(REVERT_FILE, &path));
    assert!(session.redo());
    assert!(session.is_reverted(REVERT_FILE, &path));
    assert!(
        session.preview_workspace().docs[REVERT_FILE]
            .get(&path)
            .is_none()
    );
}

#[test]
fn revert_then_override_rejected() {
    let (_tmp, _disk, mut session) = open_revert();
    revert_key(&mut session);
    assert!(matches!(
        session.override_inherited(REVERT_FILE, &NodePath::from_dotted("child"), "k"),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn revert_rejects_pending_edit_inside() {
    let (_tmp, _disk, mut session) = open_revert();
    let path = NodePath::from_dotted("child.obj.a");
    session
        .set_value(REVERT_FILE, &path, NewValue::Number("10".into()))
        .unwrap();
    assert!(matches!(
        session.revert_override(REVERT_FILE, &NodePath::from_dotted("child"), "obj"),
        Err(SessionError::NotEditable(_))
    ));
    assert!(session.undo());
    let object = NodePath::from_dotted("child");
    session
        .revert_override(REVERT_FILE, &object, "obj")
        .unwrap();
    assert!(matches!(
        session.set_value(REVERT_FILE, &path, NewValue::Number("10".into())),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn revert_rejects_non_overridden_key() {
    let (_tmp, _disk, mut session) = open_revert();
    assert!(matches!(
        session.revert_override(REVERT_FILE, &NodePath::from_dotted("child"), "local"),
        Err(SessionError::NotEditable(_))
    ));
    assert_eq!(session.pending_count(), 0);
}

#[test]
fn revert_override_saves_removal() {
    let (tmp, disk, mut session) = open_revert();
    revert_key(&mut session);
    let diff = session.diff_preview();
    assert_eq!(diff[0].changes[0].old_text, "5");
    assert_eq!(diff[0].changes[0].new_text, "");
    let report = session.save();
    assert!(report.all_saved(), "{report:?}");
    assert_eq!(fs::read(disk).unwrap(), br#"{"base":{"k":1,"j":2,"obj":{"a":1}},"child":{"$ref":{"path":"base"},"obj":{"a":6},"local":7}}"#);
    let backups = BackupStore::new(tmp.path().join("backups"));
    let backup = &backups.list().unwrap()[0];
    assert_eq!(
        backups.read_entry(backup, "default/revert.xc").unwrap(),
        REVERT_SRC.as_bytes()
    );
    assert_eq!(session.pending_count(), 0);
    assert!(!session.can_undo());
}

#[test]
fn revert_rejects_insert_in_same_object_in_both_orders() {
    let (_tmp, _disk, mut session) = open_revert();
    let child = NodePath::from_dotted("child");
    session
        .override_inherited(REVERT_FILE, &child, "j")
        .unwrap();
    assert!(matches!(
        session.revert_override(REVERT_FILE, &child, "k"),
        Err(SessionError::NotEditable(_))
    ));
    assert!(session.undo());
    revert_key(&mut session);
    assert!(matches!(
        session.override_inherited(REVERT_FILE, &child, "j"),
        Err(SessionError::NotEditable(_))
    ));
}

#[test]
fn revert_saves_with_insertion_and_detachment_elsewhere() {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join("default").join(REVERT_FILE);
    fs::write(&disk, r#"{"base":{"k":1,"j":2},"child":{"$ref":{"path":"base"},"k":5},"other":{"$ref":{"path":"base"}},"alias":${"base.j"}}"#).unwrap();
    let mut session = open_at(&xvm, &tmp);
    session
        .override_inherited(REVERT_FILE, &NodePath::from_dotted("other"), "j")
        .unwrap();
    session
        .detach_macro(REVERT_FILE, &NodePath::from_dotted("alias"))
        .unwrap();
    revert_key(&mut session);
    let expected = r#"{"base":{"k":1,"j":2},"child":{"$ref":{"path":"base"}},"other":{"$ref":{"path":"base"}, "j": 2},"alias":2}"#;
    assert_eq!(session.preview_workspace().docs[REVERT_FILE].src, expected);
    let report = session.save();
    assert!(report.all_saved(), "{report:?}");
    assert_eq!(fs::read_to_string(disk).unwrap(), expected);
}
