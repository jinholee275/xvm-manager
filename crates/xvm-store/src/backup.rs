use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::StoreError;
use crate::root::{XvmRoot, validate_rel};

const KEEP: usize = 50;

/// 백업을 만든 작업. 최초 스냅샷은 폴더 이름으로 구분한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupKind {
    Initial,
    Save,
    Restore { source: String },
}

/// manifest가 기록한 파일 경로와 체크섬.
#[derive(Debug, Clone)]
pub struct BackupEntry {
    pub rel: String,
    pub sha256: String,
}

/// 백업 목록의 한 항목. manifest가 손상된 경우에도 폴더 이름과 오류를 제공한다.
#[derive(Debug, Clone)]
pub struct BackupInfo {
    pub name: String,
    pub kind: BackupKind,
    pub created: Option<String>,
    pub root: Option<String>,
    pub entries: Vec<BackupEntry>,
    pub error: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    path: String,
    sha256: String,
}

#[derive(Deserialize, Serialize)]
struct Manifest {
    created: String,
    root: String,
    entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn write_manifest(
    dir: &Path,
    root: &str,
    entries: Vec<Entry>,
    kind: BackupKind,
) -> Result<(), StoreError> {
    let (kind, source) = match kind {
        BackupKind::Restore { source } => (Some("restore".to_string()), Some(source)),
        BackupKind::Initial | BackupKind::Save => (None, None),
    };
    let manifest = Manifest {
        created: chrono::Local::now().to_rfc3339(),
        root: root.to_string(),
        entries,
        kind,
        source,
    };
    let path = dir.join("manifest.json");
    let json = serde_json::to_string_pretty(&manifest).map_err(|source| StoreError::Json {
        path: path.clone(),
        source,
    })?;
    fs::write(&path, json).map_err(|e| StoreError::io(path, e))
}

/// `YYYYMMDD-HHMMSS-mmm` 또는 `YYYYMMDD-HHMMSS-mmm-N` 형태인지 검사한다.
fn is_timestamp_dir(name: &str) -> bool {
    let mut parts = name.split('-');
    let digits = |s: Option<&str>, n: usize| {
        s.is_some_and(|s| s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
    };
    if !(digits(parts.next(), 8) && digits(parts.next(), 6) && digits(parts.next(), 3)) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(s) => !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && parts.next().is_none(),
    }
}

/// 백업 폴더나 항목의 링크가 정해진 상위 폴더 밖으로 이어지는지 검사한다.
fn canonical_inside(base: &Path, path: &Path) -> Result<PathBuf, StoreError> {
    let canonical = fs::canonicalize(path).map_err(|e| StoreError::io(path, e))?;
    if canonical == base || !canonical.starts_with(base) {
        return Err(StoreError::OutsideRoot(path.to_string_lossy().into_owned()));
    }
    Ok(canonical)
}

/// 이름이 가리키는 백업 폴더가 다른 폴더로 연결되면 거절한다.
fn backup_dir(base: &Path, name: &str) -> Result<PathBuf, StoreError> {
    let path = base.join(name);
    let canonical = fs::canonicalize(&path).map_err(|e| StoreError::io(&path, e))?;
    if canonical != path {
        return Err(StoreError::OutsideRoot(name.to_string()));
    }
    Ok(canonical)
}

fn read_manifest(base: &Path, name: &str) -> Result<Manifest, StoreError> {
    let dir = backup_dir(base, name)?;
    let path = canonical_inside(&dir, &dir.join("manifest.json"))?;
    let bytes = fs::read(&path).map_err(|e| StoreError::io(&path, e))?;
    serde_json::from_slice(&bytes).map_err(|source| StoreError::Json { path, source })
}

impl BackupInfo {
    fn from_dir(base: &Path, name: String) -> Self {
        let mut info = Self {
            kind: if name == "initial" {
                BackupKind::Initial
            } else {
                BackupKind::Save
            },
            name,
            created: None,
            root: None,
            entries: Vec::new(),
            error: None,
        };
        let manifest = match read_manifest(base, &info.name) {
            Ok(manifest) => manifest,
            Err(error) => {
                info.error = Some(format!("{error:?}"));
                return info;
            }
        };
        match (manifest.kind.as_deref(), manifest.source) {
            (None | Some("save"), _) => {}
            (Some("restore"), Some(source)) if info.kind == BackupKind::Save => {
                info.kind = BackupKind::Restore { source };
            }
            (Some(kind), _) => {
                info.error = Some(format!("Invalid backup kind or source: {kind}"));
                return info;
            }
        }
        info.created = Some(manifest.created);
        info.root = Some(manifest.root);
        info.entries = manifest
            .entries
            .into_iter()
            .map(|entry| BackupEntry {
                rel: entry.path,
                sha256: entry.sha256,
            })
            .collect();
        info
    }
}

/// `base/stem`, 이미 있으면 `stem-1`, `stem-2`, ... 를 만들어 돌려준다.
fn unique_dir(base: &Path, stem: &str) -> Result<PathBuf, StoreError> {
    let mut n = 0u32;
    loop {
        let name = if n == 0 {
            stem.to_string()
        } else {
            format!("{stem}-{n}")
        };
        let dir = base.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(StoreError::io(dir, e)),
        }
    }
}

/// 백업 폴더 모음(`initial`과 타임스탬프 폴더들).
#[derive(Debug, Clone)]
pub struct BackupStore {
    dir: PathBuf,
}

impl BackupStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// 최신 타임스탬프 폴더부터 읽고, 최초 스냅샷은 맨 끝에 둔다.
    pub fn list(&self) -> Result<Vec<BackupInfo>, StoreError> {
        let dirs = match fs::read_dir(&self.dir) {
            Ok(dirs) => dirs,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StoreError::io(&self.dir, e)),
        };
        let base = fs::canonicalize(&self.dir).map_err(|e| StoreError::io(&self.dir, e))?;
        let mut names = Vec::new();
        for entry in dirs {
            let entry = entry.map_err(|e| StoreError::io(&self.dir, e))?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if (name == "initial" || is_timestamp_dir(&name))
                && !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                names.push(name);
            }
        }
        names.sort_unstable_by(|a, b| (a == "initial").cmp(&(b == "initial")).then(b.cmp(a)));
        Ok(names
            .into_iter()
            .map(|name| BackupInfo::from_dir(&base, name))
            .collect())
    }

    /// manifest의 체크섬과 일치하는 백업 바이트만 돌려준다.
    pub fn read_entry(&self, info: &BackupInfo, rel: &str) -> Result<Vec<u8>, StoreError> {
        validate_rel(rel)?;
        if info.name != "initial" && !is_timestamp_dir(&info.name) {
            return Err(StoreError::OutsideRoot(info.name.clone()));
        }
        let entry = info
            .entries
            .iter()
            .find(|entry| entry.rel == rel)
            .ok_or_else(|| StoreError::BackupCorrupt(rel.to_string()))?;
        let base = fs::canonicalize(&self.dir).map_err(|e| StoreError::io(&self.dir, e))?;
        let dir = backup_dir(&base, &info.name)?;
        let path = canonical_inside(&dir, &dir.join(rel))?;
        let bytes = fs::read(&path).map_err(|e| StoreError::io(path, e))?;
        if sha256_hex(&bytes) != entry.sha256 {
            return Err(StoreError::BackupCorrupt(rel.to_string()));
        }
        Ok(bytes)
    }

    /// 백업 폴더가 XVM 루트(루트 자신 포함) 안에 있으면 `BackupInsideRoot`다.
    /// 백업을 루트 안에 두면 스냅샷이 자기 자신을 복사하고, 게임이 백업 `.xc`까지 읽을 수 있다.
    /// 정규화한 경로끼리 비교하며, 폴더가 아직 없으면 존재하는 가장 가까운 상위 폴더로 판단한다.
    fn check_outside(&self, root: &XvmRoot) -> Result<(), StoreError> {
        let dir = std::path::absolute(&self.dir).map_err(|e| StoreError::io(&self.dir, e))?;
        let mut anc = dir.as_path();
        while fs::symlink_metadata(anc).is_err() {
            match anc.parent() {
                Some(p) => anc = p,
                None => break,
            }
        }
        let canon_anc = fs::canonicalize(anc).map_err(|e| StoreError::io(anc, e))?;
        // 존재하지 않는 나머지 부분은 어휘적으로 붙인다(`..`은 한 단계 올라간다).
        let rest = dir.strip_prefix(anc).unwrap_or(Path::new(""));
        let mut full = canon_anc;
        for c in rest.components() {
            match c {
                Component::ParentDir => {
                    full.pop();
                }
                Component::Normal(n) => full.push(n),
                _ => {}
            }
        }
        if full.starts_with(root.path()) {
            return Err(StoreError::BackupInsideRoot(self.dir.clone()));
        }
        Ok(())
    }

    /// `initial/`이 없으면 루트의 모든 `.xc`를 복사해 만든다. 새로 만들었으면 true.
    pub fn ensure_initial_snapshot(&self, root: &XvmRoot) -> Result<bool, StoreError> {
        self.check_outside(root)?;
        let initial = self.dir.join("initial");
        if initial.exists() {
            return Ok(false);
        }
        // 중간 실패 시 반쯤 만들어진 initial이 남지 않도록 임시 폴더에 만든 뒤 옮긴다.
        let tmp = self.dir.join("initial.tmp");
        if tmp.exists() {
            fs::remove_dir_all(&tmp).map_err(|e| StoreError::io(&tmp, e))?;
        }
        fs::create_dir_all(&tmp).map_err(|e| StoreError::io(&tmp, e))?;
        let mut entries = Vec::new();
        copy_xc(root.path(), root.path(), &tmp, &mut entries)?;
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        write_manifest(
            &tmp,
            &root.path().to_string_lossy(),
            entries,
            BackupKind::Initial,
        )?;
        fs::rename(&tmp, &initial).map_err(|e| StoreError::io(&initial, e))?;
        Ok(true)
    }

    /// 새 타임스탬프 백업 세션을 시작한다. 폴더 이름은 UTC 시각이라 시간대나 서머타임이
    /// 바뀌어도 이름순이 곧 시간순이다(`prune`이 이 순서에 기댄다).
    pub fn begin(&self, root: &XvmRoot) -> Result<BackupSession, StoreError> {
        self.begin_with_kind(root, BackupKind::Save)
    }

    /// 타임스탬프 백업을 시작한다. 복원 백업에는 원본 백업 이름을 기록한다.
    /// `Initial`은 `Save`로 기록된다.
    pub fn begin_with_kind(
        &self,
        root: &XvmRoot,
        kind: BackupKind,
    ) -> Result<BackupSession, StoreError> {
        self.check_outside(root)?;
        fs::create_dir_all(&self.dir).map_err(|e| StoreError::io(&self.dir, e))?;
        let stem = chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string();
        let dir = unique_dir(&self.dir, &stem)?;
        Ok(BackupSession {
            store: self.clone(),
            dir,
            root: root.path().to_string_lossy().into_owned(),
            entries: Vec::new(),
            kind,
        })
    }

    /// `initial`을 뺀 타임스탬프 폴더 중 이름순으로 최근 `keep`개만 남긴다.
    pub fn prune(&self, keep: usize) -> Result<(), StoreError> {
        self.prune_excluding(keep, None)
    }

    /// `prune`과 같지만 `protect` 폴더는 어떤 경우에도 지우지 않는다.
    fn prune_excluding(&self, keep: usize, protect: Option<&Path>) -> Result<(), StoreError> {
        let rd = fs::read_dir(&self.dir).map_err(|e| StoreError::io(&self.dir, e))?;
        let mut names = Vec::new();
        for ent in rd {
            let ent = ent.map_err(|e| StoreError::io(&self.dir, e))?;
            let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if let Some(name) = ent.file_name().to_str()
                && is_dir
                && is_timestamp_dir(name)
            {
                names.push(name.to_string());
            }
        }
        names.sort();
        let remove = names.len().saturating_sub(keep);
        for name in &names[..remove] {
            let p = self.dir.join(name);
            if protect == Some(p.as_path()) {
                continue;
            }
            fs::remove_dir_all(&p).map_err(|e| StoreError::io(p, e))?;
        }
        Ok(())
    }
}

fn copy_xc(
    base: &Path,
    dir: &Path,
    dest: &Path,
    entries: &mut Vec<Entry>,
) -> Result<(), StoreError> {
    let rd = fs::read_dir(dir).map_err(|e| StoreError::io(dir, e))?;
    for ent in rd {
        let ent = ent.map_err(|e| StoreError::io(dir, e))?;
        let path = ent.path();
        let ft = ent.file_type().map_err(|e| StoreError::io(&path, e))?;
        if ft.is_dir() {
            if ent.file_name() == "py_macro" {
                continue;
            }
            copy_xc(base, &path, dest, entries)?;
        } else if ft.is_file() && path.extension().is_some_and(|x| x == "xc") {
            let Ok(rel) = path.strip_prefix(base) else {
                continue;
            };
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let target = dest.join(rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
            }
            fs::copy(&path, &target).map_err(|e| StoreError::io(&path, e))?;
            let bytes = fs::read(&target).map_err(|e| StoreError::io(&target, e))?;
            entries.push(Entry {
                path: rel_str,
                sha256: sha256_hex(&bytes),
            });
        }
    }
    Ok(())
}

/// 파일을 만들거나 비우고 `bytes`를 쓴 뒤 `sync_all`로 디스크에 내린다.
fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// 한 번의 저장에 대한 백업 세션.
#[derive(Debug)]
pub struct BackupSession {
    store: BackupStore,
    dir: PathBuf,
    root: String,
    entries: Vec<(String, String)>,
    kind: BackupKind,
}

impl BackupSession {
    /// `rel` 파일의 기존 내용을 백업에 기록한다. 같은 `rel`이면 덮어쓴다.
    ///
    /// 내구성 보장: 이 함수가 `Ok`를 돌려주기 전에 백업 파일의 내용은 `sync_all`로 디스크에
    /// 내려간다. 파일 디렉터리 항목(이름)의 내구성은 따로 fsync하지 않고 NTFS 메타데이터
    /// 저널링에 기댄다.
    /// `save_file`은 이 보장에 기대어 원본을 교체하고 `.xvm-old`를 지운다. 이 보장이 없으면
    /// 저장 직후 전원이 꺼졌을 때 원본이 어디에도 남지 않을 수 있다.
    pub fn record(&mut self, rel: &str, bytes: &[u8]) -> Result<(), StoreError> {
        validate_rel(rel)?;
        let target = self.dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| StoreError::io(parent, e))?;
        }
        write_durable(&target, bytes).map_err(|e| StoreError::io(target, e))?;
        let hash = sha256_hex(bytes);
        match self.entries.iter_mut().find(|(p, _)| p == rel) {
            Some(e) => e.1 = hash,
            None => self.entries.push((rel.to_string(), hash)),
        }
        Ok(())
    }

    /// manifest를 쓰고 오래된 백업을 정리한 뒤 세션 폴더를 돌려준다.
    pub fn finish(self) -> Result<PathBuf, StoreError> {
        let entries = self
            .entries
            .into_iter()
            .map(|(path, sha256)| Entry { path, sha256 })
            .collect();
        write_manifest(&self.dir, &self.root, entries, self.kind)?;
        self.store.prune_excluding(KEEP, Some(&self.dir))?;
        Ok(self.dir)
    }

    /// 저장을 끝내지 못하고 세션을 닫는다. 기록된 항목이 없으면 세션 폴더를 지우고,
    /// 있으면 `finish`로 manifest를 써서 원본 백업을 남긴다.
    pub fn close(self) -> Result<(), StoreError> {
        if self.entries.is_empty() {
            return fs::remove_dir_all(&self.dir).map_err(|e| StoreError::io(&self.dir, e));
        }
        self.finish().map(|_| ())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn unique_dir_appends_suffix_on_collision() {
        let t = tempfile::TempDir::new().unwrap();
        fs::create_dir(t.path().join("s")).unwrap();
        fs::create_dir(t.path().join("s-1")).unwrap();
        let d = unique_dir(t.path(), "s").unwrap();
        assert_eq!(d, t.path().join("s-2"));
        assert!(d.is_dir());
    }

    #[test]
    fn record_rewrites_same_rel_with_exact_bytes() {
        let t = tempfile::TempDir::new().unwrap();
        let mut s = BackupSession {
            store: BackupStore::new(t.path().to_path_buf()),
            dir: t.path().join("session"),
            root: String::new(),
            entries: Vec::new(),
            kind: BackupKind::Save,
        };
        s.record("default/a.xc", b"first, longer content").unwrap();
        assert_eq!(
            fs::read(t.path().join("session/default/a.xc")).unwrap(),
            b"first, longer content"
        );
        // 더 짧은 내용으로 다시 기록하면 앞 내용이 남지 않아야 한다.
        s.record("default/a.xc", b"second").unwrap();
        assert_eq!(
            fs::read(t.path().join("session/default/a.xc")).unwrap(),
            b"second"
        );
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[0].1, sha256_hex(b"second"));
    }
}
