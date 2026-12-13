#![allow(clippy::unwrap_used)]

use xc_core::{NodePath, VerifyAllow, apply_edits, member_removal, parse, verify_with};

fn remove(src: &str, expected: &str) {
    let doc = parse(src).unwrap();
    let edit = member_removal(&doc, &NodePath::default(), "k").unwrap();
    assert!(edit.new_text.is_empty());
    let new_src = apply_edits(src, &[edit]).unwrap();
    assert_eq!(new_src, expected);
    assert!(parse(&new_src).is_ok());
}

#[test]
fn removal_middle_member_own_line() {
    remove(
        "{\n  \"$ref\": {\"path\":\"a\"},\n  \"k\": 1, // c\n  \"b\": 2\n}",
        "{\n  \"$ref\": {\"path\":\"a\"},\n  \"b\": 2\n}",
    );
}

#[test]
fn removal_last_member_drops_previous_comma() {
    remove(
        "{\n  \"$ref\": {\"path\":\"a\"},\n  \"k\": 1\n}",
        "{\n  \"$ref\": {\"path\":\"a\"}\n}",
    );
}

#[test]
fn removal_last_member_with_trailing_comma_drops_both_commas() {
    remove(
        "{\n  \"a\": 0, // keep\n  \"k\": 1,\n}",
        "{\n  \"a\": 0 // keep\n}",
    );
    remove(
        "{\n  \"a\": 0, // keep\n  \"k\": 1\n  , // keep this too\n}",
        "{\n  \"a\": 0 // keep\n   // keep this too\n}",
    );
}

#[test]
fn removal_last_member_keeps_comment_after_comma() {
    remove(
        "{\n  \"$ref\": {\"path\":\"a\"}, // r\n  \"k\": 1\n}",
        "{\n  \"$ref\": {\"path\":\"a\"} // r\n}",
    );
}

#[test]
fn removal_same_line_members() {
    remove(
        "{ \"$ref\": {\"path\":\"a\"}, \"k\": 1, \"b\": 2 }",
        "{ \"$ref\": {\"path\":\"a\"}, \"b\": 2 }",
    );
    remove(
        "{ \"$ref\": {\"path\":\"a\"}, \"k\": 1 }",
        "{ \"$ref\": {\"path\":\"a\"} }",
    );
}

#[test]
fn removal_multiline_value() {
    remove(
        "{\n  \"k\": {\n    \"a\": 1\n  },\n  \"b\": 2\n}",
        "{\n  \"b\": 2\n}",
    );
}

#[test]
fn removal_keeps_other_bytes_crlf_bom() {
    remove(
        "\u{feff}{\r\n\t\"a\": 0, // keep\r\n\t// description\r\n\t\"k\": 1 // remove\r\n}\r\n",
        "\u{feff}{\r\n\t\"a\": 0 // keep\r\n\t// description\r\n}\r\n",
    );
}

#[test]
fn removal_rejects_ref_member() {
    let doc = parse(r#"{"$ref":{"path":"a"}}"#).unwrap();
    assert!(member_removal(&doc, &NodePath::default(), "$ref").is_none());
}

#[test]
fn verify_allows_member_removal() {
    let doc = parse(r#"{"k":{"a":1},"b":2}"#).unwrap();
    let edits = [member_removal(&doc, &NodePath::default(), "k").unwrap()];
    let allow = VerifyAllow {
        detached: &[],
        inserted: &[],
        appended: &[],
        removed: &[NodePath::from_dotted("k")],
        duplicated: &[],
    };
    assert!(verify_with(&doc, &edits, &allow, r#"{"b":2}"#).is_ok());
    assert!(verify_with(&doc, &edits, &allow, r#"{"b":3}"#).is_err());

    let mut forged = edits.clone();
    forged[0].span.end = doc.src.len() - 1;
    assert!(verify_with(&doc, &forged, &allow, "{}").is_err());
}

#[test]
fn removal_keeps_next_members_comment() {
    remove(
        "{ \"k\": 1, /* describe b */ \"b\": 2 }",
        "{  /* describe b */ \"b\": 2 }",
    );
    remove(
        "{ \"k\": 1, // remove\n  // describe b\n  \"b\": 2 }",
        "{ \n  // describe b\n  \"b\": 2 }",
    );
}
