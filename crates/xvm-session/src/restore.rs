//! 백업 복원 후보를 조사하고, 미리보기 때 읽은 지문을 기준으로 복원한다.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use xvm_store::{
    BackupInfo, BackupKind, BackupSession, Fingerprint, SaveError, StoreError, active_profile,
    list_profiles, read_with_fingerprint, save_file,
};

use crate::{FileSaveResult, SaveFailReason, Session, SessionError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreState {
    Changed,
    Same,
    Missing,
    Corrupt,
    Unsupported,
    OtherRoot,
    ProfileBlocked(String),
}

#[derive(Debug, Clone)]
pub struct RestoreCandidate {
    pub rel: String,
    pub state: RestoreState,
    pub backup_bytes: Option<Vec<u8>>,
    pub current_bytes: Option<Vec<u8>>,
    /// 미리보기 때 읽은 지문.
    pub current_fp: Option<Fingerprint>,
    /// 루트의 xvm.xc가 다른 프로필을 가리키면 그 이름.
    pub profile_change: Option<String>,
}

impl RestoreCandidate {
    pub fn selectable(&self) -> bool {
        self.state == RestoreState::Changed
    }
}

#[derive(Debug)]
pub struct RestoreReport {
    pub results: Vec<(String, FileSaveResult)>,
    pub backup_error_source: Option<StoreError>,
    pub reloaded: Result<(), SessionError>,
}

impl Session {
    pub fn backup_list(&self) -> Result<Vec<BackupInfo>, SessionError> {
        Ok(self.backups.list()?)
    }

    pub fn restore_candidates(&self, info: &BackupInfo) -> Vec<RestoreCandidate> {
        let same_root = self.backup_root_matches(info);
        info.entries
            .iter()
            .map(|entry| self.restore_candidate(info, &entry.rel, same_root))
            .collect()
    }

    fn backup_root_matches(&self, info: &BackupInfo) -> bool {
        info.root
            .as_deref()
            .and_then(|root| fs::canonicalize(root).ok())
            .is_some_and(|root| {
                root.to_string_lossy().to_lowercase()
                    == self.root.path().to_string_lossy().to_lowercase()
            })
    }

    fn restore_candidate(&self, info: &BackupInfo, rel: &str, same_root: bool) -> RestoreCandidate {
        let mut candidate = RestoreCandidate {
            rel: rel.to_string(),
            state: RestoreState::OtherRoot,
            backup_bytes: None,
            current_bytes: None,
            current_fp: None,
            profile_change: None,
        };
        if !same_root {
            return candidate;
        }
        if !is_xc(Path::new(rel)) {
            candidate.state = RestoreState::Unsupported;
            return candidate;
        }
        let Ok(backup) = self.backups.read_entry(info, rel) else {
            candidate.state = RestoreState::Corrupt;
            return candidate;
        };
        candidate.state = self.inspect_restore_target(rel, &backup, &mut candidate);
        candidate.backup_bytes = Some(backup);
        candidate
    }

    fn inspect_restore_target(
        &self,
        rel: &str,
        backup: &[u8],
        candidate: &mut RestoreCandidate,
    ) -> RestoreState {
        let Ok(path) = self.root.resolve(rel) else {
            return RestoreState::Corrupt;
        };
        if !is_xc(&path) {
            return RestoreState::Unsupported;
        }
        let (current, fp) = match read_with_fingerprint(&self.root, rel) {
            Ok(read) => read,
            Err(StoreError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => {
                return RestoreState::Missing;
            }
            Err(_) => return RestoreState::Corrupt,
        };
        let same = current == backup;
        candidate.current_bytes = Some(current);
        candidate.current_fp = Some(fp);
        if self.is_boot_file(rel, &path) {
            match self.backup_profile(backup) {
                Ok(target) if target != self.profile => candidate.profile_change = Some(target),
                Ok(_) => {}
                Err(StoreError::UnknownProfile(name)) => {
                    return RestoreState::ProfileBlocked(format!("Profile is unavailable: {name}"));
                }
                Err(_) => {
                    return RestoreState::ProfileBlocked(
                        "Cannot validate the backup profile".into(),
                    );
                }
            }
        }
        if same {
            RestoreState::Same
        } else {
            RestoreState::Changed
        }
    }

    fn is_boot_file(&self, rel: &str, resolved: &Path) -> bool {
        rel.eq_ignore_ascii_case("xvm.xc")
            || (resolved.parent() == Some(self.root.path())
                && resolved
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("xvm.xc")))
    }

    fn backup_profile(&self, bytes: &[u8]) -> Result<String, StoreError> {
        let text =
            std::str::from_utf8(bytes).map_err(|_| StoreError::BackupCorrupt("xvm.xc".into()))?;
        let target = active_profile(text)?;
        if list_profiles(&self.root)?.iter().any(|p| p.name == target) {
            Ok(target)
        } else {
            Err(StoreError::UnknownProfile(target))
        }
    }

    /// 선택한 파일마다 미리보기의 지문으로 저장하고, 공유 백업 세션을 닫은 뒤 다시 불러온다.
    pub fn restore(
        &mut self,
        info: &BackupInfo,
        picks: &[RestoreCandidate],
    ) -> Result<RestoreReport, SessionError> {
        if !self.pending.is_empty() {
            return Err(SessionError::Dirty);
        }
        let picks: Vec<_> = picks.iter().filter(|pick| pick.selectable()).collect();
        let mut results = Vec::with_capacity(picks.len());
        let mut backup_error_source = None;
        if !picks.is_empty() {
            let kind = BackupKind::Restore {
                source: info.name.clone(),
            };
            let backup = if self.backup_root_matches(info) {
                self.backups.begin_with_kind(&self.root, kind)
            } else {
                Err(StoreError::BackupCorrupt(info.name.clone()))
            };
            match backup {
                Ok(mut backup) => {
                    for pick in picks {
                        let result = match self.restore_one(info, pick, &mut backup) {
                            Ok(()) => FileSaveResult::Saved,
                            Err(error) => save_failure(error),
                        };
                        results.push((pick.rel.clone(), result));
                    }
                    backup_error_source = backup.close().err();
                }
                Err(error) => {
                    let message = format!(
                        "백업을 시작하지 못해 저장하지 않았습니다: {error}. 원본 파일은 변경되지 않았습니다"
                    );
                    let source = Arc::new(error);
                    results.extend(picks.into_iter().map(|pick| {
                        (
                            pick.rel.clone(),
                            FileSaveResult::Failed {
                                reason: SaveFailReason::Store {
                                    source: Arc::clone(&source),
                                },
                                message: message.clone(),
                                original_untouched: true,
                            },
                        )
                    }));
                }
            }
        }
        Ok(RestoreReport {
            results,
            backup_error_source,
            reloaded: self.reload_discarding(),
        })
    }

    fn restore_one(
        &self,
        info: &BackupInfo,
        pick: &RestoreCandidate,
        backup: &mut BackupSession,
    ) -> Result<(), SaveError> {
        let rel = &pick.rel;
        let invalid = || SaveError::Store(StoreError::BackupCorrupt(rel.clone()));
        let expected = pick.current_fp.as_ref().ok_or_else(invalid)?;
        let path = self.root.resolve(rel).map_err(SaveError::Store)?;
        if !is_xc(Path::new(rel)) || !is_xc(&path) {
            return Err(invalid());
        }
        let bytes = self
            .backups
            .read_entry(info, rel)
            .map_err(SaveError::Store)?;
        if pick.backup_bytes.as_deref() != Some(bytes.as_slice()) {
            return Err(invalid());
        }
        // 미리보기 뒤에 프로필 폴더가 사라졌으면 부트 파일은 쓰지 않는다.
        if self.is_boot_file(rel, &path) {
            self.backup_profile(&bytes).map_err(SaveError::Store)?;
        }
        save_file(&self.root, rel, expected, &bytes, backup).map(|_| ())
    }
}

fn is_xc(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xc"))
}

fn save_failure(error: SaveError) -> FileSaveResult {
    let message = error.to_string();
    let original_untouched = error.original_untouched();
    let reason = match error {
        SaveError::Conflict { .. } => return FileSaveResult::Conflict,
        SaveError::Locked { rel } => SaveFailReason::Locked { rel },
        SaveError::Io { rel, source, .. } => SaveFailReason::Io {
            rel,
            os: source.to_string(),
        },
        SaveError::Store(error) => SaveFailReason::Store {
            source: Arc::new(error),
        },
    };
    FileSaveResult::Failed {
        reason,
        message,
        original_untouched,
    }
}
