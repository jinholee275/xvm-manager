//! 값의 타입 분류와, 원래 토큰 종류를 보존하는 토큰 원문 생성.

use crate::cst::{Document, Node, Scalar, Value};
use crate::lexer::unescape;

/// 값의 편집 관점 타입.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    Bool,
    Number { quoted: bool },
    Color,
    Text,
    Null,
    Macro,
    Container,
}

/// 편집기에서 새로 입력한 값.
#[derive(Debug, Clone, PartialEq)]
pub enum NewValue {
    Bool(bool),
    Number(String),
    Text(String),
    /// 6자리 hex, 접두사 없음.
    Color(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    #[error("type mismatch: expected {expected:?}")]
    TypeMismatch { expected: ValueType },
    #[error("invalid number: {0}")]
    InvalidNumber(String),
    #[error("invalid color: {0}")]
    InvalidColor(String),
}

/// `^-?\d+(\.\d+)?$`
fn is_number(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    match s.split_once('.') {
        Some((i, f)) => digits(i) && digits(f),
        None => digits(s),
    }
}

/// 접두사(`0x` 또는 `#`)와 6자리 hex로 분리한다.
fn split_color(s: &str) -> Option<(&str, &str)> {
    let (prefix, hex) = if let Some(h) = s.strip_prefix("0x") {
        ("0x", h)
    } else {
        ("#", s.strip_prefix('#')?)
    };
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some((prefix, hex))
}

/// 문자열 값(unescape 후)의 타입.
fn classify_str(s: &str) -> ValueType {
    if is_number(s) {
        ValueType::Number { quoted: true }
    } else if split_color(s).is_some() {
        ValueType::Color
    } else {
        ValueType::Text
    }
}

pub fn classify(_doc: &Document, node: &Node) -> ValueType {
    match &node.value {
        Value::Object(_) | Value::Array(_) => ValueType::Container,
        Value::Macro(_) => ValueType::Macro,
        Value::Scalar(Scalar::Bool(_)) => ValueType::Bool,
        Value::Scalar(Scalar::Null) => ValueType::Null,
        Value::Scalar(Scalar::Number) => ValueType::Number { quoted: false },
        Value::Scalar(Scalar::String(s)) => classify_str(s),
    }
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // 나머지 제어 문자는 문자열 안에 날것으로 둘 수 없으므로 `\u00XX`로 쓴다.
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn check_number(s: &str) -> Result<(), EncodeError> {
    if is_number(s) {
        Ok(())
    } else {
        Err(EncodeError::InvalidNumber(s.to_string()))
    }
}

/// 원래 토큰 종류를 유지한 채 새 값을 토큰 원문으로 만든다.
pub fn encode_value(old_token_text: &str, new: &NewValue) -> Result<String, EncodeError> {
    if old_token_text.starts_with('"') {
        // 원래 문자열이 해석되지 않으면 Text로 취급한다.
        let old = unescape(old_token_text).unwrap_or_default();
        let old_type = classify_str(&old);
        return match new {
            NewValue::Text(t) => Ok(escape(t)),
            NewValue::Number(n) => {
                check_number(n)?;
                Ok(format!("\"{n}\""))
            }
            NewValue::Color(c) => {
                if !(c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit())) {
                    return Err(EncodeError::InvalidColor(c.clone()));
                }
                let Some((prefix, old_hex)) = split_color(&old) else {
                    return Err(EncodeError::TypeMismatch { expected: old_type });
                };
                let has_letter = old_hex.bytes().any(|b| b.is_ascii_alphabetic());
                let lower = has_letter && !old_hex.bytes().any(|b| b.is_ascii_uppercase());
                let hex = if lower {
                    c.to_ascii_lowercase()
                } else {
                    c.to_ascii_uppercase()
                };
                Ok(format!("\"{prefix}{hex}\""))
            }
            NewValue::Bool(_) => Err(EncodeError::TypeMismatch { expected: old_type }),
        };
    }
    match old_token_text {
        "true" | "false" => match new {
            NewValue::Bool(b) => Ok(b.to_string()),
            _ => Err(EncodeError::TypeMismatch {
                expected: ValueType::Bool,
            }),
        },
        "null" => Err(EncodeError::TypeMismatch {
            expected: ValueType::Null,
        }),
        // 숫자 토큰(첫 글자가 `-` 또는 ASCII 숫자)만 숫자로 교체한다.
        // 매크로(`${`)는 Macro, 컨테이너(`{`, `[`)는 Container, 그 밖은 Text로 거절한다.
        t if t.starts_with(|c: char| c == '-' || c.is_ascii_digit()) => match new {
            NewValue::Number(n) => {
                check_number(n)?;
                Ok(n.clone())
            }
            _ => Err(EncodeError::TypeMismatch {
                expected: ValueType::Number { quoted: false },
            }),
        },
        t if t.starts_with("${") => Err(EncodeError::TypeMismatch {
            expected: ValueType::Macro,
        }),
        t if t.starts_with(['{', '[']) => Err(EncodeError::TypeMismatch {
            expected: ValueType::Container,
        }),
        _ => Err(EncodeError::TypeMismatch {
            expected: ValueType::Text,
        }),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::cst::{NodePath, parse};

    #[test]
    fn quoted_number_stays_string() {
        assert_eq!(
            encode_value("\"100\"", &NewValue::Number("90".into())).unwrap(),
            "\"90\""
        );
    }
    #[test]
    fn bare_number_stays_number() {
        assert_eq!(
            encode_value("100", &NewValue::Number("10.5".into())).unwrap(),
            "10.5"
        );
    }
    #[test]
    fn bool_token() {
        assert_eq!(
            encode_value("true", &NewValue::Bool(false)).unwrap(),
            "false"
        );
    }
    #[test]
    fn bool_rejects_text() {
        assert!(matches!(
            encode_value("true", &NewValue::Text("x".into())),
            Err(EncodeError::TypeMismatch {
                expected: ValueType::Bool
            })
        ));
    }
    #[test]
    fn invalid_number() {
        assert!(matches!(
            encode_value("1", &NewValue::Number("1e".into())),
            Err(EncodeError::InvalidNumber(_))
        ));
    }
    #[test]
    fn color_keeps_prefix_and_case() {
        assert_eq!(
            encode_value("\"0xF4EFE8\"", &NewValue::Color("ff6655".into())).unwrap(),
            "\"0xFF6655\""
        );
        assert_eq!(
            encode_value("\"#a0b0c0\"", &NewValue::Color("FF6655".into())).unwrap(),
            "\"#ff6655\""
        );
        assert_eq!(
            encode_value("\"#123456\"", &NewValue::Color("abcdef".into())).unwrap(),
            "\"#ABCDEF\""
        );
    }
    #[test]
    fn color_validation_and_mismatch() {
        assert!(matches!(
            encode_value("\"#a0b0c0\"", &NewValue::Color("#FF6655".into())),
            Err(EncodeError::InvalidColor(_))
        ));
        assert!(matches!(
            encode_value("\"hello\"", &NewValue::Color("FF6655".into())),
            Err(EncodeError::TypeMismatch {
                expected: ValueType::Text
            })
        ));
    }
    #[test]
    fn null_rejects_everything() {
        assert!(matches!(
            encode_value("null", &NewValue::Bool(true)),
            Err(EncodeError::TypeMismatch {
                expected: ValueType::Null
            })
        ));
    }
    #[test]
    fn text_escapes_and_korean() {
        assert_eq!(
            encode_value("\"a\"", &NewValue::Text("한\"글\\\n".into())).unwrap(),
            r#""한\"글\\\n""#
        );
    }
    #[test]
    fn control_chars_are_escaped_and_roundtrip() {
        let s = "a\u{0}b\u{b}c\u{1b}d\u{1f}\n\r\t한글\"\\끝";
        let enc = encode_value("\"a\"", &NewValue::Text(s.into())).unwrap();
        assert_eq!(
            enc,
            "\"a\\u0000b\\u000bc\\u001bd\\u001f\\n\\r\\t한글\\\"\\\\끝\""
        );
        assert!(!enc.chars().any(|c| (c as u32) < 0x20));
        assert_eq!(unescape(&enc).unwrap(), s);
    }
    #[test]
    fn macro_and_container_tokens_are_protected() {
        let mismatch = |old: &str, new: NewValue, expected: ValueType| {
            assert_eq!(
                encode_value(old, &new),
                Err(EncodeError::TypeMismatch { expected })
            );
        };
        mismatch("${\"a\"}", NewValue::Number("5".into()), ValueType::Macro);
        mismatch("{", NewValue::Number("5".into()), ValueType::Container);
        mismatch("${\"a\"}", NewValue::Bool(true), ValueType::Macro);
    }
    #[test]
    fn classify_rules() {
        let src = r##"{"a":"0xF4EFE8","b":"#FF6655","c":"{{py:x}}#FF6655","d":"100","e":100,"f":${"a"},"g":{},"h":true,"i":null,"j":"x"}"##;
        let doc = parse(src).unwrap();
        let t = |k: &str| classify(&doc, doc.get(&NodePath::from_dotted(k)).unwrap());
        assert_eq!(t("a"), ValueType::Color);
        assert_eq!(t("b"), ValueType::Color);
        assert_eq!(t("c"), ValueType::Text);
        assert_eq!(t("d"), ValueType::Number { quoted: true });
        assert_eq!(t("e"), ValueType::Number { quoted: false });
        assert_eq!(t("f"), ValueType::Macro);
        assert_eq!(t("g"), ValueType::Container);
        assert_eq!(t("h"), ValueType::Bool);
        assert_eq!(t("i"), ValueType::Null);
        assert_eq!(t("j"), ValueType::Text);
    }
}
