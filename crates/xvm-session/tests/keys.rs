#![allow(clippy::unwrap_used)]

use std::fs;
use tempfile::TempDir;
use xc_core::{NewValue, NodePath};
use xvm_session::Session;
use xvm_store::{BackupStore, XvmRoot};

const FILE: &str = "keys.xc";
const DEFAULT: &str =
    "{\n  \"o\": {\n    \"a\": 1,\n    \"b\": { \"x\": 2 },\n    \"c\": 3\n  }\n}";
const MINE: &str = "{\n  \"o\": {\n    \"a\": 1 // c\n  }\n}";

fn p(path: &str) -> NodePath {
    NodePath::from_dotted(path)
}

fn open(profile: &str, default: &str, mine: &str) -> (TempDir, Session) {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("xvm");
    for (name, text) in [("default", default), ("mine", mine)] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join(FILE), text).unwrap();
    }
    fs::write(
        root.join("xvm.xc"),
        format!(r#"${{"{profile}/@xvm.xc":"."}}"#),
    )
    .unwrap();
    let session = Session::open(
        XvmRoot::open(&root).unwrap(),
        BackupStore::new(tmp.path().join("backup")),
    )
    .unwrap();
    (tmp, session)
}

fn addable(session: &Session) -> Vec<String> {
    session.addable_keys(FILE, &p("o"), &["a".into(), "b".into(), "c".into()])
}

#[test]
fn addable_keys_lists_missing_catalog_keys() {
    let (_tmp, session) = open("mine", DEFAULT, MINE);
    assert_eq!(addable(&session), ["b", "c"]);
    let (_tmp, session) = open(
        "mine",
        DEFAULT,
        r#"{"base":{"b":2},"o":{"$ref":{"path":"base"},"a":1}}"#,
    );
    assert_eq!(addable(&session), ["c"]);
}

#[test]
fn addable_keys_skip_macro_values() {
    let (_tmp, session) = open(
        "mine",
        r#"{"o":{"b":2,"c":${"x"},"nested":{"list":[{"$ref":{"path":"x"}}]}}}"#,
        MINE,
    );
    assert_eq!(
        session.addable_keys(FILE, &p("o"), &["b".into(), "c".into(), "nested".into()]),
        ["b"]
    );
}

#[test]
fn addable_keys_empty_on_default_profile() {
    let (_tmp, session) = open("default", DEFAULT, MINE);
    assert!(addable(&session).is_empty());
}

#[test]
fn add_key_previews_and_saves() {
    let (tmp, mut session) = open("mine", DEFAULT, MINE);
    session.add_key(FILE, &p("o"), "b").unwrap();
    assert!(session.is_added(FILE, &p("o.b")));
    let doc = &session.preview_workspace().docs[FILE];
    assert_eq!(doc.text(doc.get(&p("o.b")).unwrap().span), r#"{ "x": 2 }"#);
    assert!(
        session
            .set_value(FILE, &p("o.b.x"), NewValue::Number("4".into()))
            .is_err()
    );
    assert_eq!(session.diff_preview()[0].changes[0].old_text, "");
    assert!(session.save().all_saved());
    assert_eq!(
        fs::read(tmp.path().join("xvm/mine").join(FILE)).unwrap(),
        b"{\n  \"o\": {\n    \"a\": 1, // c\n    \"b\": { \"x\": 2 }\n  }\n}"
    );
    assert_eq!(
        fs::read(tmp.path().join("xvm/default").join(FILE)).unwrap(),
        DEFAULT.as_bytes()
    );
}

#[test]
fn add_two_keys_keeps_order() {
    let (tmp, mut session) = open("mine", DEFAULT, MINE);
    session.add_key(FILE, &p("o"), "c").unwrap();
    session.add_key(FILE, &p("o"), "b").unwrap();
    assert!(session.save().all_saved());
    assert_eq!(
        fs::read(tmp.path().join("xvm/mine").join(FILE)).unwrap(),
        b"{\n  \"o\": {\n    \"a\": 1, // c\n    \"c\": 3,\n    \"b\": { \"x\": 2 }\n  }\n}"
    );
}

#[test]
fn remove_key_previews_and_saves() {
    let (tmp, mut session) = open("mine", DEFAULT, r#"{"o":{"a":1,"b":2}}"#);
    session.remove_key(FILE, &p("o"), "b").unwrap();
    assert!(session.is_removed(FILE, &p("o.b")));
    assert!(
        session.preview_workspace().docs[FILE]
            .get(&p("o.b"))
            .is_none()
    );
    let diff = session.diff_preview();
    assert_eq!(diff[0].changes[0].old_text, "2");
    assert_eq!(diff[0].changes[0].new_text, "");
    assert!(session.save().all_saved());
    assert_eq!(
        fs::read(tmp.path().join("xvm/mine").join(FILE)).unwrap(),
        br#"{"o":{"a":1}}"#
    );
}

#[test]
fn key_edit_undo_redo() {
    let (_tmp, mut session) = open("mine", DEFAULT, MINE);
    session.add_key(FILE, &p("o"), "b").unwrap();
    assert!(session.undo());
    assert!(!session.is_added(FILE, &p("o.b")));
    assert!(session.redo());
    assert!(session.is_added(FILE, &p("o.b")));
    assert!(session.undo());
    session.remove_key(FILE, &p("o"), "a").unwrap();
    assert!(session.undo());
    assert!(!session.is_removed(FILE, &p("o.a")));
    assert!(session.redo());
    assert!(session.is_removed(FILE, &p("o.a")));
}

#[test]
fn remove_key_rejected_when_referenced() {
    let (_tmp, mut session) = open("mine", DEFAULT, r#"{"o":{"a":{"x":1}},"macro":${"o.a.x"}}"#);
    assert!(session.remove_key(FILE, &p("o"), "a").is_err());
    assert_eq!(session.pending_count(), 0);
}

#[test]
fn remove_key_rejected_for_overridden_and_ref() {
    let (_tmp, mut session) = open(
        "mine",
        DEFAULT,
        r#"{"base":{"a":2},"o":{"$ref":{"path":"base"},"a":1}}"#,
    );
    assert!(session.remove_key(FILE, &p("o"), "a").is_err());
    assert!(session.remove_key(FILE, &p("o"), "$ref").is_err());
    session.revert_override(FILE, &p("o"), "a").unwrap();
    assert!(session.is_reverted(FILE, &p("o.a")));
    assert!(!session.is_removed(FILE, &p("o.a")));
}

#[test]
fn add_and_remove_same_object_rejected() {
    let (_tmp, mut session) = open("mine", DEFAULT, MINE);
    session.add_key(FILE, &p("o"), "b").unwrap();
    assert!(session.remove_key(FILE, &p("o"), "a").is_err());
    assert!(session.undo());
    session.remove_key(FILE, &p("o"), "a").unwrap();
    assert!(session.add_key(FILE, &p("o"), "b").is_err());
}

#[test]
fn remove_key_rejects_macro_chain_intermediate() {
    let (_tmp, mut session) = open(
        "mine",
        DEFAULT,
        r#"{"o":{"alias":${"value"}},"value":1,"use":${"o.alias"}}"#,
    );
    assert!(session.remove_key(FILE, &p("o"), "alias").is_err());
}

#[test]
fn append_and_override_can_share_the_last_ref() {
    let (_tmp, mut session) = open(
        "mine",
        DEFAULT,
        "{\n  \"base\": {\"a\":1},\n  \"o\": {\n    \"$ref\": {\"path\":\"base\"}, // c\n  }\n}",
    );
    session.add_key(FILE, &p("o"), "b").unwrap();
    session.override_inherited(FILE, &p("o"), "a").unwrap();
    let doc = &session.preview_workspace().docs[FILE];
    assert!(doc.get(&p("o.a")).is_some());
    assert!(doc.get(&p("o.b")).is_some());
    assert!(session.save().all_saved());
}

#[test]
fn remove_key_preserves_reference_when_detach_save_conflicts() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("xvm");
    fs::create_dir_all(root.join("mine")).unwrap();
    fs::write(root.join("xvm.xc"), r#"${"mine/@xvm.xc":"."}"#).unwrap();
    fs::write(root.join("mine/keys.xc"), r#"{"o":{"a":1}}"#).unwrap();
    let alias = root.join("mine/ref.xc");
    fs::write(&alias, r#"{"use":${"keys.xc":"o.a"}}"#).unwrap();
    let mut session = Session::open(
        XvmRoot::open(&root).unwrap(),
        BackupStore::new(tmp.path().join("backup")),
    )
    .unwrap();
    session.detach_macro("ref.xc", &p("use")).unwrap();
    session.remove_key(FILE, &p("o"), "a").unwrap();
    fs::write(&alias, r#"{"use":${"keys.xc":"o.a"}} // 다른 편집"#).unwrap();
    assert!(!session.save().all_saved());
    assert_eq!(
        fs::read_to_string(root.join("mine/keys.xc")).unwrap(),
        r#"{"o":{"a":1}}"#
    );
}

#[test]
fn default_value_is_cached_per_session() {
    let (tmp, mut session) = open("mine", DEFAULT, MINE);
    assert_eq!(addable(&session), ["b", "c"]);
    fs::write(
        tmp.path().join("xvm/default").join(FILE),
        DEFAULT.replace("3", "4"),
    )
    .unwrap();
    session.add_key(FILE, &p("o"), "c").unwrap();
    assert_eq!(session.diff_preview()[0].changes[0].new_text, "3");
}

#[test]
fn remove_key_keeps_default_profile_read_only() {
    let (_tmp, mut session) = open("default", DEFAULT, MINE);
    assert!(session.remove_key(FILE, &p("o"), "a").is_err());
    assert_eq!(session.pending_count(), 0);
}

#[test]
fn add_key_uses_target_line_endings() {
    let default =
        "{\r\n  \"o\": {\r\n    \"a\": 1,\r\n    \"b\": {\r\n      \"x\": 2\r\n    }\r\n  }\r\n}";
    let (tmp, mut session) = open("mine", default, MINE);
    session.add_key(FILE, &p("o"), "b").unwrap();
    assert!(session.save().all_saved());
    assert_eq!(
        fs::read(tmp.path().join("xvm/mine").join(FILE)).unwrap(),
        b"{\n  \"o\": {\n    \"a\": 1, // c\n    \"b\": {\n      \"x\": 2\n    }\n  }\n}"
    );
}

#[test]
fn remove_key_rejected_when_root_references_section() {
    let (tmp, mut session) = open("mine", DEFAULT, r#"{"o":{"a":1},"p":{"q":1}}"#);
    fs::write(
        tmp.path().join("xvm/mine/@xvm.xc"),
        format!(r#"{{"o":${{"{FILE}":"o"}},"p":${{"{FILE}":"p"}}}}"#),
    )
    .unwrap();
    session.reload_discarding().unwrap();
    assert!(session.remove_key(FILE, &NodePath::default(), "o").is_err());
    assert_eq!(session.pending_count(), 0);
    session.remove_key(FILE, &p("p"), "q").unwrap();
    assert_eq!(session.pending_count(), 1);
}

#[test]
fn default_cache_resets_on_reload() {
    let (tmp, mut session) = open("mine", DEFAULT, MINE);
    assert_eq!(addable(&session), ["b", "c"]);
    fs::write(
        tmp.path().join("xvm/default").join(FILE),
        DEFAULT.replace("3", "4"),
    )
    .unwrap();
    session.reload_discarding().unwrap();
    session.add_key(FILE, &p("o"), "c").unwrap();
    assert_eq!(session.diff_preview()[0].changes[0].new_text, "4");
}
