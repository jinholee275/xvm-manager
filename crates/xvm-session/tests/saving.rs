#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath, Scalar, Value};
use xvm_session::{FileSaveResult, SaveFailReason, Session, SessionError};
use xvm_store::{BackupStore, XvmRoot};

const BOOL_KEY: &str = "hangar.showBuyPremiumButton";
const BOOL_TOKEN: &str = "\"showBuyPremiumButton\": true";
const BOOL_TOKEN_NEW: &str = "\"showBuyPremiumButton\": false";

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
fn revision_changes_on_edit_undo_save() {
    let (_tmp, _xvm, mut session) = open();
    let initial = session.revision();
    session
        .set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let edited = session.revision();
    assert!(edited > initial);

    assert!(session.undo());
    let undone = session.revision();
    assert!(undone > edited);

    session
        .set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let edited_again = session.revision();
    assert!(edited_again > undone);

    let report = session.save();
    assert!(matches!(
        report.results.as_slice(),
        [(file, FileSaveResult::Saved)] if file == "hangar.xc"
    ));
    assert!(session.revision() > edited_again);
}

fn text_of<'a>(s: &'a Session, name: &str) -> &'a str {
    &s.files().find(|f| f.name == name).unwrap().text
}

/// `initial`을 뺀 백업 세션 폴더들.
fn backup_sessions(tmp: &TempDir) -> Vec<PathBuf> {
    let dir = tmp.path().join("backups");
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap() != "initial")
        .collect();
    v.sort();
    v
}

/// 원본에서 `from` 한 곳만 `to`로 바꾼 바이트.
fn replaced_once(original: &str, from: &str, to: &str) -> String {
    assert_eq!(original.matches(from).count(), 1, "{from}");
    original.replacen(from, to, 1)
}

#[test]
fn save_writes_only_edited_token() {
    let (tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let original = fs::read_to_string(&disk).unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let report = s.save();

    assert!(report.all_saved(), "{report:?}");
    assert!(!report.has_conflict());
    assert!(report.backup_error.is_none(), "{report:?}");
    assert_eq!(report.results.len(), 1);
    assert!(matches!(&report.results[0], (f, FileSaveResult::Saved) if f == "hangar.xc"));
    let expected = replaced_once(&original, BOOL_TOKEN, BOOL_TOKEN_NEW);
    assert_eq!(fs::read_to_string(&disk).unwrap(), expected);
    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo(), "저장한 파일의 undo 기록은 지워진다");
    // 원문을 다시 로드했다.
    assert_eq!(text_of(&s, "hangar.xc"), expected);

    let sessions = backup_sessions(&tmp);
    assert_eq!(sessions.len(), 1);
    let manifest = fs::read_to_string(sessions[0].join("manifest.json")).unwrap();
    assert!(manifest.contains("\"default/hangar.xc\""), "{manifest}");
    assert_eq!(
        fs::read_to_string(sessions[0].join("default/hangar.xc")).unwrap(),
        original
    );
}

#[test]
fn conflict_keeps_edits_and_disk() {
    let (tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let original = fs::read_to_string(&disk).unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let external = replaced_once(
        &original,
        "\"showPremiumShopButton\": true",
        "\"showPremiumShopButton\": false",
    );
    fs::write(&disk, &external).unwrap();

    let report = s.save();
    assert!(report.has_conflict(), "{report:?}");
    assert!(!report.all_saved());
    assert!(matches!(&report.results[0], (f, FileSaveResult::Conflict) if f == "hangar.xc"));
    assert_eq!(s.pending_count(), 1);
    assert_eq!(s.pending_text("hangar.xc", &key()), Some("false"));
    assert_eq!(fs::read_to_string(&disk).unwrap(), external);
    // 아무것도 저장하지 않았으면 빈 백업 세션 폴더가 남지 않는다.
    assert!(backup_sessions(&tmp).is_empty());

    s.reload_discarding().unwrap();
    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo());
    assert_eq!(text_of(&s, "hangar.xc"), external);
}

#[test]
fn unchanged_files_are_not_written() {
    let (tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let before = fs::read(&disk).unwrap();
    let mtime = fs::metadata(&disk).unwrap().modified().unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    s.set_value("hangar.xc", &key(), NewValue::Bool(true))
        .unwrap();
    let report = s.save();

    assert!(report.results.is_empty(), "{report:?}");
    assert!(report.all_saved());
    assert_eq!(fs::read(&disk).unwrap(), before);
    assert_eq!(fs::metadata(&disk).unwrap().modified().unwrap(), mtime);
    assert!(backup_sessions(&tmp).is_empty());
}

#[test]
fn multi_file_save_partial_failure() {
    let (tmp, xvm, mut s) = open();
    let hangar = xvm.join("default/hangar.xc");
    let login = xvm.join("default/login.xc");
    let hangar_orig = fs::read_to_string(&hangar).unwrap();
    let login_orig = fs::read_to_string(&login).unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    s.set_value(
        "login.xc",
        &NodePath::from_dotted("login.autologin"),
        NewValue::Bool(true),
    )
    .unwrap();
    let external = format!("{login_orig} ");
    fs::write(&login, &external).unwrap();

    let report = s.save();
    let names: Vec<_> = report.results.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(names, ["hangar.xc", "login.xc"]);
    assert!(matches!(report.results[0].1, FileSaveResult::Saved));
    assert!(matches!(report.results[1].1, FileSaveResult::Conflict));
    assert!(report.has_conflict());

    assert_eq!(
        fs::read_to_string(&hangar).unwrap(),
        replaced_once(&hangar_orig, BOOL_TOKEN, BOOL_TOKEN_NEW)
    );
    assert_eq!(fs::read_to_string(&login).unwrap(), external);
    assert_eq!(
        s.dirty_files().into_iter().collect::<Vec<_>>(),
        ["login.xc"]
    );
    assert_eq!(s.pending_count(), 1);
    // 실패한 파일의 undo 기록은 남는다.
    assert!(s.undo());
    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo());

    let sessions = backup_sessions(&tmp);
    assert_eq!(sessions.len(), 1);
    let manifest = fs::read_to_string(sessions[0].join("manifest.json")).unwrap();
    assert!(manifest.contains("\"default/hangar.xc\""), "{manifest}");
    assert!(!manifest.contains("login.xc"), "{manifest}");
}

#[test]
fn locked_file_reports_failed_untouched() {
    let (tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let before = fs::read(&disk).unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&disk)
        .unwrap();
    let report = s.save();
    drop(lock);

    match &report.results[..] {
        [
            (
                f,
                FileSaveResult::Failed {
                    reason: SaveFailReason::Locked { rel },
                    message,
                    original_untouched,
                },
            ),
        ] => {
            assert_eq!(f, "hangar.xc");
            assert_eq!(rel, "default/hangar.xc");
            assert!(*original_untouched);
            assert!(
                message.contains("원본 파일은 변경되지 않았습니다"),
                "{message}"
            );
        }
        r => panic!("{r:?}"),
    }
    assert!(!report.all_saved());
    assert!(!report.has_conflict());
    assert_eq!(s.pending_count(), 1);
    assert_eq!(fs::read(&disk).unwrap(), before);
    assert!(backup_sessions(&tmp).is_empty());
}

#[test]
fn switch_profile_blocked_when_dirty_then_works() {
    let (tmp, xvm, mut s) = open();
    common::copy_dir(&xvm.join("default"), &xvm.join("alt"));
    fs::write(
        xvm.join("alt/hangar.xc"),
        replaced_once(
            &fs::read_to_string(xvm.join("default/hangar.xc")).unwrap(),
            BOOL_TOKEN,
            BOOL_TOKEN_NEW,
        ),
    )
    .unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let e = s.switch_profile("alt").unwrap_err();
    assert!(matches!(e, SessionError::Dirty), "{e:?}");
    assert_eq!(s.profile(), "default");
    assert!(
        fs::read_to_string(xvm.join("xvm.xc"))
            .unwrap()
            .contains("\"default/@xvm.xc\"")
    );

    assert!(s.undo());
    s.switch_profile("alt").unwrap();
    assert_eq!(s.profile(), "alt");
    assert!(
        fs::read_to_string(xvm.join("xvm.xc"))
            .unwrap()
            .contains("\"alt/@xvm.xc\"")
    );
    assert_eq!(s.pending_count(), 0);
    assert!(!s.undo() && !s.redo());
    // 새 프로필의 파일을 로드했다.
    assert!(text_of(&s, "hangar.xc").contains(BOOL_TOKEN_NEW));
    // 전환 전 xvm.xc가 백업되었다.
    let sessions = backup_sessions(&tmp);
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].join("xvm.xc").is_file());
}

#[test]
fn switch_to_unknown_profile_keeps_session() {
    let (_tmp, _xvm, mut s) = open();
    let e = s.switch_profile("nope").unwrap_err();
    assert!(matches!(e, SessionError::Store(_)), "{e:?}");
    assert_eq!(s.profile(), "default");
    assert_eq!(s.files().count(), 46);
}

#[test]
fn saved_value_semantics_rebuilt() {
    let (_tmp, _xvm, mut s) = open();
    // @xvm.xc의 "hangar"는 ${"hangar.xc":"hangar"} 매크로다.
    let at = Location {
        file: "@xvm.xc".into(),
        path: key(),
    };
    let bool_at = |s: &Session| {
        let (loc, node) = s.workspace().resolve(&at).unwrap();
        assert_eq!(loc.file, "hangar.xc");
        node.value.clone()
    };
    assert_eq!(bool_at(&s), Value::Scalar(Scalar::Bool(true)));

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    // 저장 전에는 원문 기준이다.
    assert_eq!(bool_at(&s), Value::Scalar(Scalar::Bool(true)));
    assert!(s.save().all_saved());
    assert_eq!(bool_at(&s), Value::Scalar(Scalar::Bool(false)));
    assert!(!s.semantic().edges.is_empty());
}

#[test]
fn multi_edit_same_file_with_korean_text() {
    let (tmp, xvm, mut s) = open();
    let disk = xvm.join("default/hangar.xc");
    let original = fs::read_to_string(&disk).unwrap();
    let text_key = NodePath::from_dotted("hangar.lockerIconsFolder");
    let korean = "한글 \"따옴표\" 역\\슬래시";

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    s.set_value("hangar.xc", &text_key, NewValue::Text(korean.into()))
        .unwrap();
    assert!(s.save().all_saved());

    let expected = replaced_once(
        &replaced_once(&original, BOOL_TOKEN, BOOL_TOKEN_NEW),
        "\"lockerIconsFolder\": \"xvm://res/locker/\"",
        "\"lockerIconsFolder\": \"한글 \\\"따옴표\\\" 역\\\\슬래시\"",
    );
    assert_eq!(fs::read_to_string(&disk).unwrap(), expected);

    // 새 세션으로 다시 읽어도 새 값이 파싱된다.
    let fresh = open_at(&xvm, &tmp);
    let doc = fresh
        .files()
        .find(|f| f.name == "hangar.xc")
        .unwrap()
        .doc
        .as_ref()
        .unwrap();
    assert_eq!(
        doc.get(&text_key).unwrap().value,
        Value::Scalar(Scalar::String(korean.into()))
    );
    assert_eq!(
        doc.get(&key()).unwrap().value,
        Value::Scalar(Scalar::Bool(false))
    );
}

/// default를 복사해 alt 프로필을 만든다.
fn add_alt(xvm: &Path) {
    common::copy_dir(&xvm.join("default"), &xvm.join("alt"));
}

#[test]
fn switch_profile_with_unparsable_files_loads_them_read_only() {
    let (_tmp, xvm, mut s) = open();
    add_alt(&xvm);
    fs::write(xvm.join("alt/bad.xc"), [0xFF, 0xFE, b'{', b'}']).unwrap();
    fs::write(xvm.join("alt/broken.xc"), "{ \"a\": ").unwrap();

    s.switch_profile("alt").unwrap();
    assert_eq!(s.profile(), "alt");
    assert_eq!(s.files().count(), 48);
    for name in ["bad.xc", "broken.xc"] {
        assert!(s.files().find(|f| f.name == name).unwrap().doc.is_err());
        let e = s
            .set_value(name, &NodePath::from_dotted("a"), NewValue::Bool(true))
            .unwrap_err();
        assert!(matches!(e, SessionError::ReadOnlyFile(_)), "{e:?}");
    }
    assert!(!s.workspace().docs.contains_key("bad.xc"));
}

#[test]
fn switch_profile_unreadable_target_writes_nothing() {
    let (tmp, xvm, mut s) = open();
    add_alt(&xvm);
    let boot = xvm.join("xvm.xc");
    let boot_before = fs::read(&boot).unwrap();

    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(xvm.join("alt/hangar.xc"))
        .unwrap();
    let r = s.switch_profile("alt");
    drop(lock);

    let e = r.unwrap_err();
    assert!(matches!(e, SessionError::Store(_)), "{e:?}");
    assert_eq!(fs::read(&boot).unwrap(), boot_before);
    assert_eq!(s.profile(), "default");
    assert_eq!(s.files().count(), 46);
    assert!(backup_sessions(&tmp).is_empty());
}

#[test]
fn bom_crlf_file_saves_only_edited_token() {
    let (tmp, xvm) = common::temp_xvm();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synthetic/bom_crlf.xc");
    let disk = xvm.join("default/bomcrlf.xc");
    fs::copy(&fixture, &disk).unwrap();
    let original = fs::read(&disk).unwrap();
    let original_str = String::from_utf8(original.clone()).unwrap();
    assert!(original.starts_with(&[0xEF, 0xBB, 0xBF]));
    let crlf = original_str.matches("\r\n").count();
    assert!(crlf > 0);

    let mut s = open_at(&xvm, &tmp);
    s.set_value(
        "bomcrlf.xc",
        &NodePath::from_dotted("n"),
        NewValue::Number("90".into()),
    )
    .unwrap();
    let report = s.save();

    assert!(report.all_saved(), "{report:?}");
    let after = fs::read(&disk).unwrap();
    let expected = replaced_once(&original_str, "\"n\": \"100\"", "\"n\": \"90\"");
    assert_eq!(after, expected.as_bytes());
    assert!(after.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(
        String::from_utf8(after).unwrap().matches("\r\n").count(),
        crlf
    );
}

#[test]
fn backup_finish_failure_is_reported_neutrally() {
    let (tmp, _xvm, mut s) = open();
    // 정리 대상이 될 오래된 백업 폴더를 보관 한도보다 많이 만들고, 가장 오래된 폴더의 파일을
    // 잠가 정리(prune)가 실패하게 한다.
    let backups = tmp.path().join("backups");
    for n in 0..60 {
        fs::create_dir_all(backups.join(format!("20000101-000000-000-{n:02}"))).unwrap();
    }
    let oldest = backups.join("20000101-000000-000-00/locked.xc");
    fs::write(&oldest, b"x").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&oldest)
        .unwrap();

    s.set_value("hangar.xc", &key(), NewValue::Bool(false))
        .unwrap();
    let report = s.save();
    drop(lock);

    assert!(report.all_saved(), "{report:?}");
    assert!(
        matches!(
            report.backup_error_source,
            Some(xvm_store::StoreError::Io { .. })
        ),
        "{report:?}"
    );
    let msg = report.backup_error.expect("정리 실패가 보고돼야 한다");
    assert!(msg.contains("백업 기록을 마무리하지 못했습니다"), "{msg}");
    assert!(!msg.contains("manifest"), "{msg}");
}

#[test]
fn switch_to_unlisted_profile_is_unknown() {
    let (tmp, xvm, mut s) = open();
    // @xvm.xc가 없는 폴더도 목록에 없으므로 선로드하지 않고 거절한다.
    fs::create_dir_all(xvm.join("half")).unwrap();
    fs::write(xvm.join("half/hangar.xc"), b"{}").unwrap();
    let before = fs::read(xvm.join("xvm.xc")).unwrap();
    for name in ["nope", "half"] {
        let e = s.switch_profile(name).unwrap_err();
        assert!(
            matches!(&e, SessionError::Store(xvm_store::StoreError::UnknownProfile(n)) if n == name),
            "{e:?}"
        );
    }
    assert_eq!(fs::read(xvm.join("xvm.xc")).unwrap(), before);
    assert!(backup_sessions(&tmp).is_empty());
    assert_eq!(s.profile(), "default");
}
