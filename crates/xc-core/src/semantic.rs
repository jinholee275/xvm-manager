//! 참조 해석, 역참조 인덱스, `$ref` 상속.
//!
//! XVM은 `${"file.xc":"path"}`(파일 생략 시 같은 파일)와
//! `"$ref": { "file"?, "path" }`로 다른 위치의 값을 가져온다.
//! `$ref`는 대상 객체를 복사한 뒤 로컬 키로 덮어쓰는 병합이다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::cst::{Document, Member, Node, NodePath, Scalar, Seg, Value};
use crate::lexer::MacroRef;

/// 프로필 안의 위치. `file`은 프로필 폴더 기준 파일 이름이다(예: `"hangar.xc"`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Location {
    pub file: String,
    pub path: NodePath,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.0.is_empty() {
            write!(f, "{}:.", self.file)
        } else {
            write!(f, "{}:{}", self.file, self.path)
        }
    }
}

/// 참조 해석 오류.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    #[error("참조한 파일을 찾을 수 없습니다: {0}")]
    MissingFile(String),
    #[error("참조한 경로를 찾을 수 없습니다: {0}")]
    MissingPath(Location),
    #[error("순환 참조입니다: {}", chain(.0))]
    Cycle(Vec<Location>),
    #[error("프로필 폴더 밖을 가리키는 파일 이름입니다: {0}")]
    Escape(String),
}

fn chain(locs: &[Location]) -> String {
    locs.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" → ")
}

/// 참조 간선. `to`는 매크로를 끝까지 따라간 최종 위치다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefEdge {
    pub from: Location,
    pub to: Location,
}

/// 상속받은 키와 그 키를 정의한 객체의 위치.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inherited {
    pub key: String,
    pub source: Location,
}

/// `analyze()` 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Semantic {
    pub edges: Vec<RefEdge>,
    pub diagnostics: Vec<(Location, ResolveError)>,
    macro_steps: Vec<RefEdge>,
    indexed_targets: BTreeSet<Location>,
}

impl Semantic {
    /// 키나 그 하위 값에 대한 참조를 확인한다. 함께 지우는 하위의 참조는 제외한다.
    /// 루트 파일은 섹션 전체를 가리키므로, 루트에서 온 참조는 대상 자신이나 하위를
    /// 가리킬 때만 센다(조상을 가리키는 참조는 키 하나를 지워도 끊기지 않는다).
    pub fn subtree_referenced(&self, target: &Location, removed_sources: &[NodePath]) -> bool {
        let use_survives = |edge: &RefEdge| {
            edge.to.file == target.file
                && (edge.from.file != target.file
                    || !removed_sources
                        .iter()
                        .any(|path| path.is_prefix_of(&edge.from.path)))
        };
        self.edges
            .iter()
            .filter(|edge| use_survives(edge))
            .any(|edge| {
                target.path.is_prefix_of(&edge.to.path)
                    || (edge.from.file != ROOT_FILE && edge.to.path.is_prefix_of(&target.path))
            })
            || self
                .macro_steps
                .iter()
                .filter(|edge| use_survives(edge))
                .any(|edge| target.path.is_prefix_of(&edge.to.path))
    }

    /// 해당 배열의 인덱스 변경으로 대상이 달라질 수 있는 참조가 있는지 확인한다.
    pub fn array_elements_referenced(&self, array: &Location, from_index: usize) -> bool {
        self.indexed_targets.iter().any(|target| {
            target.file == array.file
                && matches!(target.path.0.strip_prefix(array.path.0.as_slice()),
                    Some([Seg::Index(index), ..]) if *index >= from_index)
        })
    }

    /// `target`이나 그 조상을 가리키는 간선 수.
    /// `@xvm.xc`에서 나온 간선은 프로필 조립용이므로 세지 않는다.
    pub fn usages(&self, target: &Location) -> usize {
        self.edges
            .iter()
            .filter(|e| {
                e.from.file != ROOT_FILE
                    && e.to.file == target.file
                    && e.to.path.is_prefix_of(&target.path)
            })
            .count()
    }
}

/// 프로필을 조립하는 루트 파일.
const ROOT_FILE: &str = "@xvm.xc";

/// 한 번의 해석에서 따라갈 수 있는 참조 수의 상한(순환 감지의 안전장치).
const MAX_HOPS: usize = 64;

/// 해석 중 방문 스택과 누적 이동 수.
#[derive(Default)]
struct Ctx {
    stack: Vec<Location>,
    macro_steps: Vec<Location>,
    hops: usize,
    indexed_targets: BTreeSet<Location>,
}

impl Ctx {
    fn starting_at(loc: &Location) -> Ctx {
        Ctx {
            stack: vec![loc.clone()],
            macro_steps: Vec::new(),
            hops: 0,
            indexed_targets: BTreeSet::new(),
        }
    }

    fn enter(&mut self, loc: &Location) -> Result<(), ResolveError> {
        if self.hops >= MAX_HOPS || self.stack.contains(loc) {
            let mut cycle = self.stack.clone();
            cycle.push(loc.clone());
            return Err(ResolveError::Cycle(cycle));
        }
        self.hops += 1;
        self.stack.push(loc.clone());
        Ok(())
    }

    fn leave(&mut self) {
        self.stack.pop();
    }
}

/// 파일 이름이 프로필 폴더 안의 파일인지 확인한다.
fn check_file(file: &str) -> Result<(), ResolveError> {
    if file.contains("..") || file.contains('/') || file.contains('\\') {
        return Err(ResolveError::Escape(file.to_string()));
    }
    Ok(())
}

fn key_loc(loc: &Location, key: &str) -> Location {
    Location {
        file: loc.file.clone(),
        path: loc.path.child(Seg::Key(key.to_string())),
    }
}

/// 한 프로필의 문서 모음(파싱에 성공한 파일만 담는다).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Workspace {
    pub docs: BTreeMap<String, Document>,
}

impl Workspace {
    /// `at`의 노드를 찾는다. 경로를 내려가는 도중이나 도착한 뒤 매크로를 만나면
    /// 대상으로 이동하고, 로컬에 없는 키는 `$ref` 대상에서 찾는다.
    /// 최종 비매크로 노드와 그 위치를 돌려준다.
    pub fn resolve(&self, at: &Location) -> Result<(Location, &Node), ResolveError> {
        self.resolve_in(at, &mut Ctx::default())
    }

    /// 모든 문서의 매크로와 `$ref`를 해석해 간선과 진단을 모은다.
    pub fn analyze(&self) -> Semantic {
        let mut sem = Semantic::default();
        for (file, doc) in &self.docs {
            for (path, node) in doc.walk() {
                let from = Location {
                    file: file.clone(),
                    path,
                };
                match &node.value {
                    Value::Macro(m) => {
                        let mut ctx = Ctx::starting_at(&from);
                        let r =
                            macro_target(&from.file, m).and_then(|t| self.resolve_in(&t, &mut ctx));
                        sem.indexed_targets.extend(ctx.indexed_targets);
                        if r.is_ok() {
                            sem.macro_steps
                                .extend(ctx.macro_steps.into_iter().map(|to| RefEdge {
                                    from: from.clone(),
                                    to,
                                }));
                        }
                        record(&mut sem, from, r.map(|(l, _)| l));
                    }
                    // `$ref`는 키 단위 간선이다: 로컬에서 덮어쓰지 않은 상속 키마다
                    // `객체.키 → 그 키를 실제로 정의한 위치`. 객체 단위 간선은 만들지 않는다.
                    Value::Object(ms) => {
                        let mut ctx = Ctx::starting_at(&from);
                        let inherited = self.inherited_in(&from, ms, &mut ctx);
                        sem.indexed_targets.extend(ctx.indexed_targets);
                        match inherited {
                            None => {}
                            Some(Err(e)) => sem.diagnostics.push((from, e)),
                            Some(Ok(keys)) => {
                                for Inherited { key, source } in keys {
                                    // 원본 값이 매크로면 그 최종 위치를 가리킨다. 해석에 실패하면
                                    // (그 매크로 자체의 진단으로 드러난다) 원본 키 위치에 둔다.
                                    let defined = key_loc(&source, &key);
                                    let to = match self.resolve(&defined) {
                                        Ok((l, _)) => l,
                                        Err(_) => defined,
                                    };
                                    sem.edges.push(RefEdge {
                                        from: key_loc(&from, &key),
                                        to,
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        sem
    }

    /// `at` 객체가 `$ref`로 상속받는 키 중 로컬에 없는 키.
    /// 순서는 병합된 대상 객체의 순서를 따른다. `$ref`가 없거나 해석에 실패하면 빈 Vec이다.
    pub fn inherited(&self, at: &Location) -> Vec<Inherited> {
        let Ok((
            loc,
            Node {
                value: Value::Object(ms),
                ..
            },
        )) = self.resolve(at)
        else {
            return Vec::new();
        };
        match self.inherited_in(&loc, ms, &mut Ctx::starting_at(&loc)) {
            Some(Ok(v)) => v,
            _ => Vec::new(),
        }
    }

    /// `at` 객체의 `$ref` 대상이 제공하는 키와 원본 객체의 위치.
    /// 로컬 키와 겹쳐도 포함한다. `$ref`가 없거나 해석에 실패하면 빈 Vec이다.
    pub fn ref_provided(&self, at: &Location) -> Vec<Inherited> {
        let Ok((
            loc,
            Node {
                value: Value::Object(ms),
                ..
            },
        )) = self.resolve(at)
        else {
            return Vec::new();
        };
        match self.ref_provided_in(&loc, ms, &mut Ctx::starting_at(&loc)) {
            Some(Ok(keys)) => keys,
            _ => Vec::new(),
        }
    }

    /// `inherited`의 본체. `$ref`가 없으면 `None`, 대상 해석이나 사슬이 실패하면 오류다.
    fn inherited_in(
        &self,
        loc: &Location,
        ms: &[Member],
        ctx: &mut Ctx,
    ) -> Option<Result<Vec<Inherited>, ResolveError>> {
        Some(self.ref_provided_in(loc, ms, ctx)?.map(|mut keys| {
            keys.retain(|key| !ms.iter().any(|member| member.key == key.key));
            keys
        }))
    }

    fn ref_provided_in(
        &self,
        loc: &Location,
        ms: &[Member],
        ctx: &mut Ctx,
    ) -> Option<Result<Vec<Inherited>, ResolveError>> {
        let target = ref_target(loc, ms)?;
        let r = target
            .and_then(|t| self.resolve_in(&t, ctx))
            .and_then(|(tl, tn)| self.effective_keys(&tl, tn, ctx))
            .map(|keys| {
                keys.into_iter()
                    .map(|(key, source)| Inherited { key, source })
                    .collect()
            });
        Some(r)
    }

    /// 파일 이름으로 문서를 찾는다. 정확히 일치하는 이름이 없으면 ASCII 대소문자를 무시하고
    /// 다시 찾는다(Windows 파일 시스템은 대소문자를 구분하지 않는다). 실제 문서 이름도 돌려준다.
    fn doc(&self, file: &str) -> Option<(&String, &Document)> {
        self.docs.get_key_value(file).or_else(|| {
            self.docs
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(file))
        })
    }

    fn resolve_in<'a>(
        &'a self,
        at: &Location,
        ctx: &mut Ctx,
    ) -> Result<(Location, &'a Node), ResolveError> {
        ctx.enter(at)?;
        let r = self.descend(at, ctx);
        // 괄호가 포함된 기존 객체 키를 먼저 찾고, 없으면 배열 인덱스로 해석한다.
        let r = if matches!(&r, Err(ResolveError::MissingPath(path)) if path == at)
            && let Some(path) = indexed_path(&at.path)
        {
            self.descend(
                &Location {
                    file: at.file.clone(),
                    path,
                },
                ctx,
            )
        } else {
            r
        };
        ctx.leave();
        r
    }

    fn descend<'a>(
        &'a self,
        at: &Location,
        ctx: &mut Ctx,
    ) -> Result<(Location, &'a Node), ResolveError> {
        check_file(&at.file)?;
        let (name, doc) = self
            .doc(&at.file)
            .ok_or_else(|| ResolveError::MissingFile(at.file.clone()))?;
        let mut cur = (
            Location {
                file: name.clone(),
                path: NodePath::default(),
            },
            &doc.root,
        );
        for seg in &at.path.0 {
            let (loc, node) = self.deref(cur.0, cur.1, ctx)?;
            let next = match (&node.value, seg) {
                (Value::Object(_), Seg::Key(k)) => self.lookup_key(&loc, node, k, ctx)?,
                (Value::Array(items), Seg::Index(i)) => items.get(*i).map(|n| {
                    let l = Location {
                        file: loc.file.clone(),
                        path: loc.path.child(seg.clone()),
                    };
                    ctx.indexed_targets.insert(l.clone());
                    (l, n)
                }),
                _ => None,
            };
            cur = next.ok_or_else(|| ResolveError::MissingPath(at.clone()))?;
        }
        self.deref(cur.0, cur.1, ctx)
    }

    /// 매크로 노드면 대상으로 이동한다.
    fn deref<'a>(
        &'a self,
        loc: Location,
        node: &'a Node,
        ctx: &mut Ctx,
    ) -> Result<(Location, &'a Node), ResolveError> {
        match &node.value {
            Value::Macro(m) => {
                let target = macro_target(&loc.file, m)?;
                ctx.macro_steps.push(loc);
                self.resolve_in(&target, ctx)
            }
            _ => Ok((loc, node)),
        }
    }

    /// 객체에서 키를 찾는다. 로컬에 없으면 `$ref` 대상에서 재귀로 찾는다.
    fn lookup_key<'a>(
        &'a self,
        loc: &Location,
        node: &'a Node,
        key: &str,
        ctx: &mut Ctx,
    ) -> Result<Option<(Location, &'a Node)>, ResolveError> {
        let Value::Object(ms) = &node.value else {
            return Ok(None);
        };
        if let Some(m) = ms.iter().find(|m| m.key == key) {
            return Ok(Some((key_loc(loc, key), &m.value)));
        }
        if key == REF_KEY {
            return Ok(None);
        }
        let Some(target) = ref_target(loc, ms) else {
            return Ok(None);
        };
        let (tl, tn) = self.resolve_in(&target?, ctx)?;
        ctx.enter(&tl)?;
        let r = self.lookup_key(&tl, tn, key, ctx);
        ctx.leave();
        r
    }

    /// `$ref` 병합을 적용한 객체의 키와 각 키를 정의한 객체의 위치.
    fn effective_keys(
        &self,
        loc: &Location,
        node: &Node,
        ctx: &mut Ctx,
    ) -> Result<Vec<(String, Location)>, ResolveError> {
        let Value::Object(ms) = &node.value else {
            return Ok(Vec::new());
        };
        let mut out = match ref_target(loc, ms) {
            None => Vec::new(),
            Some(target) => {
                let (tl, tn) = self.resolve_in(&target?, ctx)?;
                ctx.enter(&tl)?;
                let r = self.effective_keys(&tl, tn, ctx);
                ctx.leave();
                r?
            }
        };
        for m in ms.iter().filter(|m| m.key != REF_KEY) {
            match out.iter_mut().find(|(k, _)| *k == m.key) {
                Some(entry) => entry.1 = loc.clone(),
                None => out.push((m.key.clone(), loc.clone())),
            }
        }
        Ok(out)
    }
}

const REF_KEY: &str = "$ref";

/// 객체 키 또는 배열 인덱스를 점과 괄호로 표기한 경로를 변환한다.
fn indexed_path(path: &NodePath) -> Option<NodePath> {
    let mut indexed = Vec::new();
    for seg in &path.0 {
        let Seg::Key(key) = seg else {
            indexed.push(seg.clone());
            continue;
        };
        let Some((key, mut indices)) = key.split_once('[') else {
            indexed.push(seg.clone());
            continue;
        };
        if !key.is_empty() {
            indexed.push(Seg::Key(key.to_owned()));
        }
        loop {
            let (index, rest) = indices.split_once(']')?;
            if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            indexed.push(Seg::Index(index.parse().ok()?));
            if rest.is_empty() {
                break;
            }
            indices = rest.strip_prefix('[')?;
        }
    }
    (path.0 != indexed).then_some(NodePath(indexed))
}

fn record(sem: &mut Semantic, from: Location, r: Result<Location, ResolveError>) {
    match r {
        Ok(to) => sem.edges.push(RefEdge { from, to }),
        Err(e) => sem.diagnostics.push((from, e)),
    }
}

/// 매크로의 대상 위치. 파일이 없으면 같은 파일이다.
fn macro_target(file: &str, m: &MacroRef) -> Result<Location, ResolveError> {
    let file = m.file.clone().unwrap_or_else(|| file.to_string());
    check_file(&file)?;
    Ok(Location {
        file,
        path: NodePath::from_dotted(&m.path),
    })
}

/// 객체의 `"$ref": { "path", "file"? }` 대상 위치. `$ref`가 없으면 `None`이다.
/// 형식이 잘못되면 `$ref` 멤버 위치의 `MissingPath`다.
fn ref_target(loc: &Location, ms: &[Member]) -> Option<Result<Location, ResolveError>> {
    let r = ms.iter().find(|m| m.key == REF_KEY)?;
    let bad = || ResolveError::MissingPath(key_loc(loc, REF_KEY));
    let Value::Object(fields) = &r.value.value else {
        return Some(Err(bad()));
    };
    let string = |name: &str| {
        fields
            .iter()
            .find(|f| f.key == name)
            .map(|f| match &f.value.value {
                Value::Scalar(Scalar::String(s)) => Ok(s.clone()),
                _ => Err(bad()),
            })
    };
    let path = match string("path") {
        Some(Ok(p)) => p,
        Some(Err(e)) => return Some(Err(e)),
        None => return Some(Err(bad())),
    };
    let file = match string("file") {
        None => loc.file.clone(),
        Some(Ok(f)) => f,
        Some(Err(e)) => return Some(Err(e)),
    };
    if let Err(e) = check_file(&file) {
        return Some(Err(e));
    }
    Some(Ok(Location {
        file,
        path: NodePath::from_dotted(&path),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::parse;

    fn ws(files: &[(&str, &str)]) -> Workspace {
        Workspace {
            docs: files
                .iter()
                .map(|(name, src)| (name.to_string(), parse(src).unwrap()))
                .collect(),
        }
    }

    fn loc(file: &str, path: &str) -> Location {
        Location {
            file: file.to_string(),
            path: NodePath::from_dotted(path),
        }
    }

    const XVM: &str = r#"{"hangar": ${"hangar.xc":"hangar"}}"#;
    const HANGAR: &str = r#"{"def": {"c": "0x112233"}, "hangar": {"x": ${"def.c"}, "y": 1}}"#;

    #[test]
    fn resolves_cross_file_and_same_file() {
        let w = ws(&[("@xvm.xc", XVM), ("hangar.xc", HANGAR)]);
        let (l, n) = w.resolve(&loc("hangar.xc", "hangar.x")).unwrap();
        assert_eq!(l, loc("hangar.xc", "def.c"));
        assert!(
            matches!(&n.value, crate::Value::Scalar(crate::Scalar::String(s)) if s == "0x112233")
        );
        let (l, _) = w.resolve(&loc("@xvm.xc", "hangar.y")).unwrap();
        assert_eq!(l, loc("hangar.xc", "hangar.y"));
        // 경로 "."은 루트다.
        let (l, _) = w.resolve(&loc("@xvm.xc", "")).unwrap();
        assert_eq!(l, loc("@xvm.xc", ""));
    }

    #[test]
    fn macro_in_array_element_is_resolved() {
        let w = ws(&[("a.xc", r#"{"v": 1, "arr": [${"v"}, 2]}"#)]);
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        assert_eq!(s.edges.len(), 1);
        assert_eq!(s.edges[0].to, loc("a.xc", "v"));
        assert_eq!(s.edges[0].from.path.to_string(), "arr[0]");
    }

    #[test]
    fn usages_counts_exact_and_ancestor_but_not_xvm_root() {
        let hangar =
            r#"{"def": {"c": "0x112233"}, "hangar": {"x": ${"def.c"}, "y": 1, "z": ${"def"}}}"#;
        let w = ws(&[("@xvm.xc", XVM), ("hangar.xc", hangar)]);
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        assert_eq!(s.usages(&loc("hangar.xc", "def.c")), 2);
        // @xvm.xc의 조립용 참조는 세지 않는다.
        assert_eq!(s.usages(&loc("hangar.xc", "hangar.y")), 0);
        assert!(s.edges.iter().any(|e| e.from.file == "@xvm.xc"));
    }

    #[test]
    fn cycle_and_missing_are_diagnostics() {
        let w = ws(&[(
            "a.xc",
            r#"{"p": ${"q"}, "q": ${"p"}, "m": ${"nope.xc":"x"}}"#,
        )]);
        let s = w.analyze();
        let cycles = s
            .diagnostics
            .iter()
            .filter(|(_, e)| matches!(e, ResolveError::Cycle(_)))
            .count();
        assert!(cycles >= 1, "{:?}", s.diagnostics);
        let missing: Vec<_> = s
            .diagnostics
            .iter()
            .filter(|(_, e)| matches!(e, ResolveError::MissingFile(_)))
            .collect();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].1, ResolveError::MissingFile("nope.xc".into()));
        assert_eq!(missing[0].0, loc("a.xc", "m"));
    }

    #[test]
    fn missing_path_is_diagnostic() {
        let w = ws(&[("a.xc", r#"{"p": ${"no.such"}}"#)]);
        let s = w.analyze();
        assert_eq!(
            s.diagnostics,
            vec![(
                loc("a.xc", "p"),
                ResolveError::MissingPath(loc("a.xc", "no.such"))
            )]
        );
    }

    #[test]
    fn parent_dir_reference_is_escape() {
        let w = ws(&[(
            "a.xc",
            r#"{"p": ${"../x.xc":"a"}, "q": ${"sub/x.xc":"a"}, "r": ${"sub\\x.xc":"a"}}"#,
        )]);
        assert_eq!(
            w.resolve(&loc("a.xc", "p")).unwrap_err(),
            ResolveError::Escape("../x.xc".into())
        );
        let s = w.analyze();
        assert_eq!(s.diagnostics.len(), 3);
        assert!(
            s.diagnostics
                .iter()
                .all(|(_, e)| matches!(e, ResolveError::Escape(_)))
        );
    }

    const T: &str = r#"{"def": {"base": {"a":1,"b":2}, "mid": {"$ref":{"path":"def.base"}, "b":3, "c":4}},
                        "x": {"$ref":{"path":"def.mid"}, "c":5}}"#;

    #[test]
    fn inherited_keys_follow_ref_chain() {
        let w = ws(&[("t.xc", T)]);
        let got = w.inherited(&loc("t.xc", "x"));
        assert_eq!(
            got,
            vec![
                Inherited {
                    key: "a".into(),
                    source: loc("t.xc", "def.base")
                },
                Inherited {
                    key: "b".into(),
                    source: loc("t.xc", "def.mid")
                },
            ]
        );
        assert!(w.inherited(&loc("t.xc", "def.base")).is_empty());
    }

    #[test]
    fn ref_provided_includes_local_keys() {
        let w = ws(&[
            ("t.xc", T),
            (
                "broken.xc",
                r#"{"x": {"$ref": {"path": "missing"}, "c": 5}}"#,
            ),
        ]);
        assert_eq!(
            w.ref_provided(&loc("t.xc", "x")),
            vec![
                Inherited {
                    key: "a".into(),
                    source: loc("t.xc", "def.base")
                },
                Inherited {
                    key: "b".into(),
                    source: loc("t.xc", "def.mid")
                },
                Inherited {
                    key: "c".into(),
                    source: loc("t.xc", "def.mid")
                },
            ]
        );
        assert!(w.ref_provided(&loc("t.xc", "def.base")).is_empty());
        assert!(w.ref_provided(&loc("broken.xc", "x")).is_empty());
    }

    #[test]
    fn path_descends_through_inherited_keys() {
        let w = ws(&[("t.xc", T)]);
        let (l, _) = w.resolve(&loc("t.xc", "x.a")).unwrap();
        assert_eq!(l, loc("t.xc", "def.base.a"));
        let (l, _) = w.resolve(&loc("t.xc", "x.b")).unwrap();
        assert_eq!(l, loc("t.xc", "def.mid.b"));
        let (l, _) = w.resolve(&loc("t.xc", "x.c")).unwrap();
        assert_eq!(l, loc("t.xc", "x.c"));
        // "$ref" 자체는 상속되지 않는다.
        assert!(w.resolve(&loc("t.xc", "def.mid.$ref.path")).is_ok());
        assert!(matches!(
            w.resolve(&loc("t.xc", "x.nope")),
            Err(ResolveError::MissingPath(_))
        ));
    }

    #[test]
    fn analyze_records_ref_edges() {
        let w = ws(&[("t.xc", T)]);
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        // 키 단위 간선만 있다(객체 단위 간선 없음).
        let mut edges: Vec<_> = s
            .edges
            .iter()
            .map(|e| (e.from.to_string(), e.to.to_string()))
            .collect();
        edges.sort();
        let e = |f: &str, t: &str| (f.to_string(), t.to_string());
        assert_eq!(
            edges,
            vec![
                e("t.xc:def.mid.a", "t.xc:def.base.a"),
                e("t.xc:x.a", "t.xc:def.base.a"),
                e("t.xc:x.b", "t.xc:def.mid.b"),
            ]
        );
        // def.base.a를 바꾸면 def.mid.a와 x.a가 모두 바뀐다.
        assert_eq!(s.usages(&loc("t.xc", "def.base.a")), 2);
        // x가 c를 덮어쓰므로 def.mid.c는 쓰이지 않는다.
        assert_eq!(s.usages(&loc("t.xc", "def.mid.c")), 0);
        // x는 b를 def.mid에서 상속한다(def.base.b는 def.mid가 덮어씀).
        assert_eq!(s.usages(&loc("t.xc", "def.mid.b")), 1);
        assert_eq!(s.usages(&loc("t.xc", "def.base.b")), 0);
        // usages는 target 자신과 조상을 가리키는 간선만 센다. def.mid 자체를 가리키는 간선은 없다.
        assert_eq!(s.usages(&loc("t.xc", "def.mid")), 0);
    }

    #[test]
    fn usages_count_inheritor_of_macro_sourced_key() {
        let w = ws(&[(
            "t.xc",
            r#"{"c": {"v": 1}, "def": {"base": {"k": ${"c.v"}}}, "x": {"$ref": {"path": "def.base"}}}"#,
        )]);
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        // def.base.k(매크로) + x.k(상속)
        assert_eq!(s.usages(&loc("t.xc", "c.v")), 2);
    }

    #[test]
    fn file_lookup_ignores_ascii_case() {
        let w = ws(&[
            ("hangar.xc", r#"{"hangar": {"y": 1}}"#),
            ("@xvm.xc", r#"{"h": ${"Hangar.xc":"hangar"}}"#),
        ]);
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        // 해석된 위치는 실제 문서 이름을 쓴다.
        let (l, _) = w.resolve(&loc("@xvm.xc", "h.y")).unwrap();
        assert_eq!(l, loc("hangar.xc", "hangar.y"));
        // 정확히 일치하지도, 대소문자만 다르지도 않으면 진단에 원래 표기를 쓴다.
        let bad = ws(&[("@xvm.xc", r#"{"h": ${"Hanger.xc":"hangar"}}"#)]);
        assert_eq!(
            bad.analyze().diagnostics,
            vec![(
                loc("@xvm.xc", "h"),
                ResolveError::MissingFile("Hanger.xc".into())
            )]
        );
    }

    #[test]
    fn ref_cycle_is_diagnostic() {
        let w = ws(&[(
            "c.xc",
            r#"{"a": {"$ref":{"path":"b"}}, "b": {"$ref":{"path":"a"}}}"#,
        )]);
        let s = w.analyze();
        assert!(
            s.diagnostics
                .iter()
                .any(|(_, e)| matches!(e, ResolveError::Cycle(_))),
            "{:?}",
            s.diagnostics
        );
        assert!(matches!(
            w.resolve(&loc("c.xc", "a.k")),
            Err(ResolveError::Cycle(_))
        ));
    }

    #[test]
    fn ref_with_file() {
        let w = ws(&[
            ("m.xc", r#"{"minimap": {"enabled": true, "zoom": 2}}"#),
            (
                "alt.xc",
                r#"{"minimap": {"$ref": {"file":"m.xc","path":"minimap"}, "zoom": 3}}"#,
            ),
        ]);
        assert_eq!(
            w.inherited(&loc("alt.xc", "minimap")),
            vec![Inherited {
                key: "enabled".into(),
                source: loc("m.xc", "minimap")
            }]
        );
        let (l, _) = w.resolve(&loc("alt.xc", "minimap.enabled")).unwrap();
        assert_eq!(l, loc("m.xc", "minimap.enabled"));
        let s = w.analyze();
        assert!(s.diagnostics.is_empty(), "{:?}", s.diagnostics);
        assert_eq!(s.usages(&loc("m.xc", "minimap.enabled")), 1);
        assert_eq!(s.usages(&loc("m.xc", "minimap.zoom")), 0);

        let bad = ws(&[(
            "alt.xc",
            r#"{"minimap": {"$ref": {"file":"../m.xc","path":"minimap"}}}"#,
        )]);
        assert_eq!(
            bad.analyze().diagnostics,
            vec![(
                loc("alt.xc", "minimap"),
                ResolveError::Escape("../m.xc".into())
            )]
        );
    }
}
