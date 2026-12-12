//! 주석을 키 설명으로 추출한다.
//!
//! 멤버 위의 연속된 `//` 주석과 같은 줄 뒤의 `//` 주석을 설명으로 본다.
//! 배열 요소에는 설명을 붙이지 않는다.

use std::collections::HashMap;

use crate::{Document, Member, NodePath, Seg, Span, Token, TokenKind, Value};

/// 추출된 설명.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Descriptions {
    /// 파일 머리의 `/** ... */` 설명.
    pub file: Option<String>,
    /// 객체 멤버 경로별 설명.
    pub by_path: HashMap<NodePath, String>,
}

/// 문서에서 파일 설명과 키별 설명을 추출한다.
pub fn extract(doc: &Document) -> Descriptions {
    let mut out = Descriptions {
        file: file_description(doc),
        by_path: HashMap::new(),
    };
    collect(doc, &NodePath::default(), &doc.root.value, &mut out);
    out
}

fn collect(doc: &Document, path: &NodePath, value: &Value, out: &mut Descriptions) {
    match value {
        Value::Object(members) => {
            for m in members {
                let child = path.child(Seg::Key(m.key.clone()));
                if let Some(text) = member_description(doc, m) {
                    out.by_path.entry(child.clone()).or_insert(text);
                }
                collect(doc, &child, &m.value.value, out);
            }
        }
        Value::Array(items) => {
            for (i, n) in items.iter().enumerate() {
                collect(doc, &path.child(Seg::Index(i)), &n.value, out);
            }
        }
        _ => {}
    }
}

/// 시작 오프셋이 `offset`인 토큰의 인덱스.
fn token_index(tokens: &[Token], offset: usize) -> Option<usize> {
    tokens.binary_search_by(|t| t.span.start.cmp(&offset)).ok()
}

fn is_ws_with_newline(doc: &Document, t: &Token) -> bool {
    t.kind == TokenKind::Whitespace && doc.text(t.span).contains('\n')
}

fn member_description(doc: &Document, m: &Member) -> Option<String> {
    let mut lines = above_lines(doc, m.key_span);
    if let Some(t) = trailing_comment(doc, m.value.span) {
        lines.push(t);
    }
    let lines: Vec<String> = lines
        .into_iter()
        .filter(|l| !is_commented_code(l))
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// `//`를 떼고 trim한 본문.
fn comment_body(doc: &Document, span: Span) -> String {
    doc.text(span)
        .strip_prefix("//")
        .unwrap_or_else(|| doc.text(span))
        .trim()
        .to_string()
}

/// 주석 처리된 코드로 보이는 줄인지.
fn is_commented_code(line: &str) -> bool {
    line.is_empty() || line.starts_with(['"', '{', '}', '[', ']', '$'])
}

/// 키 바로 위의 연속된 줄 주석(위에서 아래 순서). 이전 멤버의 뒤 주석은 포함하지 않는다.
fn above_lines(doc: &Document, key_span: Span) -> Vec<String> {
    let tokens = &doc.tokens;
    let Some(mut i) = token_index(tokens, key_span.start) else {
        return Vec::new();
    };
    let mut rev = Vec::new();
    while let Some(ws) = i.checked_sub(1).map(|k| tokens[k]) {
        // 키(또는 아래 주석)와 위 주석 사이: 개행 하나와 들여쓰기만 허용
        if ws.kind != TokenKind::Whitespace || doc.text(ws.span).matches('\n').count() != 1 {
            break;
        }
        let Some(ci) = i.checked_sub(2) else { break };
        let c = tokens[ci];
        if c.kind != TokenKind::LineComment {
            break;
        }
        // 주석이 자기 줄을 차지해야 한다(앞 토큰이 개행 포함 공백이거나 파일 시작)
        let own_line = match ci.checked_sub(1).map(|k| &tokens[k]) {
            None => true,
            Some(p) => is_ws_with_newline(doc, p) || p.kind == TokenKind::Bom,
        };
        if !own_line {
            break;
        }
        rev.push(comment_body(doc, c.span));
        i = ci;
    }
    rev.reverse();
    rev
}

/// 값 뒤 같은 줄의 줄 주석.
fn trailing_comment(doc: &Document, value_span: Span) -> Option<String> {
    let tokens = &doc.tokens;
    // 값 끝에서 시작하는 첫 토큰
    let mut i = tokens.partition_point(|t| t.span.start < value_span.end);
    let skip_inline_ws = |i: &mut usize| {
        if let Some(t) = tokens.get(*i)
            && t.kind == TokenKind::Whitespace
            && !doc.text(t.span).contains('\n')
        {
            *i += 1;
        }
    };
    skip_inline_ws(&mut i);
    if tokens.get(i).is_some_and(|t| t.kind == TokenKind::Comma) {
        i += 1;
        skip_inline_ws(&mut i);
    }
    let t = tokens.get(i)?;
    (t.kind == TokenKind::LineComment).then(|| comment_body(doc, t.span))
}

/// 루트 값 앞의 첫 `/** ... */`.
fn file_description(doc: &Document) -> Option<String> {
    let t = doc
        .tokens
        .iter()
        .take_while(|t| t.span.start < doc.root.span.start)
        .find(|t| t.kind == TokenKind::BlockComment)?;
    let text = doc.text(t.span);
    let inner = text.strip_prefix("/**")?;
    let inner = inner.strip_suffix("*/").unwrap_or(inner);
    let lines: Vec<&str> = inner
        .lines()
        .map(|l| {
            l.trim_start_matches(|c: char| c == '*' || c.is_whitespace())
                .trim_end()
        })
        .collect();
    let start = lines.iter().position(|l| !l.is_empty())?;
    let end = lines.iter().rposition(|l| !l.is_empty())?;
    Some(lines[start..=end].join("\n"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::parse;

    fn desc(src: &str) -> Descriptions {
        extract(&parse(src).unwrap())
    }

    fn key(k: &str) -> NodePath {
        NodePath::from_dotted(k)
    }

    #[test]
    fn above_and_trailing_comments() {
        let d = desc("{\r\n  // 위 설명\r\n  \"a\": \"100\",  // 매우 나쁨\r\n  \"b\": 1\r\n}");
        assert_eq!(d.by_path[&key("a")], "위 설명\n매우 나쁨");
        assert!(!d.by_path.contains_key(&key("b")));
    }

    #[test]
    fn commented_out_code_is_excluded() {
        let d = desc("{\n  //  { \"value\": 500, \"color\": 1 },\n  // 진짜 설명\n  \"a\": 1\n}");
        assert_eq!(d.by_path[&key("a")], "진짜 설명");
    }

    #[test]
    fn all_code_lines_yield_no_entry() {
        let d = desc("{\n  // \"x\": 1,\n  \"a\": 1\n}");
        assert!(d.by_path.is_empty());
    }

    #[test]
    fn blank_line_breaks_above_block() {
        let d = desc("{\n  // x\n\n  \"a\": 1\n}");
        assert!(d.by_path.is_empty());
    }

    #[test]
    fn file_header_block_comment() {
        let d = desc("/**\r\n * Parameters for hangar.\r\n */\r\n{}");
        assert_eq!(d.file.as_deref(), Some("Parameters for hangar."));
    }

    #[test]
    fn url_in_string_is_not_trailing_comment() {
        assert!(desc("{\"u\": \"https://x\"}").by_path.is_empty());
    }

    #[test]
    fn trailing_comment_is_not_above_comment_of_next() {
        let d = desc("{\n  \"a\": 1, // t\n  \"b\": 2\n}");
        assert_eq!(d.by_path[&key("a")], "t");
        assert!(!d.by_path.contains_key(&key("b")));
    }

    #[test]
    fn nested_members_and_multiline_above() {
        let d = desc("{\n  \"o\": {\n    // l1\n    // l2\n    \"k\": 1\n  }\n}");
        assert_eq!(d.by_path[&key("o.k")], "l1\nl2");
    }
}
