//! 상속 객체에 직접 키를 끼워 넣을 위치와 텍스트를 만든다.

use crate::{
    Document, Edit, Node, NodePath, Seg, Span, TokenKind, Value, encode::escape, lex,
    remove::following_entry,
};

/// 새 키를 끼워 넣을 바이트 위치와 키 앞에 붙일 공백.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertPoint {
    pub offset: usize,
    pub sep: String,
    pub after_line_comment: bool,
}

/// 객체에 값이 객체인 $ref 멤버가 하나만 있으면 삽입 지점을 돌려준다.
pub fn ref_insert_point(doc: &Document, object: &NodePath) -> Option<InsertPoint> {
    let node = doc.get(object)?;
    let Value::Object(members) = &node.value else {
        return None;
    };
    let mut refs = members.iter().enumerate().filter(|(_, m)| m.key == "$ref");
    let (index, member) = refs.next()?;
    if refs.next().is_some() || !matches!(member.value.value, Value::Object(_)) {
        return None;
    }

    let offset = member.value.span.end;
    let next_token = members
        .get(index + 1)
        .map_or(node.span.end - 1, |m| m.key_span.start);
    let before_key = &doc.src[..member.key_span.start];
    let line_prefix = before_key.rsplit('\n').next().unwrap_or("");
    let line_prefix = line_prefix.strip_prefix('\u{feff}').unwrap_or(line_prefix);
    let after_value = &doc.src[offset..];
    if let Some(lf) = after_value.find('\n') {
        let (line, line_ending) = after_value[..lf]
            .strip_suffix('\r')
            .map_or((&after_value[..lf], "\n"), |line| (line, "\r\n"));
        let tail = line.trim_start_matches([' ', '\t']);
        if !line.contains('\r')
            && tail
                .strip_prefix(',')
                .is_some_and(|tail| tail.trim_start_matches([' ', '\t']).starts_with("//"))
        {
            let indent_len = line_prefix.len() - line_prefix.trim_start_matches([' ', '\t']).len();
            let indent = members
                .get(index + 1)
                .filter(|_| indent_len != line_prefix.len())
                .and_then(|next| doc.src.get(offset + lf + 1..next.key_span.start))
                .and_then(|before_next_key| before_next_key.rsplit('\n').next())
                .filter(|prefix| prefix.trim_start_matches([' ', '\t']).is_empty())
                .unwrap_or(&line_prefix[..indent_len]);
            return Some(InsertPoint {
                offset: offset + line.len(),
                sep: format!("{line_ending}{indent}"),
                after_line_comment: true,
            });
        }
    }
    let sep = if line_prefix.bytes().all(|b| matches!(b, b' ' | b'\t'))
        && doc.src[member.key_span.end..next_token].contains('\n')
    {
        // 키 앞에 줄바꿈이 없으면 파일의 첫 줄바꿈을 따른다.
        let line_ending = before_key
            .rfind('\n')
            .or_else(|| doc.src.find('\n'))
            .filter(|&lf| doc.src.as_bytes()[..lf].ends_with(b"\r"))
            .map_or("\n", |_| "\r\n");
        format!("{line_ending}{line_prefix}")
    } else {
        " ".to_string()
    };
    Some(InsertPoint {
        offset,
        sep,
        after_line_comment: false,
    })
}

/// 키를 JSON 문자열로 이스케이프하고 주어진 순서로 삽입할 원문을 만든다.
pub fn insertion_text(point: &InsertPoint, entries: &[(&str, &str)]) -> String {
    let mut text = String::new();
    for (key, value) in entries {
        if !point.after_line_comment {
            text.push(',');
        }
        text.push_str(&point.sep);
        text.push_str(&escape(key));
        text.push_str(": ");
        text.push_str(value);
        if point.after_line_comment {
            text.push(',');
        }
    }
    text
}

/// 객체 끝에 키와 값 원문을 붙인다.
pub fn member_append(
    doc: &Document,
    object: &NodePath,
    key: &str,
    value_text: &str,
) -> Option<Edit> {
    append_members(doc, object, &[(key, value_text)])
}

/// 같은 객체에 추가할 키를 하나의 편집에 담는다.
pub fn append_members(doc: &Document, object: &NodePath, entries: &[(&str, &str)]) -> Option<Edit> {
    let node = doc.get(object)?;
    let Value::Object(members) = &node.value else {
        return None;
    };
    let (first, _) = entries.first()?;
    let mut keys = std::collections::BTreeSet::new();
    if entries.iter().any(|(key, _)| {
        *key == "$ref" || !keys.insert(*key) || members.iter().any(|member| member.key == *key)
    }) {
        return None;
    }
    let path = object.child(Seg::Key((*first).to_owned()));
    let render = |separator: &str| {
        entries
            .iter()
            .map(|(key, value)| format!("{}: {value}", escape(key)))
            .collect::<Vec<_>>()
            .join(&format!(",{separator}"))
    };
    if let Some(last) = members.last() {
        let entry = Span {
            start: last.key_span.start,
            end: last.value.span.end,
        };
        Some(following_entry(
            doc,
            path,
            entry,
            node.span.end - 1,
            false,
            render,
        ))
    } else {
        let offset = node.span.start + 1;
        Some(Edit {
            path,
            span: Span {
                start: offset,
                end: offset,
            },
            new_text: format!(" {} ", render(" ")),
            extra_removals: Vec::new(),
        })
    }
}

/// 지정한 줄의 첫 들여쓰기.
pub fn line_indent(src: &str, offset: usize) -> &str {
    let line = src
        .get(..offset)
        .unwrap_or_default()
        .rsplit(['\r', '\n'])
        .next()
        .unwrap_or_default();
    let line = line.strip_prefix('\u{feff}').unwrap_or(line);
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// 새 키 줄에 사용할 들여쓰기.
pub fn member_append_indent<'a>(doc: &'a Document, object: &NodePath) -> Option<&'a str> {
    let node = doc.get(object)?;
    let Value::Object(members) = &node.value else {
        return None;
    };
    let start = members
        .last()
        .map_or(node.span.start, |member| member.key_span.start);
    Some(line_indent(&doc.src, start))
}

/// 키 줄 기준의 들여쓰기를 값의 둘째 줄부터 옮긴다.
pub fn reindent(text: &str, from: &str, to: &str) -> String {
    if from == to || !text.contains(['\r', '\n']) {
        return text.to_owned();
    }
    let tokens = lex(text).unwrap_or_default();
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        let (line, tail) = rest.split_at(end);
        let offset = text.len() - rest.len();
        let token = tokens.get(tokens.partition_point(|token| token.span.end <= offset));
        let in_string =
            token.is_some_and(|token| token.kind == TokenKind::String && token.span.start < offset);
        if offset > 0
            && !line.is_empty()
            && !in_string
            && let Some(relative) = line.strip_prefix(from)
        {
            result.push_str(to);
            result.push_str(relative);
        } else {
            result.push_str(line);
        }
        let ending = if tail.starts_with("\r\n") {
            2
        } else {
            usize::from(!tail.is_empty())
        };
        result.push_str(&tail[..ending]);
        rest = &tail[ending..];
    }
    result
}

/// 다른 프로필에 그대로 복사할 수 있는 값인지 확인한다.
pub fn can_copy_value(node: &Node) -> bool {
    match &node.value {
        Value::Macro(_) => false,
        Value::Object(members) => members
            .iter()
            .all(|member| member.key != "$ref" && can_copy_value(&member.value)),
        Value::Array(items) => items.iter().all(can_copy_value),
        Value::Scalar(_) => true,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{Edit, NodePath, Span, apply_edits, parse};

    #[test]
    fn insert_point_multiline_with_following_member() {
        let src = "{\n  \"x\": {\n    \"$ref\": { \"path\":\"def.a\" },\n    \"b\": 1\n  }\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::from_dotted("x")).unwrap();
        assert_eq!(point.sep, "\n    ");
        assert_eq!(point.offset, src.find("},").unwrap() + 1);
    }

    #[test]
    fn insert_after_last_ref_member_adds_comma() {
        let src = "{\n  \"x\": {\n    \"$ref\": { \"path\":\"def.a\" }\n  }\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::from_dotted("x")).unwrap();
        let edit = Edit {
            path: NodePath::from_dotted("x.alpha"),
            span: Span {
                start: point.offset,
                end: point.offset,
            },
            extra_removals: Vec::new(),
            new_text: insertion_text(&point, &[("alpha", "50")]),
        };
        let new_src = apply_edits(src, &[edit]).unwrap();
        assert_eq!(
            new_src,
            "{\n  \"x\": {\n    \"$ref\": { \"path\":\"def.a\" },\n    \"alpha\": 50\n  }\n}"
        );
        assert!(parse(&new_src).is_ok());
    }

    #[test]
    fn insert_after_ref_with_trailing_comment_preserves_bytes() {
        let src = "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"b\": 1\n}";
        let doc = parse(src).unwrap();
        let point = ref_insert_point(&doc, &NodePath::default()).unwrap();
        let edit = Edit {
            path: NodePath::from_dotted("a"),
            span: Span {
                start: point.offset,
                end: point.offset,
            },
            extra_removals: Vec::new(),
            new_text: insertion_text(&point, &[("a", "1")]),
        };
        let new_src = apply_edits(src, &[edit]).unwrap();
        assert_eq!(
            new_src,
            "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"a\": 1,\n  \"b\": 1\n}"
        );
        assert_eq!(
            point.offset,
            src.find(" // note").unwrap() + " // note".len()
        );
        assert!(point.after_line_comment);
    }

    #[test]
    fn insert_point_same_line_ref_uses_next_member_indent() {
        let src =
            "{\r\n  \"x\": { \"$ref\": { \"path\": \"def.a\" }, // c\r\n    \"b\": 1\r\n  }\r\n}";
        let doc = parse(src).unwrap();
        let point = ref_insert_point(&doc, &NodePath::from_dotted("x")).unwrap();
        assert_eq!(point.sep, "\r\n    ");
        assert!(point.after_line_comment);

        let mut edited = src.to_owned();
        edited.insert_str(point.offset, &insertion_text(&point, &[("k", "2")]));
        assert!(
            parse(&edited)
                .unwrap()
                .get(&NodePath::from_dotted("x.k"))
                .is_some()
        );
    }

    #[test]
    fn insert_point_same_line_ref_next_member_same_line() {
        let src = "{\r\n  \"x\": { \"$ref\": { \"path\": \"def.a\" }, \"b\": 1 // c\r\n  }\r\n}";
        let doc = parse(src).unwrap();
        let point = ref_insert_point(&doc, &NodePath::from_dotted("x")).unwrap();
        assert_eq!(point.sep, " ");
        assert!(!point.after_line_comment);
        assert_eq!(insertion_text(&point, &[("k", "2")]), ", \"k\": 2");
    }

    #[test]
    fn insert_after_line_comment_multiple_keys() {
        let src = "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"b\": 1\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        let mut new_src = src.to_string();
        new_src.insert_str(
            point.offset,
            &insertion_text(&point, &[("a", "1"), ("c", "2")]),
        );
        assert_eq!(
            new_src,
            "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"a\": 1,\n  \"c\": 2,\n  \"b\": 1\n}"
        );
    }

    #[test]
    fn insert_after_line_comment_crlf() {
        let src = "{\r\n  \"$ref\": { \"path\":\"def.a\" }, // note\r\n  \"b\": 1\r\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        assert_eq!(insertion_text(&point, &[("a", "1")]), "\r\n  \"a\": 1,");
        assert_eq!(point.offset, src.find("note\r").unwrap() + "note".len());
        assert!(point.after_line_comment);
    }

    #[test]
    fn insert_after_comma_block_comment_uses_old_rule() {
        for (tail, insertion) in [
            (", /* note */\n  \"b\": 1\n}", ",\n  \"a\": 1"),
            (", \"b\": 1 // x\n}", ", \"a\": 1"),
            (", // x\r  \"b\": 1\n}", ", \"a\": 1"),
        ] {
            let src = format!("{{\n  \"$ref\": {{ \"path\":\"def.a\" }}{tail}");
            let point = ref_insert_point(&parse(&src).unwrap(), &NodePath::default()).unwrap();
            assert_eq!(point.offset, src.find(tail).unwrap());
            assert!(!point.after_line_comment);
            assert_eq!(insertion_text(&point, &[("a", "1")]), insertion);
        }
    }

    #[test]
    fn insert_last_member_with_comment_unchanged() {
        let src = "{\n  \"$ref\": { \"path\":\"def.a\" }  // note\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        assert_eq!(point.offset, src.find("  // note").unwrap());
        assert!(!point.after_line_comment);
        assert_eq!(insertion_text(&point, &[("a", "1")]), ",\n  \"a\": 1");
    }

    #[test]
    fn insert_point_single_line_object() {
        let src = "{ \"$ref\": { \"path\":\"def.a\" }, \"from\": 99 }";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        assert_eq!(point.sep, " ");
    }

    #[test]
    fn insert_point_multiline_ref_with_inline_closing_brace() {
        let src = "{\n  \"$ref\": {\n    \"path\":\"def.a\"\n  }}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        assert_eq!(point.sep, "\n  ");
        assert_eq!(point.offset, src.find("}}").unwrap() + 1);
    }

    #[test]
    fn insert_text_uses_file_line_ending() {
        let src = "\u{feff}{\r\n\t\"$ref\": {\r\n\t\t\"path\":\"def.a\"\n\t},\n\t\"b\": 1\r\n}";
        let point = ref_insert_point(&parse(src).unwrap(), &NodePath::default()).unwrap();
        assert_eq!(point.offset, src.find("},").unwrap() + 1);
        assert_eq!(point.sep, "\r\n\t");
        assert_eq!(insertion_text(&point, &[("a", "1")]), ",\r\n\t\"a\": 1");
    }

    #[test]
    fn insert_point_none_without_single_object_ref() {
        for src in [
            r#"{"a":1}"#,
            r#"{"$ref":{"path":"def.a"},"$ref":{"path":"def.b"}}"#,
            r#"{"$ref":"s"}"#,
        ] {
            assert!(ref_insert_point(&parse(src).unwrap(), &NodePath::default()).is_none());
        }
    }

    #[test]
    fn insertion_text_two_keys_in_order() {
        let point = InsertPoint {
            offset: 0,
            sep: "\n    ".into(),
            after_line_comment: false,
        };
        assert_eq!(
            insertion_text(&point, &[("a", "1"), ("b", "\"t\"")]),
            ",\n    \"a\": 1,\n    \"b\": \"t\""
        );
    }

    #[test]
    fn insertion_text_escapes_key() {
        let point = InsertPoint {
            offset: 0,
            sep: " ".into(),
            after_line_comment: false,
        };
        assert_eq!(
            insertion_text(&point, &[("한\"\\\n\u{1}", "1")]),
            r#", "한\"\\\n\u0001": 1"#
        );
    }
}
