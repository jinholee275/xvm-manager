//! 트리 행 모델. GPUI 없이 세션에서 화면에 그릴 행 목록을 만든다.
//!
//! 트리 뷰는 `rows()`가 돌려준 행을 그대로 그리기만 한다. 어떤 행이 보이는지, 깊이와
//! 이름, 매크로 미리보기, `$ref` 상속 행, 검색 필터는 모두 여기서 정한다.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use xc_core::{
    Descriptions, Document, Location, Node, NodePath, Scalar, Seg, Semantic, Value, ValueType,
    Workspace, classify, extract, ref_insert_point,
};
use xvm_session::{LoadedFile, Session};

use crate::choices::Choices;
use crate::describe::Descriptions as HelpCatalog;
use crate::i18n::Catalog;
use crate::messages;
use crate::row_text::{display_value, is_single_line, multiline_first_line};

/// `$ref` 상속을 지정하는 멤버 키.
const REF_KEY: &str = "$ref";

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    /// `len`은 로컬 멤버 수다(상속 키는 세지 않는다).
    Object {
        expanded: bool,
        len: usize,
    },
    Array {
        expanded: bool,
        len: usize,
    },
    /// bool·숫자·색상·문자열. `text`는 pending 편집이 있으면 그 토큰 원문, 없으면 원본 토큰 원문이다.
    Editable {
        ty: ValueType,
        text: String,
        dirty: bool,
        detached_from: Option<String>,
        overridden: Option<Location>,
    },
    Null,
    /// 구조 변경을 보류한 배열의 값 원문.
    ReadOnly {
        text: String,
    },
    /// `target`은 매크로를 끝까지 따라간 위치다. 해석에 실패하면 `None`이고 `error`에 이유가 있다.
    Macro {
        target: Option<Location>,
        preview: String,
        error: Option<String>,
        detachable: bool,
    },
    /// `"$ref": { "file"?, "path" }` 멤버. 자식 행은 만들지 않는다.
    RefSource {
        file: Option<String>,
        path: String,
    },
    /// `$ref`로 상속받은 키. `source`는 그 키를 실제로 정의한 위치(객체 경로 + 키)다.
    Inherited {
        source: Location,
        preview: String,
        overridable: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub path: NodePath,
    pub depth: usize,
    pub label: String,
    pub kind: RowKind,
    pub description: Option<String>,
    pub help: Option<Arc<str>>,
    /// `Editable` 행에서만 다른 곳이 이 값을 참조하는 수다. 나머지 행은 0이다.
    pub usages: usize,
    pub choices: Option<&'static [String]>,
    /// 로컬 멤버를 지우고 상속 값을 다시 표시할 수 있다.
    pub revertible: bool,
    /// 저장 전 삭제로 상속 값이 다시 표시되고 있다.
    pub reverted: bool,
    /// 배열 요소에 구조 편집 버튼을 표시한다.
    pub element_editable: bool,
    /// 보류 중인 배열 머리 행에 안내를 표시한다.
    pub array_pending: bool,
    pub key_addable: bool,
    pub key_removable: bool,
    key_pending: Option<KeyPending>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyPending {
    Added,
    Removed,
}

impl Row {
    pub fn key_pending_text<'a>(&self, cat: &'a Catalog) -> Option<&'a str> {
        Some(cat.ui(match self.key_pending? {
            KeyPending::Added => "added_pending",
            KeyPending::Removed => "removed_pending",
        }))
    }
}

/// 파일 하나의 펼침 상태. 컨테이너는 기본으로 접혀 있다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeState {
    expanded: HashSet<NodePath>,
}

impl TreeState {
    pub fn toggle(&mut self, path: &NodePath) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.clone());
        }
    }

    pub fn is_expanded(&self, path: &NodePath) -> bool {
        self.expanded.contains(path)
    }

    /// `path`가 보이도록 조상(루트 제외)을 모두 펼친다. `path` 자신은 건드리지 않는다.
    pub fn reveal(&mut self, path: &NodePath) {
        for i in 1..path.0.len() {
            self.expanded.insert(NodePath(path.0[..i].to_vec()));
        }
    }

    /// 파일의 모든 객체와 배열을 펼친다. 루트는 처음부터 보인다.
    pub fn expand_all(&mut self, session: &Session, file: &str) {
        let Some(doc) = session.preview_workspace().docs.get(file) else {
            return;
        };
        self.expanded
            .extend(doc.walk().into_iter().filter_map(|(path, node)| {
                (!path.0.is_empty() && matches!(node.value, Value::Object(_) | Value::Array(_)))
                    .then_some(path)
            }));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileView {
    Rows(Vec<Row>),
    ParseFailed { message: String },
}

/// `file`의 보이는 행을 문서 순서(전위 순회)로 만든다. 루트는 행이 아니며 루트의 자식이 depth 0이다.
///
/// 검색 결과와 그 조상을 표시하며, 조상은 `state`와 상관없이 펼친다.
pub fn rows(
    session: &Session,
    file: &str,
    state: &TreeState,
    filter: Option<&str>,
    desc: &HelpCatalog,
) -> FileView {
    let Some(loaded) = session.files().find(|f| f.name == file) else {
        return FileView::Rows(Vec::new());
    };
    let help = FileHelp::new(session, loaded, desc);
    rows_with_help(session, loaded, state, filter, desc, &help)
}

pub(crate) fn rows_with_help(
    session: &Session,
    loaded: &LoadedFile,
    state: &TreeState,
    filter: Option<&str>,
    catalog: &HelpCatalog,
    help: &FileHelp,
) -> FileView {
    let cat = Catalog::get(catalog.lang());
    let file = &loaded.name;
    let doc = match &loaded.doc {
        Ok(doc) => doc,
        Err(e) => {
            return FileView::ParseFailed {
                message: messages::parse_error(cat, file, e),
            };
        }
    };
    let files = session
        .files()
        .map(|file| (file.name.as_str(), file))
        .collect();
    let workspace = session.preview_workspace();
    let preview_doc = workspace.docs.get(file);
    let preview_descriptions = preview_doc
        .filter(|_| session.has_pending_array(file))
        .map(extract);
    let filter = filter
        .filter(|q| !q.is_empty())
        .map(|q| Filter::new(session, &files, loaded, workspace, help, cat, q));
    let b = Builder {
        cat,
        catalog,
        session,
        workspace,
        semantic: session.preview_semantic(),
        file,
        files,
        doc,
        descriptions: &loaded.descriptions,
        preview_descriptions: preview_descriptions.as_ref(),
        help,
        state,
        filter: filter.as_ref(),
    };
    let mut out = Vec::new();
    let root = NodePath::default();
    if session.array_pending(file, &root) || b.key_addable(&root) {
        b.node(
            root,
            ".".to_owned(),
            &doc.root,
            0,
            b.filter.is_some(),
            &mut out,
        );
    } else {
        b.children(&root, &doc.root, 0, b.filter.is_some(), &mut out);
    }
    FileView::Rows(out)
}

/// 파일을 열었을 때 검색 조건에 일치하는 행이 있는지 확인한다.
pub(crate) fn file_matches(
    session: &Session,
    loaded: &LoadedFile,
    cat: &Catalog,
    help: &FileHelp,
    files: &HashMap<&str, &LoadedFile>,
    query: &str,
) -> bool {
    if loaded.doc.is_err() {
        return false;
    }
    let workspace = session.preview_workspace();
    !Filter::new(session, files, loaded, workspace, help, cat, query)
        .matched
        .is_empty()
}

#[derive(Clone)]
struct HelpText {
    text: Arc<str>,
    lowercase: Arc<str>,
}

/// 파일의 로컬 행과 상속 행을 표시 경로로 색인한다.
pub(crate) struct FileHelp {
    by_path: HashMap<NodePath, HelpText>,
}

impl FileHelp {
    pub(crate) fn new(session: &Session, file: &LoadedFile, desc: &HelpCatalog) -> Self {
        let mut by_path = HashMap::new();
        let mut by_text = HashMap::new();
        let mut add = |path, name: &str, source: &NodePath| {
            if let Some((text, _)) = desc.describe(name, source) {
                let help = by_text.entry(text).or_insert_with(|| HelpText {
                    text: Arc::from(text),
                    lowercase: Arc::from(text.to_lowercase()),
                });
                by_path.insert(path, help.clone());
            }
        };
        if let Ok(doc) = &file.doc {
            for (path, node) in doc.walk() {
                if let Value::Object(members) = &node.value
                    && has_ref(node)
                {
                    let object = Location {
                        file: file.name.clone(),
                        path: path.clone(),
                    };
                    for inherited in session.workspace().ref_provided(&object) {
                        let is_local = members.iter().any(|member| member.key == inherited.key);
                        let (key, source) = inherited_source(inherited);
                        let child = path.child(Seg::Key(key));
                        if !is_local || desc.describe(&file.name, &child).is_none() {
                            add(child, &source.file, &source.path);
                        }
                    }
                }
                if !path.0.is_empty() {
                    add(path.clone(), &file.name, &path);
                }
            }
        }
        Self { by_path }
    }

    fn text(&self, path: &NodePath) -> Option<Arc<str>> {
        self.by_path.get(path).map(|help| Arc::clone(&help.text))
    }

    fn matches(&self, path: &NodePath, query: &str) -> bool {
        self.by_path
            .get(path)
            .is_some_and(|help| help.lowercase.contains(query))
    }
}

/// 필터 결과: 일치한 노드와 그 조상(루트 제외). 행을 만들기 전에 한 번만 계산한다.
struct Filter {
    matched: HashSet<NodePath>,
    ancestors: HashSet<NodePath>,
}

impl Filter {
    fn new(
        session: &Session,
        files: &HashMap<&str, &LoadedFile>,
        file: &LoadedFile,
        workspace: &Workspace,
        help: &FileHelp,
        cat: &Catalog,
        query: &str,
    ) -> Filter {
        let mut filter = Filter {
            matched: HashSet::new(),
            ancestors: HashSet::new(),
        };
        let Ok(doc) = &file.doc else {
            return filter;
        };
        let (doc, descriptions) = if session.has_pending_array(&file.name)
            && let Some(preview) = workspace.docs.get(&file.name)
        {
            (preview, Some(extract(preview)))
        } else {
            (doc, None)
        };
        let descriptions = descriptions.as_ref().unwrap_or(&file.descriptions);
        let query = query.to_lowercase();
        let matches = |text: &str| text.to_lowercase().contains(&query);
        let value_matches = |token: &str| {
            if token.starts_with('"') {
                matches(&display_value(token))
            } else {
                matches(token)
            }
        };
        for (path, node) in doc.walk() {
            if session.is_within_reverted(&file.name, &path)
                && !session.is_removed(&file.name, &path)
            {
                continue;
            }
            if has_ref(node) {
                for (key, source) in inherited_sources(session, workspace, &file.name, &path) {
                    let inherited_path = path.child(Seg::Key(key));
                    let overridden = session.is_overridden(&file.name, &inherited_path);
                    let matches_value = || {
                        if overridden {
                            session
                                .pending_text(&file.name, &inherited_path)
                                .is_some_and(value_matches)
                        } else {
                            value_matches(&inherited_value(cat, session, workspace, &source))
                        }
                    };
                    if matches(&inherited_path.to_string())
                        || source_comment(files, &source).is_some_and(matches)
                        || help.matches(&inherited_path, &query)
                        || matches_value()
                    {
                        filter.add(inherited_path);
                    }
                }
            }
            if path.0.is_empty() {
                continue;
            }
            let matches_current_value = || {
                matches!(node.value, Value::Scalar(_) | Value::Macro(_))
                    && value_matches(
                        session
                            .pending_text(&file.name, &path)
                            .unwrap_or_else(|| doc.text(node.span)),
                    )
            };
            if matches(&path.to_string())
                || descriptions
                    .by_path
                    .get(&path)
                    .is_some_and(|text| matches(text))
                || help.matches(&path, &query)
                || matches_current_value()
            {
                filter.add(path);
            }
        }
        if let Some(preview) = workspace.docs.get(&file.name) {
            for (path, node) in preview.walk() {
                if session.is_added(&file.name, &path)
                    && (matches(&path.to_string()) || value_matches(preview.text(node.span)))
                {
                    filter.add(path);
                }
            }
        }
        filter
    }

    fn add(&mut self, path: NodePath) {
        for i in 1..path.0.len() {
            self.ancestors.insert(NodePath(path.0[..i].to_vec()));
        }
        self.matched.insert(path);
    }

    fn visible(&self, path: &NodePath) -> bool {
        self.matched.contains(path) || self.ancestors.contains(path)
    }
}

struct Builder<'a> {
    cat: &'a Catalog,
    catalog: &'a HelpCatalog,
    session: &'a Session,
    workspace: &'a Workspace,
    semantic: &'a Semantic,
    file: &'a str,
    files: HashMap<&'a str, &'a LoadedFile>,
    doc: &'a Document,
    descriptions: &'a Descriptions,
    preview_descriptions: Option<&'a Descriptions>,
    help: &'a FileHelp,
    state: &'a TreeState,
    filter: Option<&'a Filter>,
}

impl Builder<'_> {
    fn loc(&self, path: &NodePath) -> Location {
        Location {
            file: self.file.to_string(),
            path: path.clone(),
        }
    }

    fn key_addable(&self, path: &NodePath) -> bool {
        let candidates = self.catalog.child_keys(self.file, path);
        !self
            .session
            .addable_keys(self.file, path, &candidates)
            .is_empty()
    }

    fn row_usages(&self, path: &NodePath, kind: &RowKind) -> usize {
        if matches!(kind, RowKind::Editable { .. }) {
            self.semantic.usages(&self.loc(path))
        } else {
            0
        }
    }

    /// 펼친 컨테이너 `node`의 자식 행을 붙인다. `filtered`면 필터에 보이는 자식만 붙인다.
    fn children(
        &self,
        parent: &NodePath,
        node: &Node,
        depth: usize,
        filtered: bool,
        out: &mut Vec<Row>,
    ) {
        let filter = self.filter.filter(|_| filtered);
        let shown = |path: &NodePath| filter.is_none_or(|f| f.visible(path));
        match &node.value {
            Value::Object(ms) => {
                for m in ms {
                    let path = parent.child(Seg::Key(m.key.clone()));
                    if !shown(&path) || self.session.is_reverted(self.file, &path) {
                        continue;
                    }
                    if m.key == REF_KEY {
                        out.push(self.ref_source_row(path, depth, &m.value));
                    } else {
                        self.node(path, m.key.clone(), &m.value, depth, filtered, out);
                    }
                }
                if let Some(doc) = self.workspace.docs.get(self.file)
                    && let Some(Value::Object(members)) = doc.get(parent).map(|node| &node.value)
                {
                    for member in members {
                        let path = parent.child(Seg::Key(member.key.clone()));
                        if shown(&path) && self.session.is_added(self.file, &path) {
                            out.push(self.pending_key_row(
                                path,
                                member.key.clone(),
                                depth,
                                doc.text(member.value.span),
                                KeyPending::Added,
                            ));
                        }
                    }
                }
                if ms.iter().any(|m| m.key == REF_KEY) {
                    self.inherited_rows(parent, depth, filter, out);
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    let path = parent.child(Seg::Index(i));
                    if shown(&path) {
                        self.node(path, format!("[{i}]"), item, depth, filtered, out);
                    }
                }
            }
            Value::Scalar(_) | Value::Macro(_) => {}
        }
    }

    /// 노드 하나의 행을 붙이고, 펼친 컨테이너면 자식도 붙인다.
    fn node(
        &self,
        path: NodePath,
        label: String,
        node: &Node,
        depth: usize,
        filtered: bool,
        out: &mut Vec<Row>,
    ) {
        if self.session.is_removed(self.file, &path) {
            out.push(self.pending_key_row(
                path,
                label,
                depth,
                self.doc.text(node.span),
                KeyPending::Removed,
            ));
            return;
        }
        // 필터 중 조상은 항상 펼치고 자식도 걸러 낸다. 일치한 컨테이너 자신은
        // 상태대로 펼치며, 펼치면 자식을 거르지 않고 모두 보인다.
        let ancestor = || {
            self.filter
                .filter(|_| filtered)
                .is_some_and(|f| f.ancestors.contains(&path))
        };
        let array_pending = self.session.array_pending(self.file, &path);
        let read_only = self.session.is_within_pending_array(self.file, &path);
        let preview_doc = self.workspace.docs.get(self.file).filter(|_| read_only);
        let node = if array_pending {
            preview_doc.and_then(|doc| doc.get(&path)).unwrap_or(node)
        } else {
            node
        };
        let descriptions = self
            .preview_descriptions
            .filter(|_| read_only)
            .unwrap_or(self.descriptions);
        let description = descriptions.by_path.get(&path).cloned();
        let mut expand = None;
        let kind = match &node.value {
            Value::Object(ms) => {
                let anc = ancestor();
                let expanded = path.0.is_empty() || anc || self.state.is_expanded(&path);
                expand = expanded.then_some(anc);
                RowKind::Object {
                    expanded,
                    len: ms
                        .iter()
                        .filter(|member| {
                            !self
                                .session
                                .is_reverted(self.file, &path.child(Seg::Key(member.key.clone())))
                        })
                        .count(),
                }
            }
            Value::Array(items) => {
                let anc = ancestor();
                let expanded = path.0.is_empty() || anc || self.state.is_expanded(&path);
                expand = expanded.then_some(anc);
                RowKind::Array {
                    expanded,
                    len: items.len(),
                }
            }
            Value::Scalar(_) | Value::Macro(_) if read_only => RowKind::ReadOnly {
                text: preview_doc.unwrap_or(self.doc).text(node.span).to_owned(),
            },
            Value::Scalar(Scalar::Null) => RowKind::Null,
            Value::Macro(_) => self.macro_kind(&path, node),
            Value::Scalar(_) => {
                let ty = classify(self.doc, node);
                let pending = self.session.pending_text(self.file, &path);
                RowKind::Editable {
                    ty,
                    text: pending
                        .unwrap_or_else(|| self.doc.text(node.span))
                        .to_string(),
                    dirty: pending.is_some(),
                    detached_from: None,
                    overridden: None,
                }
            }
        };
        let usages = self.row_usages(&path, &kind);
        let choices = row_choices(self.file, &path, &kind);
        out.push(Row {
            help: (!read_only).then(|| self.help.text(&path)).flatten(),
            revertible: !read_only && self.session.can_revert_override(self.file, &path),
            reverted: false,
            key_addable: !read_only
                && matches!(kind, RowKind::Object { .. })
                && self.key_addable(&path),
            key_removable: !read_only && self.session.is_plain_local_key(self.file, &path),
            key_pending: None,
            element_editable: !read_only && matches!(path.0.last(), Some(Seg::Index(_))),
            array_pending,
            path: path.clone(),
            depth,
            label,
            kind,
            description,
            usages,
            choices,
        });
        // `Some(걸러 낼지)`: 펼친 컨테이너면 자식 행을 붙인다.
        if let Some(filter_children) = expand {
            self.children(
                &path,
                node,
                depth + usize::from(!path.0.is_empty() || matches!(node.value, Value::Array(_))),
                filter_children || (path.0.is_empty() && filtered),
                out,
            );
        }
    }

    fn pending_key_row(
        &self,
        path: NodePath,
        label: String,
        depth: usize,
        text: &str,
        pending: KeyPending,
    ) -> Row {
        Row {
            description: self.descriptions.by_path.get(&path).cloned(),
            help: self
                .catalog
                .describe(self.file, &path)
                .map(|(text, _)| Arc::from(text)),
            path,
            depth,
            label,
            kind: RowKind::ReadOnly {
                text: text.to_owned(),
            },
            usages: 0,
            choices: None,
            revertible: false,
            reverted: false,
            element_editable: false,
            array_pending: false,
            key_addable: false,
            key_removable: false,
            key_pending: Some(pending),
        }
    }

    fn macro_kind(&self, path: &NodePath, original: &Node) -> RowKind {
        match self.workspace.resolve(&self.loc(path)) {
            Ok((target, node)) => {
                let ty = scalar_type(self.workspace, &target, node);
                if let Some(ty) = ty
                    && self.session.is_detached(self.file, path)
                    && let Some(text) = self.session.pending_text(self.file, path)
                {
                    return RowKind::Editable {
                        ty,
                        text: text.to_owned(),
                        dirty: true,
                        detached_from: Some(self.doc.text(original.span).to_owned()),
                        overridden: None,
                    };
                }
                RowKind::Macro {
                    preview: preview(self.cat, self.session, self.workspace, &target, node),
                    target: Some(target),
                    error: None,
                    detachable: !path.0.is_empty() && ty.is_some(),
                }
            }
            Err(e) => RowKind::Macro {
                target: None,
                preview: String::new(),
                error: Some(messages::resolve_error(self.cat, &e)),
                detachable: false,
            },
        }
    }

    fn ref_source_row(&self, path: NodePath, depth: usize, node: &Node) -> Row {
        let read_only = self.session.is_within_pending_array(self.file, &path);
        let descriptions = self
            .preview_descriptions
            .filter(|_| read_only)
            .unwrap_or(self.descriptions);
        let doc = self
            .workspace
            .docs
            .get(self.file)
            .filter(|_| read_only)
            .unwrap_or(self.doc);
        let kind = match &node.value {
            _ if read_only => RowKind::ReadOnly {
                text: doc.text(node.span).to_owned(),
            },
            Value::Object(fields) => {
                let string = |name: &str| {
                    fields
                        .iter()
                        .find(|f| f.key == name)
                        .map(|f| match &f.value.value {
                            Value::Scalar(Scalar::String(s)) => s.clone(),
                            _ => self.doc.text(f.value.span).to_string(),
                        })
                };
                RowKind::RefSource {
                    file: string("file"),
                    path: string("path").unwrap_or_default(),
                }
            }
            // 형식이 잘못된 `$ref`는 원문을 그대로 보인다.
            _ => RowKind::RefSource {
                file: None,
                path: self.doc.text(node.span).to_string(),
            },
        };
        Row {
            description: descriptions.by_path.get(&path).cloned(),
            help: (!read_only).then(|| self.help.text(&path)).flatten(),
            path,
            depth,
            label: REF_KEY.to_string(),
            kind,
            usages: 0,
            choices: None,
            revertible: false,
            reverted: false,
            element_editable: false,
            array_pending: false,
            key_addable: false,
            key_removable: false,
            key_pending: None,
        }
    }

    /// 펼친 `$ref` 객체의 로컬 자식 뒤에 상속 키 행을 붙인다.
    fn inherited_rows(
        &self,
        obj: &NodePath,
        depth: usize,
        filter: Option<&Filter>,
        out: &mut Vec<Row>,
    ) {
        let can_insert = ref_insert_point(self.doc, obj).is_some()
            && !self.session.blocks_override_at(self.file, obj);
        for (key, source) in inherited_sources(self.session, self.workspace, self.file, obj) {
            let path = obj.child(Seg::Key(key.clone()));
            let reverted = self.session.is_reverted(self.file, &path);
            if filter.is_some_and(|filter| !filter.visible(&path)) {
                continue;
            }
            let ty = self
                .workspace
                .docs
                .get(&source.file)
                .and_then(|doc| doc.get(&source.path))
                .filter(|_| !self.session.is_detached(&source.file, &source.path))
                .and_then(|node| scalar_type(self.workspace, &source, node));
            let description = source_comment(&self.files, &source).map(str::to_owned);
            let kind = if let Some(ty) = ty
                && self.session.is_overridden(self.file, &path)
                && let Some(text) = self.session.pending_text(self.file, &path)
            {
                RowKind::Editable {
                    ty,
                    text: text.to_owned(),
                    dirty: true,
                    detached_from: None,
                    overridden: Some(source.clone()),
                }
            } else {
                let value = inherited_value(self.cat, self.session, self.workspace, &source);
                let display = display_value(&value);
                let preview = if value.starts_with('"') && !is_single_line(&display) {
                    multiline_first_line(&value)
                } else {
                    display
                };
                RowKind::Inherited {
                    source: source.clone(),
                    preview,
                    overridable: !reverted && can_insert && ty.is_some(),
                }
            };
            let usages = self.row_usages(&path, &kind);
            let choices = row_choices(self.file, &path, &kind);
            out.push(Row {
                help: self.help.text(&path),
                path,
                depth,
                label: key,
                description,
                kind,
                usages,
                choices,
                revertible: false,
                reverted,
                element_editable: false,
                array_pending: false,
                key_addable: false,
                key_removable: false,
                key_pending: None,
            });
        }
    }
}

fn row_choices(file: &str, path: &NodePath, kind: &RowKind) -> Option<&'static [String]> {
    let RowKind::Editable {
        ty: ValueType::Text,
        text,
        ..
    } = kind
    else {
        return None;
    };
    Choices::builtin().lookup(file, path).filter(|_| {
        !display_value(text)
            .split_once("{{")
            .is_some_and(|(_, tail)| tail.contains("}}"))
    })
}

/// 해석된 노드가 편집 가능한 스칼라이면 그 편집기 종류를 반환한다.
pub(crate) fn scalar_type(
    workspace: &Workspace,
    target: &Location,
    node: &Node,
) -> Option<ValueType> {
    let doc = workspace.docs.get(&target.file)?;
    match classify(doc, node) {
        ValueType::Null | ValueType::Container | ValueType::Macro => None,
        ty => Some(ty),
    }
}

fn has_ref(node: &Node) -> bool {
    matches!(&node.value, Value::Object(members) if members.iter().any(|member| member.key == REF_KEY))
}

fn source_comment<'a>(files: &HashMap<&str, &'a LoadedFile>, source: &Location) -> Option<&'a str> {
    files
        .get(source.file.as_str())?
        .descriptions
        .by_path
        .get(&source.path)
        .map(String::as_str)
}

fn inherited_value(
    cat: &Catalog,
    session: &Session,
    workspace: &Workspace,
    source: &Location,
) -> String {
    match workspace.resolve(source) {
        Ok((loc, node)) => preview(cat, session, workspace, &loc, node),
        Err(e) => messages::resolve_error(cat, &e),
    }
}

fn inherited_sources(
    session: &Session,
    workspace: &Workspace,
    file: &str,
    object: &NodePath,
) -> impl Iterator<Item = (String, Location)> {
    let at = Location {
        file: file.to_owned(),
        path: object.clone(),
    };
    let original = session.workspace().docs.get(file);
    let from_preview = session.is_within_pending_array(file, object);
    workspace
        .ref_provided(&at)
        .into_iter()
        .filter(move |entry| {
            let path = object.child(Seg::Key(entry.key.clone()));
            if from_preview {
                workspace
                    .docs
                    .get(file)
                    .and_then(|doc| doc.get(&path))
                    .is_none()
            } else {
                original.and_then(|doc| doc.get(&path)).is_none()
                    || session.is_reverted(file, &path)
            }
        })
        .map(inherited_source)
}

fn inherited_source(inherited: xc_core::Inherited) -> (String, Location) {
    let mut source = inherited.source;
    source.path = source.path.child(Seg::Key(inherited.key.clone()));
    (inherited.key, source)
}

/// 해석된(매크로가 아닌) 노드의 한 줄 미리보기.
/// 스칼라는 편집값 또는 토큰 원문, 객체는 `"{…} N개"`, 배열은 `"[…] N개"`다.
fn preview(
    cat: &Catalog,
    session: &Session,
    workspace: &Workspace,
    loc: &Location,
    node: &Node,
) -> String {
    if let Some(pending) = session.pending_text(&loc.file, &loc.path) {
        return pending.to_owned();
    }
    match &node.value {
        Value::Object(ms) => messages::container_preview(cat, "{…}", ms.len()),
        Value::Array(items) => messages::container_preview(cat, "[…]", items.len()),
        Value::Scalar(_) | Value::Macro(_) => workspace
            .docs
            .get(&loc.file)
            .map(|d| d.text(node.span).to_string())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn reveal_expands_ancestors() {
        let mut st = TreeState::default();
        st.reveal(&NodePath::from_dotted("a.b.c"));
        assert!(st.is_expanded(&NodePath::from_dotted("a")));
        assert!(st.is_expanded(&NodePath::from_dotted("a.b")));
        assert!(!st.is_expanded(&NodePath::from_dotted("a.b.c")));
    }

    #[test]
    fn toggle_flips_expansion() {
        let mut st = TreeState::default();
        let p = NodePath::from_dotted("hangar");
        assert!(!st.is_expanded(&p));
        st.toggle(&p);
        assert!(st.is_expanded(&p));
        st.toggle(&p);
        assert!(!st.is_expanded(&p));
    }
}
