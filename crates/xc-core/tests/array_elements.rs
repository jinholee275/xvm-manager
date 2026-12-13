#![allow(clippy::unwrap_used)]

use xc_core::{
    Document, Edit, NodePath, Seg, Value, VerifyAllow, apply_edits, element_duplicate,
    element_removal, parse, verify_with,
};

fn edit(src: &str, index: usize, op: fn(&Document, &NodePath, usize) -> Option<Edit>) -> String {
    let doc = parse(src).unwrap();
    let edit = op(&doc, &NodePath::from_dotted("a"), index).unwrap();
    let result = apply_edits(src, &[edit]).unwrap();
    parse(&result).unwrap();
    result
}

#[test]
fn duplicate_middle_element_own_line() {
    let src = "{\n  \"a\": [\n    1, // one\n    2\n  ]\n}";
    assert_eq!(
        edit(src, 0, element_duplicate),
        "{\n  \"a\": [\n    1, // one\n    1,\n    2\n  ]\n}"
    );
}

#[test]
fn duplicate_last_element_adds_comma_keeps_comment() {
    let src = "{\n  \"a\": [\n    1,\n    2 // two\n  ]\n}";
    assert_eq!(
        edit(src, 1, element_duplicate),
        "{\n  \"a\": [\n    1,\n    2, // two\n    2\n  ]\n}"
    );
}

#[test]
fn duplicate_inline() {
    assert_eq!(
        edit("{\"a\": [1, 2, 3]}", 1, element_duplicate),
        "{\"a\": [1, 2, 2, 3]}"
    );
}

#[test]
fn duplicate_object_element() {
    let src = "{\n  \"a\": [\n    {\n      \"b\": 2 // inner\n    } /* outer */\n  ]\n}";
    assert_eq!(
        edit(src, 0, element_duplicate),
        "{\n  \"a\": [\n    {\n      \"b\": 2 // inner\n    }, /* outer */\n    {\n      \"b\": 2 // inner\n    }\n  ]\n}"
    );
}

#[test]
fn remove_middle_element_own_line() {
    let src = "{\n  \"a\": [\n    1,\n    2, // two\n    3\n  ]\n}";
    assert_eq!(
        edit(src, 1, element_removal),
        "{\n  \"a\": [\n    1,\n    3\n  ]\n}"
    );
}

#[test]
fn remove_last_element_drops_previous_comma() {
    let src = "{\n  \"a\": [\n    1, // one\n    2 // two\n  ]\n}";
    assert_eq!(
        edit(src, 1, element_removal),
        "{\n  \"a\": [\n    1 // one\n  ]\n}"
    );
}

#[test]
fn remove_inline() {
    assert_eq!(
        edit("{\"a\": [1, 2, 3]}", 1, element_removal),
        "{\"a\": [1, 3]}"
    );
}

#[test]
fn remove_only_element_leaves_empty_array() {
    let result = edit("{\"a\": [\n  1\n]}", 0, element_removal);
    assert_eq!(result, "{\"a\": [\n]}");
    let doc = parse(&result).unwrap();
    assert!(
        matches!(&doc.get(&NodePath::from_dotted("a")).unwrap().value, Value::Array(items) if items.is_empty())
    );
}

#[test]
fn element_edits_keep_other_bytes_crlf_bom() {
    let src =
        "\u{feff}{\r\n  \"a\": [\r\n    1, // one\r\n    2\r\n  ],\r\n  \"x\": 0 // keep\r\n}";
    assert_eq!(
        edit(src, 0, element_duplicate),
        "\u{feff}{\r\n  \"a\": [\r\n    1, // one\r\n    1,\r\n    2\r\n  ],\r\n  \"x\": 0 // keep\r\n}"
    );
    assert_eq!(
        edit(src, 0, element_removal),
        "\u{feff}{\r\n  \"a\": [\r\n    2\r\n  ],\r\n  \"x\": 0 // keep\r\n}"
    );
}

#[test]
fn verify_allows_element_edits() {
    let src = "{\"a\": [1, 2, 3]}";
    let doc = parse(src).unwrap();
    let a = NodePath::from_dotted("a");
    let item = [a.child(Seg::Index(1))];
    for (edit, allow) in [
        (
            element_removal(&doc, &a, 1).unwrap(),
            VerifyAllow {
                removed: &item,
                ..VerifyAllow::default()
            },
        ),
        (
            element_duplicate(&doc, &a, 1).unwrap(),
            VerifyAllow {
                duplicated: &item,
                ..VerifyAllow::default()
            },
        ),
    ] {
        let result = apply_edits(src, std::slice::from_ref(&edit)).unwrap();
        assert!(verify_with(&doc, std::slice::from_ref(&edit), &allow, &result).is_ok());
        assert!(xc_core::verify(&doc, std::slice::from_ref(&edit), &result).is_err());
        let changed = result.replace('3', "9");
        assert!(verify_with(&doc, std::slice::from_ref(&edit), &allow, &changed).is_err());
        let mut forged = edit;
        forged.new_text.push(' ');
        let result = apply_edits(src, std::slice::from_ref(&forged)).unwrap();
        assert!(parse(&result).is_ok());
        assert!(verify_with(&doc, &[forged], &allow, &result).is_err());
    }
}
