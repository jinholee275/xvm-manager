#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{NewValue, NodePath, Scalar, Value};
use xvm_session::{FileSaveResult, RestoreState, SaveFailReason, Session, SessionError};
use xvm_store::{BackupInfo, BackupKind, BackupStore, StoreError, XvmRoot};

const FILE: &str = "hangar.xc";
const REL: &str = "default/hangar.xc";
const KEY: &str = "hangar.showBuyPremiumButton";

fn open_at(tmp: &TempDir, xvm: &Path) -> Session {
    let root = XvmRoot::open(xvm).unwrap();
    let backups = BackupStore::new(tmp.path().join("backups"));
    Session::open(root, backups).unwrap()
}

fn open() -> (TempDir, PathBuf, Session) {
    let (tmp, xvm) = common::temp_xvm();
    let session = open_at(&tmp, &xvm);
    (tmp, xvm, session)
}

fn set_hangar_value(session: &mut Session, value: bool) {
    session
        .set_value(FILE, &NodePath::from_dotted(KEY), NewValue::Bool(value))
        .unwrap();
}

fn save_hangar_change(session: &mut Session) -> BackupInfo {
    set_hangar_value(session, false);
    assert!(session.save().all_saved());
    session.backup_list().unwrap().remove(0)
}

fn switch_to_alt(xvm: &Path, session: &mut Session) -> BackupInfo {
    common::copy_dir(&xvm.join("default"), &xvm.join("alt"));
    session.switch_profile("alt").unwrap();
    session.backup_list().unwrap().remove(0)
}

#[test]
fn candidates_mark_changed_and_same() {
    let (_tmp, _xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    let changed = session.restore_candidates(&saved);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].rel, REL);
    assert_eq!(changed[0].state, RestoreState::Changed);
    assert!(changed[0].selectable());

    let initial = session.backup_list().unwrap().pop().unwrap();
    assert_eq!(initial.kind, BackupKind::Initial);
    let candidates = session.restore_candidates(&initial);
    let same = candidates
        .iter()
        .find(|c| c.rel == "default/login.xc")
        .unwrap();
    assert_eq!(same.state, RestoreState::Same);
    assert!(!same.selectable());
}

#[test]
fn restore_writes_backup_bytes_and_reloads() {
    let (tmp, xvm) = common::temp_xvm();
    let disk = xvm.join(REL);
    let original = fs::read(&disk).unwrap();
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend(&original);
    fs::write(&disk, &with_bom).unwrap();
    let mut session = open_at(&tmp, &xvm);
    let saved = save_hangar_change(&mut session);
    let candidates = session.restore_candidates(&saved);
    assert_eq!(
        candidates[0].backup_bytes.as_deref(),
        Some(with_bom.as_slice())
    );

    let report = session.restore(&saved, &candidates).unwrap();
    assert!(matches!(&report.results[..], [(rel, FileSaveResult::Saved)] if rel == REL));
    assert!(report.backup_error_source.is_none());
    report.reloaded.unwrap();
    assert_eq!(fs::read(&disk).unwrap(), with_bom);
    let file = session.files().find(|f| f.name == FILE).unwrap();
    let doc = file.doc.as_ref().unwrap();
    assert_eq!(
        doc.get(&NodePath::from_dotted(KEY)).unwrap().value,
        Value::Scalar(Scalar::Bool(true))
    );
}

#[test]
fn restore_creates_restore_kind_backup_with_pre_restore_bytes() {
    let (tmp, xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    let candidates = session.restore_candidates(&saved);
    let before_restore = fs::read(xvm.join(REL)).unwrap();
    let count_before = session.backup_list().unwrap().len();

    session
        .restore(&saved, &candidates)
        .unwrap()
        .reloaded
        .unwrap();
    let list = session.backup_list().unwrap();
    assert_eq!(list.len(), count_before + 1);
    let pre_restore = &list[0];
    assert_eq!(pre_restore.kind, BackupKind::Restore { source: saved.name });
    let store = BackupStore::new(tmp.path().join("backups"));
    assert_eq!(store.read_entry(pre_restore, REL).unwrap(), before_restore);
}

#[test]
fn restore_conflict_after_preview_leaves_file() {
    let (_tmp, xvm, mut session) = open();
    let login = xvm.join("default/login.xc");
    let login_original = fs::read(&login).unwrap();
    set_hangar_value(&mut session, false);
    session
        .set_value(
            "login.xc",
            &NodePath::from_dotted("login.autologin"),
            NewValue::Bool(true),
        )
        .unwrap();
    assert!(session.save().all_saved());
    let saved = session.backup_list().unwrap().remove(0);
    let candidates = session.restore_candidates(&saved);
    let disk = xvm.join(REL);
    let mut external = fs::read(&disk).unwrap();
    external.extend(b" ");
    fs::write(&disk, &external).unwrap();

    let report = session.restore(&saved, &candidates).unwrap();
    assert!(matches!(
        &report.results[..],
        [(hangar, FileSaveResult::Conflict), (login, FileSaveResult::Saved)]
            if hangar == REL && login == "default/login.xc"
    ));
    report.reloaded.unwrap();
    assert_eq!(fs::read(&disk).unwrap(), external);
    assert_eq!(fs::read(&login).unwrap(), login_original);
    let pre_restore = session.backup_list().unwrap().remove(0);
    assert_eq!(pre_restore.entries.len(), 1);
    assert_eq!(pre_restore.entries[0].rel, "default/login.xc");
}

#[test]
fn restore_refused_while_dirty() {
    let (_tmp, xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    let candidates = session.restore_candidates(&saved);
    let before = fs::read(xvm.join(REL)).unwrap();
    set_hangar_value(&mut session, true);

    assert!(matches!(
        session.restore(&saved, &candidates),
        Err(SessionError::Dirty)
    ));
    assert_eq!(session.pending_count(), 1);
    assert_eq!(fs::read(xvm.join(REL)).unwrap(), before);
}

#[test]
fn restore_missing_file_is_not_selectable() {
    let (_tmp, xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    fs::remove_file(xvm.join(REL)).unwrap();
    let candidates = session.restore_candidates(&saved);
    assert_eq!(candidates[0].state, RestoreState::Missing);
    assert!(!candidates[0].selectable());
}

#[test]
fn restore_other_root_is_not_selectable() {
    let (tmp, xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    let manifest = tmp
        .path()
        .join("backups")
        .join(saved.name)
        .join("manifest.json");
    let text = fs::read_to_string(&manifest).unwrap();
    let root = xvm.file_name().unwrap().to_str().unwrap();
    let changed = text.replacen(&format!("{root}\""), "other-xvm\"", 1);
    assert_ne!(changed, text);
    fs::write(manifest, changed).unwrap();

    let info = session.backup_list().unwrap().remove(0);
    let candidates = session.restore_candidates(&info);
    assert_eq!(candidates.len(), 1);
    assert!(
        candidates
            .iter()
            .all(|c| c.state == RestoreState::OtherRoot && !c.selectable())
    );
}

#[test]
fn restore_accepts_normalized_root_with_different_case() {
    let (_tmp, xvm, mut session) = open();
    let mut saved = save_hangar_change(&mut session);
    let alternate = xvm.parent().unwrap().join(".").join("XVM");
    saved.root = Some(alternate.to_str().unwrap().into());

    let candidates = session.restore_candidates(&saved);
    assert!(candidates[0].selectable(), "{candidates:?}");
}

#[test]
fn restore_xvm_xc_switches_profile() {
    let (_tmp, xvm, mut session) = open();
    let saved = switch_to_alt(&xvm, &mut session);
    let candidates = session.restore_candidates(&saved);
    assert_eq!(candidates[0].rel, "xvm.xc");
    assert_eq!(candidates[0].profile_change.as_deref(), Some("default"));
    assert!(candidates[0].selectable());

    let report = session.restore(&saved, &candidates).unwrap();
    assert!(matches!(&report.results[..], [(rel, FileSaveResult::Saved)] if rel == "xvm.xc"));
    report.reloaded.unwrap();
    assert_eq!(session.profile(), "default");
}

#[test]
fn restore_xvm_xc_to_missing_profile_is_blocked() {
    let (_tmp, xvm, mut session) = open();
    let saved = switch_to_alt(&xvm, &mut session);
    let default = xvm.join("default");
    fs::rename(default, xvm.join("moved")).unwrap();

    let candidates = session.restore_candidates(&saved);
    assert!(matches!(
        candidates[0].state,
        RestoreState::ProfileBlocked(_)
    ));
    assert!(!candidates[0].selectable());
}

#[test]
fn restore_reports_profile_unavailable() {
    let (_tmp, xvm, mut session) = open();
    let saved = switch_to_alt(&xvm, &mut session);
    let candidates = session.restore_candidates(&saved);
    assert!(candidates[0].selectable());
    let boot = xvm.join("xvm.xc");
    let before = fs::read(&boot).unwrap();
    fs::rename(xvm.join("default"), xvm.join("moved")).unwrap();

    let report = session.restore(&saved, &candidates).unwrap();
    assert!(matches!(
        &report.results[..],
        [(
            rel,
            FileSaveResult::Failed {
                reason: SaveFailReason::ProfileUnavailable { profile },
                original_untouched: true,
                ..
            }
        )] if rel == "xvm.xc" && profile == "default"
    ));
    report.reloaded.unwrap();
    assert_eq!(fs::read(&boot).unwrap(), before);
    assert_eq!(session.profile(), "alt");
}

#[test]
fn restore_reports_unselectable_picks_without_writing() {
    let (_tmp, xvm, mut session) = open();
    let same_rel = "default/login.xc";
    let missing_rel = "default/hangar.xc";
    let forged_rel = "default/battle.xc";
    let same_path = xvm.join(same_rel);
    let missing_path = xvm.join(missing_rel);
    let forged_path = xvm.join(forged_rel);
    let same_before = fs::read(&same_path).unwrap();
    let forged_before = fs::read(&forged_path).unwrap();
    fs::remove_file(&missing_path).unwrap();
    let initial = session.backup_list().unwrap().remove(0);
    let candidates = session.restore_candidates(&initial);
    let pick = |rel| candidates.iter().find(|c| c.rel == rel).unwrap().clone();
    let same = pick(same_rel);
    let missing = pick(missing_rel);
    let mut forged = pick(forged_rel);
    assert_eq!(same.state, RestoreState::Same);
    assert_eq!(missing.state, RestoreState::Missing);
    assert_eq!(forged.state, RestoreState::Same);
    forged.state = RestoreState::Changed;

    let picks = [same, missing, forged];
    let report = session.restore(&initial, &picks).unwrap();
    report.reloaded.unwrap();
    assert_eq!(report.results.len(), picks.len());
    for ((rel, result), pick) in report.results.iter().zip(&picks) {
        assert_eq!(rel, &pick.rel);
        assert!(matches!(
            result,
            FileSaveResult::Failed {
                original_untouched: true,
                ..
            }
        ));
    }
    assert_eq!(fs::read(same_path).unwrap(), same_before);
    assert_eq!(fs::read(forged_path).unwrap(), forged_before);
    assert!(!missing_path.exists());
    assert_eq!(session.backup_list().unwrap().len(), 1);
}

#[test]
fn restore_xvm_xc_blocked_when_target_profile_unreadable() {
    let (_tmp, xvm, mut session) = open();
    let saved = switch_to_alt(&xvm, &mut session);
    let picks = session.restore_candidates(&saved);
    assert!(picks[0].selectable());
    let boot = xvm.join("xvm.xc");
    let before = fs::read(&boot).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(xvm.join(REL))
        .unwrap();

    let candidates = session.restore_candidates(&saved);
    assert!(matches!(
        candidates[0].state,
        RestoreState::ProfileBlocked(_)
    ));
    let report = session.restore(&saved, &picks).unwrap();
    drop(lock);
    report.reloaded.unwrap();
    assert!(matches!(
        &report.results[..],
        [(
            rel,
            FileSaveResult::Failed {
                reason: SaveFailReason::Store { source },
                original_untouched: true,
                ..
            }
        )] if rel == "xvm.xc"
            && matches!(source.as_ref(), StoreError::Io { path, source }
                if path.ends_with(REL) && source.raw_os_error() == Some(32))
    ));
    assert_eq!(fs::read(&boot).unwrap(), before);
    assert_eq!(session.profile(), "alt");
}

#[test]
fn restore_dedups_same_rel() {
    let (_tmp, xvm, mut session) = open();
    let before = fs::read(xvm.join(REL)).unwrap();
    let saved = save_hangar_change(&mut session);
    let mut candidates = session.restore_candidates(&saved);
    let mut duplicate = candidates[0].clone();
    duplicate.current_fp = None;
    candidates.push(duplicate);

    let report = session.restore(&saved, &candidates).unwrap();
    assert!(matches!(&report.results[..], [(rel, FileSaveResult::Saved)] if rel == REL));
    report.reloaded.unwrap();
    assert_eq!(fs::read(xvm.join(REL)).unwrap(), before);
}

#[test]
fn restore_reports_other_root_without_writing() {
    let (tmp, xvm, mut session) = open();
    let mut saved = save_hangar_change(&mut session);
    let candidates = session.restore_candidates(&saved);
    let before = fs::read(xvm.join(REL)).unwrap();
    saved.root = Some(tmp.path().to_str().unwrap().to_string());

    let report = session.restore(&saved, &candidates).unwrap();
    report.reloaded.unwrap();
    let [
        (
            rel,
            FileSaveResult::Failed {
                reason: SaveFailReason::Store { source },
                original_untouched: true,
                ..
            },
        ),
    ] = report.results.as_slice()
    else {
        panic!("{:?}", report.results);
    };
    assert_eq!(rel, REL);
    assert!(matches!(source.as_ref(), StoreError::OutsideRoot(_)));
    assert_eq!(fs::read(xvm.join(REL)).unwrap(), before);
}

#[test]
fn restore_marks_locked_current_file_unreadable() {
    let (_tmp, xvm, mut session) = open();
    let saved = save_hangar_change(&mut session);
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(xvm.join(REL))
        .unwrap();

    let candidates = session.restore_candidates(&saved);
    assert_eq!(candidates[0].state, RestoreState::Unreadable);
    assert!(!candidates[0].selectable());
}

#[test]
fn restore_mixed_backup_blocks_only_xvm_xc() {
    let (tmp, xvm, mut session) = open();
    let before = fs::read(xvm.join(REL)).unwrap();
    let boot = fs::read(xvm.join("xvm.xc")).unwrap();
    switch_to_alt(&xvm, &mut session);
    let store = BackupStore::new(tmp.path().join("backups"));
    let root = XvmRoot::open(&xvm).unwrap();
    let mut mixed = store.begin(&root).unwrap();
    let alt_rel = "alt/hangar.xc";
    mixed.record("xvm.xc", &boot).unwrap();
    mixed.record(alt_rel, &before).unwrap();
    let path = mixed.finish().unwrap();
    set_hangar_value(&mut session, false);
    assert!(session.save().all_saved());
    fs::rename(xvm.join("default"), xvm.join("moved")).unwrap();

    let saved = session
        .backup_list()
        .unwrap()
        .into_iter()
        .find(|info| path.file_name().unwrap() == info.name.as_str())
        .unwrap();
    let candidates = session.restore_candidates(&saved);
    assert!(matches!(
        candidates[0].state,
        RestoreState::ProfileBlocked(_)
    ));
    assert_eq!(candidates[0].rel, "xvm.xc");
    assert_eq!(candidates[1].rel, alt_rel);
    assert_eq!(candidates[1].state, RestoreState::Changed);
    let report = session.restore(&saved, &candidates).unwrap();
    report.reloaded.unwrap();
    assert!(matches!(
        &report.results[..],
        [
            (
                _,
                FileSaveResult::Failed {
                    original_untouched: true,
                    ..
                }
            ),
            (_, FileSaveResult::Saved)
        ]
    ));
    assert_eq!(session.profile(), "alt");
    assert_eq!(fs::read(xvm.join(alt_rel)).unwrap(), before);
}

#[test]
fn unselectable_pick_reports_not_restorable() {
    let (_tmp, xvm, mut session) = open();
    let rel = "default/login.xc";
    let path = xvm.join(rel);
    let before = fs::read(&path).unwrap();
    let initial = session.backup_list().unwrap().remove(0);
    let pick = session
        .restore_candidates(&initial)
        .into_iter()
        .find(|c| c.rel == rel)
        .unwrap();
    assert!(!pick.selectable());

    let report = session.restore(&initial, &[pick]).unwrap();
    report.reloaded.unwrap();
    match report.results.as_slice() {
        [
            (
                got,
                FileSaveResult::Failed {
                    reason: SaveFailReason::NotRestorable { rel: reason_rel },
                    message,
                    original_untouched: true,
                },
            ),
        ] => {
            assert_eq!(got, rel);
            assert_eq!(reason_rel, rel);
            assert_eq!(
                message,
                &format!("복원할 수 없는 파일입니다({rel}). 원본 파일은 변경되지 않았습니다")
            );
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(fs::read(path).unwrap(), before);
}
