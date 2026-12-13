#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../../xvm-store/tests/common/mod.rs"]
mod fixture;

use std::fs;

use xc_core::{NodePath, ValueType};
use xvm_app::choices::{ChoiceItem, Choices, choice_items};
use xvm_app::describe::Descriptions;
use xvm_app::i18n::Lang;
use xvm_app::row_text::display_value;
use xvm_app::tree_model::{FileView, Row, RowKind, TreeState, rows};
use xvm_session::Session;
use xvm_store::{BackupStore, XvmRoot};

fn fixture_rows(macro_align: bool) -> Vec<(String, Row)> {
    let (tmp, root) = fixture::temp_xvm();
    if macro_align {
        fs::write(
            root.join("default/camera.xc"),
            br#"{"camera":{"align":"{{example}}","reference":{"align":${"camera.align"}}}}"#,
        )
        .unwrap();
    }
    let session = Session::open(
        XvmRoot::open(&root).unwrap(),
        BackupStore::new(tmp.path().join("backups")),
    )
    .unwrap();
    let mut result = Vec::new();
    for file in session.files() {
        let mut state = TreeState::default();
        state.expand_all(&session, &file.name);
        let FileView::Rows(rows) = rows(
            &session,
            &file.name,
            &state,
            None,
            Descriptions::get(Lang::Ko),
        ) else {
            panic!("{} 파싱 실패", file.name);
        };
        result.extend(rows.into_iter().map(|row| (file.name.clone(), row)));
    }
    result
}

#[test]
fn align_and_valign_have_choices() {
    let catalog = Choices::builtin();
    for (path, expected) in [
        ("text.align", ["left", "center", "right"]),
        ("text.valign", ["top", "center", "bottom"]),
    ] {
        assert_eq!(
            catalog
                .lookup("example.xc", &NodePath::from_dotted(path))
                .unwrap(),
            expected
        );
    }
}

#[test]
fn file_pattern_beats_key_rule() {
    let catalog = Choices::from_toml(
        r#"
        [keys]
        align = ["left"]
        [[file]]
        name = "example.xc"
        [[file.entry]]
        path = ["*", "align"]
        values = ["center"]
        [[file.entry]]
        path = ["text", "align"]
        values = ["right"]
        [[file.entry]]
        path = ["text", "align"]
        values = ["bottom"]
        "#,
    )
    .unwrap();
    for (file, path, value) in [
        ("EXAMPLE.xc", "text.align", "right"),
        ("example.xc", "other.align", "center"),
        ("another.xc", "text.align", "left"),
    ] {
        assert_eq!(
            catalog.lookup(file, &NodePath::from_dotted(path)).unwrap(),
            [value]
        );
    }
}

#[test]
fn every_choice_pattern_hits_string_row_in_fixture() {
    let rows = fixture_rows(false);
    let choices = Choices::builtin();
    let catalog: toml::Table = include_str!("../locales/choices.toml").parse().unwrap();
    let hits = |values: &[String]| {
        rows.iter().any(|(_, row)| {
            matches!(
                row.kind,
                RowKind::Editable {
                    ty: ValueType::Text,
                    ..
                }
            ) && row
                .choices
                .is_some_and(|actual| std::ptr::eq(actual, values))
        })
    };
    for key in catalog["keys"].as_table().unwrap().keys() {
        let values = choices.lookup("", &NodePath::from_dotted(key)).unwrap();
        assert!(hits(values), "[keys].{key}");
    }
    for (name, pattern, values) in choices.patterns() {
        assert!(hits(values), "{name} {pattern:?}");
    }
}

#[test]
fn fixture_values_are_in_list_or_reported() {
    let mut unknown = Vec::new();
    for (file, row) in fixture_rows(false) {
        if let Some(values) = row.choices {
            let RowKind::Editable {
                ty: ValueType::Text,
                text,
                ..
            } = row.kind
            else {
                panic!("{file} {} 문자열 편집 행 아님", row.path);
            };
            let display = display_value(&text);
            if !values.contains(&display) {
                unknown.push(format!("{file} {} = {display:?}", row.path));
            }
        }
    }
    assert!(unknown.is_empty(), "{}", unknown.join("\n"));
}

#[test]
fn choice_items_keep_unknown_current_value_first() {
    let values = ["left", "center", "right"].map(str::to_string);
    assert_eq!(
        choice_items(&values, "middle"),
        [
            ("middle", true),
            ("left", false),
            ("center", false),
            ("right", false)
        ]
        .map(|(value, unknown)| ChoiceItem {
            value: value.to_string(),
            unknown
        })
    );
}

#[test]
fn choice_items_known_value_not_duplicated() {
    let values = ["left", "center", "right"].map(str::to_string);
    assert_eq!(
        choice_items(&values, "center"),
        values.map(|value| ChoiceItem {
            value,
            unknown: false
        })
    );
}

#[test]
fn macro_value_has_no_choices() {
    let rows = fixture_rows(true);
    for path in ["camera.align", "camera.reference.align"] {
        let path = NodePath::from_dotted(path);
        let (_, row) = rows
            .iter()
            .find(|(file, row)| file == "camera.xc" && row.path == path)
            .unwrap();
        assert!(row.choices.is_none(), "{path}");
    }
}
