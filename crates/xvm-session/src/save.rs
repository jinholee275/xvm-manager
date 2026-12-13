//! 저장, 충돌 시 다시 불러오기, 프로필 전환.
//!
//! 파일마다 편집 적용 → 3중 검증 → (store) 충돌 확인 → 백업 → 원자적 교체 → 다시 파싱 순서로
//! 처리한다. 실패한 파일은 쓰지 않고 편집을 그대로 둔다. 한 파일의 실패가 다른 파일의 저장을
//! 막지 않는다.

use std::{collections::BTreeMap, sync::Arc};

use xc_core::{
    Document, Edit, Location, NodePath, Semantic, Span, Value, VerifyAllow, VerifyError, Workspace,
    append_members, apply_edits, extract, insertion_text, parse, ref_insert_point, verify_with,
};
use xvm_store::{BackupSession, SaveError, StoreError, save_file};

use crate::SessionError;
use crate::session::{ElementOp, Loaded, LoadedFile, Session, read_active_profile};

/// 저장 한 번의 결과. dirty였던 파일만 이름순으로 담는다.
#[derive(Debug)]
pub struct SaveReport {
    pub results: Vec<(String, FileSaveResult)>,
    /// 백업 세션 마무리에 실패했을 때 남기는 로그용 한국어 메시지.
    pub backup_error: Option<String>,
    /// 백업 세션 마무리(매니페스트 기록, 오래된 백업 정리)에 실패한 원인.
    /// 파일별 결과는 이미 확정된 상태이고, 원본 백업 파일 자체는 디스크에 남아 있다.
    pub backup_error_source: Option<StoreError>,
}

/// 화면에서 번역할 수 있도록 구분한 저장 실패 원인.
#[derive(Debug)]
pub enum SaveFailReason {
    NotLoaded,
    Locked {
        rel: String,
    },
    Io {
        rel: String,
        os: String,
    },
    Store {
        source: Arc<StoreError>,
    },
    /// 복원에서 고를 수 없는 파일을 골랐다(같은 내용, 없는 파일, 복원 대상이 아닌 파일 등).
    NotRestorable {
        rel: String,
    },
    /// 백업이 가리키는 프로필을 열 수 없다.
    ProfileUnavailable {
        profile: String,
    },
}

/// 파일 하나의 저장 결과.
#[derive(Debug)]
pub enum FileSaveResult {
    Saved,
    /// 로드한 뒤 다른 프로그램이 파일을 바꿨다. 파일은 그대로이고 편집은 남아 있다.
    Conflict,
    /// 편집 적용이나 검증에 실패했다. 아무것도 쓰지 않았다.
    VerifyFailed(VerifyError),
    /// 그 밖의 저장 실패. 로그용 한국어 `message`는
    /// 원본이 그대로면 "원본 파일은 변경되지 않았습니다"를 포함한다.
    Failed {
        reason: SaveFailReason,
        message: String,
        original_untouched: bool,
    },
}

impl SaveReport {
    pub fn has_conflict(&self) -> bool {
        self.results
            .iter()
            .any(|(_, r)| matches!(r, FileSaveResult::Conflict))
    }

    /// 모든 dirty 파일을 저장했으면 true. 저장할 파일이 없었어도 true다.
    pub fn all_saved(&self) -> bool {
        self.results
            .iter()
            .all(|(_, r)| matches!(r, FileSaveResult::Saved))
    }
}

impl Session {
    /// dirty 파일을 저장하고 파일 이름순으로 결과를 돌려준다. 백업 세션은 저장 한 번에 하나다.
    pub fn save(&mut self) -> SaveReport {
        let dirty = self.dirty_files();
        let mut results = Vec::with_capacity(dirty.len());
        if dirty.is_empty() {
            return SaveReport {
                results,
                backup_error: None,
                backup_error_source: None,
            };
        }

        let mut backup = match self.backups.begin(&self.root) {
            Ok(b) => b,
            Err(e) => {
                let message = format!(
                    "백업을 시작하지 못해 저장하지 않았습니다: {e}. 원본 파일은 변경되지 않았습니다"
                );
                let source = Arc::new(e);
                for name in dirty {
                    results.push((
                        name,
                        FileSaveResult::Failed {
                            reason: SaveFailReason::Store {
                                source: Arc::clone(&source),
                            },
                            message: message.clone(),
                            original_untouched: true,
                        },
                    ));
                }
                return SaveReport {
                    results,
                    backup_error: None,
                    backup_error_source: None,
                };
            }
        };

        let mut saved_any = false;
        let mut dirty: Vec<_> = dirty.into_iter().collect();
        // 다른 파일의 매크로 풀기 등 참조 변경을 배열보다 먼저 저장한다.
        dirty.sort_by_key(|name| {
            self.elements.keys().any(|(file, _)| file == name)
                || self
                    .removals
                    .iter()
                    .any(|((file, _), removal)| file == name && removal.plain)
        });
        for name in dirty {
            let r = self.save_one(&name, &mut backup);
            saved_any |= matches!(r, FileSaveResult::Saved);
            results.push((name, r));
        }
        results.sort_by(|(left, _), (right, _)| left.cmp(right));

        // 원본 백업 파일은 record 시점에 이미 디스크에 있다. 여기서의 실패는 manifest 기록이나
        // 오래된 백업 정리 실패뿐이라 파일별 결과는 바꾸지 않고 따로 알린다.
        let end = if saved_any {
            backup.finish().map(|_| ())
        } else {
            backup.close()
        };
        let backup_error_source = end.err();
        let backup_error = backup_error_source.as_ref().map(|e| {
            format!("백업 기록을 마무리하지 못했습니다: {e}. 파일별 저장 결과는 그대로이고, 백업 폴더에 기록된 원본 사본은 남아 있습니다")
        });

        if saved_any {
            self.rebuild_semantics();
        }
        SaveReport {
            results,
            backup_error,
            backup_error_source,
        }
    }

    /// 파일 하나를 저장한다. 성공하면 그 파일을 다시 로드하고 편집 기록을 지운다.
    fn save_one(&mut self, name: &str, backup: &mut BackupSession) -> FileSaveResult {
        let Some(f) = self.files.get(name) else {
            return not_loaded(name);
        };
        let Ok(doc) = &f.doc else {
            return not_loaded(name);
        };
        let mut edits: Vec<Edit> = self
            .pending
            .iter()
            .filter(|((file, _), _)| file == name)
            .map(|((_, span), p)| Edit {
                path: p.path.clone(),
                span: *span,
                new_text: p.text.clone(),
                extra_removals: Vec::new(),
            })
            .collect();
        let detached: Vec<_> = edits
            .iter()
            .filter(|edit| {
                doc.get(&edit.path)
                    .is_some_and(|node| matches!(node.value, Value::Macro(_)))
            })
            .map(|edit| edit.path.clone())
            .collect();

        let inserted = match self.append_insert_edits(name, doc, &mut edits, false) {
            Ok(paths) => paths,
            Err(error) => return FileSaveResult::VerifyFailed(error),
        };
        let mut removed = Vec::new();
        let mut plain = Vec::new();
        for ((file, path), removal) in &self.removals {
            if file == name {
                if removal.plain {
                    plain.push(&removal.edit);
                } else {
                    edits.push(removal.edit.clone());
                    removed.push(path.clone());
                }
            }
        }
        if !plain.is_empty() {
            // 다른 파일의 매크로 풀기 저장이 실패했으면 참조 대상을 지우지 않는다.
            let semantic = match self.save_semantic(name, doc, &edits) {
                Ok(semantic) => semantic,
                Err(error) => return FileSaveResult::VerifyFailed(error),
            };
            let paths: Vec<_> = plain.iter().map(|edit| edit.path.clone()).collect();
            for path in &paths {
                let at = Location {
                    file: name.to_owned(),
                    path: path.clone(),
                };
                if semantic.subtree_referenced(&at, &paths) {
                    return FileSaveResult::VerifyFailed(VerifyError::UnexpectedChange(
                        path.clone(),
                    ));
                }
            }
            edits.extend(plain.into_iter().cloned());
            removed.extend(paths);
        }
        let elements: Vec<_> = self
            .elements
            .iter()
            .filter(|((file, _), _)| file == name)
            .collect();
        let mut duplicated = Vec::new();
        if !elements.is_empty() {
            // 다른 파일의 저장 실패가 참조를 남겼다면 배열 인덱스를 밀 수 없다.
            let semantic = match self.save_semantic(name, doc, &edits) {
                Ok(semantic) => semantic,
                Err(error) => return FileSaveResult::VerifyFailed(error),
            };
            for ((_, array), (op, edit)) in elements {
                let index = match *op {
                    ElementOp::Remove(index) => {
                        removed.push(edit.path.clone());
                        index
                    }
                    ElementOp::Duplicate(index) => {
                        duplicated.push(edit.path.clone());
                        index
                    }
                };
                if Self::array_referenced(&semantic, name, array, index) {
                    return FileSaveResult::VerifyFailed(VerifyError::UnexpectedChange(
                        edit.path.clone(),
                    ));
                }
                edits.push(edit.clone());
            }
        }
        let allow = VerifyAllow {
            detached: &detached,
            inserted: &inserted,
            appended: &[],
            removed: &removed,
            duplicated: &duplicated,
        };
        let new_doc = match apply_edits(&f.text, &edits)
            .and_then(|src| verify_with(doc, &edits, &allow, &src))
            .and_then(|doc| self.apply_appends(name, doc))
        {
            Ok(v) => v,
            Err(e) => return FileSaveResult::VerifyFailed(e),
        };
        let new_src = new_doc.src.clone();

        let rel = format!("{}/{}", self.profile, name);
        let fingerprint =
            match save_file(&self.root, &rel, &f.fingerprint, new_src.as_bytes(), backup) {
                Ok(fp) => fp,
                Err(e) => {
                    let message = e.to_string();
                    let original_untouched = e.original_untouched();
                    let reason = match e {
                        SaveError::Locked { rel } => SaveFailReason::Locked { rel },
                        SaveError::Io { rel, source, .. } => SaveFailReason::Io {
                            rel,
                            os: source.to_string(),
                        },
                        SaveError::Store(error) => SaveFailReason::Store {
                            source: Arc::new(error),
                        },
                        SaveError::Conflict { .. } => return FileSaveResult::Conflict,
                    };
                    return FileSaveResult::Failed {
                        reason,
                        message,
                        original_untouched,
                    };
                }
            };

        // verify가 돌려준 문서는 방금 쓴 바이트를 다시 파싱한 결과다. fingerprint도 디스크를 다시
        // 읽은 값이 아니라 이 바이트를 기준으로 만든 것이라, 그사이 다른 프로그램이 쓴 변경은
        // 다음 저장에서 Conflict로 드러난다.
        let descriptions = extract(&new_doc);
        self.files.insert(
            name.to_string(),
            LoadedFile {
                name: name.to_string(),
                text: new_src,
                fingerprint,
                doc: Ok(new_doc),
                descriptions,
            },
        );
        self.pending.retain(|(file, _), _| file != name);
        self.inserts.retain(|(file, _), _| file != name);
        self.removals.retain(|(file, _), _| file != name);
        self.elements.retain(|(file, _), _| file != name);
        self.undo.retain(|c| c.file != name);
        self.redo.retain(|c| c.file != name);
        FileSaveResult::Saved
    }

    fn save_semantic(
        &self,
        file: &str,
        doc: &Document,
        edits: &[Edit],
    ) -> Result<Semantic, VerifyError> {
        let before = parse(&apply_edits(&doc.src, edits)?)?;
        let mut workspace = Workspace {
            docs: self
                .files
                .iter()
                .filter_map(|(name, loaded)| {
                    Some((name.clone(), loaded.doc.as_ref().ok()?.clone()))
                })
                .collect(),
        };
        workspace.docs.insert(file.to_owned(), before);
        Ok(workspace.analyze())
    }

    /// 기존 편집을 적용한 문서의 객체 끝에 새 키를 넣고 검증한다.
    pub(crate) fn apply_appends(&self, file: &str, doc: Document) -> Result<Document, VerifyError> {
        let mut edits = Vec::new();
        let appended = self.append_insert_edits(file, &doc, &mut edits, true)?;
        if edits.is_empty() {
            return Ok(doc);
        }
        let src = apply_edits(&doc.src, &edits)?;
        let allow = VerifyAllow {
            appended: &appended,
            ..VerifyAllow::default()
        };
        verify_with(&doc, &edits, &allow, &src)
    }

    /// 객체별로 생성 순서대로 모은 키를 한 삽입으로 묶는다.
    pub(crate) fn append_insert_edits(
        &self,
        name: &str,
        doc: &Document,
        edits: &mut Vec<Edit>,
        append: bool,
    ) -> Result<Vec<NodePath>, VerifyError> {
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for ((file, path), insert) in &self.inserts {
            if file == name && insert.append == append {
                groups
                    .entry(&insert.object)
                    .or_default()
                    .push((path, insert));
            }
        }

        let mut inserted = Vec::new();
        for (object, mut group) in groups {
            group.sort_unstable_by_key(|(_, insert)| insert.seq);
            let first = group[0].0;
            let mismatch = || VerifyError::EditTargetMismatch(first.clone());
            let entries: Vec<_> = group
                .iter()
                .map(|(_, insert)| (insert.key.as_str(), insert.text.as_str()))
                .collect();
            let edit = if append {
                append_members(doc, object, &entries).ok_or_else(mismatch)?
            } else {
                let point = ref_insert_point(doc, object).ok_or_else(mismatch)?;
                Edit {
                    path: first.clone(),
                    span: Span {
                        start: point.offset,
                        end: point.offset,
                    },
                    new_text: insertion_text(&point, &entries),
                    extra_removals: Vec::new(),
                }
            };
            edits.push(edit);
            inserted.extend(group.into_iter().map(|(path, _)| path.clone()));
        }
        Ok(inserted)
    }

    /// 모든 편집과 undo/redo를 버리고 `open`과 같은 방법으로 디스크에서 다시 로드한다.
    /// 읽기에 실패하면 세션은 그대로다.
    pub fn reload_discarding(&mut self) -> Result<(), SessionError> {
        let loaded = Loaded::read(&self.root)?;
        self.replace_with(loaded);
        Ok(())
    }

    /// 저장하지 않은 편집이 있으면 `Dirty`로 거절한다. 사용자 확인은 UI가 먼저 받는다.
    ///
    /// 새 프로필 파일을 먼저 모두 읽어 두고(실패하면 아무것도 쓰지 않는다), 그다음 `xvm.xc`를
    /// 백업 후 바꾼다. 그래서 디스크의 `xvm.xc`와 세션의 프로필이 어긋나지 않는다.
    /// - 교체에 실패했고 `xvm.xc`가 여전히 이전 프로필이면 세션도 이전 프로필 그대로다.
    /// - 교체는 끝났는데 백업 마무리 등이 실패했으면 새 프로필로 바꾸고
    ///   `SwitchedBackupIncomplete`를 돌려준다.
    pub fn switch_profile(&mut self, target: &str) -> Result<(), SessionError> {
        if self.pending_count() != 0 {
            return Err(SessionError::Dirty);
        }
        // 목록에 없는 이름은 파일을 읽기 전에 거절한다.
        if !xvm_store::list_profiles(&self.root)?
            .iter()
            .any(|p| p.name == target)
        {
            return Err(StoreError::UnknownProfile(target.to_string()).into());
        }
        let preloaded = Loaded::read_profile(&self.root, target.to_string())?;
        match xvm_store::switch_profile(&self.root, &self.backups, target) {
            Ok(()) => {
                self.replace_with(preloaded);
                Ok(())
            }
            Err(e) => match read_active_profile(&self.root) {
                Ok(active) if active == target => {
                    self.replace_with(preloaded);
                    Err(SessionError::SwitchedBackupIncomplete(e))
                }
                _ => Err(e.into()),
            },
        }
    }
}

/// pending이 있는 파일은 로드되어 파싱된 파일뿐이므로 실제로는 생기지 않는다.
fn not_loaded(name: &str) -> FileSaveResult {
    FileSaveResult::Failed {
        reason: SaveFailReason::NotLoaded,
        message: format!(
            "해석하지 못한 파일이라 저장할 수 없습니다({name}). 원본 파일은 변경되지 않았습니다"
        ),
        original_untouched: true,
    }
}
