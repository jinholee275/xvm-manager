use xc_core::{ParseError, ParseErrorKind, VerifyError};
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::messages::{parse_error, save_result, session_error};
use xvm_session::{FileSaveResult, SaveFailReason, SessionError};
use xvm_store::StoreError;

fn untouched_messages(cat: &Catalog) -> [String; 6] {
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
    for msg in untouched_messages(cat)
        .into_iter()
        .chain([changed_message(cat)])
    {
        assert!(
            !msg.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)),
            "{msg}"
        );
    }
}
