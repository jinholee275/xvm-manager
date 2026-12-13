#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::temp_xvm;
use tempfile::TempDir;
use xvm_store::{
    BackupStore, BootFileProblem, StoreError, SwitchCheckReason, XvmRoot, active_profile,
    list_profiles, plan_switch, switch_profile,
};

#[test]
fn boot_file_problem_display_unchanged() {
    for (problem, old_detail) in [
        (BootFileProblem::NotUtf8, "UTF-8이 아닙니다"),
        (BootFileProblem::Lex("렉서 원문".into()), "렉서 원문"),
        (
            BootFileProblem::Macro("매크로 파서 원문".into()),
            "매크로 파서 원문",
        ),
        (BootFileProblem::NoString, "매크로에 문자열이 없습니다"),
        (BootFileProblem::Unclosed, "문자열이 닫히지 않았습니다"),
        (
            BootFileProblem::NotProfilePath("other.xc".into()),
            "프로필 경로가 아닙니다: other.xc",
        ),
        (
            BootFileProblem::SwitchCheck(SwitchCheckReason::WrongProfile),
            "프로필 전환 결과를 확인하지 못했습니다: 활성 프로필이 목표와 다릅니다",
        ),
        (
            BootFileProblem::SwitchCheck(SwitchCheckReason::OutsideChanged),
            "프로필 전환 결과를 확인하지 못했습니다: 경로 문자열 밖의 내용이 바뀌었습니다",
        ),
    ] {
        assert_eq!(problem.to_string(), old_detail);
        assert_eq!(
            StoreError::BadBootFile(problem).to_string(),
            format!("xvm.xc를 해석할 수 없습니다: {old_detail}")
        );
    }
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for ent in fs::read_dir(from).unwrap() {
        let ent = ent.unwrap();
        let dest = to.join(ent.file_name());
        if ent.file_type().unwrap().is_dir() {
            copy_dir(&ent.path(), &dest);
        } else {
            fs::copy(ent.path(), dest).unwrap();
        }
    }
}

fn with_alt() -> (TempDir, std::path::PathBuf, XvmRoot) {
    let (t, p) = temp_xvm();
    copy_dir(&p.join("default"), &p.join("alt"));
    fs::create_dir_all(p.join("empty_dir")).unwrap();
    let root = XvmRoot::open(&p).unwrap();
    (t, p, root)
}

const FIXTURE_XC: &str = include_str!("../../../tests/fixtures/xvm/xvm.xc");

#[test]
fn lists_profiles() {
    let (_t, _p, root) = with_alt();
    let names: Vec<String> = list_profiles(&root)
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["alt", "default"]);
}

#[test]
fn active_from_fixture() {
    assert_eq!(active_profile(FIXTURE_XC).unwrap(), "default");
}

#[test]
fn zero_macros_rejected() {
    let src = "/** c */\n// ${\"a/@xvm.xc\":\".\"}\n";
    assert!(matches!(
        active_profile(src),
        Err(StoreError::ActiveMacroCount(0))
    ));
}

#[test]
fn two_macros_rejected() {
    let src = "${\"a/@xvm.xc\":\".\"}\n${\"b/@xvm.xc\":\".\"}\n";
    assert!(matches!(
        active_profile(src),
        Err(StoreError::ActiveMacroCount(2))
    ));
}

#[test]
fn bad_path_rejected() {
    let src = "${\"a/other.xc\":\".\"}\n";
    assert!(matches!(
        active_profile(src),
        Err(StoreError::BadBootFile(_))
    ));
}

#[test]
fn plan_switch_changes_only_path_token() {
    let out = plan_switch(FIXTURE_XC, "alt").unwrap();
    assert_eq!(
        out,
        FIXTURE_XC.replacen("\"default/@xvm.xc\"", "\"alt/@xvm.xc\"", 1)
    );
}

#[test]
fn switch_rejects_unknown_and_bad_names() {
    let (t, _p, root) = with_alt();
    let store = BackupStore::new(t.path().join("bk"));
    assert!(matches!(
        switch_profile(&root, &store, "nope"),
        Err(StoreError::UnknownProfile(_))
    ));
    for bad in ["../x", "", "a/b", "a\\b", ".."] {
        assert!(matches!(
            switch_profile(&root, &store, bad),
            Err(StoreError::InvalidProfileName(_))
        ));
    }
}

#[test]
fn switch_writes_and_backs_up() {
    let (t, p, root) = with_alt();
    let bk = t.path().join("bk");
    let store = BackupStore::new(bk.clone());
    switch_profile(&root, &store, "alt").unwrap();
    let after = fs::read_to_string(p.join("xvm.xc")).unwrap();
    assert_eq!(active_profile(&after).unwrap(), "alt");
    let found = fs::read_dir(&bk).unwrap().any(|e| {
        let m = e.unwrap().path().join("manifest.json");
        m.is_file() && fs::read_to_string(m).unwrap().contains("\"xvm.xc\"")
    });
    assert!(found);
}

#[test]
fn switch_to_current_is_noop() {
    let (t, p, root) = with_alt();
    let store = BackupStore::new(t.path().join("bk"));
    switch_profile(&root, &store, "default").unwrap();
    assert_eq!(fs::read_to_string(p.join("xvm.xc")).unwrap(), FIXTURE_XC);
    assert!(
        !t.path().join("bk").exists() || fs::read_dir(t.path().join("bk")).unwrap().count() == 0
    );
}

#[test]
fn plan_switch_whitespace_variant() {
    let src = "${ \"default/@xvm.xc\" : \".\" }\n";
    assert_eq!(
        plan_switch(src, "alt").unwrap(),
        "${ \"alt/@xvm.xc\" : \".\" }\n"
    );
}

#[test]
fn plan_switch_preserves_bom_and_crlf() {
    let src = "\u{feff}// c\r\n${\"default/@xvm.xc\":\".\"}\r\n";
    let out = plan_switch(src, "alt").unwrap();
    assert_eq!(out, src.replacen("default", "alt", 1));
    assert!(out.starts_with('\u{feff}') && out.contains("\r\n"));
}

#[test]
fn switch_rejects_non_utf8_boot_file() {
    let (t, p, root) = with_alt();
    fs::write(p.join("xvm.xc"), [0xFF, 0xFE, 0x80]).unwrap();
    let store = BackupStore::new(t.path().join("bk"));
    assert!(matches!(
        switch_profile(&root, &store, "alt"),
        Err(StoreError::BadBootFile(_))
    ));
}

#[test]
fn close_empty_session_removes_dir() {
    let (t, _p, root) = with_alt();
    let bk = t.path().join("bk");
    let store = BackupStore::new(bk.clone());
    let s = store.begin(&root).unwrap();
    s.close().unwrap();
    assert_eq!(fs::read_dir(&bk).unwrap().count(), 0);
}

#[test]
fn close_with_entry_writes_manifest() {
    let (t, _p, root) = with_alt();
    let bk = t.path().join("bk");
    let store = BackupStore::new(bk.clone());
    let mut s = store.begin(&root).unwrap();
    s.record("xvm.xc", b"x").unwrap();
    s.close().unwrap();
    let dirs: Vec<_> = fs::read_dir(&bk)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 1);
    assert!(dirs[0].join("manifest.json").is_file());
}

#[cfg(windows)]
#[test]
fn locked_boot_file_fails_before_backup_session() {
    // 저장 실패 뒤 세션 정리(close)는 `close` 단위 테스트가 다루며, 여기서는 읽기 단계 실패만 확인한다.
    use std::os::windows::fs::OpenOptionsExt;
    let (t, p, root) = with_alt();
    let bk = t.path().join("bk");
    let store = BackupStore::new(bk.clone());
    let _held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(p.join("xvm.xc"))
        .unwrap();
    assert!(matches!(
        switch_profile(&root, &store, "alt"),
        Err(StoreError::Io { .. })
    ));
    assert!(!bk.exists() || fs::read_dir(&bk).unwrap().count() == 0);
}
