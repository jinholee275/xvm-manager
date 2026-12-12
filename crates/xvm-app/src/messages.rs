//! 오류와 결과를 한국어 사용자 메시지 한 줄로 바꾼다. 화면은 이 모듈의 문자열만 보여 준다.

use xc_core::ParseError;
use xvm_session::{FileSaveResult, SaveReport, SessionError};
use xvm_store::StoreError;

use crate::env::EnvError;

/// 실패했지만 사용자 파일은 그대로임을 알리는 문장.
pub const UNTOUCHED: &str = "원본 파일은 변경되지 않았습니다.";

/// 문장 끝의 마침표를 뺀 `UNTOUCHED`. 하위 계층 메시지에 이미 들어 있는지 확인할 때 쓴다.
const UNTOUCHED_STEM: &str = "원본 파일은 변경되지 않았습니다";

/// 메시지에 `UNTOUCHED` 문장이 이미 있으면 그대로, 없으면 덧붙인다. 같은 문장을 두 번 쓰지 않는다.
fn with_untouched(msg: String) -> String {
    if msg.contains(UNTOUCHED_STEM) {
        msg
    } else {
        format!("{msg} {UNTOUCHED}")
    }
}

pub fn parse_error(file: &str, e: &ParseError) -> String {
    with_untouched(format!(
        "{file} {}행 {}열을 읽지 못했습니다: {}. 이 파일은 읽기 전용으로 엽니다.",
        e.line, e.column, e.message
    ))
}

pub fn save_result(file: &str, r: &FileSaveResult) -> String {
    match r {
        FileSaveResult::Saved => format!("{file}: 저장했습니다."),
        FileSaveResult::Conflict => with_untouched(format!(
            "{file}: 다른 프로그램이 파일을 바꿨습니다. 다시 불러오거나 취소하세요."
        )),
        FileSaveResult::VerifyFailed(_) => with_untouched(format!(
            "{file}: 저장 전 검증에 실패해 저장하지 않았습니다."
        )),
        // 세션이 만든 문구를 그대로 쓴다. 원본이 그대로면 문구에 이미 문장이 들어 있다.
        FileSaveResult::Failed { message, .. } => format!("{file}: {message}"),
    }
}

pub fn save_summary(r: &SaveReport) -> String {
    let saved = r
        .results
        .iter()
        .filter(|(_, x)| matches!(x, FileSaveResult::Saved))
        .count();
    let failed = r.results.len() - saved;
    let mut s = format!("{saved}개 파일 저장, {failed}개 실패");
    if let Some(e) = &r.backup_error {
        s.push_str(&format!("\n백업 기록 경고: {e}"));
    }
    s
}

pub fn session_error(e: &SessionError) -> String {
    match e {
        // 저장 오류는 원본이 그대로일 때만 문장을 담고 있으므로 그대로 쓴다.
        SessionError::Store(StoreError::Save(save)) => save.to_string(),
        // 그 밖의 저장소 오류는 사용자 파일을 쓰기 전에 난다.
        SessionError::Store(other) => with_untouched(other.to_string()),
        SessionError::ReadOnlyFile(_) => "읽기 전용 파일이라 편집할 수 없습니다.".to_string(),
        SessionError::NoSuchPath(loc) => {
            format!("이 파일에 없는 설정 경로라 편집할 수 없습니다: {loc}")
        }
        SessionError::NotEditable(loc) => {
            format!("매크로, 객체/배열, null은 직접 편집할 수 없습니다: {loc}")
        }
        SessionError::Encode(inner) => format!("입력한 값을 변환할 수 없습니다: {inner}"),
        SessionError::Dirty => "저장하지 않은 변경이 있어 프로필을 바꿀 수 없습니다.".to_string(),
        // 전환은 이미 일어났으므로 원본 불변 문장을 붙이지 않는다.
        SessionError::SwitchedBackupIncomplete(msg) => {
            format!("프로필은 바뀌었지만 백업 기록을 마무리하지 못했습니다: {msg}")
        }
    }
}

/// `EnvError`는 이미 한국어이며 XVM 폴더에는 아무것도 쓰지 않았다.
pub fn env_error(e: &EnvError) -> String {
    e.to_string()
}

/// 게임이 실행 중일 때 창 위쪽에 보이는 배너.
pub const GAME_RUNNING_BANNER: &str = "⚠ 게임 실행 중: 저장하면 게임이 설정을 바로 다시 읽습니다";

/// 상태 표시줄의 변경 건수.
pub fn pending_status(n: usize) -> String {
    format!("변경 {n}건")
}

pub const BUTTON_UNDO: &str = "되돌리기 ↶";
pub const BUTTON_REDO: &str = "다시 실행 ↷";
pub const BUTTON_SHOW_CHANGES: &str = "변경 내역 보기";
pub const BUTTON_SAVE: &str = "저장";
pub const BUTTON_OPEN_BACKUPS: &str = "백업 폴더 열기";
pub const SEARCH_PLACEHOLDER: &str = "설정 검색";
pub const PROFILE_LABEL: &str = "프로필";
pub const TREE_PLACEHOLDER: &str = "왼쪽에서 파일을 고르세요.";
pub const OPEN_FAILED_TITLE: &str = "XVM 설정을 열지 못했습니다.";
pub const NOTHING_WRITTEN: &str = "아무 파일도 변경하지 않았습니다.";

/// 변경이 없는데 변경 내역 보기나 저장을 눌렀을 때.
pub const NO_CHANGES: &str = "저장할 변경이 없습니다.";

pub const DIALOG_DIFF_TITLE: &str = "변경 내역";
pub const DIALOG_SAVE_RESULT_TITLE: &str = "저장 결과";
pub const DIALOG_CONFLICT_TITLE: &str = "저장 충돌";
pub const DIALOG_CONFLICT_BODY: &str = "앱이 파일을 읽은 뒤 다른 프로그램이 파일을 바꿔 저장하지 못한 파일이 있습니다. 다시 불러오면 지금까지의 편집을 버리고 디스크의 내용을 읽습니다.";
pub const DIALOG_SWITCH_TITLE: &str = "프로필 전환";
pub const DIALOG_CLOSE_TITLE: &str = "저장하지 않은 변경";
pub const BUTTON_CANCEL: &str = "취소";
pub const BUTTON_OK: &str = "확인";
pub const BUTTON_SWITCH: &str = "전환";
pub const BUTTON_RELOAD_DISCARD: &str = "다시 불러오기(편집 버림)";
pub const BUTTON_CLOSE_WITHOUT_SAVE: &str = "저장하지 않고 닫기";

/// 변경 내역 한 줄: `"{path}: {old} → {new}"`.
pub fn diff_line(path: &xc_core::NodePath, old: &str, new: &str) -> String {
    format!("{path}: {old} → {new}")
}

/// 프로필 전환 확인 문구.
pub fn switch_profile_prompt(name: &str) -> String {
    format!("'{name}' 프로필로 전환합니다. xvm.xc를 바꾸기 전에 백업합니다.")
}

/// 창을 닫을 때 저장하지 않은 변경이 남아 있다는 문구. `uncommitted`면 입력창에 아직 반영하지
/// 않은 글자가 있다는 문장을 덧붙인다.
pub fn close_confirm_body(pending: usize, uncommitted: bool) -> String {
    if pending == 0 && uncommitted {
        return "아직 반영하지 않은 입력이 있습니다. 저장하지 않고 닫으면 입력 내용을 잃습니다."
            .to_string();
    }
    let mut s = format!(
        "저장하지 않은 변경 {pending}건이 있습니다. 저장하지 않고 닫으면 변경 내용을 잃습니다."
    );
    if uncommitted {
        s.push_str(" 아직 반영하지 않은 입력도 함께 사라집니다.");
    }
    s
}

/// IME 조합 중에 대화상자를 열거나 창을 닫으려 할 때.
pub const FINISH_INPUT_FIRST: &str = "입력을 마친 뒤 다시 시도하세요.";

/// 대화상자가 열린 동안 확정하려던 값. 입력창 글자는 그대로 두고 닫은 뒤 반영한다.
pub const APPLIED_AFTER_DIALOG: &str = "대화상자를 닫은 뒤 반영됩니다.";

/// 오류 창에 보이는 설정 파일 경로 줄.
pub fn config_file_line(path: &std::path::Path) -> String {
    format!("설정 파일: {}", path.display())
}

/// 백업 폴더를 열지 못했을 때.
pub fn backups_folder_missing(dir: &std::path::Path) -> String {
    format!(
        "백업 폴더가 아직 없습니다: {}. 앱이 파일을 열거나 저장하면 만들어집니다.",
        dir.display()
    )
}

pub fn open_backups_failed(detail: &str) -> String {
    format!("백업 폴더를 열지 못했습니다: {detail}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use xc_core::{EncodeError, Location, NodePath, ParseError, ValueType, VerifyError};
    use xvm_session::{FileSaveResult, SaveReport, SessionError};
    use xvm_store::{SaveError, StoreError};

    use crate::env::EnvError;

    fn count(haystack: &str, needle: &str) -> usize {
        haystack.matches(needle).count()
    }

    fn loc() -> Location {
        Location {
            file: "a.xc".into(),
            path: NodePath(vec![]),
        }
    }

    #[test]
    fn parse_error_has_position_and_untouched() {
        let e = ParseError {
            offset: 0,
            line: 3,
            column: 7,
            message: "예상치 못한 문자".into(),
        };
        let m = parse_error("a.xc", &e);
        assert_eq!(
            m,
            format!(
                "a.xc 3행 7열을 읽지 못했습니다: 예상치 못한 문자. 이 파일은 읽기 전용으로 엽니다. {UNTOUCHED}"
            )
        );
    }

    #[test]
    fn save_result_variants() {
        assert_eq!(
            save_result("a.xc", &FileSaveResult::Saved),
            "a.xc: 저장했습니다."
        );
        let c = save_result("a.xc", &FileSaveResult::Conflict);
        assert!(c.contains(UNTOUCHED));
        assert!(c.starts_with("a.xc: "));
        let v = save_result("a.xc", &FileSaveResult::VerifyFailed(VerifyError::Overlap));
        assert!(v.contains(UNTOUCHED));
        let f = save_result(
            "a.xc",
            &FileSaveResult::Failed {
                message: "입출력 오류".into(),
                original_untouched: false,
            },
        );
        assert_eq!(f, "a.xc: 입출력 오류");
        assert!(!f.contains(UNTOUCHED));
    }

    #[test]
    fn save_summary_counts_and_backup_warning() {
        let r = SaveReport {
            results: vec![
                ("a.xc".into(), FileSaveResult::Saved),
                ("b.xc".into(), FileSaveResult::Conflict),
                ("c.xc".into(), FileSaveResult::Saved),
            ],
            backup_error: None,
        };
        assert_eq!(save_summary(&r), "2개 파일 저장, 1개 실패");
        let r = SaveReport {
            results: vec![],
            backup_error: Some("manifest 실패".into()),
        };
        assert_eq!(
            save_summary(&r),
            "0개 파일 저장, 0개 실패\n백업 기록 경고: manifest 실패"
        );
    }

    #[test]
    fn session_error_fixed_strings() {
        assert_eq!(
            session_error(&SessionError::Dirty),
            "저장하지 않은 변경이 있어 프로필을 바꿀 수 없습니다."
        );
        assert_eq!(
            session_error(&SessionError::ReadOnlyFile("a.xc".into())),
            "읽기 전용 파일이라 편집할 수 없습니다."
        );
        let m = session_error(&SessionError::SwitchedBackupIncomplete("x".into()));
        assert_eq!(
            m,
            "프로필은 바뀌었지만 백업 기록을 마무리하지 못했습니다: x"
        );
        assert!(!m.contains(UNTOUCHED));
    }

    #[test]
    fn session_error_edit_errors_are_korean_without_untouched() {
        for e in [
            SessionError::NoSuchPath(loc()),
            SessionError::NotEditable(loc()),
            SessionError::Encode(EncodeError::TypeMismatch {
                expected: ValueType::Bool,
            }),
        ] {
            let m = session_error(&e);
            assert!(!m.is_empty());
            assert!(!m.contains(UNTOUCHED), "{m}");
        }
    }

    #[test]
    fn session_error_store_save_has_sentence_exactly_once() {
        let e = SessionError::Store(StoreError::Save(Box::new(SaveError::Conflict {
            rel: "a.xc".into(),
        })));
        assert_eq!(
            count(&session_error(&e), UNTOUCHED.trim_end_matches('.')),
            1
        );
    }

    #[test]
    fn session_error_other_store_appends_untouched_once() {
        let e = SessionError::Store(StoreError::BackupInsideRoot(PathBuf::from("x")));
        let m = session_error(&e);
        assert_eq!(count(&m, UNTOUCHED.trim_end_matches('.')), 1);
        assert!(m.ends_with(UNTOUCHED));
    }

    #[test]
    fn env_error_is_display() {
        let e = EnvError::NoAppData;
        assert_eq!(env_error(&e), e.to_string());
    }
}
