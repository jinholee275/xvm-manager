#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::temp_xvm;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use xvm_store::{BackupStore, StoreError, XvmRoot};

#[test]
fn resolve_rejects_escape() {
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    for bad in [
        "../x.xc",
        "C:/Windows/x",
        "default/../../x",
        "",
        "/etc/x",
        "default\\hangar.xc",
        "C:x",
    ] {
        assert!(
            matches!(root.resolve(bad), Err(StoreError::OutsideRoot(_))),
            "{bad}"
        );
    }
    let ok = root.resolve("default/hangar.xc").unwrap();
    assert!(ok.starts_with(root.path()));
    let new = root.resolve("newdir/sub/a.xc").unwrap();
    assert!(new.starts_with(root.path()));
}

#[test]
fn open_requires_xvm_xc() {
    let t = TempDir::new().unwrap();
    assert!(matches!(
        XvmRoot::open(t.path()),
        Err(StoreError::NotXvmRoot(_))
    ));
}

#[test]
fn initial_snapshot_once() {
    let (_t, p) = temp_xvm();
    fs::create_dir_all(p.join("py_macro")).unwrap();
    fs::write(p.join("py_macro/m.xc"), b"x").unwrap();
    fs::write(p.join("note.txt"), b"x").unwrap();
    let root = XvmRoot::open(&p).unwrap();
    let b = TempDir::new().unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    assert!(store.ensure_initial_snapshot(&root).unwrap());
    assert_eq!(
        fs::read(b.path().join("initial/default/hangar.xc")).unwrap(),
        fs::read(p.join("default/hangar.xc")).unwrap()
    );
    assert!(b.path().join("initial/xvm.xc").is_file());
    assert!(!b.path().join("initial/py_macro").exists());
    assert!(!b.path().join("initial/note.txt").exists());
    assert!(!store.ensure_initial_snapshot(&root).unwrap());
}

#[test]
fn backup_session_writes_manifest_with_hash() {
    let b = TempDir::new().unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    let mut s = store.begin().unwrap();
    s.record("default/hangar.xc", b"abc").unwrap();
    s.record("default/hangar.xc", b"abc").unwrap();
    assert!(s.record("../x", b"").is_err());
    let dir = s.finish().unwrap();
    assert_eq!(fs::read(dir.join("default/hangar.xc")).unwrap(), b"abc");
    let v: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let want: String = Sha256::digest(b"abc")
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    assert_eq!(v["entries"].as_array().unwrap().len(), 1);
    assert_eq!(v["entries"][0]["sha256"], want);
    assert_eq!(v["entries"][0]["path"], "default/hangar.xc");
}

#[test]
fn begin_twice_gets_distinct_dirs() {
    let b = TempDir::new().unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    let dirs: Vec<_> = (0..5)
        .map(|_| store.begin().unwrap().finish().unwrap())
        .collect();
    let mut u = dirs.clone();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), 5);
}

#[test]
fn prune_keeps_latest_50_and_initial() {
    let b = TempDir::new().unwrap();
    fs::create_dir(b.path().join("initial")).unwrap();
    fs::create_dir(b.path().join("other")).unwrap();
    for i in 0..55 {
        fs::create_dir(b.path().join(format!("20260101-0000{:02}-000", i))).unwrap();
    }
    let store = BackupStore::new(b.path().to_path_buf());
    store.prune(50).unwrap();
    let n = fs::read_dir(b.path()).unwrap().count();
    assert_eq!(n, 52); // 50 + initial + other
    assert!(b.path().join("initial").is_dir());
    assert!(b.path().join("other").is_dir());
    assert!(!b.path().join("20260101-000004-000").exists());
    assert!(b.path().join("20260101-000005-000").exists());
}
