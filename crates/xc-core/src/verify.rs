//! 편집 적용과 3중 검증. 파일을 쓰기 전의 안전 관문이다.
//!
//! 편집한 토큰 밖의 바이트와 구조가 하나라도 달라지면 거절한다.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Document, NodePath, ParseError, Seg, Span, Value, append_members, can_copy_value,
    element_duplicate, element_removal, member_removal, parse, ref_insert_point,
};

/// 원문에 적용할 토큰 교체, 삽입 또는 멤버 삭제.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: NodePath,
    pub span: Span,
    pub new_text: String,
    /// 멤버 범위와 떨어져 있어 별도로 지울 쉼표 구간.
    pub extra_removals: Vec<Span>,
}

impl Edit {
    pub fn spans(&self) -> impl Iterator<Item = Span> {
        std::iter::once(self.span).chain(self.extra_removals.iter().copied())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("편집 구간이 겹칩니다")]
    Overlap,
    #[error("편집 결과가 파싱되지 않습니다: {0}")]
    Parse(#[from] ParseError),
    #[error("편집하지 않은 바이트가 바뀌었습니다 (오프셋 {offset})")]
    OutsideBytesChanged { offset: usize },
    #[error("문서 구조가 바뀌었습니다")]
    StructureChanged,
    #[error("편집하지 않은 값이 바뀌었습니다: {0}")]
    UnexpectedChange(NodePath),
    #[error("편집 대상이 원본의 스칼라 토큰과 맞지 않습니다: {0}")]
    EditTargetMismatch(NodePath),
}

struct Fragment<'a> {
    path: &'a NodePath,
    span: Span,
    new_text: &'a str,
}

/// span 순으로 정렬한 편집 조각. 겹치면 `Overlap`.
fn sorted(edits: &[Edit]) -> Result<Vec<Fragment<'_>>, VerifyError> {
    let mut v: Vec<_> = edits
        .iter()
        .flat_map(|edit| {
            let main = Fragment {
                path: &edit.path,
                span: edit.span,
                new_text: &edit.new_text,
            };
            std::iter::once(main).chain(edit.extra_removals.iter().map(|&span| Fragment {
                path: &edit.path,
                span,
                new_text: "",
            }))
        })
        .collect();
    v.sort_by_key(|e| (e.span.start, e.span.end));
    for w in v.windows(2) {
        if w[1].span.start < w[0].span.end {
            return Err(VerifyError::Overlap);
        }
    }
    Ok(v)
}

/// 편집을 원문에 적용한 새 텍스트를 만든다.
pub fn apply_edits(src: &str, edits: &[Edit]) -> Result<String, VerifyError> {
    let sorted = sorted(edits)?;
    let mut out = String::with_capacity(src.len());
    let mut cur = 0;
    for e in sorted {
        let Span { start, end } = e.span;
        if start > end
            || end > src.len()
            || !src.is_char_boundary(start)
            || !src.is_char_boundary(end)
        {
            return Err(VerifyError::EditTargetMismatch(e.path.clone()));
        }
        out.push_str(&src[cur..start]);
        out.push_str(e.new_text);
        cur = end;
    }
    out.push_str(&src[cur..]);
    Ok(out)
}

/// 편집 결과 `new_src`가 편집한 토큰 말고는 원본과 같은지 검증하고 새 문서를 돌려준다.
pub fn verify(original: &Document, edits: &[Edit], new_src: &str) -> Result<Document, VerifyError> {
    verify_with_detached(original, edits, &[], new_src)
}

/// `detached`에 표시한 경로의 매크로를 스칼라로 바꾸는 편집도 검증한다.
pub fn verify_with_detached(
    original: &Document,
    edits: &[Edit],
    detached: &[NodePath],
    new_src: &str,
) -> Result<Document, VerifyError> {
    verify_with(
        original,
        edits,
        &VerifyAllow {
            detached,
            ..VerifyAllow::default()
        },
        new_src,
    )
}

/// 매크로 풀기, 키 삽입 및 구조 변경을 허용할 경로.
#[derive(Default)]
pub struct VerifyAllow<'a> {
    pub detached: &'a [NodePath],
    pub inserted: &'a [NodePath],
    pub appended: &'a [NodePath],
    pub removed: &'a [NodePath],
    /// 복제할 원본 요소의 경로.
    pub duplicated: &'a [NodePath],
}

/// 허용 목록에 표시한 구조 편집과 스칼라 편집의 결과를 검증한다.
///
/// 같은 객체의 삽입 키는 편집 하나로 묶고 첫 키를 편집 경로로 쓴다.
/// 모든 키 경로를 $ref 뒤 삽입은 inserted에, 객체 끝 추가는 appended에 표시한다.
pub fn verify_with(
    original: &Document,
    edits: &[Edit],
    allow: &VerifyAllow,
    new_src: &str,
) -> Result<Document, VerifyError> {
    // 1. 재파싱
    let new_doc = parse(new_src)?;

    // 편집 대상의 경로와 span이 일치해야 한다. 풀기 표시가 있으면 원본은 매크로여야 한다.
    let sorted = sorted(edits)?;
    for path in allow.detached {
        if !edits.iter().any(|e| e.path == *path) {
            return Err(VerifyError::EditTargetMismatch(path.clone()));
        }
    }
    let mut structural = BTreeSet::new();
    let mut removed_spans = Vec::new();
    let mut arrays = BTreeMap::new();
    let allowed = allow
        .removed
        .iter()
        .map(|path| (path, false))
        .chain(allow.duplicated.iter().map(|path| (path, true)));
    for (path, duplicate) in allowed {
        let mismatch = || VerifyError::EditTargetMismatch(path.clone());
        let Some((segment, parent)) = path.0.split_last() else {
            return Err(mismatch());
        };
        let parent = NodePath(parent.to_vec());
        let expected = match segment {
            Seg::Key(key) if !duplicate => member_removal(original, &parent, key),
            Seg::Index(index) => {
                if arrays.keys().any(|array: &NodePath| {
                    array.is_prefix_of(&parent) || parent.is_prefix_of(array)
                }) {
                    return Err(mismatch());
                }
                arrays.insert(parent.clone(), (*index, duplicate));
                if duplicate {
                    element_duplicate(original, &parent, *index)
                } else {
                    element_removal(original, &parent, *index)
                }
            }
            Seg::Key(_) => None,
        }
        .ok_or_else(mismatch)?;
        let mut matching = edits.iter().filter(|edit| &edit.path == path);
        if matching.next() != Some(&expected)
            || matching.next().is_some()
            || !structural.insert(path)
        {
            return Err(mismatch());
        }
        if !duplicate {
            removed_spans.push(expected.span);
        }
    }

    let appended = check_appends(original, &new_doc, edits, allow.appended, &mut structural)?;
    let mut old_walk = original.walk();
    old_walk.retain(|(_, node)| {
        !removed_spans
            .iter()
            .any(|span| span.start <= node.span.start && node.span.end <= span.end)
    });
    let mut replacements = Vec::with_capacity(edits.len());
    for e in edits {
        if structural.contains(&e.path) {
            continue;
        }
        if !e.extra_removals.is_empty() {
            return Err(VerifyError::EditTargetMismatch(e.path.clone()));
        }
        let is_detached = allow.detached.contains(&e.path);
        if e.span.start == e.span.end && !is_detached && allow.inserted.contains(&e.path) {
            continue;
        }
        let idx = old_walk
            .iter()
            .position(|(p, n)| {
                *p == e.path
                    && n.span == e.span
                    && matches!(
                        (is_detached, &n.value),
                        (true, Value::Macro(_)) | (false, Value::Scalar(_))
                    )
            })
            .ok_or_else(|| VerifyError::EditTargetMismatch(e.path.clone()))?;
        replacements.push((idx, e));
    }

    // 2. 편집 밖 바이트
    check_outside_bytes(&original.src, &sorted, allow, new_src)?;

    // 3. 구조와 값
    let mut inserted = check_insertions(original, &sorted, allow, new_src)?;
    if !inserted.is_empty()
        && let Some((path, _)) = old_walk
            .iter()
            .find(|(path, _)| inserted.contains_key(path))
    {
        return Err(VerifyError::EditTargetMismatch(path.clone()));
    }
    let copies = check_array_elements(original, &new_doc, &arrays)?;
    let mut new_walk = new_doc.walk();
    new_walk.retain(|(path, node)| {
        if copies.iter().any(|copy| copy.is_prefix_of(path))
            || appended.iter().any(|(added, span)| {
                added.is_prefix_of(path)
                    && span.start <= node.span.start
                    && node.span.end <= span.end
            })
        {
            return false;
        }
        if matches!(node.value, Value::Scalar(_)) && inserted.get(path) == Some(&node.span) {
            inserted.remove(path);
            return false;
        }
        true
    });
    if !inserted.is_empty() {
        return Err(VerifyError::StructureChanged);
    }
    if old_walk.len() != new_walk.len() {
        return Err(VerifyError::StructureChanged);
    }
    for (i, ((op, on), (np, nn))) in old_walk.iter().zip(&new_walk).enumerate() {
        let valid_detach = matches!((&on.value, &nn.value), (Value::Macro(_), Value::Scalar(_)))
            && allow.detached.contains(op)
            && replacements.iter().any(|(idx, _)| *idx == i);
        if shifted_path(op, &arrays).as_ref() != np
            || (kind(&on.value) != kind(&nn.value) && !valid_detach)
        {
            return Err(VerifyError::StructureChanged);
        }
    }
    for (i, ((path, on), (_, nn))) in old_walk.iter().zip(&new_walk).enumerate() {
        if let Some((_, edit)) = replacements.iter().find(|(idx, _)| *idx == i) {
            // 원문은 의도한 그대로여야 한다. 일반 편집은 스칼라 종류도 유지해야 한다.
            let valid_value = match (&on.value, &nn.value) {
                (Value::Scalar(a), Value::Scalar(b)) => {
                    std::mem::discriminant(a) == std::mem::discriminant(b)
                }
                (Value::Macro(_), Value::Scalar(_)) => true,
                _ => false,
            };
            if !valid_value || new_doc.text(nn.span) != edit.new_text {
                return Err(VerifyError::UnexpectedChange(path.clone()));
            }
            continue;
        }
        let same = match (&on.value, &nn.value) {
            (Value::Scalar(a), Value::Scalar(b)) => a == b,
            (Value::Macro(a), Value::Macro(b)) => a == b,
            _ => true,
        };
        if !same {
            return Err(VerifyError::UnexpectedChange(path.clone()));
        }
    }
    Ok(new_doc)
}

/// 추가 대상이 객체 마지막에 정확히 한 번씩 들어갔는지 비교한다.
fn check_appends<'a>(
    old: &Document,
    new: &Document,
    edits: &'a [Edit],
    paths: &[NodePath],
    structural: &mut BTreeSet<&'a NodePath>,
) -> Result<BTreeMap<NodePath, Span>, VerifyError> {
    let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
    for path in paths {
        let Some((Seg::Key(key), parent)) = path.0.split_last() else {
            return Err(VerifyError::EditTargetMismatch(path.clone()));
        };
        if !groups
            .entry(NodePath(parent.to_vec()))
            .or_default()
            .insert(key.as_str())
        {
            return Err(VerifyError::EditTargetMismatch(path.clone()));
        }
    }
    let mut appended = BTreeMap::new();
    for (object, mut keys) in groups {
        let Some(Value::Object(members)) = new.get(&object).map(|node| &node.value) else {
            return Err(VerifyError::StructureChanged);
        };
        let Some(last) = members.len().checked_sub(keys.len()) else {
            return Err(VerifyError::StructureChanged);
        };
        let mut entries = Vec::new();
        for member in &members[last..] {
            let path = object.child(Seg::Key(member.key.clone()));
            if !keys.remove(member.key.as_str()) || !can_copy_value(&member.value) {
                return Err(VerifyError::EditTargetMismatch(path));
            }
            appended.insert(path, member.value.span);
            entries.push((member.key.as_str(), new.text(member.value.span)));
        }
        let expected =
            append_members(old, &object, &entries).ok_or(VerifyError::StructureChanged)?;
        let mut matching = edits.iter().filter(|edit| edit.path == expected.path);
        let Some(edit) = matching.next() else {
            return Err(VerifyError::EditTargetMismatch(expected.path));
        };
        if *edit != expected || matching.next().is_some() || !structural.insert(&edit.path) {
            return Err(VerifyError::EditTargetMismatch(expected.path));
        }
    }
    Ok(appended)
}

/// 바뀐 배열 안에서 기존 요소들과 복제 요소의 원문을 차례로 비교한다.
fn check_array_elements(
    old: &Document,
    new: &Document,
    arrays: &BTreeMap<NodePath, (usize, bool)>,
) -> Result<Vec<NodePath>, VerifyError> {
    let mut copies = Vec::new();
    for (path, &(index, duplicate)) in arrays {
        let spans = |doc: &Document| match doc.get(path).map(|node| &node.value) {
            Some(Value::Array(items)) => {
                Some(items.iter().map(|item| item.span).collect::<Vec<_>>())
            }
            _ => None,
        };
        let mut expected = spans(old).ok_or(VerifyError::StructureChanged)?;
        if duplicate {
            expected.insert(index + 1, expected[index]);
            copies.push(path.child(Seg::Index(index + 1)));
        } else {
            expected.remove(index);
        }
        let actual = spans(new).ok_or(VerifyError::StructureChanged)?;
        if expected.len() != actual.len() {
            return Err(VerifyError::StructureChanged);
        }
        for (i, (old_span, new_span)) in expected.into_iter().zip(actual).enumerate() {
            if old.text(old_span) != new.text(new_span) {
                return Err(VerifyError::UnexpectedChange(path.child(Seg::Index(i))));
            }
        }
    }
    Ok(copies)
}

fn shifted_path<'a>(
    path: &'a NodePath,
    arrays: &BTreeMap<NodePath, (usize, bool)>,
) -> Cow<'a, NodePath> {
    for (array, &(changed, duplicate)) in arrays {
        if array.is_prefix_of(path)
            && let Some(Seg::Index(index)) = path.0.get(array.0.len())
            && *index > changed
        {
            let mut shifted = path.clone();
            shifted.0[array.0.len()] = Seg::Index(if duplicate { index + 1 } else { index - 1 });
            return Cow::Owned(shifted);
        }
    }
    Cow::Borrowed(path)
}

/// 삽입 텍스트에서 새 문서에 나타나야 할 스칼라의 경로와 span을 구한다.
fn check_insertions(
    original: &Document,
    sorted: &[Fragment<'_>],
    allow: &VerifyAllow<'_>,
    new_src: &str,
) -> Result<BTreeMap<NodePath, Span>, VerifyError> {
    let allowed = allow.inserted;
    let mut inserted = BTreeMap::new();
    if allowed.is_empty() {
        return Ok(inserted);
    }
    let mut remaining: BTreeSet<_> = allowed.iter().cloned().collect();
    if remaining.len() != allowed.len() {
        return Err(VerifyError::StructureChanged);
    }
    let mut offsets = BTreeSet::new();
    let (mut old_end, mut new_end) = (0, 0);
    for edit in sorted {
        let start = new_end + (edit.span.start - old_end);
        old_end = edit.span.end;
        new_end = start + edit.new_text.len();
        if edit.span.start != edit.span.end
            || allow.duplicated.contains(edit.path)
            || allow.appended.contains(edit.path)
        {
            continue;
        }

        let mismatch = || VerifyError::EditTargetMismatch(edit.path.clone());
        let Some((Seg::Key(first_key), parent)) = edit.path.0.split_last() else {
            return Err(mismatch());
        };
        let object = NodePath(parent.to_vec());
        let point = ref_insert_point(original, &object).ok_or_else(mismatch)?;
        if edit.span.start != point.offset || !offsets.insert(point.offset) {
            return Err(mismatch());
        }
        if new_src.get(start..new_end) != Some(edit.new_text) {
            return Err(VerifyError::UnexpectedChange(edit.path.clone()));
        }

        // 중괄호를 붙여 삽입한 멤버를 파싱하고 여는 중괄호로 인해 밀린 위치를 보정한다.
        let (members_text, fragment_offset) = if point.after_line_comment {
            // 주석 뒤 삽입은 원본 줄의 줄바꿈과 들여쓰기로 시작해야 한다.
            if !edit.new_text.starts_with(point.sep.as_str()) {
                return Err(mismatch());
            }
            (edit.new_text.strip_suffix(',').ok_or_else(mismatch)?, 1)
        } else {
            (edit.new_text.strip_prefix(',').ok_or_else(mismatch)?, 0)
        };
        let fragment = parse(&format!("{{{members_text}}}"))?;
        let Value::Object(members) = fragment.root.value else {
            return Err(mismatch());
        };
        if members
            .first()
            .is_none_or(|member| member.key != *first_key)
        {
            return Err(mismatch());
        }
        for member in members {
            let path = object.child(Seg::Key(member.key));
            if !remaining.remove(&path) {
                return Err(VerifyError::EditTargetMismatch(path));
            }
            if !matches!(member.value.value, Value::Scalar(_)) {
                return Err(VerifyError::StructureChanged);
            }
            let span = member.value.span;
            inserted.insert(
                path,
                Span {
                    start: start + span.start - fragment_offset,
                    end: start + span.end - fragment_offset,
                },
            );
        }
    }
    if let Some(path) = remaining.pop_first() {
        return Err(VerifyError::EditTargetMismatch(path));
    }
    Ok(inserted)
}

fn kind(v: &Value) -> u8 {
    match v {
        Value::Object(_) => 0,
        Value::Array(_) => 1,
        Value::Scalar(_) => 2,
        Value::Macro(_) => 3,
    }
}

/// 편집 구간 사이의 원본 조각이 새 텍스트에 그대로 이어지는지 비교한다.
fn check_outside_bytes(
    old: &str,
    sorted: &[Fragment<'_>],
    allow: &VerifyAllow<'_>,
    new: &str,
) -> Result<(), VerifyError> {
    let (old, new) = (old.as_bytes(), new.as_bytes());
    let mut o = 0;
    let mut n = 0;
    let segment = |old_seg: &[u8], n: usize| -> Result<(), VerifyError> {
        let new_seg = new.get(n..).unwrap_or(&[]);
        let common = old_seg.len().min(new_seg.len());
        match (0..common).find(|&i| old_seg[i] != new_seg[i]) {
            Some(i) => Err(VerifyError::OutsideBytesChanged { offset: n + i }),
            None if new_seg.len() < old_seg.len() => {
                Err(VerifyError::OutsideBytesChanged { offset: n + common })
            }
            None => Ok(()),
        }
    };
    for e in sorted {
        let seg = old.get(o..e.span.start).unwrap_or(&[]);
        segment(seg, n)?;
        n += seg.len();
        if allow.duplicated.contains(e.path) || allow.appended.contains(e.path) {
            segment(e.new_text.as_bytes(), n)?;
        }
        n += e.new_text.len();
        o = e.span.end;
    }
    let tail = old.get(o..).unwrap_or(&[]);
    segment(tail, n)?;
    if new.len() != n + tail.len() {
        return Err(VerifyError::OutsideBytesChanged {
            offset: new.len().min(n + tail.len()),
        });
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{NewValue, Scalar, Seg, encode_value};
    use std::path::Path;

    const DETACH_SRC: &str =
        "{\n  \"def\": { \"en\": \"0xF50800\" },\n  \"a\": ${\"def.en\"}, // c\n  \"b\": 1\n}\n";

    fn edit(doc: &Document, key: &str, new_text: &str) -> Edit {
        let path = NodePath(vec![Seg::Key(key.to_string())]);
        let span = doc.get(&path).unwrap().span;
        Edit {
            path,
            span,
            new_text: new_text.to_string(),
            extra_removals: Vec::new(),
        }
    }

    const INSERT_SRC: &str = r#"{"x":{"$ref":{"path":"def.a"},"b":1},"n":1}"#;

    fn insert_edit(path: &str, offset: usize, new_text: &str) -> Edit {
        Edit {
            path: NodePath::from_dotted(path),
            span: Span {
                start: offset,
                end: offset,
            },
            new_text: new_text.into(),
            extra_removals: Vec::new(),
        }
    }

    fn verify_insert_edits(
        doc: &Document,
        edits: &[Edit],
        inserted: &[NodePath],
    ) -> Result<Document, VerifyError> {
        let new_src = apply_edits(&doc.src, edits).unwrap();
        verify_with(
            doc,
            edits,
            &VerifyAllow {
                detached: &[],
                inserted,
                appended: &[],
                removed: &[],
                duplicated: &[],
            },
            &new_src,
        )
    }

    #[test]
    fn verify_with_accepts_flagged_insert() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edits = [
            insert_edit("x.alpha", offset, r#", "alpha": 50"#),
            edit(&doc, "n", "42"),
        ];
        let new_doc =
            verify_insert_edits(&doc, &edits, std::slice::from_ref(&edits[0].path)).unwrap();
        assert_eq!(
            new_doc.src,
            r#"{"x":{"$ref":{"path":"def.a"}, "alpha": 50,"b":1},"n":42}"#
        );
    }

    #[test]
    fn verify_rejects_insert_after_line_comment_with_other_line_ending() {
        let src = "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"b\": 1\n}";
        let doc = parse(src).unwrap();
        let offset = src.find(" // note").unwrap() + " // note".len();
        let edits = [insert_edit("a", offset, "\r  \"a\": 1,")];
        let allow = VerifyAllow {
            detached: &[],
            inserted: std::slice::from_ref(&edits[0].path),
            appended: &[],
            removed: &[],
            duplicated: &[],
        };
        let new_src = apply_edits(src, &edits).unwrap();
        assert!(verify_with(&doc, &edits, &allow, &new_src).is_err());
    }

    #[test]
    fn verify_accepts_insert_after_line_comment() {
        let src = "{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"b\": 1\n}";
        let doc = parse(src).unwrap();
        let offset = src.find(" // note").unwrap() + " // note".len();
        let edits = [insert_edit("a", offset, "\n  \"a\": 1,")];
        let allow = VerifyAllow {
            detached: &[],
            inserted: std::slice::from_ref(&edits[0].path),
            appended: &[],
            removed: &[],
            duplicated: &[],
        };
        let new_src = apply_edits(src, &edits).unwrap();
        verify_with(&doc, &edits, &allow, &new_src).unwrap();

        let tampered = new_src.replace("// note", "// mote");
        assert!(matches!(
            verify_with(&doc, &edits, &allow, &tampered),
            Err(VerifyError::OutsideBytesChanged { .. })
        ));
    }

    #[test]
    fn verify_with_accepts_inserts_in_two_objects() {
        let src = r#"{"x":{"$ref":{"path":"def.a"}},"y":{"$ref":{"path":"def.b"}}}"#;
        let doc = parse(src).unwrap();
        let edits = [
            insert_edit("x.a", src.find("}},").unwrap() + 1, r#", "a": 1"#),
            insert_edit("y.b", src.rfind("}}}").unwrap() + 1, r#", "b": "t""#),
        ];
        let inserted = [edits[0].path.clone(), edits[1].path.clone()];
        let new_doc = verify_insert_edits(&doc, &edits, &inserted).unwrap();
        assert_eq!(
            new_doc.src,
            r#"{"x":{"$ref":{"path":"def.a"}, "a": 1},"y":{"$ref":{"path":"def.b"}, "b": "t"}}"#
        );
    }

    #[test]
    fn verify_with_accepts_grouped_keys() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.a", offset, r#", "a": 1, "c": "t""#);
        let inserted = [NodePath::from_dotted("x.c"), edit.path.clone()];
        let new_doc = verify_insert_edits(&doc, &[edit], &inserted).unwrap();
        assert_eq!(
            new_doc.src,
            r#"{"x":{"$ref":{"path":"def.a"}, "a": 1, "c": "t","b":1},"n":1}"#
        );
    }

    #[test]
    fn unflagged_insert_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.alpha", offset, r#", "alpha": 50"#);
        assert!(verify_insert_edits(&doc, &[edit], &[]).is_err());
    }

    #[test]
    fn grouped_insert_with_unflagged_key_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.a", offset, r#", "a": 1, "z": 2"#);
        assert!(matches!(
            verify_insert_edits(&doc, std::slice::from_ref(&edit), std::slice::from_ref(&edit.path)),
            Err(VerifyError::EditTargetMismatch(path)) if path == NodePath::from_dotted("x.z")
        ));
    }

    #[test]
    fn grouped_insert_with_edit_path_other_than_first_key_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.z", offset, r#", "a": 1, "z": 2"#);
        let inserted = [NodePath::from_dotted("x.a"), edit.path.clone()];
        assert!(matches!(
            verify_insert_edits(&doc, std::slice::from_ref(&edit), &inserted),
            Err(VerifyError::EditTargetMismatch(path)) if path == edit.path
        ));
    }

    #[test]
    fn insert_text_that_closes_object_and_opens_another_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.a", offset, r#", "a": 1}, "y": {"z": 2"#);
        let edits = std::slice::from_ref(&edit);
        let new_src = apply_edits(INSERT_SRC, edits).unwrap();
        assert!(parse(&new_src).is_ok());
        let allow = VerifyAllow {
            detached: &[],
            inserted: std::slice::from_ref(&edit.path),
            appended: &[],
            removed: &[],
            duplicated: &[],
        };
        assert!(matches!(
            verify_with(&doc, edits, &allow, &new_src),
            Err(VerifyError::Parse(_))
        ));
    }

    #[test]
    fn duplicate_insert_path_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.a", offset, r#", "a": 1"#);
        let inserted = [edit.path.clone(), edit.path.clone()];
        assert!(matches!(
            verify_insert_edits(&doc, &[edit], &inserted),
            Err(VerifyError::StructureChanged)
        ));
    }

    #[test]
    fn insert_not_after_ref_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},\"n\"").unwrap();
        let edit = insert_edit("x.alpha", offset, r#", "alpha": 50"#);
        assert!(matches!(
            verify_insert_edits(&doc, std::slice::from_ref(&edit), std::slice::from_ref(&edit.path)),
            Err(VerifyError::EditTargetMismatch(path)) if path == edit.path
        ));
    }

    #[test]
    fn inserted_non_scalar_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        for text in [r#", "alpha": {}"#, r#", "alpha": ${"def.a"}"#] {
            let edit = insert_edit("x.alpha", offset, text);
            assert!(matches!(
                verify_insert_edits(
                    &doc,
                    std::slice::from_ref(&edit),
                    std::slice::from_ref(&edit.path)
                ),
                Err(VerifyError::StructureChanged)
            ));
        }
    }

    #[test]
    fn inserted_key_already_present_rejected() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.b", offset, r#", "b": 50"#);
        assert!(
            verify_insert_edits(
                &doc,
                std::slice::from_ref(&edit),
                std::slice::from_ref(&edit.path)
            )
            .is_err()
        );
    }

    #[test]
    fn inserted_key_path_in_duplicate_object_rejected() {
        let src = r#"{"x":{"$ref":{"path":"def.a"}},"x":{"a":1}}"#;
        let doc = parse(src).unwrap();
        let offset = src.find("}},").unwrap() + 1;
        let edit = insert_edit("x.a", offset, r#", "a": 50"#);
        assert!(
            verify_insert_edits(
                &doc,
                std::slice::from_ref(&edit),
                std::slice::from_ref(&edit.path)
            )
            .is_err()
        );
    }

    #[test]
    fn verify_with_rejects_tampered_insert_text() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edit = insert_edit("x.alpha", offset, r#", "alpha": 50"#);
        let edits = std::slice::from_ref(&edit);
        let new_src = apply_edits(INSERT_SRC, edits).unwrap().replace("50", "51");
        let allow = VerifyAllow {
            detached: &[],
            inserted: std::slice::from_ref(&edit.path),
            appended: &[],
            removed: &[],
            duplicated: &[],
        };
        assert!(verify_with(&doc, edits, &allow, &new_src).is_err());
    }

    #[test]
    fn verify_with_rejects_separate_inserts_in_one_object() {
        let doc = parse(INSERT_SRC).unwrap();
        let offset = INSERT_SRC.find("},").unwrap() + 1;
        let edits = [
            insert_edit("x.a", offset, r#", "a": 1"#),
            insert_edit("x.c", offset, r#", "c": 2"#),
        ];
        let inserted = [edits[0].path.clone(), edits[1].path.clone()];
        assert!(verify_insert_edits(&doc, &edits, &inserted).is_err());
    }

    #[test]
    fn verify_with_detached_unchanged() {
        let doc = parse(DETACH_SRC).unwrap();
        let edits = [edit(&doc, "a", "\"0x123456\""), edit(&doc, "b", "2")];
        let detached = std::slice::from_ref(&edits[0].path);
        let new_src = apply_edits(DETACH_SRC, &edits).unwrap();
        let allow = VerifyAllow {
            detached,
            inserted: &[],
            appended: &[],
            removed: &[],
            duplicated: &[],
        };
        assert_eq!(
            verify_with(&doc, &edits, &allow, &new_src).unwrap(),
            verify_with_detached(&doc, &edits, detached, &new_src).unwrap()
        );
    }

    #[test]
    fn valid_edit_passes_and_preserves_bom_crlf() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/synthetic/bom_crlf.xc");
        let src = std::fs::read_to_string(p).unwrap();
        let doc = parse(&src).unwrap();
        let e = edit(&doc, "n", "\"90\"");
        let new = apply_edits(&src, std::slice::from_ref(&e)).unwrap();
        let nd = verify(&doc, &[e], &new).unwrap();
        assert!(new.starts_with('\u{feff}'));
        assert_eq!(new.matches("\r\n").count(), src.matches("\r\n").count());
        assert_eq!(nd.src, new);
    }

    #[test]
    fn no_edits_requires_identical_text() {
        let doc = parse("{\"a\":1}").unwrap();
        assert!(verify(&doc, &[], "{\"a\":1}").is_ok());
        assert!(matches!(
            verify(&doc, &[], "{\"a\":2}"),
            Err(VerifyError::OutsideBytesChanged { offset: 5 })
        ));
    }

    #[test]
    fn detached_macro_to_scalar_accepted() {
        let doc = parse(DETACH_SRC).unwrap();
        let edit = edit(&doc, "a", "\"0x123456\"");
        let edits = std::slice::from_ref(&edit);
        let detached = std::slice::from_ref(&edit.path);
        let new = apply_edits(DETACH_SRC, edits).unwrap();
        let verified = verify_with_detached(&doc, edits, detached, &new).unwrap();
        assert_eq!(
            verified.get(&edit.path).unwrap().value,
            Value::Scalar(Scalar::String("0x123456".into()))
        );
    }

    #[test]
    fn unflagged_macro_to_scalar_rejected() {
        let doc = parse(DETACH_SRC).unwrap();
        let edit = edit(&doc, "a", "\"0x123456\"");
        let edits = std::slice::from_ref(&edit);
        let new = apply_edits(DETACH_SRC, edits).unwrap();
        assert!(matches!(
            verify(&doc, edits, &new),
            Err(VerifyError::EditTargetMismatch(path)) if path == edit.path
        ));
        assert!(matches!(
            verify_with_detached(&doc, edits, &[], &new),
            Err(VerifyError::EditTargetMismatch(path)) if path == edit.path
        ));
    }

    #[test]
    fn scalar_to_macro_rejected_even_if_flagged() {
        let doc = parse(DETACH_SRC).unwrap();
        let edit = edit(&doc, "b", "${\"def.en\"}");
        let edits = std::slice::from_ref(&edit);
        let detached = std::slice::from_ref(&edit.path);
        let new = apply_edits(DETACH_SRC, edits).unwrap();
        assert!(matches!(
            verify_with_detached(&doc, edits, detached, &new),
            Err(VerifyError::EditTargetMismatch(path)) if path == edit.path
        ));
        assert!(matches!(
            verify_with_detached(&doc, edits, &[], &new),
            Err(VerifyError::StructureChanged)
        ));
    }

    #[test]
    fn detached_flag_without_edit_rejected() {
        let doc = parse(DETACH_SRC).unwrap();
        let path = NodePath(vec![Seg::Key("a".into())]);
        assert!(matches!(
            verify_with_detached(&doc, &[], std::slice::from_ref(&path), DETACH_SRC),
            Err(VerifyError::EditTargetMismatch(rejected)) if rejected == path
        ));
    }

    #[test]
    fn detached_edit_must_keep_outside_bytes() {
        let doc = parse(DETACH_SRC).unwrap();
        let edit = edit(&doc, "a", "\"0x123456\"");
        let edits = std::slice::from_ref(&edit);
        let detached = std::slice::from_ref(&edit.path);
        let new = apply_edits(DETACH_SRC, edits).unwrap().replace("// c", "");
        assert!(matches!(
            verify_with_detached(&doc, edits, detached, &new),
            Err(VerifyError::OutsideBytesChanged { .. })
        ));
    }

    #[test]
    fn detached_and_normal_edit_together() {
        let doc = parse(DETACH_SRC).unwrap();
        let edits = [edit(&doc, "a", "\"0x123456\""), edit(&doc, "b", "2")];
        let detached = std::slice::from_ref(&edits[0].path);
        let new = apply_edits(DETACH_SRC, &edits).unwrap();
        let verified = verify_with_detached(&doc, &edits, detached, &new).unwrap();
        let target = NodePath(vec![Seg::Key("def".into()), Seg::Key("en".into())]);
        assert_eq!(
            verified.text(verified.get(&target).unwrap().span),
            "\"0xF50800\""
        );
        assert_eq!(
            verified.text(verified.get(&edits[1].path).unwrap().span),
            "2"
        );
    }

    #[test]
    fn edit_that_breaks_syntax_is_rejected() {
        let src = "{\"a\":1,\"b\":2}";
        let doc = parse(src).unwrap();
        let e = edit(&doc, "a", "\"unterminated");
        let new = apply_edits(src, std::slice::from_ref(&e)).unwrap();
        assert!(matches!(
            verify(&doc, &[e], &new),
            Err(VerifyError::Parse(_))
        ));
    }

    #[test]
    fn edit_that_changes_structure_is_rejected() {
        let src = "{\"a\":1,\"b\":2}";
        let doc = parse(src).unwrap();
        let e = edit(&doc, "a", "{\"x\":1}");
        let new = apply_edits(src, std::slice::from_ref(&e)).unwrap();
        assert!(matches!(
            verify(&doc, &[e], &new),
            Err(VerifyError::StructureChanged)
        ));
    }

    #[test]
    fn tampered_outside_byte_is_rejected() {
        let src = "{\"a\":1,\"b\":2}";
        let doc = parse(src).unwrap();
        let e = edit(&doc, "a", "5");
        let new = apply_edits(src, std::slice::from_ref(&e)).unwrap();
        let tampered = new.replace("\"b\":2", "\"b\":3");
        let off = tampered.find('3').unwrap();
        assert!(matches!(
            verify(&doc, &[e], &tampered),
            Err(VerifyError::OutsideBytesChanged { offset }) if offset == off
        ));
    }

    #[test]
    fn length_mismatch_is_rejected() {
        let src = "{\"a\":1}";
        let doc = parse(src).unwrap();
        let e = edit(&doc, "a", "5");
        let new = format!("{} ", apply_edits(src, std::slice::from_ref(&e)).unwrap());
        assert!(matches!(
            verify(&doc, &[e], &new),
            Err(VerifyError::OutsideBytesChanged { .. })
        ));
    }

    #[test]
    fn overlapping_edits_rejected() {
        let src = "{\"a\":1}";
        let doc = parse(src).unwrap();
        let e = edit(&doc, "a", "5");
        let mut f = e.clone();
        f.new_text = "6".into();
        assert!(matches!(
            apply_edits(src, &[e.clone(), f.clone()]),
            Err(VerifyError::Overlap)
        ));
        assert!(matches!(
            verify(&doc, &[e, f], src),
            Err(VerifyError::Overlap)
        ));
    }

    #[test]
    fn edit_target_mismatch_is_rejected() {
        let src = "{\"a\":1,\"o\":{\"k\":2}}";
        let doc = parse(src).unwrap();
        // 컨테이너 편집
        let c = edit(&doc, "o", "3");
        let new = apply_edits(src, std::slice::from_ref(&c)).unwrap();
        assert!(matches!(
            verify(&doc, &[c], &new),
            Err(VerifyError::EditTargetMismatch(_))
        ));
        // span 불일치
        let mut e = edit(&doc, "a", "5");
        e.span.end += 1;
        assert!(matches!(
            verify(&doc, &[e], src),
            Err(VerifyError::EditTargetMismatch(_))
        ));
        // 경로 불일치
        let mut e = edit(&doc, "a", "5");
        e.path = NodePath(vec![Seg::Key("zz".into())]);
        assert!(matches!(
            verify(&doc, &[e], src),
            Err(VerifyError::EditTargetMismatch(_))
        ));
    }

    #[test]
    fn edit_must_keep_scalar_kind() {
        let src = "{\"s\":\"100\",\"n\":100,\"b\":true,\"z\":null}";
        let doc = parse(src).unwrap();
        let check = |key: &str, text: &str| {
            let e = edit(&doc, key, text);
            let new = apply_edits(src, std::slice::from_ref(&e)).unwrap();
            verify(&doc, &[e], &new)
        };
        let s = NodePath(vec![Seg::Key("s".into())]);
        assert!(matches!(check("s", "100"), Err(VerifyError::UnexpectedChange(p)) if p == s));
        assert!(matches!(
            check("n", "\"100\""),
            Err(VerifyError::UnexpectedChange(_))
        ));
        assert!(matches!(
            check("b", "1"),
            Err(VerifyError::UnexpectedChange(_))
        ));
        assert!(matches!(
            check("n", "true"),
            Err(VerifyError::UnexpectedChange(_))
        ));
        assert!(matches!(
            check("z", "0"),
            Err(VerifyError::UnexpectedChange(_))
        ));
        assert!(check("b", "false").is_ok());
        assert!(check("s", "\"90\"").is_ok());
        assert!(check("n", "-1.5").is_ok());
    }

    #[test]
    fn escaped_text_roundtrips() {
        let src = "{\"a\":\"a\",\"b\":1}";
        let doc = parse(src).unwrap();
        let text = "한\"글\\\n줄";
        let enc = encode_value("\"a\"", &NewValue::Text(text.to_string())).unwrap();
        let e = edit(&doc, "a", &enc);
        let new = apply_edits(src, std::slice::from_ref(&e)).unwrap();
        let nd = verify(&doc, &[e], &new).unwrap();
        let node = nd.get(&NodePath(vec![Seg::Key("a".into())])).unwrap();
        assert_eq!(node.value, Value::Scalar(Scalar::String(text.to_string())));
    }
}
