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
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    let b = TempDir::new().unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    let mut s = store.begin(&root).unwrap();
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
    assert_eq!(v["root"], root.path().to_string_lossy().as_ref());
    assert_eq!(v["entries"].as_array().unwrap().len(), 1);
    assert_eq!(v["entries"][0]["sha256"], want);
    assert_eq!(v["entries"][0]["path"], "default/hangar.xc");
}

#[test]
fn begin_twice_gets_distinct_dirs() {
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    let b = TempDir::new().unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    let dirs: Vec<_> = (0..5)
        .map(|_| store.begin(&root).unwrap().finish().unwrap())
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

fn mklink_junction(link: &std::path::Path, target: &std::path::Path) {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mklink 실패: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn resolve_rejects_junction_escape() {
    let (_t, p) = temp_xvm();
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("existing.xc"), b"x").unwrap();
    mklink_junction(&p.join("evil"), outside.path());
    let root = XvmRoot::open(&p).unwrap();
    for rel in ["evil/x.xc", "evil/existing.xc", "evil/new/x.xc"] {
        assert!(
            matches!(root.resolve(rel), Err(StoreError::OutsideRoot(_))),
            "{rel}"
        );
    }
}

#[test]
fn resolve_rejects_dangling_junction() {
    let (_t, p) = temp_xvm();
    let outside = TempDir::new().unwrap();
    let target = outside.path().join("gone");
    fs::create_dir(&target).unwrap();
    mklink_junction(&p.join("dangling"), &target);
    fs::remove_dir(&target).unwrap();
    let root = XvmRoot::open(&p).unwrap();
    assert!(matches!(
        root.resolve("dangling"),
        Err(StoreError::OutsideRoot(_))
    ));
    assert!(matches!(
        root.resolve("dangling/x.xc"),
        Err(StoreError::OutsideRoot(_))
    ));
}

#[test]
fn stale_initial_tmp_is_rebuilt() {
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    let b = TempDir::new().unwrap();
    fs::create_dir_all(b.path().join("initial.tmp")).unwrap();
    fs::write(b.path().join("initial.tmp/stale.txt"), b"s").unwrap();
    let store = BackupStore::new(b.path().to_path_buf());
    assert!(store.ensure_initial_snapshot(&root).unwrap());
    assert!(!b.path().join("initial.tmp").exists());
    assert!(!b.path().join("initial/stale.txt").exists());
    assert!(b.path().join("initial/xvm.xc").is_file());
}

#[test]
fn prune_counts_suffixed_dirs() {
    let b = TempDir::new().unwrap();
    for n in [
        "20260101-000000-000",
        "20260101-000000-000-1",
        "20260101-000001-000",
    ] {
        fs::create_dir(b.path().join(n)).unwrap();
    }
    BackupStore::new(b.path().to_path_buf()).prune(1).unwrap();
    assert!(!b.path().join("20260101-000000-000").exists());
    assert!(!b.path().join("20260101-000000-000-1").exists());
    assert!(b.path().join("20260101-000001-000").exists());
}

#[test]
fn finish_never_deletes_current_session() {
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    let b = TempDir::new().unwrap();
    for i in 0..55 {
        fs::create_dir(b.path().join(format!("99990101-000000-{i:03}"))).unwrap();
    }
    let store = BackupStore::new(b.path().to_path_buf());
    let mut s = store.begin(&root).unwrap();
    s.record("xvm.xc", b"a").unwrap();
    let dir = s.finish().unwrap();
    assert!(dir.join("manifest.json").is_file());
    assert!(dir.join("xvm.xc").is_file());
}

#[test]
fn backup_dir_inside_root_is_rejected() {
    let (_t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    // 아직 없는 폴더(가장 가까운 상위가 루트), 루트 자신, 루트 안의 기존 폴더 모두 거부한다.
    for dir in [
        p.join("bk"),
        p.join("bk/deeper"),
        p.clone(),
        p.join("default"),
    ] {
        let store = BackupStore::new(dir.clone());
        assert!(
            matches!(
                store.ensure_initial_snapshot(&root),
                Err(StoreError::BackupInsideRoot(_))
            ),
            "{dir:?}"
        );
        assert!(
            matches!(store.begin(&root), Err(StoreError::BackupInsideRoot(_))),
            "{dir:?}"
        );
    }
    assert!(!p.join("bk").exists());
    assert!(!p.join("initial").exists());
    // 루트의 형제 폴더(이름이 루트로 시작해도)는 허용한다.
    let sibling = p.parent().unwrap().join("xvm-backup");
    let store = BackupStore::new(sibling.clone());
    assert!(store.ensure_initial_snapshot(&root).unwrap());
    store.begin(&root).unwrap().close().unwrap();
}
