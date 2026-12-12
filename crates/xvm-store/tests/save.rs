#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::Path;

use common::temp_xvm;
use tempfile::TempDir;
use xvm_store::{BackupStore, SaveError, XvmRoot, read_with_fingerprint, save_file};

const REL: &str = "default/camera.xc";

fn setup() -> (TempDir, std::path::PathBuf, XvmRoot, TempDir, BackupStore) {
    let (t, p) = temp_xvm();
    let root = XvmRoot::open(&p).unwrap();
    let bt = TempDir::new().unwrap();
    let store = BackupStore::new(bt.path().join("backups"));
    (t, p, root, bt, store)
}

fn sibling(p: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = p.file_name().unwrap().to_os_string();
    name.push(suffix);
    p.with_file_name(name)
}

#[test]
fn save_replaces_bytes_and_returns_new_fingerprint() {
    let (_t, p, root, _bt, store) = setup();
    let (bytes, fp) = read_with_fingerprint(&root, REL).unwrap();
    assert_eq!(fp.len, bytes.len() as u64);
    let mut new = bytes.clone();
    new.extend_from_slice(b"\r\n// added\r\n");
    let mut s = store.begin(&root).unwrap();
    let fp2 = save_file(&root, REL, &fp, &new, &mut s).unwrap();
    let target = p.join(REL);
    assert_eq!(fs::read(&target).unwrap(), new);
    let (_, disk_fp) = read_with_fingerprint(&root, REL).unwrap();
    assert_eq!(fp2, disk_fp);
    assert_eq!(fp2.len, new.len() as u64);
    assert_ne!(fp2.sha256, fp.sha256);
    assert!(!sibling(&target, ".xvm-tmp").exists());
    assert!(!sibling(&target, ".xvm-old").exists());
    // 반환된 Fingerprint로 바로 다시 저장할 수 있어야 한다.
    save_file(&root, REL, &fp2, &bytes, &mut s).unwrap();
    assert_eq!(fs::read(&target).unwrap(), bytes);
}

#[test]
fn external_change_is_conflict_and_file_untouched() {
    let (_t, p, root, _bt, store) = setup();
    let (_, fp) = read_with_fingerprint(&root, REL).unwrap();
    let target = p.join(REL);
    fs::write(&target, b"{ \"external\": true }").unwrap();
    let mut s = store.begin(&root).unwrap();
    let err = save_file(&root, REL, &fp, b"{}", &mut s).unwrap_err();
    assert!(matches!(err, SaveError::Conflict { .. }), "{err:?}");
    assert!(err.original_untouched());
    assert_eq!(fs::read(&target).unwrap(), b"{ \"external\": true }");
    assert!(!sibling(&target, ".xvm-tmp").exists());
}

#[test]
fn same_bytes_with_new_mtime_is_conflict() {
    let (_t, p, root, _bt, store) = setup();
    let (bytes, fp) = read_with_fingerprint(&root, REL).unwrap();
    let target = p.join(REL);
    let f = fs::OpenOptions::new().write(true).open(&target).unwrap();
    f.set_modified(fp.mtime + std::time::Duration::from_secs(5))
        .unwrap();
    drop(f);
    let mut s = store.begin(&root).unwrap();
    let err = save_file(&root, REL, &fp, b"{}", &mut s).unwrap_err();
    assert!(matches!(err, SaveError::Conflict { .. }), "{err:?}");
    assert_eq!(fs::read(&target).unwrap(), bytes);
}

#[cfg(windows)]
#[test]
fn locked_file_reports_locked_and_original_intact() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_t, p, root, _bt, store) = setup();
    let (bytes, fp) = read_with_fingerprint(&root, REL).unwrap();
    let target = p.join(REL);
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)
        .unwrap();
    let mut s = store.begin(&root).unwrap();
    let err = save_file(&root, REL, &fp, b"{}", &mut s).unwrap_err();
    drop(handle);
    assert!(matches!(err, SaveError::Locked { .. }), "{err:?}");
    assert!(err.original_untouched());
    assert!(err.to_string().contains("원본 파일은 변경되지 않았습니다"));
    assert_eq!(fs::read(&target).unwrap(), bytes);
    assert!(!sibling(&target, ".xvm-tmp").exists());
}

#[test]
fn bom_crlf_bytes_written_exactly() {
    let (_t, p, root, _bt, store) = setup();
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synthetic/bom_crlf.xc");
    let original = fs::read(src).unwrap();
    let rel = "default/bom_crlf.xc";
    fs::write(p.join(rel), &original).unwrap();
    let (bytes, fp) = read_with_fingerprint(&root, rel).unwrap();
    assert_eq!(bytes, original);
    let pos = bytes.windows(4).position(|w| w == b": 1,").unwrap();
    let mut expected = bytes.clone();
    expected[pos + 2] = b'7';
    let mut s = store.begin(&root).unwrap();
    save_file(&root, rel, &fp, &expected, &mut s).unwrap();
    let written = fs::read(p.join(rel)).unwrap();
    assert_eq!(written, expected);
    assert!(written.starts_with(&[0xEF, 0xBB, 0xBF]));
}

#[test]
fn backup_recorded_before_replace() {
    let (_t, _p, root, _bt, store) = setup();
    let (bytes, fp) = read_with_fingerprint(&root, REL).unwrap();
    let mut s = store.begin(&root).unwrap();
    save_file(&root, REL, &fp, b"{}", &mut s).unwrap();
    let dir = s.finish().unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let entries = manifest["entries"].as_array().unwrap();
    assert!(entries.iter().any(|e| e["path"] == REL));
    assert_eq!(fs::read(dir.join(REL)).unwrap(), bytes);
}

#[test]
fn leftover_temp_files_are_overwritten() {
    let (_t, p, root, _bt, store) = setup();
    let target = p.join(REL);
    fs::write(sibling(&target, ".xvm-tmp"), b"stale tmp").unwrap();
    fs::write(sibling(&target, ".xvm-old"), b"stale old").unwrap();
    let (_, fp) = read_with_fingerprint(&root, REL).unwrap();
    let mut s = store.begin(&root).unwrap();
    save_file(&root, REL, &fp, b"{ \"new\": 1 }", &mut s).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"{ \"new\": 1 }");
    assert!(!sibling(&target, ".xvm-tmp").exists());
    assert!(!sibling(&target, ".xvm-old").exists());
}

#[test]
fn outside_root_is_store_error() {
    let (_t, _p, root, _bt, store) = setup();
    let (_, fp) = read_with_fingerprint(&root, REL).unwrap();
    let mut s = store.begin(&root).unwrap();
    let err = save_file(&root, "../x.xc", &fp, b"{}", &mut s).unwrap_err();
    assert!(matches!(err, SaveError::Store(_)), "{err:?}");
    assert!(err.original_untouched());
}
