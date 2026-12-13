#![allow(clippy::unwrap_used)]

use xc_core::{NodePath, VerifyAllow, apply_edits, member_append, parse, reindent, verify_with};

fn appended(src: &str, object: &str, value: &str) -> String {
    let doc = parse(src).unwrap();
    let edit = member_append(&doc, &NodePath::from_dotted(object), "b", value).unwrap();
    apply_edits(src, &[edit]).unwrap()
}

#[test]
fn append_own_line() {
    assert_eq!(
        appended("{\n  \"a\": 1\n}", "", "2"),
        "{\n  \"a\": 1,\n  \"b\": 2\n}"
    );
}

#[test]
fn append_after_last_member_with_comment_crlf_bom() {
    assert_eq!(
        appended("\u{feff}{\r\n  \"a\": 1 // c\r\n}", "", "2"),
        "\u{feff}{\r\n  \"a\": 1, // c\r\n  \"b\": 2\r\n}"
    );
}

#[test]
fn append_after_trailing_comma() {
    assert_eq!(
        appended("{\n  \"a\": 1,\n}", "", "2"),
        "{\n  \"a\": 1,\n  \"b\": 2\n}"
    );
}

#[test]
fn append_inline_object() {
    assert_eq!(
        appended(r#"{"o": {"a": 1}}"#, "o", "2"),
        r#"{"o": {"a": 1, "b": 2}}"#
    );
}

#[test]
fn append_to_empty_object() {
    assert_eq!(appended(r#"{"o": {}}"#, "o", "2"), r#"{"o": { "b": 2 }}"#);
}

#[test]
fn append_multiline_value_reindented() {
    let value = reindent("{\n    \"x\": 1\n  }", "  ", "      ");
    assert_eq!(value, "{\n        \"x\": 1\n      }");
    let result = appended("{\n      \"a\": 1\n}", "", &value);
    let doc = parse(&result).unwrap();
    assert_eq!(
        doc.text(doc.get(&NodePath::from_dotted("b.x")).unwrap().span),
        "1"
    );
}

#[test]
fn verify_allows_member_append() {
    let src = "{\n  \"a\": 1 // comment\n}";
    let doc = parse(src).unwrap();
    let edit = member_append(&doc, &NodePath::default(), "b", "2").unwrap();
    let allow = VerifyAllow {
        appended: std::slice::from_ref(&edit.path),
        ..VerifyAllow::default()
    };
    let edits = std::slice::from_ref(&edit);
    let result = apply_edits(src, edits).unwrap();
    verify_with(&doc, edits, &allow, &result).unwrap();
    assert!(verify_with(&doc, edits, &allow, &result.replace("1,", "3,")).is_err());
}

#[test]
fn append_on_new_line_when_multiline_object_closes_inline() {
    assert_eq!(
        appended("{\r\n  \"a\": 1 /* c */}", "", "2"),
        "{\r\n  \"a\": 1, /* c */\r\n  \"b\": 2}"
    );
}

#[test]
fn reindent_keeps_spaces_inside_multiline_string() {
    assert_eq!(
        reindent("{\n    \"x\": \"first\n    second\"\n  }", "  ", "      "),
        "{\n        \"x\": \"first\n    second\"\n      }"
    );
}
