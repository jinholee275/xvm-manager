#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use tempfile::TempDir;
use xc_core::{NodePath, Seg};
use xvm_app::describe::{DescSource, Descriptions, coverage};
use xvm_app::i18n::Lang;
use xvm_session::Session;
use xvm_store::{BackupStore, XvmRoot};

fn catalog(toml: &str) -> Descriptions {
    Descriptions::from_toml(Lang::En, toml, "", "")
}

fn lookup<'a>(d: &'a Descriptions, path: &NodePath) -> Option<(&'a str, DescSource)> {
    d.describe("EXAMPLE.xc", path)
}

#[test]
fn file_path_beats_glossary() {
    let d = catalog(
        r#"
        [glossary]
        x = "용어"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["a", "x"]
        text = "항목"
    "#,
    );
    assert_eq!(
        lookup(&d, &NodePath::from_dotted("a.x")),
        Some(("항목", DescSource::FilePath))
    );
    assert_eq!(
        lookup(&d, &NodePath::from_dotted("b.x")),
        Some(("용어", DescSource::Glossary))
    );
}

#[test]
fn fewer_wildcards_win() {
    let exact = r#"
        [[file.entry]]
        path = ["a", "b"]
        text = "정확"
    "#;
    let wildcard = r#"
        [[file.entry]]
        path = ["a", "*"]
        text = "와일드카드"
    "#;
    for entries in [[exact, wildcard], [wildcard, exact]] {
        let d = catalog(&format!(
            "[[file]]\nname = \"example.xc\"\n{}{}",
            entries[0], entries[1]
        ));
        assert_eq!(
            lookup(&d, &NodePath::from_dotted("a.b")),
            Some(("정확", DescSource::FilePath))
        );
    }
}

#[test]
fn same_wildcards_first_listed_wins() {
    let d = catalog(
        r#"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["*", "b"]
        text = "첫째"
        [[file.entry]]
        path = ["a", "*"]
        text = "둘째"
    "#,
    );
    assert_eq!(
        lookup(&d, &NodePath::from_dotted("a.b")),
        Some(("첫째", DescSource::FilePath))
    );
}

#[test]
fn star_matches_index_and_key() {
    let d = catalog(
        r#"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["list", "*", "name"]
        text = "이름"
    "#,
    );
    for segment in [Seg::Index(3), Seg::Key("foo".into())] {
        let path = NodePath::from_dotted("list")
            .child(segment)
            .child(Seg::Key("name".into()));
        assert_eq!(lookup(&d, &path), Some(("이름", DescSource::FilePath)));
    }
    assert_eq!(
        lookup(&d, &NodePath::from_dotted("list.foo.bar.name")),
        None
    );
}

#[test]
fn literal_index_segment() {
    let d = catalog(
        r#"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["list", "0"]
        text = "첫 원소"
    "#,
    );
    let list = NodePath::from_dotted("list");
    assert_eq!(
        lookup(&d, &list.child(Seg::Index(0))),
        Some(("첫 원소", DescSource::FilePath))
    );
    assert_eq!(lookup(&d, &list.child(Seg::Index(1))), None);
}

#[test]
fn keys_with_dots_and_colons() {
    let d = catalog(
        r#"
        [[file]]
        name = "hitLog.xc"
        [[file.entry]]
        path = ["hitLog", "log", "c:dmg-kind"]
        text = "피해 유형별 색상"
        [[file.entry]]
        path = ["hitLog", "log", "a.b"]
        text = "점이 있는 키"
    "#,
    );
    let log = NodePath::from_dotted("hitLog.log");
    for (key, text) in [("c:dmg-kind", "피해 유형별 색상"), ("a.b", "점이 있는 키")] {
        assert_eq!(
            d.describe("hitLog.xc", &log.child(Seg::Key(key.into()))),
            Some((text, DescSource::FilePath))
        );
    }
}

#[test]
fn glossary_only_for_key_segment() {
    let d = catalog("[glossary]\n0 = \"숫자 키\"");
    assert_eq!(
        lookup(&d, &NodePath::from_dotted("list.0")),
        Some(("숫자 키", DescSource::Glossary))
    );
    let index = NodePath::from_dotted("list").child(Seg::Index(0));
    assert_eq!(lookup(&d, &index), None);
}

#[test]
fn unknown_file_falls_back() {
    let d = catalog("[glossary]\nx = \"용어\"");
    assert_eq!(d.file_title("unknown.xc"), None);
    assert_eq!(d.file_summary("unknown.xc"), None);
    assert_eq!(
        d.describe("unknown.xc", &NodePath::from_dotted("x")),
        Some(("용어", DescSource::Glossary))
    );
}

#[test]
fn per_entry_language_fallback() {
    let ja = r#"
        [glossary]
        x = "横位置"
        [[file]]
        name = "example.xc"
        title = "例"
        [[file.entry]]
        path = ["a", "*"]
        text = "項目"
    "#;
    let en = r#"
        [[file]]
        name = "Example.xc"
        summary = "Summary"
        [[file.entry]]
        path = ["a", "*"]
        text = "Item"
        [[file.entry]]
        path = ["a", "b"]
        text = "Exact item"
    "#;
    let ko = r#"
        [glossary]
        x = "가로 위치"
        y = "세로 위치"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["c"]
        text = "한국어 항목"
    "#;
    let d = Descriptions::from_toml(Lang::Ja, ja, en, ko);
    assert_eq!(d.file_title("EXAMPLE.xc"), Some("例"));
    assert_eq!(d.file_summary("EXAMPLE.xc"), Some("Summary"));
    for (path, text, source) in [
        ("a.b", "Exact item", DescSource::FilePath),
        ("a.c", "項目", DescSource::FilePath),
        ("c", "한국어 항목", DescSource::FilePath),
        ("x", "横位置", DescSource::Glossary),
        ("y", "세로 위치", DescSource::Glossary),
    ] {
        assert_eq!(
            lookup(&d, &NodePath::from_dotted(path)),
            Some((text, source))
        );
    }
}

#[test]
fn broken_toml_yields_empty_not_panic() {
    let d = catalog("[glossary");
    assert!(d.patterns().next().is_none());
    assert_eq!(d.file_title("example.xc"), None);
    assert_eq!(lookup(&d, &NodePath::from_dotted("x")), None);
}

#[test]
fn bundled_catalogs_parse() {
    for lang in Lang::ALL {
        let d = Descriptions::get(lang);
        assert!(d.patterns().next().is_some(), "{}", lang.code());
    }
}

#[test]
fn default_fixture_coverage() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/xvm");
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("xvm");
    let default = root.join("default");
    fs::create_dir_all(&default).unwrap();
    fs::copy(fixture.join("xvm.xc"), root.join("xvm.xc")).unwrap();
    for entry in fs::read_dir(fixture.join("default")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), default.join(entry.file_name())).unwrap();
    }
    let session = Session::open(
        XvmRoot::open(&root).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap();

    let counts = coverage(&session, Descriptions::get(Lang::En));
    println!("fixture coverage: {}/{}", counts.described, counts.total);
    assert!(counts.total > 0);
    assert!(counts.described <= counts.total);
}

#[test]
fn child_keys_from_catalog() {
    let d = catalog(
        r#"
        [glossary]
        g = "용어"
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["o", "a"]
        text = "직접 자식"
        [[file.entry]]
        path = ["o", "a", "b"]
        text = "손자"
        [[file.entry]]
        path = ["o", "*"]
        text = "패턴"
        [[file.entry]]
        path = ["*", "other"]
        text = "패턴"
        "#,
    );
    assert_eq!(
        d.child_keys("EXAMPLE.xc", &NodePath::from_dotted("o")),
        ["a"]
    );
}
