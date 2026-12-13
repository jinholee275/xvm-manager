//! 다른 멤버와 주석의 바이트를 보존하는 멤버 삭제 편집.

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
    let next = members.get(index + 1);
    let key_start = member.key_span.start;
    let value_end = member.value.span.end;
    let limit = next.map_or(node.span.end - 1, |member| member.key_span.start);

    let between = |start, end| {
        let first = doc.tokens.partition_point(|token| token.span.start < start);
        doc.tokens[first..]
            .iter()
            .take_while(move |token| token.span.end <= end)
    };
    let following_comma = between(value_end, limit)
        .find(|token| token.kind == TokenKind::Comma)
        .map(|token| token.span);
    let previous_comma = index.checked_sub(1).and_then(|previous| {
        between(members[previous].value.span.end, key_start)
            .find(|token| token.kind == TokenKind::Comma)
            .map(|token| token.span)
    });

    let src = &doc.src;
    let line_start = src[..key_start].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let line_end = src[value_end..]
        .find(['\r', '\n'])
        .map_or(src.len(), |i| value_end + i);
    let mut end = value_end;
    for token in between(value_end, limit) {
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
        && next.key_span.start <= line_end
        && src[end..next.key_span.start]
            .trim_matches([' ', '\t'])
            .is_empty()
    {
        end = next.key_span.start;
    }

    // 마지막 멤버 앞 쉼표는 주석이나 줄바꿈을 건너뛰어야 하면 별도로 지운다.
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
    Some(Edit {
        path: object.child(Seg::Key(key.to_owned())),
        span: Span { start, end },
        new_text: String::new(),
        extra_removals,
    })
}
