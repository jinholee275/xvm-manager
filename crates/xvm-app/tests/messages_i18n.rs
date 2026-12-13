use xc_core::{ParseError, ParseErrorKind, VerifyError};
use xvm_app::env::EnvError;
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::messages::{env_error, parse_error, save_result, save_summary, session_error};
use xvm_session::{FileSaveResult, SaveFailReason, SaveReport, SessionError};
use xvm_store::{BootFileProblem, StoreError, SwitchCheckReason};

#[test]
fn boot_switch_check_has_no_korean_outside_ko() {
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        let messages = [
            SwitchCheckReason::WrongProfile,
            SwitchCheckReason::OutsideChanged,
        ]
        .map(|reason| {
            let error = SessionError::Store(StoreError::BadBootFile(BootFileProblem::SwitchCheck(
                reason,
            )));
            session_error(cat, &error)
        });
        assert_ne!(messages[0], messages[1], "{lang:?}");
        for message in messages {
            assert_eq!(
                message.chars().any(|c| ('가'..='힣').contains(&c)),
                lang == Lang::Ko,
                "{lang:?}: {message}"
            );
            assert_eq!(message.matches(cat.ui("untouched")).count(), 1);
        }
    }
}

#[test]
fn boot_file_problem_localized_in_every_language() {
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        let detail = "원문 {detail}";
        for (problem, has_detail) in [
            (BootFileProblem::NotUtf8, false),
            (BootFileProblem::Lex(detail.into()), true),
            (BootFileProblem::Macro(detail.into()), true),
            (BootFileProblem::NoString, false),
            (BootFileProblem::Unclosed, false),
            (BootFileProblem::NotProfilePath(detail.into()), true),
        ] {
            let error = SessionError::Store(StoreError::BadBootFile(problem));
            let message = session_error(cat, &error);
            assert_eq!(message.matches(detail).count(), usize::from(has_detail));
            assert_eq!(message.matches(cat.ui("untouched")).count(), 1);
            let translated = message.replace(detail, "");
            assert_eq!(
                translated.chars().any(|c| ('가'..='힣').contains(&c)),
                lang == Lang::Ko,
                "{message}"
            );
            assert!(!translated.contains("{detail}"), "{message}");
        }
    }
}

#[test]
fn save_not_loaded_names_file_once() {
    let file = "a.xc";
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        let message = save_result(
            cat,
            file,
            &FileSaveResult::Failed {
                reason: SaveFailReason::NotLoaded,
                message: "한국어 로그".into(),
                original_untouched: true,
            },
        );
        assert!(message.starts_with(file), "{message}");
        assert_eq!(message.matches(file).count(), 1, "{message}");
    }
}

#[test]
fn restore_reports_profile_unavailable() {
    let profile = "missing-profile";
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        let message = save_result(
            cat,
            "xvm.xc",
            &FileSaveResult::Failed {
                reason: SaveFailReason::ProfileUnavailable {
                    profile: profile.into(),
                },
                message: "한국어 로그".into(),
                original_untouched: true,
            },
        );
        assert_eq!(message.matches(profile).count(), 1, "{lang:?}: {message}");
        assert_eq!(message.matches(cat.ui("untouched")).count(), 1);
        assert_eq!(
            message.chars().any(|c| ('가'..='힣').contains(&c)),
            lang == Lang::Ko
        );
    }
}

fn untouched_messages(cat: &Catalog) -> [String; 7] {
    let file = "a.xc";
    [
        save_result(cat, file, &FileSaveResult::Conflict),
        save_result(
            cat,
            file,
            &FileSaveResult::VerifyFailed(VerifyError::Overlap),
        ),
        save_result(
            cat,
            file,
            &FileSaveResult::Failed {
                reason: SaveFailReason::Locked {
                    rel: "default/a.xc".into(),
                },
                message: "한국어 로그".into(),
                original_untouched: true,
            },
        ),
        save_result(
            cat,
            file,
            &FileSaveResult::Failed {
                reason: SaveFailReason::NotLoaded,
                message: "한국어 로그".into(),
                original_untouched: true,
            },
        ),
        save_result(
            cat,
            file,
            &FileSaveResult::Failed {
                reason: SaveFailReason::Store {
                    source: StoreError::OutsideRoot("../a.xc".into()).into(),
                },
                message: "한국어 로그".into(),
                original_untouched: true,
            },
        ),
        parse_error(
            cat,
            file,
            &ParseError {
                offset: 0,
                line: 1,
                column: 1,
                kind: ParseErrorKind::UnclosedString,
                message: "한국어 로그".into(),
            },
        ),
        session_error(
            cat,
            &SessionError::Store(StoreError::UnknownProfile("missing".into())),
        ),
    ]
}

fn changed_message(cat: &Catalog) -> String {
    save_result(
        cat,
        "a.xc",
        &FileSaveResult::Failed {
            reason: SaveFailReason::Io {
                rel: "default/a.xc".into(),
                os: "Access denied".into(),
            },
            message: "한국어 로그".into(),
            original_untouched: false,
        },
    )
}

#[test]
fn untouched_exactly_once_in_every_language() {
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        for msg in untouched_messages(cat) {
            assert_eq!(msg.matches(cat.ui("untouched")).count(), 1, "{msg}");
        }
    }
}

#[test]
fn untouched_absent_when_original_changed() {
    for lang in Lang::ALL {
        let cat = Catalog::get(lang);
        let msg = changed_message(cat);
        assert_eq!(msg.matches(cat.ui("untouched")).count(), 0, "{msg}");
    }
}

#[test]
fn english_messages_have_no_hangul() {
    let cat = Catalog::get(Lang::En);
    let warning = SaveReport {
        results: vec![("a.xc".into(), FileSaveResult::Saved)],
        backup_error: Some("한국어 로그".into()),
        backup_error_source: Some(StoreError::BackupInsideRoot("backups".into())),
    };
    let switched =
        SessionError::SwitchedBackupIncomplete(StoreError::BackupInsideRoot("backups".into()));
    let bad_root = EnvError::BadRoot {
        path: "config.toml".into(),
        value: "relative".into(),
    };
    for msg in untouched_messages(cat).into_iter().chain([
        changed_message(cat),
        save_summary(cat, &warning),
        session_error(cat, &switched),
        env_error(cat, &bad_root),
    ]) {
        assert!(
            !msg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "{msg}"
        );
    }
}

#[test]
fn unexpected_character_is_shown_in_every_language() {
    let error = ParseError {
        offset: 0,
        line: 1,
        column: 1,
        kind: ParseErrorKind::UnexpectedChar('!'),
        message: "한국어 로그".into(),
    };
    for lang in Lang::ALL {
        let message = parse_error(Catalog::get(lang), "a.xc", &error);
        assert!(message.contains("'!'"), "{message}");
    }
}
