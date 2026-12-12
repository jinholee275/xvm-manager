use std::collections::BTreeSet;
use xvm_app::i18n::{Catalog, Lang, detect_system_lang};

#[test]
fn all_languages_have_all_ko_keys() {
    let expected: BTreeSet<_> = Catalog::get(Lang::Ko).ui_keys().into_iter().collect();
    assert!(!expected.is_empty());
    for lang in Lang::ALL {
        let keys: BTreeSet<_> = Catalog::get(lang).ui_keys().into_iter().collect();
        assert_eq!(keys, expected, "{}", lang.code());
    }
}

fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|tail| tail.split_once('}').map(|(name, _)| name))
        .collect()
}

#[test]
fn placeholders_match_across_languages() {
    let ko = Catalog::get(Lang::Ko);
    for key in ko.ui_keys() {
        let expected = placeholders(ko.ui(key));
        for lang in Lang::ALL {
            assert_eq!(
                placeholders(Catalog::get(lang).ui(key)),
                expected,
                "{}: {key}",
                lang.code()
            );
        }
    }
}

#[test]
fn fallback_order() {
    let catalog = Catalog::from_tables(
        Lang::Ja,
        [("common".into(), "own value".into())].into(),
        [
            ("common".into(), "English value".into()),
            ("missing_in_own".into(), "English fallback".into()),
        ]
        .into(),
        [
            ("common".into(), "Korean value".into()),
            ("missing_in_own".into(), "shadowed fallback".into()),
            ("missing_in_en".into(), "Korean fallback".into()),
        ]
        .into(),
    );
    assert_eq!(catalog.lang(), Lang::Ja);
    assert_eq!(catalog.ui("common"), "own value");
    assert_eq!(catalog.ui("missing_in_own"), "English fallback");
    assert_eq!(catalog.ui("missing_in_en"), "Korean fallback");
}

#[test]
fn detect_system_lang_prefixes() {
    for (locale, expected) in [
        (Some("ko-KR"), Lang::Ko),
        (Some("ko"), Lang::Ko),
        (Some("kok-IN"), Lang::En),
        (Some("ja-JP"), Lang::Ja),
        (Some("ru"), Lang::Ru),
        (Some("zh-TW"), Lang::ZhCn),
        (Some("zh_CN"), Lang::ZhCn),
        (Some("de-DE"), Lang::En),
        (None, Lang::En),
    ] {
        assert_eq!(detect_system_lang(locale), expected, "{locale:?}");
    }
}

#[test]
fn codes_round_trip() {
    for lang in Lang::ALL {
        assert_eq!(Lang::from_code(lang.code()), Some(lang));
    }
    assert_eq!(Lang::from_code("zh-cn"), None);
}

#[test]
fn catalog_index_matches_language_order() {
    for (index, lang) in Lang::ALL.into_iter().enumerate() {
        assert_eq!(lang as usize, index);
        assert_eq!(Catalog::get(lang).lang(), lang);
    }
}

#[test]
fn untouched_non_empty() {
    for lang in Lang::ALL {
        assert!(!Catalog::get(lang).ui("untouched").trim().is_empty());
    }
}

#[test]
fn fmt_substitutes_only_template_placeholders() {
    let catalog = Catalog::from_tables(
        Lang::En,
        [(
            "line".into(),
            "{file}: {detail} ({detail}) {unknown}".into(),
        )]
        .into(),
        Default::default(),
        Default::default(),
    );
    assert_eq!(
        catalog.fmt("line", &[("file", "{detail}.xc"), ("detail", "example")]),
        "{detail}.xc: example (example) {unknown}"
    );
}
