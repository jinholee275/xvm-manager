#![allow(clippy::unwrap_used, clippy::expect_used)]

use xc_core::{Location, NodePath};
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::row_text::{
    NULL_TEXT, color_rgb, display_value, inherited_text, macro_text, multiline_first_line,
    ref_source_text, rgb_hex, row_label, same_color, usages_text,
};

#[test]
fn display_value_unescapes_strings_only() {
    assert_eq!(display_value("true"), "true");
    assert_eq!(display_value("10.5"), "10.5");
    assert_eq!(display_value("\"100\""), "100");
    assert_eq!(display_value("\"0xFF6655\""), "0xFF6655");
    assert_eq!(display_value("\"#ff6655\""), "#ff6655");
    assert_eq!(display_value("\"a\\\"b\\\\c\\/d\""), "a\"b\\c/d");
    // 해석할 수 없는 문자열 토큰은 원문 그대로 보인다.
    assert_eq!(display_value("\"bad\\q\""), "\"bad\\q\"");
}

#[test]
fn row_label_dirty_marker() {
    assert_eq!(row_label("enabled", false), "enabled");
    assert_eq!(row_label("enabled", true), "enabled ●");
}

#[test]
fn read_only_row_texts() {
    assert_eq!(macro_text("hangar", "{…} 5개"), "⤷ hangar = {…} 5개");
    let source = Location {
        file: "hitLog.xc".into(),
        path: NodePath::from_dotted("def.hitLogBody.x"),
    };
    let cat = Catalog::get(Lang::Ko);
    assert_eq!(
        inherited_text(cat, &source),
        "hitLog.xc의 def.hitLogBody.x에서 물려받은 값입니다. 원본으로 이동하여 편집할 수 있습니다."
    );
    assert_eq!(
        ref_source_text(cat, Some("hitLog.xc"), "def.body"),
        "$ref → hitLog.xc:def.body"
    );
    assert_eq!(ref_source_text(cat, None, "def.body"), "$ref → def.body");
    assert_eq!(NULL_TEXT, "null");
}

#[test]
fn usages_text_format() {
    assert_eq!(usages_text(Catalog::get(Lang::Ko), 3), "영향받는 곳 3개");
}

#[test]
fn color_helpers() {
    assert_eq!(color_rgb("0xFF6655"), Some(0xFF6655));
    assert_eq!(color_rgb("#a0b0c0"), Some(0xA0B0C0));
    assert_eq!(color_rgb("nope"), None);
    assert_eq!(rgb_hex(1.0, 0.4, 0.0), "FF6600");
    assert_eq!(rgb_hex(0.0, 0.0, 0.0), "000000");
    // 범위를 벗어난 값은 잘라 낸다.
    assert_eq!(rgb_hex(1.5, -0.1, 0.5), "FF0080");
}

#[test]
fn single_line_check() {
    use xvm_app::row_text::is_single_line;
    assert!(is_single_line("abc 한글"));
    assert!(!is_single_line("a\nb"));
    assert!(!is_single_line("a\tb"));
    assert!(!is_single_line("a\rb"));
}

#[test]
fn multiline_editable_rules() {
    use xvm_app::row_text::multiline_editable;
    assert!(multiline_editable("a\nb"));
    assert!(multiline_editable("a\tb"));
    assert!(!multiline_editable("a\r\nb"));
    assert!(!multiline_editable("ab"));
}

#[test]
fn multiline_first_line_skips_quote_only_line() {
    assert_eq!(
        multiline_first_line("\"\r\n  first\r\n  second\""),
        "first…"
    );
}

#[test]
fn multiline_first_line_single() {
    assert_eq!(multiline_first_line("\"a\nb\""), "a…");
    assert_eq!(multiline_first_line("\"only\""), "only");
}

#[test]
fn multiline_first_line_ellipsis_only_with_more_text() {
    assert_eq!(multiline_first_line("\"a\n\""), "a");
    assert_eq!(multiline_first_line("\"a\r\n  \r\n\""), "a");
    assert_eq!(multiline_first_line("\"a\nb\""), "a…");
}

#[test]
fn same_color_ignores_prefix_and_case() {
    assert!(same_color("#ff00AA", "0xFF00aa"));
    assert!(!same_color("#ff00aa", "#ff00ab"));
}
