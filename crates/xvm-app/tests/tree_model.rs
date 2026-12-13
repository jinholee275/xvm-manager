#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use xc_core::{Location, NewValue, NodePath, Seg, Value, ValueType};
use xvm_app::describe::Descriptions;
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::row_text::display_value;

use xvm_app::tree_model::{FileView, Row, RowKind, TreeState, rows};
use xvm_session::Session;
use xvm_store::{BackupStore, XvmRoot};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn copy_dir(from: &Path, to: &Path) {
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

/// fixture XVM 폴더를 임시 디렉터리로 복사한다. `prepare`로 세션을 열기 전에 사본을 바꿀 수 있다.
fn open_with(prepare: impl FnOnce(&Path)) -> (TempDir, Session) {
    let tmp = TempDir::new().unwrap();
    let xvm = tmp.path().join("xvm");
    copy_dir(&fixtures().join("xvm"), &xvm);
    prepare(&xvm);
    let root = XvmRoot::open(&xvm).unwrap();
    let backups = BackupStore::new(tmp.path().join("backups"));
    let s = Session::open(root, backups).unwrap();
    (tmp, s)
}

fn open() -> (TempDir, Session) {
    open_with(|_| {})
}

fn p(s: &str) -> NodePath {
    NodePath::from_dotted(s)
}

fn rows_of(s: &Session, file: &str, st: &TreeState, filter: Option<&str>) -> Vec<Row> {
    match rows(s, file, st, filter, Descriptions::get(Lang::Ko)) {
        FileView::Rows(r) => r,
        FileView::ParseFailed { message } => panic!("parse failed: {message}"),
    }
}

fn find<'a>(rows: &'a [Row], path: &NodePath) -> &'a Row {
    rows.iter()
        .find(|r| &r.path == path)
        .unwrap_or_else(|| panic!("row {path} not found"))
}

const OVERRIDE_FILE: &str = "override.xc";

fn open_override() -> (TempDir, Session) {
    open_with(|xvm| {
        fs::write(
            xvm.join("default").join(OVERRIDE_FILE),
            r#"{
                "base": {"width":400,"text":"abc","section":{},"list":[],"nil":null,"alias":${"base.width"}},
                "direct": {"$ref":{"path":"base"}},
                "duplicate": {"$ref":{"path":"base"},"$ref":{"path":"base"}},
                "macroObject": ${"direct"},
                "overlay": {"$ref":{"path":"direct"}},
                "alias": ${"direct.width"}
            }"#,
        )
        .unwrap();
    })
}

#[test]
fn inherited_scalar_row_is_overridable() {
    let (_tmp, session) = open_override();
    let rows = rows_of(
        &session,
        OVERRIDE_FILE,
        &TreeState::default(),
        Some("width"),
    );
    assert!(matches!(
        find(&rows, &p("direct.width")).kind,
        RowKind::Inherited {
            overridable: true,
            ..
        }
    ));
}

#[test]
fn inherited_object_row_not_overridable() {
    let (_tmp, session) = open_override();
    let mut state = TreeState::default();
    state.toggle(&p("direct"));
    let rows = rows_of(&session, OVERRIDE_FILE, &state, None);
    for key in ["section", "list", "nil", "alias"] {
        assert!(matches!(
            find(&rows, &p(&format!("direct.{key}"))).kind,
            RowKind::Inherited {
                overridable: false,
                ..
            }
        ));
    }
}

#[test]
fn inherited_row_in_macro_expanded_object_not_overridable() {
    let (_tmp, session) = open_override();
    let mut state = TreeState::default();
    state.toggle(&p("macroObject"));
    let rows = rows_of(&session, OVERRIDE_FILE, &state, None);
    assert!(matches!(
        find(&rows, &p("macroObject")).kind,
        RowKind::Macro {
            detachable: false,
            ..
        }
    ));
    assert!(!rows.iter().any(|row| row.path == p("macroObject.width")));
}

#[test]
fn inherited_row_without_insert_point_is_not_overridable() {
    let (_tmp, session) = open_override();
    let rows = rows_of(
        &session,
        OVERRIDE_FILE,
        &TreeState::default(),
        Some("width"),
    );
    assert!(matches!(
        find(&rows, &p("duplicate.width")).kind,
        RowKind::Inherited {
            overridable: false,
            ..
        }
    ));
}

#[test]
fn overridden_row_becomes_editable_in_place() {
    let (_tmp, mut session) = open_override();
    session
        .set_value(
            OVERRIDE_FILE,
            &p("base.width"),
            NewValue::Number("480".into()),
        )
        .unwrap();
    let mut state = TreeState::default();
    state.toggle(&p("direct"));
    let before = rows_of(&session, OVERRIDE_FILE, &state, None);
    let index = before
        .iter()
        .position(|row| row.path == p("direct.width"))
        .unwrap();
    let RowKind::Inherited {
        preview, source, ..
    } = &before[index].kind
    else {
        panic!("상속 행이 아닙니다");
    };
    session
        .override_inherited(OVERRIDE_FILE, &p("direct"), "width")
        .unwrap();
    let after = rows_of(&session, OVERRIDE_FILE, &state, None);
    assert_eq!(after.len(), before.len());
    assert_eq!(after[index].path, before[index].path);
    assert_eq!(
        after[index].kind,
        RowKind::Editable {
            ty: ValueType::Number { quoted: false },
            text: preview.clone(),
            dirty: true,
            detached_from: None,
            overridden: Some(source.clone()),
        }
    );
    assert_eq!(preview, "480");
}

#[test]
fn override_string_retains_token_and_matches_inherited_display() {
    let (_tmp, mut session) = open_override();
    let object = p("direct");
    let path = p("direct.text");
    let mut state = TreeState::default();
    state.toggle(&object);

    let before = rows_of(&session, OVERRIDE_FILE, &state, None);
    let RowKind::Inherited { preview, .. } = &find(&before, &path).kind else {
        panic!("상속 문자열 행이 아닙니다");
    };
    assert_eq!(preview, "abc");

    session
        .override_inherited(OVERRIDE_FILE, &object, "text")
        .unwrap();
    let after = rows_of(&session, OVERRIDE_FILE, &state, None);
    let RowKind::Editable {
        ty: ValueType::Text,
        text,
        overridden: Some(_),
        ..
    } = &find(&after, &path).kind
    else {
        panic!("덮어쓴 문자열 편집 행이 아닙니다");
    };
    assert_eq!(text, r#""abc""#);
    assert_eq!(display_value(text), *preview);

    session
        .set_value(OVERRIDE_FILE, &path, NewValue::Text("a\"b".into()))
        .unwrap();
    assert_eq!(
        session.pending_text(OVERRIDE_FILE, &path),
        Some(r#""a\"b""#)
    );
    let edited = rows_of(&session, OVERRIDE_FILE, &state, None);
    assert!(matches!(
        &find(&edited, &path).kind,
        RowKind::Editable { text, overridden: Some(_), .. } if display_value(text) == "a\"b"
    ));
}

#[test]
fn overridden_row_survives_preview_insert() {
    let (_tmp, mut session) = open_override();
    let object = p("direct");
    let path = p("direct.width");
    let mut state = TreeState::default();
    state.toggle(&object);
    let before = rows_of(&session, OVERRIDE_FILE, &state, None);
    let original_index = before.iter().position(|row| row.path == path).unwrap();

    session
        .override_inherited(OVERRIDE_FILE, &object, "width")
        .unwrap();

    assert!(
        session.preview_workspace().docs[OVERRIDE_FILE]
            .get(&path)
            .is_some()
    );
    let after = rows_of(&session, OVERRIDE_FILE, &state, None);
    assert_eq!(after.len(), before.len());
    assert_eq!(after[original_index].path, path);
    assert!(matches!(
        &after[original_index].kind,
        RowKind::Editable { overridden: Some(source), .. } if source.path == p("base.width")
    ));
}

#[test]
fn overridden_row_usages_from_preview() {
    let (_tmp, mut session) = open_override();
    let object = p("direct");
    let mut state = TreeState::default();
    state.toggle(&object);
    session
        .override_inherited(OVERRIDE_FILE, &object, "width")
        .unwrap();

    let after = rows_of(&session, OVERRIDE_FILE, &state, None);
    let target = Location {
        file: OVERRIDE_FILE.into(),
        path: p("direct.width"),
    };
    let usages = find(&after, &target.path).usages;
    assert!(usages >= 1);
    assert_eq!(usages, session.preview_semantic().usages(&target));
    assert!(matches!(
        &find(&after, &p("alias")).kind,
        RowKind::Macro { target: Some(origin), .. } if *origin == target
    ));
}

#[test]
fn overridden_row_choices_from_override_location() {
    let file = "userInfo.xc";
    let (_tmp, mut session) = open_with(|xvm| {
        fs::write(
            xvm.join("default").join(file),
            r#"{"base":{"profileStartPage":"summary"},"userInfo":{"$ref":{"path":"base"}}}"#,
        )
        .unwrap();
    });
    let object = p("userInfo");
    let mut state = TreeState::default();
    state.toggle(&object);
    state.toggle(&p("base"));
    session
        .override_inherited(file, &object, "profileStartPage")
        .unwrap();

    let after = rows_of(&session, file, &state, None);
    assert!(find(&after, &p("base.profileStartPage")).choices.is_none());
    assert_eq!(
        find(&after, &p("userInfo.profileStartPage"))
            .choices
            .unwrap(),
        [
            "summary",
            "achievements",
            "awards",
            "statistics",
            "vehicles",
            "hof"
        ]
    );
}

#[test]
fn undo_override_restores_inherited_row() {
    let (_tmp, mut session) = open_override();
    let mut state = TreeState::default();
    state.toggle(&p("direct"));
    let before = rows_of(&session, OVERRIDE_FILE, &state, None);
    session
        .override_inherited(OVERRIDE_FILE, &p("direct"), "width")
        .unwrap();
    session.undo();
    assert_eq!(rows_of(&session, OVERRIDE_FILE, &state, None), before);
}

#[test]
fn override_filter_matches_current_path_and_value() {
    let (_tmp, mut session) = open_override();
    let path = p("direct.width");
    session
        .override_inherited(OVERRIDE_FILE, &p("direct"), "width")
        .unwrap();
    session
        .set_value(OVERRIDE_FILE, &path, NewValue::Number("98765".into()))
        .unwrap();
    for query in ["direct.width", "width", "98765"] {
        let rows = rows_of(&session, OVERRIDE_FILE, &TreeState::default(), Some(query));
        assert!(matches!(
            find(&rows, &path).kind,
            RowKind::Editable {
                overridden: Some(_),
                ..
            }
        ));
    }
    let rows = rows_of(&session, OVERRIDE_FILE, &TreeState::default(), Some("400"));
    assert!(!rows.iter().any(|row| row.path == path));
    let inherited = p("overlay.width");
    assert!(!rows.iter().any(|row| row.path == inherited));
    let rows = rows_of(
        &session,
        OVERRIDE_FILE,
        &TreeState::default(),
        Some("98765"),
    );
    assert!(matches!(
        &find(&rows, &inherited).kind,
        RowKind::Inherited { preview, source, overridable: true }
            if preview == "98765" && source.path == path
    ));
}

#[test]
fn override_ui_keys_exist_in_all_languages() {
    for lang in Lang::ALL {
        let catalog = Catalog::get(lang);
        for key in [
            "button_override_inherited",
            "overridden_from",
            "override_failed",
        ] {
            assert!(catalog.ui_keys().contains(&key), "{lang:?}");
            assert!(!catalog.ui(key).is_empty(), "{lang:?}");
        }
    }
}

#[test]
fn overridden_row_text_uses_overridden_from() {
    let cat = Catalog::get(Lang::Ko);
    assert_eq!(
        cat.fmt("overridden_from", &[("file", "a.xc"), ("path", "def.x")]),
        "덮어씀(저장 전) · a.xc의 def.x에서 물려받던 값입니다."
    );
}

#[test]
fn filter_matches_inherited_row_by_full_path() {
    let (_tmp, session) = open();
    let rows = rows_of(
        &session,
        "markersAliveExtended.xc",
        &TreeState::default(),
        Some("damageText.enabled"),
    );
    assert!(matches!(
        find(&rows, &p("ally.damageText.enabled")).kind,
        RowKind::Inherited { .. }
    ));
}

#[test]
fn filter_by_parent_name_shows_inherited_children() {
    let (_tmp, session) = open();
    let rows = rows_of(
        &session,
        "markersAliveExtended.xc",
        &TreeState::default(),
        Some("damageText"),
    );
    assert!(matches!(
        find(&rows, &p("ally.damageText.enabled")).kind,
        RowKind::Inherited { .. }
    ));
}

#[test]
fn saved_direct_key_uses_ref_source_help() {
    let (_tmp, mut session) = open();
    let file = "minimapLines.xc";
    let parent = p("lines.vehicle").child(Seg::Index(0));
    let path = parent.child(Seg::Key("inmeters".into()));
    let mut state = TreeState::default();
    state.reveal(&path);
    let before = rows_of(&session, file, &state, None);
    let inherited = find(&before, &path);
    assert!(matches!(inherited.kind, RowKind::Inherited { .. }));
    assert!(inherited.help.is_some());

    session
        .override_inherited(file, &parent, "inmeters")
        .unwrap();
    assert!(matches!(
        session.save().results.as_slice(),
        [(_, xvm_session::FileSaveResult::Saved)]
    ));
    let after = rows_of(&session, file, &state, None);
    let saved = find(&after, &path);
    assert!(matches!(saved.kind, RowKind::Editable { dirty: false, .. }));
    assert_eq!(saved.help, inherited.help);
}

#[test]
fn own_help_wins_over_ref_source_help() {
    let (_tmp, session) = open();
    for (file, path, expected) in [
        (
            "minimapLines.xc",
            p("lines.vehicle")
                .child(Seg::Index(0))
                .child(Seg::Key("from".into())),
            "차량에서 선분 시작점까지의 거리를 지정합니다.",
        ),
        (
            "battleLabelsTemplates.xc",
            p("def.hitLogBackground.format"),
            "준 피해 기록의 배경 서식을 지정합니다.",
        ),
    ] {
        let mut state = TreeState::default();
        state.reveal(&path);
        let rows = rows_of(&session, file, &state, None);
        assert_eq!(find(&rows, &path).help.as_deref(), Some(expected));
    }
}

#[test]
fn overridden_row_keeps_source_location() {
    let (_tmp, mut session) = open();
    let file = "battleLabelsTemplates.xc";
    let parent = p("def.hitLogBackground");
    let path = p("def.hitLogBackground.width");
    let mut state = TreeState::default();
    state.reveal(&path);
    let before = rows_of(&session, file, &state, None);
    let RowKind::Inherited { source, .. } = &find(&before, &path).kind else {
        panic!("상속 행이 아닙니다");
    };

    session.override_inherited(file, &parent, "width").unwrap();
    let after = rows_of(&session, file, &state, None);
    assert!(matches!(
        &find(&after, &path).kind,
        RowKind::Editable { overridden: Some(location), .. } if location == source
    ));
}

#[test]
fn help_from_file_path_layer() {
    let (_tmp, s) = open();
    let mut state = TreeState::default();
    state.toggle(&p("hitLog"));
    let rows = rows_of(&s, "hitLog.xc", &state, None);
    assert_eq!(
        find(&rows, &p("hitLog.showSelfDamage")).help.as_deref(),
        Some("내 전차가 스스로 입힌 피해를 기록에 표시합니다.")
    );
}

#[test]
fn help_from_glossary_layer() {
    let (_tmp, s) = open();
    let file = "battleLabelsTemplates.xc";
    let mut state = TreeState::default();
    let path = p("def.hitLogBody.x");
    state.reveal(&path);
    let rows = rows_of(&s, file, &state, None);
    assert_eq!(
        find(&rows, &path).help.as_deref(),
        Some("가로 위치를 지정합니다.")
    );
}

#[test]
fn comment_kept_separately() {
    let (_tmp, s) = open();
    let mut state = TreeState::default();
    state.toggle(&p("hitLog"));
    let rows = rows_of(&s, "hitLog.xc", &state, None);
    let row = find(&rows, &p("hitLog.showSelfDamage"));
    assert!(row.help.is_some());
    assert_eq!(
        row.description.as_deref(),
        Some("true - show damage by oneself.\ntrue - отображать урон по себе.")
    );
}

#[test]
fn inherited_row_help_uses_source() {
    let (_tmp, s) = open();
    let file = "battleLabelsTemplates.xc";
    let path = p("def.hitLogBackground.width");
    let mut state = TreeState::default();
    state.reveal(&path);
    let desc = Descriptions::from_toml(
        Lang::Ko,
        r#"
            [[file]]
            name = "battleLabelsTemplates.xc"
            [[file.entry]]
            path = ["def", "hitLogBody", "width"]
            text = "원본 너비 설명"
            [[file.entry]]
            path = ["def", "hitLogBackground", "width"]
            text = "상속 위치의 너비 설명"
        "#,
        "",
        "",
    );
    let FileView::Rows(rows) = rows(&s, file, &state, Some("원본 너비"), &desc) else {
        panic!("expected rows");
    };
    let row = find(&rows, &path);
    let RowKind::Inherited { source, .. } = &row.kind else {
        panic!("expected inherited row");
    };
    assert_eq!(source.path, p("def.hitLogBody.width"));
    assert_eq!(row.help.as_deref(), Some("원본 너비 설명"));
}

#[test]
fn filter_matches_inherited_source_comment() {
    let (_tmp, s) = open_with(|xvm| {
        let profile = xvm.join("default");
        fs::write(
            profile.join("source.xc"),
            "{\n  // Original source comment\n  \"setting\": true\n}",
        )
        .unwrap();
        fs::write(
            profile.join("target.xc"),
            r#"{"group": {"$ref": {"file": "source.xc", "path": "."}}}"#,
        )
        .unwrap();
    });
    let path = p("group.setting");
    let state = TreeState::default();
    let by_key = rows_of(&s, "target.xc", &state, Some("setting"));
    let inherited = find(&by_key, &path);
    assert_eq!(
        inherited.description.as_deref(),
        Some("Original source comment")
    );

    let filtered = rows_of(&s, "target.xc", &state, Some("SOURCE COMMENT"));
    assert!(matches!(
        find(&filtered, &path).kind,
        RowKind::Inherited { .. }
    ));
}

#[test]
fn filter_matches_help_text() {
    let (_tmp, s) = open();
    let rows = rows_of(
        &s,
        "hitLog.xc",
        &TreeState::default(),
        Some("스스로 입힌 피해"),
    );
    assert_eq!(
        rows.iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["hitLog", "showSelfDamage"]
    );
}

#[test]
fn root_children_are_depth_zero_and_collapsed() {
    let (_tmp, s) = open();
    let r = rows_of(&s, "hangar.xc", &TreeState::default(), None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].label, "hangar");
    assert_eq!(r[0].depth, 0);
    assert!(matches!(
        r[0].kind,
        RowKind::Object { expanded: false, len } if len > 0
    ));
}

#[test]
fn hangar_bool_row_is_editable_with_description() {
    let (_tmp, s) = open();
    let mut st = TreeState::default();
    st.toggle(&p("hangar"));
    let r = rows_of(&s, "hangar.xc", &st, None);
    assert!(matches!(r[0].kind, RowKind::Object { expanded: true, .. }));
    let row = r
        .iter()
        .find(|r| r.label == "showBuyPremiumButton")
        .unwrap();
    assert_eq!(row.path, p("hangar.showBuyPremiumButton"));
    assert_eq!(row.depth, 1);
    assert_eq!(
        row.kind,
        RowKind::Editable {
            ty: ValueType::Bool,
            text: "true".to_string(),
            dirty: false,
            detached_from: None,
            overridden: None,
        }
    );
    assert!(row.description.is_some());
    // 펼친 hangar 아래에는 직속 자식만 나온다(손자 객체는 접혀 있다).
    let doc = s
        .files()
        .find(|f| f.name == "hangar.xc")
        .unwrap()
        .doc
        .as_ref()
        .unwrap();
    let hangar_children = match &doc.get(&p("hangar")).unwrap().value {
        Value::Object(ms) => ms.len(),
        _ => unreachable!(),
    };
    assert_eq!(r.len(), 1 + hangar_children);
}

#[test]
fn pending_edit_marks_row_dirty() {
    let (_tmp, mut s) = open();
    s.set_value(
        "hangar.xc",
        &p("hangar.showBuyPremiumButton"),
        NewValue::Bool(false),
    )
    .unwrap();
    let mut st = TreeState::default();
    st.toggle(&p("hangar"));
    let r = rows_of(&s, "hangar.xc", &st, None);
    let row = find(&r, &p("hangar.showBuyPremiumButton"));
    assert_eq!(
        row.kind,
        RowKind::Editable {
            ty: ValueType::Bool,
            text: "false".to_string(),
            dirty: true,
            detached_from: None,
            overridden: None,
        }
    );
}

#[test]
fn xvm_root_macro_row_previews_target() {
    let (_tmp, s) = open();
    let r = rows_of(&s, "@xvm.xc", &TreeState::default(), None);
    let row = find(&r, &p("hangar"));
    assert_eq!(row.depth, 0);
    assert_eq!(row.usages, 0);
    match &row.kind {
        RowKind::Macro {
            target,
            preview,
            error,
            ..
        } => {
            assert_eq!(
                target,
                &Some(Location {
                    file: "hangar.xc".to_string(),
                    path: p("hangar")
                })
            );
            assert!(preview.starts_with("{…}"), "{preview}");
            assert!(preview.ends_with('개'), "{preview}");
            assert_eq!(error, &None);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn macro_row_detachable_only_for_scalar_targets() {
    let (_tmp, s) = open_with(|root| {
        fs::write(
            root.join("default/extra.xc"),
            r#"{ "missing": ${"doesNotExist"}, "null": null, "nullMacro": ${"null"} }"#,
        )
        .unwrap();
        fs::write(
            root.join("default/rootMacro.xc"),
            r#"${"colors.xc":"def.en"}"#,
        )
        .unwrap();
    });
    let color = p("colors.system.enemy_alive");
    let mut state = TreeState::default();
    state.reveal(&color);
    assert!(matches!(
        find(&rows_of(&s, "colors.xc", &state, None), &color).kind,
        RowKind::Macro {
            detachable: true,
            ..
        },
    ));
    for (file, path) in [
        ("@xvm.xc", p("hangar")),
        ("extra.xc", p("missing")),
        ("extra.xc", p("nullMacro")),
    ] {
        let rows = rows_of(&s, file, &TreeState::default(), None);
        assert!(
            matches!(
                find(&rows, &path).kind,
                RowKind::Macro {
                    detachable: false,
                    ..
                }
            ),
            "{file}:{path}"
        );
    }
    let root = rows_of(&s, "rootMacro.xc", &TreeState::default(), None);
    assert!(root.iter().all(|row| !matches!(
        row.kind,
        RowKind::Macro {
            detachable: true,
            ..
        }
    )));
}

#[test]
fn inherited_preview_uses_pending_source_value() {
    let (_tmp, mut s) = open();
    let file = "battleLabelsTemplates.xc";
    let path = p("def.hitLogBackground.width");
    let mut st = TreeState::default();
    st.reveal(&path);
    s.set_value(
        file,
        &p("def.hitLogBody.width"),
        NewValue::Number("480".into()),
    )
    .unwrap();

    let visible = rows_of(&s, file, &st, None);
    let filtered = rows_of(&s, file, &TreeState::default(), Some("480"));
    for rows in [visible, filtered] {
        assert!(matches!(
            &find(&rows, &path).kind,
            RowKind::Inherited { preview, .. } if preview == "480"
        ));
    }
}

#[test]
fn macro_preview_uses_pending_value() {
    let (_tmp, mut s) = open_with(|xvm| {
        fs::write(
            xvm.join("default/link.xc"),
            r#"{"alias": ${"hangar.xc":"hangar.showBuyPremiumButton"}}"#,
        )
        .unwrap();
    });
    s.set_value(
        "hangar.xc",
        &p("hangar.showBuyPremiumButton"),
        NewValue::Bool(false),
    )
    .unwrap();

    let rows = rows_of(&s, "link.xc", &TreeState::default(), None);
    assert!(matches!(
        &find(&rows, &p("alias")).kind,
        RowKind::Macro { preview, .. } if preview == "false"
    ));
}

#[test]
fn macro_preview_stops_at_detached_intermediate() {
    let file = "chain.xc";
    let (_tmp, mut session) = open_with(|xvm| {
        fs::write(
            xvm.join("default").join(file),
            r#"{"a": ${"b"}, "b": ${"c"}, "c": "original"}"#,
        )
        .unwrap();
    });
    let a = p("a");
    let b = p("b");
    session.detach_macro(file, &b).unwrap();
    session
        .set_value(file, &b, NewValue::Text("edited".into()))
        .unwrap();

    let macro_kind = |session: &Session| {
        let visible = rows_of(session, file, &TreeState::default(), None);
        find(&visible, &a).kind.clone()
    };
    let before = macro_kind(&session);
    assert!(matches!(
        &session.save().results[..],
        [(_, xvm_session::FileSaveResult::Saved)]
    ));
    assert_eq!(before, macro_kind(&session));
    assert!(matches!(
        before,
        RowKind::Macro { preview, target: Some(target), .. }
            if preview == r#""edited""# && target.path == b
    ));
}

#[test]
fn inherited_preview_uses_display_rules() {
    let file = "inherited.xc";
    let (_tmp, session) = open_with(|xvm| {
        fs::write(
            xvm.join("default").join(file),
            r#"{"base": {"text": "a\nb", "single": "  a  "}, "child": {"$ref": {"path": "base"}}}"#,
        )
        .unwrap();
    });
    let mut state = TreeState::default();
    state.reveal(&p("child.text"));
    let visible = rows_of(&session, file, &state, None);
    for (path, expected) in [("child.text", "a…"), ("child.single", "  a  ")] {
        assert!(matches!(
            &find(&visible, &p(path)).kind,
            RowKind::Inherited { preview, .. } if preview == expected
        ));
    }
}

/// `def.hitLogBackground`는 `enabled`, `$ref`, `format`만 로컬에 두고
/// `$ref: def.hitLogBody`에서 나머지 키를 상속한다.
#[test]
fn ref_object_shows_ref_source_and_inherited_rows() {
    let (_tmp, s) = open();
    let obj = p("def.hitLogBackground");
    let mut st = TreeState::default();
    st.reveal(&obj);
    st.toggle(&obj);
    let r = rows_of(&s, "battleLabelsTemplates.xc", &st, None);
    let obj_row = find(&r, &obj);
    assert_eq!(obj_row.depth, 1);
    assert!(matches!(
        obj_row.kind,
        RowKind::Object {
            expanded: true,
            len: 3
        }
    ));

    let children: Vec<&Row> = r
        .iter()
        .filter(|row| obj.is_prefix_of(&row.path) && row.path != obj)
        .collect();
    assert!(children.iter().all(|c| c.depth == obj_row.depth + 1));

    let labels: Vec<&str> = children.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "enabled",
            "$ref",
            "format",
            "updateEvent",
            "x",
            "y",
            "width",
            "height",
            "layer",
            "textFormat",
            "mouseEvents"
        ]
    );

    let refs: Vec<_> = children
        .iter()
        .filter(|c| matches!(c.kind, RowKind::RefSource { .. }))
        .collect();
    assert_eq!(refs.len(), 1);
    assert_eq!(
        refs[0].kind,
        RowKind::RefSource {
            file: None,
            path: "def.hitLogBody".to_string()
        }
    );

    let inherited: Vec<_> = children
        .iter()
        .filter(|c| matches!(c.kind, RowKind::Inherited { .. }))
        .collect();
    assert_eq!(inherited.len(), 8);
    assert!(inherited.iter().all(|c| c.usages == 0));
    let width = inherited.iter().find(|c| c.label == "width").unwrap();
    assert_eq!(width.path, obj.child(Seg::Key("width".into())));
    assert_eq!(
        width.kind,
        RowKind::Inherited {
            source: Location {
                file: "battleLabelsTemplates.xc".to_string(),
                path: p("def.hitLogBody.width"),
            },
            preview: "400".to_string(),
            overridable: true,
        }
    );
    let tf = inherited.iter().find(|c| c.label == "textFormat").unwrap();
    assert!(matches!(&tf.kind, RowKind::Inherited { preview, .. } if preview == "{…} 2개"));
}

#[test]
fn parse_failed_file_view() {
    let (_tmp, s) = open_with(|xvm| {
        fs::copy(
            fixtures().join("synthetic/parse_fail_truncated.xc"),
            xvm.join("default/parse_fail_truncated.xc"),
        )
        .unwrap();
    });
    let desc = Descriptions::get(Lang::Ko);
    match rows(
        &s,
        "parse_fail_truncated.xc",
        &TreeState::default(),
        None,
        desc,
    ) {
        FileView::ParseFailed { message } => {
            assert!(message.contains("parse_fail_truncated.xc"), "{message}");
            assert!(message.contains("행"), "{message}");
            assert!(
                message.contains(Catalog::get(Lang::Ko).ui("untouched")),
                "{message}"
            );
        }
        other => panic!("{other:?}"),
    }
    // 로드되지 않은 파일은 빈 행 목록이다.
    assert_eq!(
        rows(&s, "nope.xc", &TreeState::default(), None, desc),
        FileView::Rows(Vec::new())
    );
}

#[test]
fn filter_keeps_match_and_ancestors_only() {
    let (_tmp, s) = open();
    // 상태와 상관없이 조상은 펼친다.
    let r = rows_of(
        &s,
        "hangar.xc",
        &TreeState::default(),
        Some("showBuyPremium"),
    );
    let labels: Vec<_> = r.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, ["hangar", "showBuyPremiumButton"]);
    assert!(matches!(r[0].kind, RowKind::Object { expanded: true, .. }));
    // 대소문자는 search와 같이 무시한다.
    let r2 = rows_of(
        &s,
        "hangar.xc",
        &TreeState::default(),
        Some("SHOWBUYPREMIUM"),
    );
    assert_eq!(r2, r);
    // 빈 필터는 필터가 없는 것과 같다.
    let r3 = rows_of(&s, "hangar.xc", &TreeState::default(), Some(""));
    assert_eq!(r3, rows_of(&s, "hangar.xc", &TreeState::default(), None));
}

#[test]
fn filter_shows_inherited_children_of_matching_expanded_container() {
    let (_tmp, s) = open();
    let obj = p("def.hitLogBackground");
    let mut st = TreeState::default();
    st.reveal(&obj);
    st.toggle(&obj);
    let r = rows_of(
        &s,
        "battleLabelsTemplates.xc",
        &st,
        Some("Background of the log of applied damage."),
    );
    assert!(r.iter().any(|row| row.path == obj));
    assert!(
        r.iter()
            .any(|row| matches!(row.kind, RowKind::Inherited { .. }))
    );
}

#[test]
fn filter_matches_inherited_key_and_preview() {
    let (_tmp, s) = open();
    let file = "battleLabelsTemplates.xc";
    let path = p("def.hitLogBackground.updateEvent");
    for query in ["UPDATEEVENT", "on_hit_log"] {
        let rows = rows_of(&s, file, &TreeState::default(), Some(query));
        assert!(matches!(find(&rows, &path).kind, RowKind::Inherited { .. }));
    }
}

#[test]
fn filter_matches_display_value_without_token_quotes() {
    let (_tmp, s) = open_with(|xvm| {
        fs::write(
            xvm.join("default/quotes.xc"),
            r#"{"plain":"normal","quoted":"a\"b"}"#,
        )
        .unwrap();
    });
    let rows = rows_of(&s, "quotes.xc", &TreeState::default(), Some("\""));
    assert_eq!(
        rows.iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["quoted"]
    );
}

#[test]
fn filter_finds_folded_ref_fields() {
    let (_tmp, s) = open();
    let rows = rows_of(
        &s,
        "battleLabelsTemplates.xc",
        &TreeState::default(),
        Some("def.hitLogBackground.$ref.path"),
    );
    assert_eq!(
        rows.iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["def", "hitLogBackground", "$ref"]
    );
}

#[test]
fn array_elements_are_labeled_by_index() {
    let (_tmp, s) = open();
    // 비어 있지 않은 배열 하나를 찾아 펼친다.
    let (name, path, len) = s
        .files()
        .find_map(|f| {
            let doc = f.doc.as_ref().ok()?;
            doc.walk()
                .into_iter()
                .find_map(|(path, node)| match &node.value {
                    Value::Array(items) if !items.is_empty() && !path.0.is_empty() => {
                        Some((f.name.clone(), path, items.len()))
                    }
                    _ => None,
                })
        })
        .unwrap();
    let mut st = TreeState::default();
    st.reveal(&path);
    st.toggle(&path);
    let r = rows_of(&s, &name, &st, None);
    let arr = find(&r, &path);
    assert_eq!(
        arr.kind,
        RowKind::Array {
            expanded: true,
            len
        }
    );
    let first = find(&r, &path.child(Seg::Index(0)));
    assert_eq!(first.label, "[0]");
    assert_eq!(first.depth, arr.depth + 1);
}

/// 모든 파일의 모든 컨테이너를 펼치면 루트를 뺀 모든 노드가 행으로 나온다(상속 행은 그 밖에 더해진다).
#[test]
fn fully_expanded_files_show_every_node() {
    let (_tmp, s) = open();
    let start = std::time::Instant::now();
    for f in s.files() {
        let doc = f.doc.as_ref().unwrap();
        let mut st = TreeState::default();
        let walk = doc.walk();
        for (path, node) in &walk {
            if matches!(node.value, Value::Object(_) | Value::Array(_)) && !path.0.is_empty() {
                st.toggle(path);
            }
        }
        let r = rows_of(&s, &f.name, &st, None);
        // `$ref` 객체의 하위 필드(`file`, `path`)는 RefSource 한 행으로 접힌다.
        let hidden = walk
            .iter()
            .filter(|(p, _)| {
                p.0.iter()
                    .rev()
                    .skip(1)
                    .any(|seg| matches!(seg, Seg::Key(k) if k == "$ref"))
            })
            .count();
        let local = r
            .iter()
            .filter(|row| !matches!(row.kind, RowKind::Inherited { .. }))
            .count();
        assert_eq!(local, walk.len() - 1 - hidden, "{}", f.name);
    }
    eprintln!("fully expanded all files in {:?}", start.elapsed());
}

const REVERT_FILE: &str = "revert.xc";

fn open_revert() -> (TempDir, Session) {
    open_with(|xvm| {
        fs::write(
            xvm.join("default").join(REVERT_FILE),
            r#"{"base":{"k":1,"j":2},"child":{"$ref":{"path":"base"},"k":5,"local":7}}"#,
        )
        .unwrap();
    })
}

#[test]
fn revert_button_only_on_overridden_local_key() {
    let (_tmp, session) = open_revert();
    let mut state = TreeState::default();
    state.toggle(&p("child"));
    let rows = rows_of(&session, REVERT_FILE, &state, None);
    assert_eq!(
        rows.iter()
            .filter(|row| row.revertible)
            .map(|row| &row.path)
            .collect::<Vec<_>>(),
        [&p("child.k")]
    );
}

#[test]
fn reverted_row_shows_inherited_once() {
    let (_tmp, mut session) = open_revert();
    let mut state = TreeState::default();
    state.toggle(&p("child"));
    session
        .revert_override(REVERT_FILE, &p("child"), "k")
        .unwrap();

    let path = p("child.k");
    let rows = rows_of(&session, REVERT_FILE, &state, None);
    let mut matching = rows.iter().enumerate().filter(|(_, row)| row.path == path);
    let (position, row) = matching.next().unwrap();
    assert!(matching.next().is_none());
    let RowKind::Inherited {
        preview,
        source,
        overridable: false,
    } = &row.kind
    else {
        panic!("상속 행이 아닙니다");
    };
    assert!(row.reverted);
    assert_eq!(preview, "1");
    assert_eq!(
        xvm_app::messages::reverted_pending(Catalog::get(Lang::Ko), source),
        "상속으로 되돌림(저장 전) · revert.xc의 base.k에서 물려받습니다."
    );
    assert!(session.save().all_saved());
    let saved = rows_of(&session, REVERT_FILE, &state, None);
    assert_eq!(saved[position].path, path);
    assert!(!saved[position].reverted);
}

fn open_preview_chain() -> (TempDir, Session, TreeState) {
    let (tmp, mut session) = open_with(|xvm| {
        fs::write(
            xvm.join("default").join(REVERT_FILE),
            r#"{"w":{"first":0,"value":1},"x":{"$ref":{"path":"w"}},"y":{"$ref":{"path":"x"}}}"#,
        )
        .unwrap();
    });
    session
        .override_inherited(REVERT_FILE, &p("x"), "value")
        .unwrap();
    session
        .set_value(REVERT_FILE, &p("x.value"), NewValue::Number("2".into()))
        .unwrap();
    let mut state = TreeState::default();
    state.toggle(&p("y"));
    (tmp, session, state)
}

#[test]
fn overridden_row_source_uses_preview_chain() {
    let (_tmp, mut session, state) = open_preview_chain();
    session
        .override_inherited(REVERT_FILE, &p("y"), "value")
        .unwrap();
    let rows = rows_of(&session, REVERT_FILE, &state, None);
    assert!(matches!(
        &find(&rows, &p("y.value")).kind,
        RowKind::Editable { overridden: Some(source), text, .. }
            if source.path == p("x.value") && text == "2"
    ));
}

#[test]
fn inherited_order_matches_after_save() {
    let (_tmp, mut session, state) = open_preview_chain();
    let paths = |session: &Session| {
        rows_of(session, REVERT_FILE, &state, None)
            .into_iter()
            .filter(|row| matches!(row.kind, RowKind::Inherited { .. }))
            .map(|row| row.path)
            .collect::<Vec<_>>()
    };
    let before = paths(&session);
    assert!(session.save().all_saved());
    assert_eq!(paths(&session), before);
    assert_eq!(before, [p("y.first"), p("y.value")]);
}

const ARRAY_FILE: &str = "array.xc";

fn open_array() -> (TempDir, Session, TreeState) {
    let (tmp, session) = open_with(|xvm| {
        fs::write(
            xvm.join("default").join(ARRAY_FILE),
            r#"{"a": [1, {"k": 2}, [3]], "b": 4}"#,
        )
        .unwrap();
    });
    let mut state = TreeState::default();
    state.toggle(&p("a"));
    (tmp, session, state)
}

#[test]
fn element_rows_have_duplicate_and_remove() {
    let (_tmp, session, state) = open_array();
    let rows = rows_of(&session, ARRAY_FILE, &state, None);
    assert_eq!(
        rows.iter()
            .filter(|row| row.element_editable)
            .map(|row| row.path.to_string())
            .collect::<Vec<_>>(),
        ["a[0]", "a[1]", "a[2]"]
    );
}

#[test]
fn pending_array_rows_are_read_only_preview() {
    let (_tmp, mut session, state) = open_array();
    let before = rows_of(&session, ARRAY_FILE, &state, None);
    session.duplicate_element(ARRAY_FILE, &p("a"), 0).unwrap();
    let after = rows_of(&session, ARRAY_FILE, &state, None);
    assert_eq!(after.len(), before.len() + 1);
    assert!(find(&after, &p("a")).array_pending);
    assert_eq!(
        Catalog::get(Lang::Ko).ui("array_pending"),
        "배열 구조 변경(저장 전) · 저장한 뒤 항목 값을 편집할 수 있습니다."
    );
    let item = p("a").child(xc_core::Seg::Index(1));
    assert!(matches!(&find(&after, &item).kind, RowKind::ReadOnly { text, .. } if text == "1"));
    assert!(!after.iter().any(|row| row.element_editable));
}

fn open_keys() -> (TempDir, Session) {
    open_with(|xvm| {
        fs::create_dir(xvm.join("mine")).unwrap();
        fs::write(xvm.join("xvm.xc"), r#"${"mine/@xvm.xc":"."}"#).unwrap();
        fs::write(xvm.join("default/keys.xc"), r#"{"o":{"b":{"x":2}}}"#).unwrap();
        fs::write(xvm.join("mine/keys.xc"), r#"{"base":{"inherited":4},"o":{"a":1},"other":{"$ref":{"path":"base"},"inherited":3},"useMacro":${"base.inherited"}}"#).unwrap();
    })
}

fn key_rows(session: &Session) -> Vec<Row> {
    let catalog = Descriptions::from_toml(
        Lang::Ko,
        r#"
        [[file]]
        name = "keys.xc"
        [[file.entry]]
        path = ["o", "b"]
        text = "기본 값"
        "#,
        "",
        "",
    );
    let mut tree = TreeState::default();
    tree.expand_all(session, "keys.xc");
    let FileView::Rows(rows) = rows(session, "keys.xc", &tree, None, &catalog) else {
        panic!("키 행을 만들지 못했습니다");
    };
    rows
}

#[test]
fn object_row_has_add_key_only_when_addable() {
    let (_tmp, mut session) = open_keys();
    let rows = key_rows(&session);
    assert!(find(&rows, &p("o")).key_addable);
    assert!(!find(&rows, &p("other")).key_addable);
    session.add_key("keys.xc", &p("o"), "b").unwrap();
    assert!(!find(&key_rows(&session), &p("o")).key_addable);
}

#[test]
fn local_row_has_remove_key() {
    let (_tmp, session) = open_keys();
    let rows = key_rows(&session);
    assert!(find(&rows, &p("o.a")).key_removable);
    assert!(find(&rows, &p("base")).key_removable);
    assert!(find(&rows, &p("base.inherited")).key_removable);
    assert!(!find(&rows, &p("other.inherited")).key_removable);
    assert!(!find(&rows, &p("other.$ref")).key_removable);
}

#[test]
fn added_and_removed_rows_show_pending_text() {
    let (_tmp, mut session) = open_keys();
    session.add_key("keys.xc", &p("o"), "b").unwrap();
    session
        .remove_key("keys.xc", &NodePath::default(), "other")
        .unwrap();
    let rows = key_rows(&session);
    for (path, expected) in [
        ("o.b", "추가함(저장 전) · 기본 프로필의 값입니다."),
        (
            "other",
            "삭제함(저장 전) · 저장하면 이 키가 파일에서 사라집니다.",
        ),
    ] {
        let row = find(&rows, &p(path));
        assert_eq!(row.key_pending_text(Catalog::get(Lang::Ko)), Some(expected));
        assert!(matches!(row.kind, RowKind::ReadOnly { .. }));
    }
}
