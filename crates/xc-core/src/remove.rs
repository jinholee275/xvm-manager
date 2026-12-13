//! 주변 바이트를 보존하는 멤버 삭제와 배열 편집.

use crate::{Document, Edit, NodePath, Seg, Span, TokenKind, Value};

/// 객체의 첫 번째 일치 멤버를 지운다. 상속 선언 자체는 지울 수 없다.
pub fn member_removal(doc: &Document, object: &NodePath, key: &str) -> Option<Edit> {
    let node = doc.get(object)?;
    let Value::Object(members) = &node.value else {
        return None;
    };
    if key == "$ref" {
        return None;
    }
    let index = members.iter().position(|member| member.key == key)?;
    let member = &members[index];
    Some(removal(
        doc,
        object.child(Seg::Key(key.to_owned())),
        Span {
            start: member.key_span.start,
            end: member.value.span.end,
        },
        index.checked_sub(1).map(|i| members[i].value.span.end),
        members.get(index + 1).map(|m| m.key_span.start),
        node.span.end - 1,
    ))
}

/// 배열에서 원본 인덱스의 요소를 지운다.
pub fn element_removal(doc: &Document, array: &NodePath, index: usize) -> Option<Edit> {
    let node = doc.get(array)?;
    let Value::Array(items) = &node.value else {
        return None;
    };
    Some(removal(
        doc,
        array.child(Seg::Index(index)),
        items.get(index)?.span,
        index.checked_sub(1).map(|i| items[i].span.end),
        items.get(index + 1).map(|item| item.span.start),
        node.span.end - 1,
    ))
}

/// 배열 요소의 원문을 바로 뒤에 복제한다.
pub fn element_duplicate(doc: &Document, array: &NodePath, index: usize) -> Option<Edit> {
    let node = doc.get(array)?;
    let Value::Array(items) = &node.value else {
        return None;
    };
    let item = items.get(index)?.span;
    let limit = items
        .get(index + 1)
        .map_or(node.span.end - 1, |item| item.span.start);
    Some(following_entry(
        doc,
        array.child(Seg::Index(index)),
        item,
        limit,
        true,
        |_| doc.text(item).to_owned(),
    ))
}

/// 마지막 값 뒤의 줄과 쉼표를 보존하면서 다음 항목을 넣는다.
pub(crate) fn following_entry(
    doc: &Document,
    path: NodePath,
    entry: Span,
    limit: usize,
    keep_trailing_comma: bool,
    render: impl FnOnce(&str) -> String,
) -> Edit {
    let src = &doc.src;
    let (line_start, mut line_end) = line_bounds(src, entry);
    let indent = &src[line_start..entry.start];
    let tail = between(doc, entry.end, limit);
    for token in tail {
        // 여러 줄 블록 주석 중간에는 새 요소를 삽입할 수 없다.
        if token.kind == TokenKind::BlockComment
            && token.span.start < line_end
            && token.span.end > line_end
        {
            line_end = line_bounds(src, token.span).1;
        }
    }
    let own_line = indent.trim_matches([' ', '\t']).is_empty();
    let (end, new_text) = if own_line && (line_end < limit || !keep_trailing_comma) {
        let ending = if line_end < limit {
            line_ending(&src[line_end..])
        } else {
            // 마지막 값의 줄에서 객체가 닫히면 키 앞 줄바꿈을 따른다.
            let before_key = &src[..line_start];
            if before_key.ends_with("\r\n") {
                "\r\n"
            } else if before_key.ends_with('\r') {
                "\r"
            } else {
                "\n"
            }
        };
        let line_end = line_end.min(limit);
        let tail = &src[entry.end..line_end];
        let comma_on_line = comma_between(doc, entry.end, line_end).is_some();
        let before = if comma_on_line { "" } else { "," };
        let after = if comma_on_line && keep_trailing_comma {
            ","
        } else {
            ""
        };
        let separator = format!("{ending}{indent}");
        let text = render(&separator);
        (
            line_end,
            format!("{before}{tail}{ending}{indent}{text}{after}"),
        )
    } else {
        (entry.end, format!(", {}", render(" ")))
    };
    Edit {
        path,
        span: Span {
            start: entry.end,
            end,
        },
        new_text,
        extra_removals: Vec::new(),
    }
}

fn between(doc: &Document, start: usize, end: usize) -> impl Iterator<Item = &crate::Token> {
    let first = doc.tokens.partition_point(|token| token.span.start < start);
    doc.tokens[first..]
        .iter()
        .take_while(move |token| token.span.end <= end)
}

fn comma_between(doc: &Document, start: usize, end: usize) -> Option<Span> {
    between(doc, start, end)
        .find(|token| token.kind == TokenKind::Comma)
        .map(|token| token.span)
}

fn line_ending(tail: &str) -> &str {
    if tail.starts_with("\r\n") {
        "\r\n"
    } else if tail.starts_with('\r') {
        "\r"
    } else {
        "\n"
    }
}

fn line_bounds(src: &str, span: Span) -> (usize, usize) {
    let start = src[..span.start].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let end = src[span.end..]
        .find(['\r', '\n'])
        .map_or(src.len(), |i| span.end + i);
    (start, end)
}

fn removal(
    doc: &Document,
    path: NodePath,
    entry: Span,
    previous_end: Option<usize>,
    next: Option<usize>,
    container_end: usize,
) -> Edit {
    let limit = next.unwrap_or(container_end);
    let Span {
        start: key_start,
        end: value_end,
    } = entry;
    let following_comma = comma_between(doc, value_end, limit);
    let previous_comma = previous_end.and_then(|end| comma_between(doc, end, key_start));
    let src = &doc.src;
    let (line_start, line_end) = line_bounds(src, entry);
    let mut end = value_end;
    for token in between(doc, value_end, limit) {
        if token.span.end > line_end {
            break;
        }
        match token.kind {
            TokenKind::Whitespace => {}
            TokenKind::Comma | TokenKind::LineComment => end = token.span.end,
            TokenKind::BlockComment
                if limit > line_end
                    || following_comma.is_none_or(|comma| comma.start > token.span.start) =>
            {
                end = token.span.end;
            }
            _ => break,
        }
    }

    let mut start = key_start;
    if line_end <= limit
        && src[line_start..key_start]
            .trim_matches([' ', '\t'])
            .is_empty()
        && src[end..line_end].trim_matches([' ', '\t']).is_empty()
    {
        start = line_start;
        end = if src[line_end..].starts_with("\r\n") {
            line_end + 2
        } else {
            (line_end + 1).min(src.len())
        };
    } else if let Some(next) = next
        && next <= line_end
        && src[end..next].trim_matches([' ', '\t']).is_empty()
    {
        end = next;
    }

    // 마지막 항목 앞 쉼표는 주석이나 줄바꿈을 건너뛰어야 하면 별도로 지운다.
    let mut extra_removals = Vec::new();
    if next.is_none()
        && let Some(comma) = previous_comma
    {
        if src[comma.end..start].trim_matches([' ', '\t']).is_empty() {
            start = comma.start;
        } else {
            extra_removals.push(comma);
        }
    }
    extra_removals.extend(following_comma.filter(|comma| comma.start >= end));
    Edit {
        path,
        span: Span { start, end },
        new_text: String::new(),
        extra_removals,
    }
}
