#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../../xvm-store/tests/common/mod.rs"]
mod fixture;

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use tempfile::TempDir;
use xc_core::{NodePath, Seg};
use xvm_app::describe::{Descriptions, coverage};
use xvm_app::i18n::Lang;
use xvm_app::tree_model::{FileView, RowKind, TreeState, rows};
use xvm_session::Session;
use xvm_store::{BackupStore, XvmRoot};

const CATALOGS: [(Lang, &str); 2] = [
    (Lang::Ko, include_str!("../locales/ko/xvm.toml")),
    (Lang::En, include_str!("../locales/en/xvm.toml")),
];

#[derive(Deserialize)]
struct Content {
    glossary: BTreeMap<String, String>,
}

fn open_fixture() -> (TempDir, Session) {
    let (tmp, root) = fixture::temp_xvm();
    let session = Session::open(
        XvmRoot::open(&root).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap();
    (tmp, session)
}

fn own_catalog(lang: Lang, source: &str) -> Descriptions {
    Descriptions::from_toml(lang, source, "", "")
}

fn matches(pattern: &[String], path: &NodePath) -> bool {
    pattern.len() == path.0.len()
        && pattern.iter().zip(&path.0).all(|(part, segment)| {
            part == "*"
                || match segment {
                    Seg::Key(key) => part == key,
                    Seg::Index(index) => part == &index.to_string(),
                }
        })
}

#[test]
fn every_pattern_hits_fixture() {
    let (_tmp, session) = open_fixture();
    let paths: BTreeMap<_, Vec<_>> = session
        .files()
        .map(|file| {
            let doc = file.doc.as_ref().unwrap();
            let paths = doc.walk().into_iter().map(|(path, _)| path).collect();
            (file.name.as_str(), paths)
        })
        .collect();

    for (lang, source) in CATALOGS {
        for (file, pattern) in own_catalog(lang, source).patterns() {
            assert!(
                paths
                    .get(file)
                    .is_some_and(|paths| paths.iter().any(|path| matches(pattern, path))),
                "{} {file} {pattern:?}",
                lang.code()
            );
        }
    }
}

#[test]
fn every_default_file_has_title_and_summary() {
    let (_tmp, session) = open_fixture();
    assert_eq!(session.files().count(), 46);
    for (lang, source) in CATALOGS {
        let catalog = own_catalog(lang, source);
        for file in session.files() {
            let name = &file.name;
            assert!(
                catalog
                    .file_title(name)
                    .is_some_and(|title| !title.trim().is_empty()),
                "{} {name} 제목이 비었습니다",
                lang.code()
            );
            assert!(
                catalog
                    .file_summary(name)
                    .is_some_and(|summary| !summary.trim().is_empty()),
                "{} {name} 요약이 비었습니다",
                lang.code()
            );
        }
    }
}

fn most_frequent_missing_paths(session: &Session, catalog: &Descriptions) -> Vec<(usize, String)> {
    let mut missing = BTreeMap::new();
    for file in session
        .files()
        .filter(|file| file.name != "vehicleNames.xc")
    {
        let mut state = TreeState::default();
        state.expand_all(session, &file.name);
        let FileView::Rows(rows) = rows(session, &file.name, &state, None) else {
            continue;
        };
        for row in rows {
            let (name, path) = match &row.kind {
                RowKind::Editable { .. } => (file.name.as_str(), &row.path),
                RowKind::Inherited { source, .. } => (source.file.as_str(), &source.path),
                _ => continue,
            };
            if catalog.describe(name, path).is_none() {
                *missing.entry(format!("{name} {path:?}")).or_insert(0) += 1;
            }
        }
    }
    let mut ranked: Vec<_> = missing
        .into_iter()
        .map(|(path, count)| (count, path))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(20);
    ranked
}

#[test]
fn coverage_at_least_80_percent() {
    let (_tmp, session) = open_fixture();
    let mut failures = Vec::new();
    for (lang, source) in CATALOGS {
        let catalog = own_catalog(lang, source);
        let counts = coverage(&session, &catalog);
        assert!(counts.total > 0);
        let percentage = 100.0 * counts.described as f64 / counts.total as f64;
        let result = format!(
            "{}: {}/{} ({percentage:.2}%)",
            lang.code(),
            counts.described,
            counts.total
        );
        println!("{result}");
        if counts.described * 100 < counts.total * 80 {
            failures.push(format!(
                "{result}\n설명이 없는 상위 경로: {:#?}",
                most_frequent_missing_paths(&session, &catalog)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn ko_en_same_entries() {
    let [ko, en] = CATALOGS.map(|(lang, source)| {
        let catalog = own_catalog(lang, source);
        let entries: BTreeSet<_> = catalog
            .patterns()
            .map(|(file, path)| (file.to_owned(), path.to_vec()))
            .collect();
        assert_eq!(entries.len(), catalog.patterns().count(), "{}", lang.code());
        let content: Content = toml::from_str(source).unwrap();
        (
            entries,
            content.glossary.into_keys().collect::<BTreeSet<_>>(),
        )
    });
    assert_eq!(ko, en);
}

#[test]
fn glossary_excludes_context_dependent_keys() {
    for (lang, source) in CATALOGS {
        let content: Content = toml::from_str(source).unwrap();
        assert!(
            (40..=60).contains(&content.glossary.len()),
            "{}",
            lang.code()
        );
        for key in ["format", "color"] {
            assert!(!content.glossary.contains_key(key), "{} {key}", lang.code());
        }
        assert!(
            content
                .glossary
                .values()
                .all(|text| !text.trim().is_empty())
        );
    }
}
