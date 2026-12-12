//! 무손실 렉서. 모든 바이트(BOM, 공백, 주석 포함)를 토큰으로 보존한다.

use crate::Span;

/// 토큰 종류. 값 자체는 `Span`으로 원본에서 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Bom,
    /// 개행을 포함한 공백.
    Whitespace,
    /// `// ...` (개행은 포함하지 않는다).
    LineComment,
    /// `/* ... */`
    BlockComment,
    String,
    Number,
    True,
    False,
    Null,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Comma,
    /// `${ ... }` 전체.
    Macro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LexErrorKind {
    #[error("문자열이 닫히지 않았습니다")]
    UnterminatedString,
    #[error("블록 주석이 닫히지 않았습니다")]
    UnterminatedComment,
    #[error("매크로가 닫히지 않았습니다")]
    UnterminatedMacro,
    #[error("잘못된 이스케이프입니다")]
    BadEscape,
    #[error("예상하지 못한 문자 {0:?}")]
    UnexpectedChar(char),
    #[error("매크로 형식이 올바르지 않습니다")]
    BadMacro,
}

/// 렉서 오류. `offset`은 원본의 바이트 오프셋이다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{kind} (오프셋 {offset})")]
pub struct LexError {
    pub offset: usize,
    pub kind: LexErrorKind,
}

fn err<T>(offset: usize, kind: LexErrorKind) -> Result<T, LexError> {
    Err(LexError { offset, kind })
}

/// `bytes[start]`가 여는 따옴표일 때 닫는 따옴표 다음 위치를 반환한다.
fn scan_string(bytes: &[u8], start: usize) -> Result<usize, LexError> {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Ok(i + 1),
            _ => i += 1,
        }
    }
    err(start, LexErrorKind::UnterminatedString)
}

/// `${`부터 짝이 맞는 `}` 다음 위치를 반환한다. 문자열 안의 중괄호는 무시한다.
/// `start`는 `$`의 위치이다.
fn scan_macro(bytes: &[u8], start: usize) -> Result<usize, LexError> {
    let mut depth = 0usize;
    let mut i = start + 1; // `{`
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i = match scan_string(bytes, i) {
                    Ok(end) => end,
                    Err(_) => return err(start, LexErrorKind::UnterminatedMacro),
                };
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    err(start, LexErrorKind::UnterminatedMacro)
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let digits = |mut i: usize| {
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    i = digits(i);
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i = digits(i + 1);
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if bytes.get(j).is_some_and(u8::is_ascii_digit) {
            i = digits(j);
        }
    }
    i
}

/// 소스를 토큰으로 나눈다. 토큰 span은 `0..src.len()`을 빈틈없이 덮는다.
pub fn lex(src: &str) -> Result<Vec<Token>, LexError> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        let (kind, end) = match b {
            _ if src[i..].starts_with('\u{feff}') => (TokenKind::Bom, i + '\u{feff}'.len_utf8()),
            b' ' | b'\t' | b'\r' | b'\n' => {
                while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                    i += 1;
                }
                (TokenKind::Whitespace, i)
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                    i += 1;
                }
                (TokenKind::LineComment, i)
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => match src[i + 2..].find("*/") {
                Some(p) => (TokenKind::BlockComment, i + 2 + p + 2),
                None => return err(start, LexErrorKind::UnterminatedComment),
            },
            b'"' => (TokenKind::String, scan_string(bytes, i)?),
            b'$' if bytes.get(i + 1) == Some(&b'{') => (TokenKind::Macro, scan_macro(bytes, i)?),
            b'{' => (TokenKind::LBrace, i + 1),
            b'}' => (TokenKind::RBrace, i + 1),
            b'[' => (TokenKind::LBracket, i + 1),
            b']' => (TokenKind::RBracket, i + 1),
            b':' => (TokenKind::Colon, i + 1),
            b',' => (TokenKind::Comma, i + 1),
            b'-' | b'0'..=b'9' => {
                let end = scan_number(bytes, i);
                if end == i + usize::from(b == b'-') {
                    return err(start, LexErrorKind::UnexpectedChar(b as char));
                }
                (TokenKind::Number, end)
            }
            _ if src[i..].starts_with("true") => (TokenKind::True, i + 4),
            _ if src[i..].starts_with("false") => (TokenKind::False, i + 5),
            _ if src[i..].starts_with("null") => (TokenKind::Null, i + 4),
            _ => {
                let c = src[i..].chars().next().unwrap_or('\0');
                return err(start, LexErrorKind::UnexpectedChar(c));
            }
        };
        tokens.push(Token {
            kind,
            span: Span { start, end },
        });
        i = end;
    }
    Ok(tokens)
}

fn hex4(chars: &mut std::str::CharIndices<'_>, off: usize) -> Result<u32, LexError> {
    let bad = || LexError {
        offset: off,
        kind: LexErrorKind::BadEscape,
    };
    let mut v = 0u32;
    for _ in 0..4 {
        let (_, h) = chars.next().ok_or_else(bad)?;
        v = v * 16 + h.to_digit(16).ok_or_else(bad)?;
    }
    Ok(v)
}

/// 따옴표를 포함한 문자열 토큰 텍스트를 이스케이프 해제한다.
pub fn unescape(raw_with_quotes: &str) -> Result<String, LexError> {
    let inner = raw_with_quotes
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .filter(|_| raw_with_quotes.len() >= 2)
        .ok_or(LexError {
            offset: 0,
            kind: LexErrorKind::UnterminatedString,
        })?;
    let bad = |offset| LexError {
        offset,
        kind: LexErrorKind::BadEscape,
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.char_indices();
    while let Some((idx, c)) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let off = idx + 1; // 여는 따옴표 보정
        let (_, e) = chars.next().ok_or_else(|| bad(off))?;
        match e {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let hi = hex4(&mut chars, off)?;
                let cp = if (0xD800..0xDC00).contains(&hi) {
                    // 서로게이트 쌍
                    if chars.next().map(|(_, c)| c) != Some('\\')
                        || chars.next().map(|(_, c)| c) != Some('u')
                    {
                        return Err(bad(off));
                    }
                    let lo = hex4(&mut chars, off)?;
                    if !(0xDC00..0xE000).contains(&lo) {
                        return Err(bad(off));
                    }
                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                } else {
                    hi
                };
                out.push(char::from_u32(cp).ok_or_else(|| bad(off))?);
            }
            _ => return Err(bad(off)),
        }
    }
    Ok(out)
}

/// `${"path"}` 또는 `${"file":"path"}` 매크로 참조.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroRef {
    pub file: Option<String>,
    pub path: String,
}

/// `Macro` 토큰 텍스트를 해석한다. `${`, `:`, `}` 주변 공백을 허용한다.
pub fn parse_macro(token_text: &str) -> Result<MacroRef, LexError> {
    let bad = || LexError {
        offset: 0,
        kind: LexErrorKind::BadMacro,
    };
    let inner = token_text
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .ok_or_else(bad)?
        .trim();
    let bytes = inner.as_bytes();
    if bytes.first() != Some(&b'"') {
        return Err(bad());
    }
    let first_end = scan_string(bytes, 0).map_err(|_| bad())?;
    let first = unescape(&inner[..first_end]).map_err(|_| bad())?;
    let rest = inner[first_end..].trim_start();
    if rest.is_empty() {
        return Ok(MacroRef {
            file: None,
            path: first,
        });
    }
    let second = rest.strip_prefix(':').ok_or_else(bad)?.trim_start();
    if !second.starts_with('"') {
        return Err(bad());
    }
    let second_end = scan_string(second.as_bytes(), 0).map_err(|_| bad())?;
    if !second[second_end..].trim().is_empty() {
        return Err(bad());
    }
    let path = unescape(&second[..second_end]).map_err(|_| bad())?;
    Ok(MacroRef {
        file: Some(first),
        path,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn string_with_double_slash_is_not_comment() {
        assert_eq!(
            kinds(r#""url": "https://modxvm.com/""#),
            [
                TokenKind::String,
                TokenKind::Colon,
                TokenKind::Whitespace,
                TokenKind::String
            ]
        );
    }

    #[test]
    fn macro_whitespace_variants() {
        let m = |f: Option<&str>, p: &str| MacroRef {
            file: f.map(String::from),
            path: p.to_string(),
        };
        assert_eq!(parse_macro(r#"${"S"}"#).unwrap(), m(None, "S"));
        assert_eq!(parse_macro(r#"${ "S" }"#).unwrap(), m(None, "S"));
        assert_eq!(parse_macro(r#"${"S"      }"#).unwrap(), m(None, "S"));
        assert_eq!(parse_macro(r#"${ "S":"T" }"#).unwrap(), m(Some("S"), "T"));
        assert_eq!(
            parse_macro(r#"${"f.xc":"."}"#).unwrap(),
            m(Some("f.xc"), ".")
        );
        assert_eq!(parse_macro(r#"${ "S" : "T" }"#).unwrap(), m(Some("S"), "T"));
        assert_eq!(
            parse_macro("${S}").unwrap_err().kind,
            LexErrorKind::BadMacro
        );
    }

    #[test]
    fn bom_and_crlf_are_tokens() {
        assert_eq!(
            kinds("\u{feff}{\r\n}"),
            [
                TokenKind::Bom,
                TokenKind::LBrace,
                TokenKind::Whitespace,
                TokenKind::RBrace
            ]
        );
    }

    #[test]
    fn block_and_line_comments() {
        assert_eq!(
            kinds("/** a */ // b\n1"),
            [
                TokenKind::BlockComment,
                TokenKind::Whitespace,
                TokenKind::LineComment,
                TokenKind::Whitespace,
                TokenKind::Number
            ]
        );
    }

    #[test]
    fn unescape_handles_all_escapes() {
        assert_eq!(unescape(r#""a\"b\\c\nd\u0041""#).unwrap(), "a\"b\\c\ndA");
        assert_eq!(unescape(r#""\/\b\f\r\t""#).unwrap(), "/\u{8}\u{c}\r\t");
        assert_eq!(
            unescape(r#""\q""#).unwrap_err().kind,
            LexErrorKind::BadEscape
        );
    }

    #[test]
    fn unterminated_string_reports_offset() {
        let e = lex("\"abc").unwrap_err();
        assert_eq!(e.kind, LexErrorKind::UnterminatedString);
        assert_eq!(e.offset, 0);
    }

    #[test]
    fn literals_numbers_and_unterminated() {
        assert_eq!(
            kinds("[true,false,null,-1.5e+3]"),
            [
                TokenKind::LBracket,
                TokenKind::True,
                TokenKind::Comma,
                TokenKind::False,
                TokenKind::Comma,
                TokenKind::Null,
                TokenKind::Comma,
                TokenKind::Number,
                TokenKind::RBracket
            ]
        );
        assert_eq!(
            lex("/* x").unwrap_err().kind,
            LexErrorKind::UnterminatedComment
        );
        assert_eq!(
            lex(r#"${"a""#).unwrap_err().kind,
            LexErrorKind::UnterminatedMacro
        );
        assert_eq!(
            lex("@").unwrap_err().kind,
            LexErrorKind::UnexpectedChar('@')
        );
    }

    #[test]
    fn macro_token_skips_braces_in_strings() {
        let toks = lex(r#"${"a}b"}"#).unwrap();
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0].kind, TokenKind::Macro);
    }
}
