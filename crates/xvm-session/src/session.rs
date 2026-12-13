//! 세션: 로드, span 기준 편집 맵, undo/redo, 검색, diff 미리보기.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::sync::OnceLock;

use xc_core::{
    Descriptions, Document, Edit, Location, Member, NewValue, NodePath, ParseError, Scalar, Seg,
    Semantic, Span, Value, ValueType, Workspace, apply_edits, can_copy_value, classify,
    element_duplicate, element_removal, encode_value, extract, line_indent, member_append_indent,
    member_removal, parse, ref_insert_point, reindent,
};
use xvm_store::{
    BackupStore, BootFileProblem, Fingerprint, StoreError, XvmRoot, active_profile,
    read_with_fingerprint,
};

use crate::SessionError;

/// 프로필 선택을 담은 루트 부트 파일.
const BOOT_FILE: &str = "xvm.xc";

/// 프로필 폴더의 파일 하나. 원문(`text`)은 저장 전까지 바뀌지 않는다.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    /// 프로필 폴더 기준 이름(`"hangar.xc"`). 디스크 상대 경로는 `"<profile>/<name>"`이다.
    pub name: String,
    /// UTF-8이 아니면 빈 문자열이다.
    pub text: String,
    pub fingerprint: Fingerprint,
    /// 파싱에 실패한 파일은 읽기 전용이다.
    pub doc: Result<Document, ParseError>,
    pub descriptions: Descriptions,
}

/// 파일 하나의 변경 미리보기. `changes`는 원문 위치 순서다.
#[derive(Debug, Clone, PartialEq)]
pub struct FileDiff {
    pub file: String,
    pub changes: Vec<ValueChange>,
}

/// 값 토큰 하나의 변경. 삽입이면 원본 텍스트가, 삭제면 새 텍스트가 비어 있다.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueChange {
    pub path: NodePath,
    pub old_text: String,
    pub new_text: String,
}

/// pending 맵의 값: 편집한 노드의 경로와 새 토큰 원문.
#[derive(Debug, Clone)]
pub(crate) struct PendingEdit {
    pub(crate) path: NodePath,
    pub(crate) text: String,
}

/// 상속받은 키를 직접 키로 저장할 때 필요한 원문과 생성 순번.
#[derive(Debug, Clone)]
pub(crate) struct PendingInsert {
    pub(crate) object: NodePath,
    pub(crate) key: String,
    pub(crate) text: String,
    pub(crate) seq: u64,
    pub(crate) append: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingRemoval {
    pub(crate) edit: Edit,
    pub(crate) plain: bool,
}

#[derive(Debug)]
enum ChangeTarget {
    Replace(Span),
    Remove(PendingRemoval),
    Element {
        array: NodePath,
        op: ElementOp,
        edit: Edit,
    },
    Insert {
        object: NodePath,
        key: String,
        seq: u64,
        append: bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ElementOp {
    Remove(usize),
    Duplicate(usize),
}

/// undo/redo 단위. `None`은 pending 편집이 없음(원본 그대로)을 뜻한다.
#[derive(Debug)]
pub(crate) struct Change {
    pub(crate) file: String,
    target: ChangeTarget,
    path: NodePath,
    before: Option<String>,
    after: Option<String>,
}

/// 한 프로필의 편집 세션. 저장(`save.rs`)도 같은 상태를 다루므로 필드는 crate 안에 연다.
#[derive(Debug)]
pub struct Session {
    pub(crate) root: XvmRoot,
    pub(crate) backups: BackupStore,
    pub(crate) profile: String,
    pub(crate) files: BTreeMap<String, LoadedFile>,
    workspace: Workspace,
    semantic: Semantic,
    preview_cache: OnceLock<Option<(Workspace, Semantic)>>,
    defaults: BTreeMap<String, OnceLock<Option<Document>>>,
    revision: u64,
    pub(crate) pending: BTreeMap<(String, Span), PendingEdit>,
    pub(crate) inserts: BTreeMap<(String, NodePath), PendingInsert>,
    pub(crate) removals: BTreeMap<(String, NodePath), PendingRemoval>,
    pub(crate) elements: BTreeMap<(String, NodePath), (ElementOp, Edit)>,
    next_insert_seq: u64,
    pub(crate) undo: Vec<Change>,
    pub(crate) redo: Vec<Change>,
}

/// 디스크에서 읽은 활성 프로필과 그 파일들.
pub(crate) struct Loaded {
    profile: String,
    files: BTreeMap<String, LoadedFile>,
}

impl Loaded {
    /// `xvm.xc`에서 활성 프로필을 찾고 그 폴더의 `*.xc`를 모두 로드한다.
    pub(crate) fn read(root: &XvmRoot) -> Result<Loaded, SessionError> {
        Self::read_profile(root, read_active_profile(root)?)
    }

    /// `xvm.xc`를 거치지 않고 `profile` 폴더의 `*.xc`를 모두 로드한다.
    /// UTF-8이 아니거나 파싱에 실패한 파일은 읽기 전용으로 담고, 읽지 못한 파일이 있으면 실패한다.
    pub(crate) fn read_profile(root: &XvmRoot, profile: String) -> Result<Loaded, SessionError> {
        let mut files = BTreeMap::new();
        for name in profile_file_names(root, &profile)? {
            let f = load_file(root, &profile, &name)?;
            files.insert(name, f);
        }
        Ok(Loaded { profile, files })
    }
}

/// `xvm.xc`가 가리키는 활성 프로필 이름.
pub(crate) fn read_active_profile(root: &XvmRoot) -> Result<String, SessionError> {
    let (bytes, _) = read_with_fingerprint(root, BOOT_FILE)?;
    let boot =
        String::from_utf8(bytes).map_err(|_| StoreError::BadBootFile(BootFileProblem::NotUtf8))?;
    Ok(active_profile(&boot)?)
}

fn load_file(root: &XvmRoot, profile: &str, name: &str) -> Result<LoadedFile, SessionError> {
    let (bytes, fingerprint) = read_with_fingerprint(root, &format!("{profile}/{name}"))?;
    let (text, doc) = match String::from_utf8(bytes) {
        Ok(text) => {
            let doc = parse(&text);
            (text, doc)
        }
        Err(_) => (
            String::new(),
            Err(ParseError::at("", 0, "UTF-8이 아닙니다")),
        ),
    };
    let descriptions = doc.as_ref().map(extract).unwrap_or_default();
    Ok(LoadedFile {
        name: name.to_string(),
        text,
        fingerprint,
        doc,
        descriptions,
    })
}

/// 프로필 폴더 바로 아래의 `*.xc` 일반 파일 이름(이름순, 하위 폴더는 보지 않는다).
fn profile_file_names(root: &XvmRoot, profile: &str) -> Result<Vec<String>, SessionError> {
    let dir = root.resolve(profile)?;
    let io = |source| StoreError::Io {
        path: dir.clone(),
        source,
    };
    let mut names = Vec::new();
    for ent in fs::read_dir(&dir).map_err(io)? {
        let ent = ent.map_err(io)?;
        let is_file = ent.file_type().map(|t| t.is_file()).unwrap_or(false);
        if let Some(name) = ent.file_name().to_str()
            && is_file
            && name.ends_with(".xc")
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

impl Session {
    /// 첫 스냅샷을 만들고, `xvm.xc`에서 활성 프로필을 찾고, 그 폴더의 `*.xc`를 모두 로드한다.
    pub fn open(root: XvmRoot, backups: BackupStore) -> Result<Session, SessionError> {
        backups.ensure_initial_snapshot(&root)?;
        let loaded = Loaded::read(&root)?;
        let mut s = Session {
            root,
            backups,
            profile: String::new(),
            files: BTreeMap::new(),
            workspace: Workspace::default(),
            semantic: Semantic::default(),
            preview_cache: OnceLock::new(),
            defaults: BTreeMap::new(),
            revision: 0,
            pending: BTreeMap::new(),
            inserts: BTreeMap::new(),
            removals: BTreeMap::new(),
            elements: BTreeMap::new(),
            next_insert_seq: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        s.replace_with(loaded);
        Ok(s)
    }

    /// 다시 읽은 프로필로 상태를 바꾸고 편집과 undo/redo를 모두 버린다.
    pub(crate) fn replace_with(&mut self, loaded: Loaded) {
        self.profile = loaded.profile;
        self.files = loaded.files;
        // 기본 프로필도 다시 읽도록 캐시를 비운다(프로필 전환·다시 읽기).
        self.defaults.clear();
        for name in self.files.keys() {
            self.defaults.entry(name.clone()).or_default();
        }
        self.pending.clear();
        self.inserts.clear();
        self.removals.clear();
        self.elements.clear();
        self.next_insert_seq = 0;
        self.undo.clear();
        self.redo.clear();
        self.rebuild_semantics();
    }

    /// 로드한 파일들로 `Workspace`와 `Semantic`을 다시 만든다. 파싱에 실패한 파일은 뺀다.
    pub(crate) fn rebuild_semantics(&mut self) {
        self.invalidate_preview();
        self.workspace = Workspace {
            docs: self
                .files
                .iter()
                .filter_map(|(name, f)| Some((name.clone(), f.doc.as_ref().ok()?.clone())))
                .collect(),
        };
        self.semantic = self.workspace.analyze();
    }

    fn invalidate_preview(&mut self) {
        self.preview_cache.take();
        self.revision += 1;
    }

    /// 미리보기 캐시를 비울 때마다 증가한다.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// 로드한 파일들(이름순).
    pub fn files(&self) -> impl Iterator<Item = &LoadedFile> {
        self.files.values()
    }

    pub fn semantic(&self) -> &Semantic {
        &self.semantic
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// 다음 편집이나 원본 재로드까지 캐시한 미리보기 문서를 사용한다.
    pub fn preview_workspace(&self) -> &Workspace {
        self.preview()
            .map_or(&self.workspace, |(workspace, _)| workspace)
    }

    /// 미리보기 문서에 대응하는 참조와 사용처를 반환한다.
    pub fn preview_semantic(&self) -> &Semantic {
        self.preview()
            .map_or(&self.semantic, |(_, semantic)| semantic)
    }

    fn preview(&self) -> Option<&(Workspace, Semantic)> {
        self.preview_cache
            .get_or_init(|| self.build_preview())
            .as_ref()
    }

    /// 참조 해석에 구조 변경, 매크로 풀기, 덮어쓰기 및 상속 되돌리기를 반영한다.
    fn build_preview(&self) -> Option<(Workspace, Semantic)> {
        let mut edits = BTreeMap::<&str, Vec<Edit>>::new();
        for ((file, span), pending) in &self.pending {
            if self
                .workspace
                .docs
                .get(file)
                .and_then(|doc| doc.get(&pending.path))
                .is_some_and(|node| matches!(node.value, Value::Macro(_)))
            {
                edits.entry(file).or_default().push(Edit {
                    path: pending.path.clone(),
                    span: *span,
                    new_text: pending.text.clone(),
                    extra_removals: Vec::new(),
                });
            }
        }
        for (file, _) in self.inserts.keys() {
            edits.entry(file).or_default();
        }
        for ((file, _), removal) in &self.removals {
            edits.entry(file).or_default().push(removal.edit.clone());
        }
        for ((file, _), (_, edit)) in &self.elements {
            edits.entry(file).or_default().push(edit.clone());
        }
        let mut workspace = Cow::Borrowed(&self.workspace);
        for (file, mut edits) in edits {
            let Some(original) = self.workspace.docs.get(file) else {
                continue;
            };
            // 보류 토큰을 적용하거나 파싱할 수 없으면 해당 파일은 원본으로 계속 탐색한다.
            if self
                .append_insert_edits(file, original, &mut edits, false)
                .is_ok()
                && let Ok(text) = apply_edits(&original.src, &edits)
                && let Ok(doc) = parse(&text)
                && let Ok(doc) = self.apply_appends(file, doc)
            {
                workspace.to_mut().docs.insert(file.to_owned(), doc);
            }
        }
        match workspace {
            Cow::Borrowed(_) => None,
            Cow::Owned(workspace) => {
                let semantic = workspace.analyze();
                Some((workspace, semantic))
            }
        }
    }

    /// 매크로가 가리키는 최종 스칼라의 현재 원문을 이 위치의 편집으로 기록한다.
    pub fn detach_macro(&mut self, file: &str, path: &NodePath) -> Result<(), SessionError> {
        let loc = Location {
            file: file.to_string(),
            path: path.clone(),
        };
        let not_editable = || SessionError::NotEditable(loc.clone());
        let node = self
            .workspace()
            .docs
            .get(file)
            .and_then(|doc| doc.get(path))
            .ok_or_else(not_editable)?;
        let span = node.span;
        if path.0.is_empty()
            || !matches!(node.value, Value::Macro(_))
            || self.pending.contains_key(&(file.to_string(), span))
            || self.is_within_reverted(file, path)
            || self.is_within_pending_array(file, path)
        {
            return Err(not_editable());
        }

        let workspace = self.preview_workspace();
        let (target, node) = workspace.resolve(&loc).map_err(|_| not_editable())?;
        if !matches!(
            node.value,
            Value::Scalar(Scalar::String(_) | Scalar::Number | Scalar::Bool(_))
        ) {
            return Err(not_editable());
        }
        let doc = workspace.docs.get(&target.file).ok_or_else(not_editable)?;
        let text = self
            .pending_text(&target.file, &target.path)
            .unwrap_or_else(|| doc.text(node.span))
            .to_string();
        self.record_change(Change {
            file: loc.file,
            target: ChangeTarget::Replace(span),
            path: loc.path,
            before: None,
            after: Some(text),
        });
        Ok(())
    }

    /// 원본은 매크로이고 풀어서 편집 중인 경로인지 확인한다.
    pub fn is_detached(&self, file: &str, path: &NodePath) -> bool {
        self.workspace()
            .docs
            .get(file)
            .and_then(|doc| doc.get(path))
            .is_some_and(|node| {
                matches!(node.value, Value::Macro(_))
                    && self.pending.contains_key(&(file.to_string(), node.span))
            })
    }

    /// 상속된 스칼라 원문을 복사해 `object`에 직접 쓸 키로 보류한다.
    pub fn override_inherited(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
    ) -> Result<(), SessionError> {
        let segment = Seg::Key(key.to_owned());
        let path = object.child(segment.clone());
        let not_editable = || {
            SessionError::NotEditable(Location {
                file: file.to_owned(),
                path: path.clone(),
            })
        };
        let doc = self.workspace().docs.get(file).ok_or_else(not_editable)?;
        if ref_insert_point(doc, object).is_none()
            || doc.get(&path).is_some()
            || self.is_overridden(file, &path)
            || self.blocks_override_at(file, object)
        {
            return Err(not_editable());
        }

        let at = Location {
            file: file.to_owned(),
            path: object.clone(),
        };
        let workspace = self.preview_workspace();
        let inherited = workspace
            .inherited(&at)
            .into_iter()
            .find(|entry| entry.key == key)
            .ok_or_else(not_editable)?;
        let source = inherited.source;
        let source_path = source.path.child(segment);
        if self.is_detached(&source.file, &source_path) {
            return Err(not_editable());
        }
        let source_doc = workspace.docs.get(&source.file).ok_or_else(not_editable)?;
        let node = source_doc.get(&source_path).ok_or_else(not_editable)?;
        if !matches!(
            node.value,
            Value::Scalar(Scalar::String(_) | Scalar::Number | Scalar::Bool(_))
        ) {
            return Err(not_editable());
        }
        let text = self
            .pending_text(&source.file, &source_path)
            .unwrap_or_else(|| source_doc.text(node.span))
            .to_owned();
        self.insert_key(at, inherited.key, path, text, false)
    }

    fn insert_key(
        &mut self,
        at: Location,
        key: String,
        path: NodePath,
        text: String,
        append: bool,
    ) -> Result<(), SessionError> {
        let seq = self.next_insert_seq;
        self.next_insert_seq = seq.checked_add(1).ok_or_else(|| {
            SessionError::NotEditable(Location {
                file: at.file.clone(),
                path: path.clone(),
            })
        })?;
        self.record_change(Change {
            file: at.file,
            target: ChangeTarget::Insert {
                object: at.path,
                key,
                seq,
                append,
            },
            path,
            before: None,
            after: Some(text),
        });
        Ok(())
    }

    /// 이 경로에 직접 쓸 키가 보류 중인지 확인한다.
    pub fn is_overridden(&self, file: &str, path: &NodePath) -> bool {
        self.inserts
            .get(&(file.to_owned(), path.clone()))
            .is_some_and(|insert| !insert.append)
    }

    /// 카탈로그 후보 중 현재 객체에 기본 프로필 값을 추가할 수 있는 키를 고른다.
    pub fn addable_keys(
        &self,
        file: &str,
        object: &NodePath,
        candidates: &[String],
    ) -> Vec<String> {
        if candidates.is_empty() {
            return Vec::new();
        }
        let Some((local, defaults)) = self.add_key_source(file, object) else {
            return Vec::new();
        };
        let at = Location {
            file: file.to_owned(),
            path: object.clone(),
        };
        let inherited = self.preview_workspace().inherited(&at);
        candidates
            .iter()
            .filter(|key| {
                let path = object.child(Seg::Key((*key).clone()));
                key.as_str() != "$ref"
                    && !self.inserts.contains_key(&(file.to_owned(), path))
                    && !local.iter().any(|member| member.key == **key)
                    && !inherited.iter().any(|entry| entry.key == **key)
                    && unique_member(defaults, key)
                        .is_some_and(|member| can_copy_value(&member.value))
            })
            .cloned()
            .collect()
    }

    fn default_document(&self, file: &str) -> Option<&Document> {
        self.defaults
            .get(file)?
            .get_or_init(|| load_file(&self.root, "default", file).ok()?.doc.ok())
            .as_ref()
    }

    fn add_key_source(&self, file: &str, object: &NodePath) -> Option<(&[Member], &[Member])> {
        if self.profile.eq_ignore_ascii_case("default")
            || self.blocks_override_at(file, object)
            || within_ref(object)
        {
            return None;
        }
        let Value::Object(local) = &self.workspace.docs.get(file)?.get(object)?.value else {
            return None;
        };
        let Value::Object(defaults) = &self.default_document(file)?.get(object)?.value else {
            return None;
        };
        Some((local, defaults))
    }

    pub fn add_key(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
    ) -> Result<(), SessionError> {
        let path = object.child(Seg::Key(key.to_owned()));
        let not_editable = || {
            SessionError::NotEditable(Location {
                file: file.to_owned(),
                path: path.clone(),
            })
        };
        if self
            .addable_keys(file, object, &[key.to_owned()])
            .is_empty()
        {
            return Err(not_editable());
        }
        let default = self.default_document(file).ok_or_else(not_editable)?;
        let Value::Object(members) = &default.get(object).ok_or_else(not_editable)?.value else {
            return Err(not_editable());
        };
        let member = unique_member(members, key).ok_or_else(not_editable)?;
        let doc = self.workspace.docs.get(file).ok_or_else(not_editable)?;
        let to = member_append_indent(doc, object).ok_or_else(not_editable)?;
        let from = line_indent(&default.src, member.key_span.start);
        let text = reindent(default.text(member.value.span), from, to);
        // 여러 줄 값 안쪽 줄바꿈도 대상 파일의 줄바꿈으로 맞춘다(JSON 문자열에는
        // 날 줄바꿈이 없으므로 값 원문 전체를 바꿔도 된다).
        let lf = text.replace("\r\n", "\n");
        let text = if doc.src.contains("\r\n") {
            lf.replace('\n', "\r\n")
        } else {
            lf
        };
        self.insert_key(
            Location {
                file: file.to_owned(),
                path: object.clone(),
            },
            key.to_owned(),
            path,
            text,
            true,
        )
    }

    pub fn is_added(&self, file: &str, path: &NodePath) -> bool {
        self.inserts
            .get(&(file.to_owned(), path.clone()))
            .is_some_and(|insert| insert.append)
    }

    pub fn is_removed(&self, file: &str, path: &NodePath) -> bool {
        self.removals
            .get(&(file.to_owned(), path.clone()))
            .is_some_and(|removal| removal.plain)
    }

    /// 로컬 키가 기본 프로필의 키나 상속 값을 덮어쓴 키인지 구분한다.
    pub fn is_plain_local_key(&self, file: &str, path: &NodePath) -> bool {
        let Some((Seg::Key(key), parent)) = path.0.split_last() else {
            return false;
        };
        let object = NodePath(parent.to_vec());
        self.plain_local_key(file, &object, key)
    }

    fn plain_local_key(&self, file: &str, object: &NodePath, key: &str) -> bool {
        if self.profile.eq_ignore_ascii_case("default") || key == "$ref" || within_ref(object) {
            return false;
        }
        let Some(Value::Object(members)) = self
            .workspace
            .docs
            .get(file)
            .and_then(|doc| doc.get(object))
            .map(|node| &node.value)
        else {
            return false;
        };
        if unique_member(members, key).is_none() {
            return false;
        }
        if !members.iter().any(|member| member.key == "$ref") {
            return true;
        }
        let at = Location {
            file: file.to_owned(),
            path: object.clone(),
        };
        [self.workspace(), self.preview_workspace()]
            .into_iter()
            .all(|workspace| {
                !workspace
                    .ref_provided(&at)
                    .iter()
                    .any(|entry| entry.key == key)
            })
    }

    pub fn remove_key(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
    ) -> Result<(), SessionError> {
        self.remove_member(file, object, key, true)
    }

    /// 저장된 로컬 키를 지워 상속 값이 다시 보이도록 한다.
    pub fn revert_override(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
    ) -> Result<(), SessionError> {
        self.remove_member(file, object, key, false)
    }

    fn remove_member(
        &mut self,
        file: &str,
        object: &NodePath,
        key: &str,
        plain: bool,
    ) -> Result<(), SessionError> {
        let path = object.child(Seg::Key(key.to_owned()));
        let Some(edit) = self.key_removal(file, object, key, &path, plain) else {
            return Err(SessionError::NotEditable(Location {
                file: file.to_owned(),
                path,
            }));
        };
        self.record_change(Change {
            file: file.to_owned(),
            target: ChangeTarget::Remove(PendingRemoval { edit, plain }),
            path,
            before: None,
            after: Some(String::new()),
        });
        Ok(())
    }

    /// 현재 상태에서 이 로컬 키를 상속으로 되돌릴 수 있는지 확인한다.
    pub fn can_revert_override(&self, file: &str, path: &NodePath) -> bool {
        let Some((Seg::Key(key), parent)) = path.0.split_last() else {
            return false;
        };
        self.key_removal(file, &NodePath(parent.to_vec()), key, path, false)
            .is_some()
    }

    fn key_removal(
        &self,
        file: &str,
        object: &NodePath,
        key: &str,
        path: &NodePath,
        plain: bool,
    ) -> Option<Edit> {
        if self.elements.keys().any(|(name, array)| {
            name == file && (array.is_prefix_of(path) || path.is_prefix_of(array))
        }) {
            return None;
        }
        let doc = self.workspace.docs.get(file)?;
        let Value::Object(members) = &doc.get(object)?.value else {
            return None;
        };
        if key == "$ref" {
            return None;
        }
        let value = unique_member(members, key)?.value.span;
        let at = Location {
            file: file.to_owned(),
            path: object.clone(),
        };
        if plain {
            if !self.plain_local_key(file, object, key)
                || self.preview_semantic().subtree_referenced(
                    &Location {
                        file: at.file,
                        path: path.clone(),
                    },
                    &[],
                )
            {
                return None;
            }
        } else if !members.iter().any(|member| member.key == "$ref")
            || !self
                .workspace
                .ref_provided(&at)
                .iter()
                .any(|entry| entry.key == key)
        {
            return None;
        }
        if self
            .pending
            .keys()
            .any(|(name, span)| name == file && value.start <= span.start && span.end <= value.end)
            || self.inserts.iter().any(|((name, _), insert)| {
                name == file && (insert.object == *object || path.is_prefix_of(&insert.object))
            })
        {
            return None;
        }
        let edit = member_removal(doc, object, key)?;
        if self.removals.iter().any(|((name, _), pending)| {
            name == file
                && pending
                    .edit
                    .spans()
                    .any(|a| edit.spans().any(|b| a.start < b.end && b.start < a.end))
        }) {
            return None;
        }
        Some(edit)
    }

    /// 해당 키를 지우는 편집이 보류 중인지 확인한다.
    pub fn is_reverted(&self, file: &str, path: &NodePath) -> bool {
        self.removals
            .get(&(file.to_owned(), path.clone()))
            .is_some_and(|removal| !removal.plain)
    }

    /// 삭제 대상과 그 안에 있는 원본 노드를 구분한다.
    pub fn is_within_reverted(&self, file: &str, path: &NodePath) -> bool {
        self.removals
            .keys()
            .any(|(name, removed)| name == file && removed.is_prefix_of(path))
    }

    /// 같은 객체의 삽입과 삭제는 같은 쉼표를 건드릴 수 있다.
    pub fn blocks_override_at(&self, file: &str, object: &NodePath) -> bool {
        self.is_within_pending_array(file, object)
            || self.removals.keys().any(|(name, path)| {
                name == file
                    && (path.is_prefix_of(object)
                        || path
                            .0
                            .split_last()
                            .is_some_and(|(_, parent)| parent == object.0))
            })
    }

    pub fn remove_element(
        &mut self,
        file: &str,
        array: &NodePath,
        index: usize,
    ) -> Result<(), SessionError> {
        self.edit_element(file, array, ElementOp::Remove(index))
    }

    pub fn duplicate_element(
        &mut self,
        file: &str,
        array: &NodePath,
        index: usize,
    ) -> Result<(), SessionError> {
        self.edit_element(file, array, ElementOp::Duplicate(index))
    }

    /// 이 배열 자체에 구조 변경이 보류되어 있는지 확인한다.
    pub fn array_pending(&self, file: &str, array: &NodePath) -> bool {
        self.elements
            .contains_key(&(file.to_owned(), array.clone()))
    }

    pub fn has_pending_array(&self, file: &str) -> bool {
        self.elements.keys().any(|(name, _)| name == file)
    }

    /// 배열 머리와 그 아래의 미리보기 경로를 구분한다.
    pub fn is_within_pending_array(&self, file: &str, path: &NodePath) -> bool {
        self.elements
            .keys()
            .any(|(name, array)| name == file && array.is_prefix_of(path))
    }

    fn edit_element(
        &mut self,
        file: &str,
        array: &NodePath,
        op: ElementOp,
    ) -> Result<(), SessionError> {
        let index = match op {
            ElementOp::Remove(index) | ElementOp::Duplicate(index) => index,
        };
        let path = array.child(Seg::Index(index));
        let not_editable = || {
            SessionError::NotEditable(Location {
                file: file.to_owned(),
                path: path.clone(),
            })
        };
        let overlaps = |other: &NodePath| array.is_prefix_of(other) || other.is_prefix_of(array);
        if self
            .elements
            .keys()
            .chain(self.removals.keys())
            .chain(self.inserts.keys())
            .any(|(name, other)| name == file && overlaps(other))
            || self
                .pending
                .iter()
                .any(|((name, _), edit)| name == file && overlaps(&edit.path))
        {
            return Err(not_editable());
        }
        let doc = self.workspace.docs.get(file).ok_or_else(not_editable)?;
        let edit = match op {
            ElementOp::Remove(index) => element_removal(doc, array, index),
            ElementOp::Duplicate(index) => element_duplicate(doc, array, index),
        }
        .ok_or_else(not_editable)?;
        if Self::array_referenced(self.preview_semantic(), file, array, index) {
            return Err(not_editable());
        }
        self.record_change(Change {
            file: file.to_owned(),
            target: ChangeTarget::Element {
                array: array.clone(),
                op,
                edit,
            },
            path,
            before: None,
            after: Some(String::new()),
        });
        Ok(())
    }

    pub(crate) fn array_referenced(
        semantic: &Semantic,
        file: &str,
        array: &NodePath,
        index: usize,
    ) -> bool {
        let location = Location {
            file: file.to_owned(),
            path: array.clone(),
        };
        semantic.array_elements_referenced(&location, index)
            || semantic.usages(&location) > 0
            || semantic.edges.iter().any(|edge| {
                edge.to.file == file
                    && matches!(edge.to.path.0.strip_prefix(array.0.as_slice()),
                        Some([Seg::Index(i), ..]) if *i >= index)
            })
    }

    /// `file`의 `path` 값을 보류한다. 덮어쓴 키도 저장 전까지 여기서 편집한다.
    pub fn set_value(
        &mut self,
        file: &str,
        path: &NodePath,
        new: NewValue,
    ) -> Result<(), SessionError> {
        if self.is_within_pending_array(file, path) || self.is_added(file, path) {
            return Err(SessionError::NotEditable(Location {
                file: file.to_owned(),
                path: path.clone(),
            }));
        }
        if let Some(insert) = self.inserts.get(&(file.to_owned(), path.clone())) {
            let text = encode_value(&insert.text, &new)?;
            if text != insert.text {
                self.record_change(Change {
                    file: file.to_owned(),
                    target: ChangeTarget::Insert {
                        object: insert.object.clone(),
                        key: insert.key.clone(),
                        seq: insert.seq,
                        append: false,
                    },
                    path: path.clone(),
                    before: Some(insert.text.clone()),
                    after: Some(text),
                });
            }
            return Ok(());
        }
        let loc = || Location {
            file: file.to_string(),
            path: path.clone(),
        };
        let f = self
            .files
            .get(file)
            .ok_or_else(|| SessionError::NoSuchPath(loc()))?;
        let doc = f
            .doc
            .as_ref()
            .map_err(|_| SessionError::ReadOnlyFile(file.to_string()))?;
        let node = doc
            .get(path)
            .ok_or_else(|| SessionError::NoSuchPath(loc()))?;
        if self.is_within_reverted(file, path) {
            return Err(SessionError::NotEditable(loc()));
        }
        let original = doc.text(node.span);
        let key = (file.to_string(), node.span);
        let before = self.pending.get(&key).map(|p| p.text.as_str());
        let encoding_source = match (classify(doc, node), before) {
            (ValueType::Macro, Some(text)) => text,
            (ValueType::Macro | ValueType::Container | ValueType::Null, _) => {
                return Err(SessionError::NotEditable(loc()));
            }
            _ => original,
        };
        let new_text = encode_value(encoding_source, &new)?;
        if new_text == before.unwrap_or(original) {
            return Ok(());
        }
        let after = (new_text != original).then_some(new_text);
        self.record_change(Change {
            file: key.0,
            target: ChangeTarget::Replace(node.span),
            path: path.clone(),
            before: before.map(str::to_owned),
            after,
        });
        Ok(())
    }

    fn record_change(&mut self, change: Change) {
        self.apply(&change, &change.after);
        self.undo.push(change);
        self.redo.clear();
    }

    /// pending 맵의 한 항목을 `text`로 맞춘다(`None`이면 지운다).
    fn apply(&mut self, change: &Change, text: &Option<String>) {
        self.invalidate_preview();
        match &change.target {
            ChangeTarget::Element { array, op, edit } => {
                let address = (change.file.clone(), array.clone());
                if text.is_some() {
                    self.elements.insert(address, (*op, edit.clone()));
                } else {
                    self.elements.remove(&address);
                }
            }
            ChangeTarget::Remove(edit) => {
                let address = (change.file.clone(), change.path.clone());
                if text.is_some() {
                    self.removals.insert(address, edit.clone());
                } else {
                    self.removals.remove(&address);
                }
            }
            ChangeTarget::Replace(span) => {
                let address = (change.file.clone(), *span);
                if let Some(text) = text {
                    self.pending.insert(
                        address,
                        PendingEdit {
                            path: change.path.clone(),
                            text: text.clone(),
                        },
                    );
                } else {
                    self.pending.remove(&address);
                }
            }
            ChangeTarget::Insert {
                object,
                key,
                seq,
                append,
            } => {
                let address = (change.file.clone(), change.path.clone());
                if let Some(text) = text {
                    self.inserts.insert(
                        address,
                        PendingInsert {
                            object: object.clone(),
                            key: key.clone(),
                            text: text.clone(),
                            seq: *seq,
                            append: *append,
                        },
                    );
                } else {
                    self.inserts.remove(&address);
                }
            }
        }
    }

    /// 되돌릴 변경이 있으면 true.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// 다시 적용할 변경이 있으면 true.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 마지막 변경을 되돌린다. 되돌릴 것이 없으면 false.
    pub fn undo(&mut self) -> bool {
        let Some(c) = self.undo.pop() else {
            return false;
        };
        self.apply(&c, &c.before);
        self.redo.push(c);
        true
    }

    /// 되돌린 변경을 다시 적용한다. 다시 할 것이 없으면 false.
    pub fn redo(&mut self) -> bool {
        let Some(c) = self.redo.pop() else {
            return false;
        };
        self.apply(&c, &c.after);
        self.undo.push(c);
        true
    }

    /// `file`의 `path`에 걸린 pending 토큰 원문. 편집이 없으면 None.
    pub fn pending_text(&self, file: &str, path: &NodePath) -> Option<&str> {
        if let Some(insert) = self.inserts.get(&(file.to_owned(), path.clone())) {
            return Some(&insert.text);
        }
        let doc = self.files.get(file)?.doc.as_ref().ok()?;
        let node = doc.get(path)?;
        self.pending
            .get(&(file.to_string(), node.span))
            .map(|p| p.text.as_str())
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len() + self.inserts.len() + self.removals.len() + self.elements.len()
    }

    /// pending 편집이 하나라도 있는 파일 이름.
    pub fn dirty_files(&self) -> BTreeSet<String> {
        self.pending
            .keys()
            .map(|(file, _)| file)
            .chain(self.inserts.keys().map(|(file, _)| file))
            .chain(self.removals.keys().map(|(file, _)| file))
            .chain(self.elements.keys().map(|(file, _)| file))
            .cloned()
            .collect()
    }

    /// 경로 문자열이나 설명에 `query`가 든(대소문자 무시) 노드를 파일 이름순, 경로 순서로 돌려준다.
    /// 루트 경로는 제외한다.
    pub fn search(&self, query: &str) -> Vec<Location> {
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for f in self.files.values() {
            let Ok(doc) = &f.doc else {
                continue;
            };
            for (path, _) in doc.walk() {
                if path.0.is_empty() {
                    continue;
                }
                let hit = path.to_string().to_lowercase().contains(&q)
                    || f.descriptions
                        .by_path
                        .get(&path)
                        .is_some_and(|d| d.to_lowercase().contains(&q));
                if hit {
                    out.push(Location {
                        file: f.name.clone(),
                        path,
                    });
                }
            }
        }
        out
    }

    /// dirty 파일마다(이름순) 원래 토큰과 새 토큰을 원문 위치 순서로 돌려준다.
    pub fn diff_preview(&self) -> Vec<FileDiff> {
        let mut changes = Vec::with_capacity(self.pending_count());
        for ((file, span), edit) in &self.pending {
            let Some(Ok(doc)) = self.files.get(file).map(|f| &f.doc) else {
                continue;
            };
            let change = ValueChange {
                path: edit.path.clone(),
                old_text: doc.text(*span).to_string(),
                new_text: edit.text.clone(),
            };
            changes.push((file, span.start, 0, change));
        }
        for ((file, path), insert) in &self.inserts {
            let Some(doc) = self.workspace.docs.get(file) else {
                continue;
            };
            let offset = if insert.append {
                doc.get(&insert.object).map(|node| node.span.end)
            } else {
                ref_insert_point(doc, &insert.object).map(|point| point.offset)
            };
            let Some(offset) = offset else {
                continue;
            };
            let change = ValueChange {
                path: path.clone(),
                old_text: String::new(),
                new_text: insert.text.clone(),
            };
            changes.push((file, offset, insert.seq, change));
        }
        for (file, path) in self.removals.keys() {
            let Some(doc) = self.workspace.docs.get(file) else {
                continue;
            };
            let Some(node) = doc.get(path) else {
                continue;
            };
            let change = ValueChange {
                path: path.clone(),
                old_text: doc.text(node.span).to_owned(),
                new_text: String::new(),
            };
            changes.push((file, node.span.start, 0, change));
        }
        for ((file, array), (op, edit)) in &self.elements {
            let Some(doc) = self.workspace.docs.get(file) else {
                continue;
            };
            let Some(node) = doc.get(&edit.path) else {
                continue;
            };
            let text = doc.text(node.span).to_owned();
            let change = match *op {
                ElementOp::Remove(_) => ValueChange {
                    path: edit.path.clone(),
                    old_text: text,
                    new_text: String::new(),
                },
                ElementOp::Duplicate(index) => ValueChange {
                    path: array.child(Seg::Index(index + 1)),
                    old_text: String::new(),
                    new_text: text,
                },
            };
            changes.push((file, node.span.start, 0, change));
        }
        changes.sort_unstable_by_key(|&(file, offset, seq, _)| (file, offset, seq));

        let mut out: Vec<FileDiff> = Vec::new();
        for (file, _, _, change) in changes {
            match out.last_mut() {
                Some(d) if &d.file == file => d.changes.push(change),
                _ => out.push(FileDiff {
                    file: file.clone(),
                    changes: vec![change],
                }),
            }
        }
        out
    }
}

fn unique_member<'a>(members: &'a [Member], key: &str) -> Option<&'a Member> {
    let mut matching = members.iter().filter(|member| member.key == key);
    let member = matching.next()?;
    matching.next().is_none().then_some(member)
}

fn within_ref(path: &NodePath) -> bool {
    path.0
        .iter()
        .any(|seg| matches!(seg, Seg::Key(key) if key == "$ref"))
}
