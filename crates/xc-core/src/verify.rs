//! 편집 적용과 3중 검증. 파일을 쓰기 전의 안전 관문이다.
//!
//! 편집한 토큰 밖의 바이트와 구조가 하나라도 달라지면 거절한다.

use crate::{Document, NodePath, ParseError, Span, Value, parse};

/// 값 토큰 하나를 새 원문으로 바꾸는 편집.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: NodePath,
    pub span: Span,
    pub new_text: String,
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

/// span 순으로 정렬한 편집 목록. 겹치면 `Overlap`.
fn sorted(edits: &[Edit]) -> Result<Vec<&Edit>, VerifyError> {
    let mut v: Vec<&Edit> = edits.iter().collect();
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
        out.push_str(&e.new_text);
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
    // 1. 재파싱
    let new_doc = parse(new_src)?;

    // 편집 대상의 경로와 span이 일치해야 한다. 풀기 표시가 있으면 원본은 매크로여야 한다.
    let sorted = sorted(edits)?;
    for path in detached {
        if !edits.iter().any(|e| e.path == *path) {
            return Err(VerifyError::EditTargetMismatch(path.clone()));
        }
    }
    let old_walk = original.walk();
    let mut edited_idx = Vec::with_capacity(sorted.len());
    for e in &sorted {
        let is_detached = detached.contains(&e.path);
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
        edited_idx.push(idx);
    }

    // 2. 편집 밖 바이트
    check_outside_bytes(&original.src, &sorted, new_src)?;

    // 3. 구조와 값
    let new_walk = new_doc.walk();
    if old_walk.len() != new_walk.len() {
        return Err(VerifyError::StructureChanged);
    }
    for (i, ((op, on), (np, nn))) in old_walk.iter().zip(&new_walk).enumerate() {
        let valid_detach = matches!((&on.value, &nn.value), (Value::Macro(_), Value::Scalar(_)))
            && detached.contains(op)
            && edited_idx.contains(&i);
        if op != np || (kind(&on.value) != kind(&nn.value) && !valid_detach) {
            return Err(VerifyError::StructureChanged);
        }
    }
    for (i, ((path, on), (_, nn))) in old_walk.iter().zip(&new_walk).enumerate() {
        if let Some(k) = edited_idx.iter().position(|&x| x == i) {
            // 원문은 의도한 그대로여야 한다. 일반 편집은 스칼라 종류도 유지해야 한다.
            let valid_value = match (&on.value, &nn.value) {
                (Value::Scalar(a), Value::Scalar(b)) => {
                    std::mem::discriminant(a) == std::mem::discriminant(b)
                }
                (Value::Macro(_), Value::Scalar(_)) => true,
                _ => false,
            };
            if !valid_value || new_doc.text(nn.span) != sorted[k].new_text {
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

fn kind(v: &Value) -> u8 {
    match v {
        Value::Object(_) => 0,
        Value::Array(_) => 1,
        Value::Scalar(_) => 2,
        Value::Macro(_) => 3,
    }
}

/// 편집 구간 사이의 원본 조각이 새 텍스트에 그대로 이어지는지 비교한다.
fn check_outside_bytes(old: &str, sorted: &[&Edit], new: &str) -> Result<(), VerifyError> {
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
        n += seg.len() + e.new_text.len();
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
        }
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
