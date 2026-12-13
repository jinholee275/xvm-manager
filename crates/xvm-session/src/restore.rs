//! 백업 복원 후보를 조사하고, 미리보기 때 읽은 지문을 기준으로 복원한다.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use xvm_store::{
    BackupInfo, BackupKind, Fingerprint, SaveError, StoreError, active_profile, list_profiles,
    read_with_fingerprint, save_file,
};

use crate::session::Loaded;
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
    Unreadable,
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

    /// 백업이 현재 세션의 XVM 루트에서 만들어졌는지 확인한다.
    pub fn backup_root_matches(&self, info: &BackupInfo) -> bool {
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
            return RestoreState::Unreadable;
        };
        if !is_xc(&path) {
            return RestoreState::Unsupported;
        }
        let (current, fp) = match read_with_fingerprint(&self.root, rel) {
            Ok(read) => read,
            Err(StoreError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => {
                return RestoreState::Missing;
            }
            Err(_) => return RestoreState::Unreadable,
        };
        let same = current == backup;
        candidate.current_bytes = Some(current);
        candidate.current_fp = Some(fp);
        if self.is_boot_file(rel, &path) {
            match backup_profile(backup)
                .map_err(SessionError::from)
                .and_then(|target| {
                    self.check_backup_profile(&target)?;
                    Ok(target)
                }) {
                Ok(target) if target != self.profile => candidate.profile_change = Some(target),
                Ok(_) => {}
                Err(SessionError::Store(StoreError::UnknownProfile(name))) => {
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

    fn check_backup_profile(&self, target: &str) -> Result<(), SessionError> {
        if !list_profiles(&self.root)?.iter().any(|p| p.name == target) {
            return Err(StoreError::UnknownProfile(target.to_owned()).into());
        }
        if target != self.profile {
            Loaded::read_profile(&self.root, target.to_owned())?;
        }
        Ok(())
    }

    /// 선택한 파일마다 미리보기의 지문으로 저장하고, 공유 백업 세션을 닫은 뒤 다시 불러온다.
    pub fn restore(
        &mut self,
        info: &BackupInfo,
        picks: &[RestoreCandidate],
    ) -> Result<RestoreReport, SessionError> {
        if self.pending_count() != 0 {
            return Err(SessionError::Dirty);
        }
        let mut results = Vec::with_capacity(picks.len());
        let mut seen = BTreeSet::new();
        let mut backup = None;
        let same_root = self.backup_root_matches(info);
        for pick in picks.iter().filter(|pick| seen.insert(pick.rel.as_str())) {
            let result = match self.prepare_restore(info, pick, same_root) {
                Err(failure) => failure,
                Ok((expected, bytes)) => {
                    let backup = backup.get_or_insert_with(|| {
                        let kind = BackupKind::Restore {
                            source: info.name.clone(),
                        };
                        self.backups
                            .begin_with_kind(&self.root, kind)
                            .map_err(Arc::new)
                    });
                    match backup {
                        Ok(backup) => {
                            match save_file(&self.root, &pick.rel, expected, &bytes, backup) {
                                Ok(_) => FileSaveResult::Saved,
                                Err(error) => save_failure(error),
                            }
                        }
                        Err(source) => FileSaveResult::Failed {
                            reason: SaveFailReason::Store {
                                source: Arc::clone(source),
                            },
                            message: format!(
                                "백업을 시작하지 못해 저장하지 않았습니다: {source}. 원본 파일은 변경되지 않았습니다"
                            ),
                            original_untouched: true,
                        },
                    }
                }
            };
            results.push((pick.rel.clone(), result));
        }
        let backup_error_source = backup.and_then(Result::ok).and_then(|b| b.close().err());
        Ok(RestoreReport {
            results,
            backup_error_source,
            reloaded: self.reload_discarding(),
        })
    }

    fn prepare_restore<'a>(
        &self,
        info: &BackupInfo,
        pick: &'a RestoreCandidate,
        same_root: bool,
    ) -> Result<(&'a Fingerprint, Vec<u8>), FileSaveResult> {
        let rel = &pick.rel;
        if !same_root {
            let root = info.root.as_ref().unwrap_or(&info.name);
            return Err(store_failure(StoreError::OutsideRoot(root.clone())));
        }
        let invalid = || FileSaveResult::Failed {
            reason: SaveFailReason::NotRestorable { rel: rel.clone() },
            message: format!("복원할 수 없는 파일입니다({rel}). 원본 파일은 변경되지 않았습니다"),
            original_untouched: true,
        };
        if !pick.selectable() {
            return Err(invalid());
        }
        let expected = pick.current_fp.as_ref().ok_or_else(invalid)?;
        let current = pick.current_bytes.as_deref().ok_or_else(invalid)?;
        let path = self.root.resolve(rel).map_err(store_failure)?;
        if !is_xc(Path::new(rel)) || !is_xc(&path) {
            return Err(invalid());
        }
        let bytes = self.backups.read_entry(info, rel).map_err(store_failure)?;
        if pick.backup_bytes.as_deref() != Some(bytes.as_slice()) {
            return Err(store_failure(StoreError::BackupCorrupt(rel.clone())));
        }
        if current == bytes {
            return Err(invalid());
        }
        // 미리보기 이후에도 전환 대상 프로필을 열 수 있는지 쓰기 전에 확인한다.
        if self.is_boot_file(rel, &path) {
            let profile = backup_profile(&bytes).map_err(store_failure)?;
            self.check_backup_profile(&profile)
                .map_err(|error| match error {
                    SessionError::Store(StoreError::UnknownProfile(profile)) => FileSaveResult::Failed {
                        message: format!("프로필을 열 수 없습니다({profile}). 원본 파일은 변경되지 않았습니다"),
                        reason: SaveFailReason::ProfileUnavailable { profile },
                        original_untouched: true,
                    },
                    SessionError::Store(source) => store_failure(source),
                    _ => invalid(),
                })?;
        }
        Ok((expected, bytes))
    }
}

fn backup_profile(bytes: &[u8]) -> Result<String, StoreError> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| StoreError::BackupCorrupt("xvm.xc".into()))?;
    active_profile(text)
}

fn is_xc(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xc"))
}

fn store_failure(error: StoreError) -> FileSaveResult {
    save_failure(SaveError::Store(error))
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
