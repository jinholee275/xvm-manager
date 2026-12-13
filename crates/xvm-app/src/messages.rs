//! 오류와 결과를 카탈로그에서 사용자 메시지로 바꾼다.

use std::borrow::Cow;
use std::path::Path;

use xc_core::{
    EncodeError, Location, NodePath, ParseError, ParseErrorKind, ResolveError, ValueType,
};
use xvm_session::{
    FileSaveResult, RestoreReport, RestoreState, SaveFailReason, SaveReport, SessionError,
};
use xvm_store::{BootFileProblem, SaveError, StoreError, SwitchCheckReason};

use crate::env::EnvError;
use crate::i18n::Catalog;
use crate::prefs::PrefsError;

fn with_untouched(cat: &Catalog, msg: &str) -> String {
    cat.fmt(
        "with_untouched",
        &[("msg", msg), ("untouched", cat.ui("untouched"))],
    )
}

pub fn prefs_save_failed(cat: &Catalog, error: &PrefsError) -> String {
    cat.fmt("prefs_save_failed", &[("detail", &error.to_string())])
}

pub fn resolve_error(cat: &Catalog, error: &ResolveError) -> String {
    let (key, detail) = match error {
        ResolveError::MissingFile(file) => ("ref_missing_file", Cow::Borrowed(file.as_str())),
        ResolveError::MissingPath(path) => ("ref_missing_path", Cow::Owned(path.to_string())),
        ResolveError::Cycle(paths) => (
            "ref_cycle",
            Cow::Owned(
                paths
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" → "),
            ),
        ),
        ResolveError::Escape(file) => ("ref_escape", Cow::Borrowed(file.as_str())),
    };
    cat.fmt(key, &[("detail", &detail)])
}

pub fn container_preview(cat: &Catalog, shape: &str, len: usize) -> String {
    cat.fmt(
        "row_container",
        &[("shape", shape), ("n", &len.to_string())],
    )
}

pub fn parse_error(cat: &Catalog, file: &str, e: &ParseError) -> String {
    let detail = match e.kind {
        ParseErrorKind::UnclosedString => Cow::Borrowed(cat.ui("parse_unclosed_string")),
        ParseErrorKind::UnclosedComment => Cow::Borrowed(cat.ui("parse_unclosed_comment")),
        ParseErrorKind::UnclosedMacro => Cow::Borrowed(cat.ui("parse_unclosed_macro")),
        ParseErrorKind::BadEscape => Cow::Borrowed(cat.ui("parse_bad_escape")),
        ParseErrorKind::UnexpectedChar(ch) => {
            Cow::Owned(cat.fmt("parse_unexpected_char", &[("ch", &format!("{ch:?}"))]))
        }
        ParseErrorKind::Syntax => Cow::Borrowed(cat.ui("parse_syntax")),
    };
    let msg = cat.fmt(
        "parse_error",
        &[
            ("file", file),
            ("line", &e.line.to_string()),
            ("column", &e.column.to_string()),
            ("detail", &detail),
        ],
    );
    with_untouched(cat, &msg)
}

pub fn save_result(cat: &Catalog, file: &str, r: &FileSaveResult) -> String {
    let file_arg = &[("file", file)];
    match r {
        FileSaveResult::Saved => cat.fmt("save_saved", file_arg),
        FileSaveResult::Conflict => with_untouched(cat, &cat.fmt("save_conflict", file_arg)),
        FileSaveResult::VerifyFailed(_) => {
            with_untouched(cat, &cat.fmt("save_verify_failed", file_arg))
        }
        FileSaveResult::Failed {
            reason,
            original_untouched,
            ..
        } => {
            let detail = match reason {
                SaveFailReason::NotLoaded => cat.ui("save_not_loaded").to_string(),
                SaveFailReason::Locked { rel } => cat.fmt("save_locked", &[("rel", rel)]),
                SaveFailReason::Io { rel, os } => save_io(cat, rel, os, *original_untouched),
                SaveFailReason::Store { source } => store_error(cat, source),
                SaveFailReason::NotRestorable { rel } => {
                    cat.fmt("save_fail_not_restorable", &[("rel", rel)])
                }
                SaveFailReason::ProfileUnavailable { profile } => {
                    cat.fmt("save_fail_profile_unavailable", &[("profile", profile)])
                }
            };
            let msg = cat.fmt("save_failed", &[("file", file), ("message", &detail)]);
            if *original_untouched {
                with_untouched(cat, &msg)
            } else {
                msg
            }
        }
    }
}

fn save_io(cat: &Catalog, rel: &str, os: &str, original_untouched: bool) -> String {
    let key = if original_untouched {
        "save_io"
    } else {
        "save_io_changed"
    };
    cat.fmt(key, &[("rel", rel), ("os", os)])
}

pub fn save_summary(cat: &Catalog, r: &SaveReport) -> String {
    let saved = r
        .results
        .iter()
        .filter(|(_, x)| matches!(x, FileSaveResult::Saved))
        .count();
    let failed = r.results.len() - saved;
    let mut s = cat.fmt(
        "save_summary",
        &[
            ("saved", &saved.to_string()),
            ("failed", &failed.to_string()),
        ],
    );
    append_backup_warning(cat, &mut s, r.backup_error_source.as_ref());
    s
}

fn append_backup_warning(cat: &Catalog, text: &mut String, error: Option<&StoreError>) {
    if let Some(error) = error {
        let reason = store_error(cat, error);
        let detail = cat.fmt("save_backup_failed", &[("detail", &reason)]);
        text.push_str(&cat.fmt("save_backup_warning", &[("detail", &detail)]));
    }
}

pub fn restore_result(cat: &Catalog, report: &RestoreReport) -> String {
    let ok = report
        .results
        .iter()
        .filter(|(_, result)| matches!(result, FileSaveResult::Saved))
        .count();
    let failed = report.results.len() - ok;
    let mut text = cat.fmt(
        "restore_result",
        &[("ok", &ok.to_string()), ("failed", &failed.to_string())],
    );
    for (file, result) in &report.results {
        if !matches!(result, FileSaveResult::Saved) {
            text.push('\n');
            text.push_str(&save_result(cat, file, result));
        }
    }
    append_backup_warning(cat, &mut text, report.backup_error_source.as_ref());
    if report.reloaded.is_err() {
        text.push('\n');
        text.push_str(cat.ui("restore_reload_failed"));
    }
    text
}

pub fn restore_save_blocked(cat: &Catalog) -> String {
    with_untouched(cat, cat.ui("restore_reload_failed"))
}

pub fn restore_state<'a>(cat: &'a Catalog, state: &RestoreState) -> &'a str {
    cat.ui(match state {
        RestoreState::Changed => "restore_state_changed",
        RestoreState::Same => "restore_state_same",
        RestoreState::Missing => "restore_state_missing",
        RestoreState::Corrupt => "restore_state_corrupt",
        RestoreState::Unsupported => "restore_state_unsupported",
        RestoreState::OtherRoot => "restore_state_other_root",
        RestoreState::ProfileBlocked(_) => "restore_state_profile_blocked",
        RestoreState::Unreadable => "restore_state_unreadable",
    })
}

fn store_error(cat: &Catalog, e: &StoreError) -> String {
    match e {
        StoreError::OutsideRoot(path) => cat.fmt("store_outside_root", &[("path", path)]),
        StoreError::NotXvmRoot(path) => {
            cat.fmt("store_not_xvm_root", &[("path", &path.to_string_lossy())])
        }
        StoreError::Io { path, source } => cat.fmt(
            "store_io",
            &[
                ("path", &path.to_string_lossy()),
                ("detail", &source.to_string()),
            ],
        ),
        StoreError::Json { path, source } => cat.fmt(
            "store_json",
            &[
                ("path", &path.to_string_lossy()),
                ("detail", &source.to_string()),
            ],
        ),
        StoreError::ActiveMacroCount(count) => {
            cat.fmt("store_active_macro_count", &[("count", &count.to_string())])
        }
        StoreError::UnknownProfile(name) => cat.fmt("store_unknown_profile", &[("name", name)]),
        StoreError::InvalidProfileName(name) => {
            cat.fmt("store_invalid_profile_name", &[("name", name)])
        }
        StoreError::BadBootFile(problem) => {
            let detail = match problem {
                BootFileProblem::NotUtf8 => Cow::Borrowed(cat.ui("boot_not_utf8")),
                BootFileProblem::Lex(source) => {
                    Cow::Owned(cat.fmt("boot_lex", &[("detail", source)]))
                }
                BootFileProblem::Macro(source) => {
                    Cow::Owned(cat.fmt("boot_macro", &[("detail", source)]))
                }
                BootFileProblem::NoString => Cow::Borrowed(cat.ui("boot_no_string")),
                BootFileProblem::Unclosed => Cow::Borrowed(cat.ui("boot_unclosed")),
                BootFileProblem::NotProfilePath(path) => {
                    Cow::Owned(cat.fmt("boot_not_profile_path", &[("detail", path)]))
                }
                BootFileProblem::SwitchCheck(reason) => {
                    let key = match reason {
                        SwitchCheckReason::WrongProfile => "boot_switch_wrong_profile",
                        SwitchCheckReason::OutsideChanged => "boot_switch_outside_changed",
                    };
                    Cow::Owned(cat.fmt("boot_switch_check", &[("detail", cat.ui(key))]))
                }
            };
            cat.fmt("store_bad_boot_file", &[("detail", &detail)])
        }
        StoreError::BackupInsideRoot(path) => cat.fmt(
            "store_backup_inside_root",
            &[("path", &path.to_string_lossy())],
        ),
        StoreError::BackupCorrupt(path) => cat.fmt("store_backup_corrupt", &[("path", path)]),
        StoreError::Save(save) => match save.as_ref() {
            SaveError::Conflict { rel } => cat.fmt("store_save_conflict", &[("rel", rel)]),
            SaveError::Locked { rel } => cat.fmt("save_locked", &[("rel", rel)]),
            SaveError::Store(inner) => store_error(cat, inner),
            SaveError::Io {
                rel,
                source,
                original_untouched,
            } => save_io(cat, rel, &source.to_string(), *original_untouched),
        },
    }
}

pub fn session_error(cat: &Catalog, e: &SessionError) -> String {
    match e {
        SessionError::Store(e) => {
            let msg = store_error(cat, e);
            if matches!(e, StoreError::Save(save) if !save.original_untouched()) {
                msg
            } else {
                with_untouched(cat, &msg)
            }
        }
        SessionError::ReadOnlyFile(_) => cat.ui("session_read_only").to_string(),
        SessionError::NoSuchPath(loc) => {
            cat.fmt("session_no_such_path", &[("loc", &loc.to_string())])
        }
        SessionError::NotEditable(loc) => {
            cat.fmt("session_not_editable", &[("loc", &loc.to_string())])
        }
        SessionError::Encode(inner) => {
            let detail = match inner {
                EncodeError::TypeMismatch { expected } => cat.fmt(
                    "encode_type_mismatch",
                    &[("expected", value_type_label(cat, *expected))],
                ),
                EncodeError::InvalidNumber(value) => {
                    cat.fmt("encode_invalid_number", &[("value", value)])
                }
                EncodeError::InvalidColor(value) => {
                    cat.fmt("encode_invalid_color", &[("value", value)])
                }
            };
            cat.fmt("session_encode", &[("inner", &detail)])
        }
        SessionError::Dirty => cat.ui("session_dirty").to_string(),
        SessionError::SwitchedBackupIncomplete(source) => cat.fmt(
            "session_switched_backup_incomplete",
            &[("msg", &store_error(cat, source))],
        ),
    }
}

/// 매크로 풀기에 실패하면 디스크의 원본이 그대로임을 알린다.
pub fn detach_error(cat: &Catalog, error: &SessionError) -> String {
    with_untouched(cat, &session_error(cat, error))
}

pub fn override_error(cat: &Catalog, error: &SessionError) -> String {
    let message = cat.fmt("override_failed", &[("msg", &session_error(cat, error))]);
    with_untouched(cat, &message)
}

pub fn revert_error(cat: &Catalog, error: &SessionError) -> String {
    let message = cat.fmt("revert_failed", &[("msg", &session_error(cat, error))]);
    with_untouched(cat, &message)
}

pub fn key_edit_error(cat: &Catalog, error: &SessionError) -> String {
    let message = cat.fmt("key_edit_failed", &[("msg", &session_error(cat, error))]);
    with_untouched(cat, &message)
}

pub fn element_edit_error(cat: &Catalog, error: &SessionError) -> String {
    let message = cat.fmt(
        "element_edit_failed",
        &[("msg", &session_error(cat, error))],
    );
    with_untouched(cat, &message)
}

pub fn reverted_pending(cat: &Catalog, source: &Location) -> String {
    cat.fmt(
        "reverted_pending",
        &[("file", &source.file), ("path", &source.path.to_string())],
    )
}

fn value_type_label(cat: &Catalog, value_type: ValueType) -> &str {
    cat.ui(match value_type {
        ValueType::Bool => "value_type_bool",
        ValueType::Number { .. } => "value_type_number",
        ValueType::Color => "value_type_color",
        ValueType::Text => "value_type_string",
        ValueType::Null => "value_type_null",
        ValueType::Macro => "value_type_macro",
        ValueType::Container => "value_type_container",
    })
}

pub fn env_error(cat: &Catalog, e: &EnvError) -> String {
    match e {
        EnvError::NoAppData => cat.ui("env_no_app_data").to_string(),
        EnvError::BadConfig { path, message } => cat.fmt(
            "env_bad_config",
            &[("path", &path.to_string_lossy()), ("detail", message)],
        ),
        EnvError::BadRoot { path, value } => cat.fmt(
            "env_bad_root",
            &[("path", &path.to_string_lossy()), ("value", value)],
        ),
        EnvError::BaseInsideRoot { base, .. } => with_untouched(
            cat,
            &cat.fmt("env_base_inside_root", &[("base", &base.to_string_lossy())]),
        ),
        EnvError::MissingRoot(path) => {
            cat.fmt("env_missing_root", &[("path", &path.to_string_lossy())])
        }
        EnvError::Io { path, source } => cat.fmt(
            "env_io",
            &[
                ("path", &path.to_string_lossy()),
                ("detail", &source.to_string()),
            ],
        ),
        EnvError::Logging(detail) => cat.fmt("env_logging", &[("detail", detail)]),
    }
}

/// 상태 표시줄의 변경 건수.
pub fn pending_status(cat: &Catalog, n: usize) -> String {
    cat.fmt("pending_status", &[("n", &n.to_string())])
}

/// 변경 내역 한 줄.
pub fn diff_line(cat: &Catalog, path: &NodePath, old: &str, new: &str) -> String {
    let new = if new.is_empty() {
        cat.ui("diff_removed")
    } else {
        new
    };
    cat.fmt(
        "diff_line",
        &[("path", &path.to_string()), ("old", old), ("new", new)],
    )
}

/// 프로필 전환 확인 문구.
pub fn switch_profile_prompt(cat: &Catalog, name: &str) -> String {
    cat.fmt("switch_profile_prompt", &[("name", name)])
}

/// 창을 닫을 때 저장하지 않은 변경과 아직 반영하지 않은 입력을 알린다.
pub fn close_confirm_body(cat: &Catalog, pending: usize, uncommitted: bool) -> String {
    if pending == 0 && uncommitted {
        return cat.ui("close_confirm_uncommitted_only").to_string();
    }
    let mut s = cat.fmt(
        "close_confirm_pending",
        &[("pending", &pending.to_string())],
    );
    if uncommitted {
        s.push_str(cat.ui("close_confirm_uncommitted_suffix"));
    }
    s
}

/// 오류 창에 보이는 설정 파일 경로 줄.
pub fn config_file_line(cat: &Catalog, path: &Path) -> String {
    cat.fmt("config_file_line", &[("path", &path.to_string_lossy())])
}

/// 백업 폴더를 열지 못했을 때.
pub fn backups_folder_missing(cat: &Catalog, dir: &Path) -> String {
    cat.fmt("backups_folder_missing", &[("dir", &dir.to_string_lossy())])
}

pub fn open_backups_failed(cat: &Catalog, detail: &str) -> String {
    cat.fmt("open_backups_failed", &[("detail", detail)])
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
    use crate::i18n::Lang;

    const UNTOUCHED: &str = "원본 파일은 변경되지 않았습니다.";

    fn ko() -> &'static Catalog {
        Catalog::get(Lang::Ko)
    }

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
            message: "예상하지 못한 문자 '!'".into(),
            kind: ParseErrorKind::UnexpectedChar('!'),
        };
        let m = parse_error(ko(), "a.xc", &e);
        assert_eq!(
            m,
            format!(
                "a.xc 3행 7열을 읽지 못했습니다: 예상하지 못한 문자 '!'. 이 파일은 읽기 전용으로 엽니다. {UNTOUCHED}"
            )
        );
    }

    #[test]
    fn save_result_variants() {
        assert_eq!(
            save_result(ko(), "a.xc", &FileSaveResult::Saved),
            "a.xc: 저장했습니다."
        );
        let c = save_result(ko(), "a.xc", &FileSaveResult::Conflict);
        assert!(c.contains(UNTOUCHED));
        assert!(c.starts_with("a.xc: "));
        let v = save_result(
            ko(),
            "a.xc",
            &FileSaveResult::VerifyFailed(VerifyError::Overlap),
        );
        assert!(v.contains(UNTOUCHED));
        let f = save_result(
            ko(),
            "a.xc",
            &FileSaveResult::Failed {
                message: "입출력 오류".into(),
                reason: SaveFailReason::Store {
                    source: StoreError::OutsideRoot("../a.xc".into()).into(),
                },
                original_untouched: false,
            },
        );
        assert_eq!(f, "a.xc: XVM 루트 밖의 경로입니다: ../a.xc");
        assert!(!f.contains(UNTOUCHED));
    }

    #[test]
    fn not_restorable_reason_has_rel_and_untouched_in_all_languages() {
        let r = FileSaveResult::Failed {
            message: String::new(),
            reason: SaveFailReason::NotRestorable {
                rel: "default/a.xc".into(),
            },
            original_untouched: true,
        };
        assert_eq!(
            save_result(ko(), "default/a.xc", &r),
            format!("default/a.xc: 복원할 수 없는 파일입니다(default/a.xc). {UNTOUCHED}")
        );
        for lang in Lang::ALL {
            let cat = Catalog::get(lang);
            let m = save_result(cat, "default/a.xc", &r);
            assert_eq!(count(&m, "default/a.xc"), 2, "{m}");
            assert!(m.ends_with(cat.ui("untouched")), "{m}");
        }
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
            backup_error_source: None,
        };
        assert_eq!(save_summary(ko(), &r), "2개 파일 저장, 1개 실패");
        let r = SaveReport {
            results: vec![],
            backup_error: Some("manifest 실패".into()),
            backup_error_source: Some(StoreError::OutsideRoot("../manifest.json".into())),
        };
        assert_eq!(
            save_summary(ko(), &r),
            "0개 파일 저장, 0개 실패\n백업 기록 경고: 백업 기록을 마무리하지 못했습니다: XVM 루트 밖의 경로입니다: ../manifest.json. 파일별 저장 결과는 그대로이고, 백업 폴더에 기록된 원본 사본은 남아 있습니다"
        );
    }

    #[test]
    fn session_error_fixed_strings() {
        assert_eq!(
            session_error(ko(), &SessionError::Dirty),
            "저장하지 않은 변경이 있어 프로필을 바꿀 수 없습니다."
        );
        assert_eq!(
            session_error(ko(), &SessionError::ReadOnlyFile("a.xc".into())),
            "읽기 전용 파일이라 편집할 수 없습니다."
        );
        let error = SessionError::SwitchedBackupIncomplete(StoreError::OutsideRoot("x".into()));
        let m = session_error(ko(), &error);
        assert_eq!(
            m,
            "프로필은 바뀌었지만 백업 기록을 마무리하지 못했습니다: XVM 루트 밖의 경로입니다: x"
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
            let m = session_error(ko(), &e);
            assert!(!m.is_empty());
            assert!(!m.contains(UNTOUCHED), "{m}");
        }
    }

    #[test]
    fn session_encode_errors_use_korean_value_type_and_details() {
        for (error, expected) in [
            (
                EncodeError::TypeMismatch {
                    expected: ValueType::Bool,
                },
                "값의 유형이 올바르지 않습니다. 필요한 유형은 참/거짓입니다.",
            ),
            (
                EncodeError::InvalidNumber("abc".into()),
                "올바르지 않은 숫자입니다. 입력값은 abc입니다.",
            ),
            (
                EncodeError::InvalidColor("xyz".into()),
                "올바르지 않은 색상입니다. 입력값은 xyz입니다.",
            ),
        ] {
            assert_eq!(
                session_error(ko(), &SessionError::Encode(error)),
                format!("입력한 값을 변환할 수 없습니다: {expected}")
            );
        }
    }

    #[test]
    fn session_error_store_save_has_sentence_exactly_once() {
        let e = SessionError::Store(StoreError::Save(Box::new(SaveError::Conflict {
            rel: "a.xc".into(),
        })));
        assert_eq!(
            count(&session_error(ko(), &e), UNTOUCHED.trim_end_matches('.')),
            1
        );
    }

    #[test]
    fn session_error_other_store_appends_untouched_once() {
        let e = SessionError::Store(StoreError::BackupInsideRoot(PathBuf::from("x")));
        let m = session_error(ko(), &e);
        assert_eq!(count(&m, UNTOUCHED.trim_end_matches('.')), 1);
        assert!(m.ends_with(UNTOUCHED));
    }

    #[test]
    fn missing_app_data_error_is_localized() {
        let e = EnvError::NoAppData;
        assert_eq!(env_error(ko(), &e), "APPDATA 환경 변수를 찾을 수 없습니다");
    }
}
