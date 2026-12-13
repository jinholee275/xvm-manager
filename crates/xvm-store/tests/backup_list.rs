#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use tempfile::TempDir;
use xvm_store::{BackupKind, BackupStore, StoreError, XvmRoot};

const REL: &str = "default/hangar.xc";
const BYTES: &[u8] = b"\xef\xbb\xbf{\r\n}\r\n";

fn setup() -> (TempDir, XvmRoot, BackupStore) {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("xvm");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("xvm.xc"), BYTES).unwrap();
    let store = BackupStore::new(tmp.path().join("backup"));
    (tmp, XvmRoot::open(&root).unwrap(), store)
}

fn name(dir: &Path) -> &str {
    dir.file_name().unwrap().to_str().unwrap()
}

#[test]
fn list_orders_newest_first_initial_last() {
    let (tmp, root, store) = setup();
    store.ensure_initial_snapshot(&root).unwrap();
    let first = store.begin(&root).unwrap().finish().unwrap();
    let second = store.begin(&root).unwrap().finish().unwrap();
    fs::create_dir(tmp.path().join("backup/initial.tmp")).unwrap();

    let list = store.list().unwrap();
    let names: Vec<_> = list.iter().map(|info| info.name.as_str()).collect();
    assert_eq!(names, [name(&second), name(&first), "initial"]);
    assert_eq!(list[0].kind, BackupKind::Save);
    assert_eq!(list[1].kind, BackupKind::Save);
    assert_eq!(list[2].kind, BackupKind::Initial);
    assert!(list[2].created.is_some());
    assert_eq!(list[2].root.as_deref(), root.path().to_str());
    assert_eq!(store.read_entry(&list[2], "xvm.xc").unwrap(), BYTES);
}

#[test]
fn list_marks_broken_manifest_without_failing() {
    let (_tmp, root, store) = setup();
    let healthy = store.begin(&root).unwrap().finish().unwrap();
    let broken = store.begin(&root).unwrap().finish().unwrap();
    fs::write(broken.join("manifest.json"), "{").unwrap();

    let list = store.list().unwrap();
    assert_eq!(list.len(), 2);
    let broken = list.iter().find(|info| info.name == name(&broken)).unwrap();
    assert!(broken.error.is_some());
    assert!(broken.entries.is_empty());
    let healthy = list
        .iter()
        .find(|info| info.name == name(&healthy))
        .unwrap();
    assert!(healthy.error.is_none());
}

#[test]
fn list_reads_restore_kind_and_source() {
    let (_tmp, root, store) = setup();
    let kind = BackupKind::Restore {
        source: "20261213-010203-000".into(),
    };
    let mut session = store.begin_with_kind(&root, kind.clone()).unwrap();
    session.record(REL, BYTES).unwrap();
    let dir = session.finish().unwrap();

    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["kind"], "restore");
    assert_eq!(manifest["source"], "20261213-010203-000");
    assert_eq!(store.list().unwrap()[0].kind, kind);
}

#[test]
fn save_manifest_has_no_kind_field() {
    let (_tmp, root, store) = setup();
    let dir = store.begin(&root).unwrap().finish().unwrap();
    let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    assert!(!manifest.contains("\"kind\""));
}

#[test]
fn begin_with_initial_kind_records_save() {
    let (_tmp, root, store) = setup();
    let dir = store
        .begin_with_kind(&root, BackupKind::Initial)
        .unwrap()
        .finish()
        .unwrap();
    let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    assert!(!manifest.contains("\"kind\""));
    assert_eq!(store.list().unwrap()[0].kind, BackupKind::Save);
}

#[test]
fn read_entry_returns_backup_bytes() {
    let (_tmp, root, store) = setup();
    let mut session = store.begin(&root).unwrap();
    session.record(REL, BYTES).unwrap();
    session.finish().unwrap();

    let list = store.list().unwrap();
    assert_eq!(list[0].entries[0].rel, REL);
    assert_eq!(store.read_entry(&list[0], REL).unwrap(), BYTES);
}

#[test]
fn read_entry_rejects_hash_mismatch() {
    let (_tmp, root, store) = setup();
    let mut session = store.begin(&root).unwrap();
    session.record(REL, BYTES).unwrap();
    let dir = session.finish().unwrap();
    fs::write(dir.join(REL), b"changed").unwrap();

    let list = store.list().unwrap();
    assert!(matches!(
        store.read_entry(&list[0], REL),
        Err(StoreError::BackupCorrupt(_))
    ));
}

#[test]
fn read_entry_rejects_escape() {
    let (_tmp, root, store) = setup();
    let mut session = store.begin(&root).unwrap();
    session.record(REL, BYTES).unwrap();
    session.finish().unwrap();

    let mut info = store.list().unwrap().remove(0);
    assert!(matches!(
        store.read_entry(&info, "../x.xc"),
        Err(StoreError::OutsideRoot(_))
    ));
    info.name = "../xvm".into();
    assert!(matches!(
        store.read_entry(&info, REL),
        Err(StoreError::OutsideRoot(_))
    ));
}

#[cfg(windows)]
#[test]
fn read_entry_rejects_junction_to_another_backup() {
    let (_tmp, root, store) = setup();
    let mut session = store.begin(&root).unwrap();
    session.record(REL, BYTES).unwrap();
    let original = session.finish().unwrap();
    let replacement = original.with_file_name("20261213-010203-000");
    let info = store.list().unwrap().remove(0);
    fs::rename(&original, &replacement).unwrap();
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&original)
        .arg(&replacement)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    assert!(matches!(
        store.read_entry(&info, REL),
        Err(StoreError::OutsideRoot(_))
    ));
}

#[test]
fn list_on_missing_dir_is_empty() {
    let (_tmp, _root, store) = setup();
    assert!(store.list().unwrap().is_empty());
}
