use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::StoreError;

/// 검증된 XVM 루트 폴더. 모든 경로는 이 루트 아래로 제한된다.
#[derive(Debug, Clone)]
pub struct XvmRoot {
    path: PathBuf,
}

/// 상대 경로(`/` 구분) 문법을 검사한다. 위반하면 `OutsideRoot`.
pub(crate) fn validate_rel(rel: &str) -> Result<(), StoreError> {
    let bad = || StoreError::OutsideRoot(rel.to_string());
    if rel.is_empty() || rel.contains('\\') {
        return Err(bad());
    }
    let p = Path::new(rel);
    if p.is_absolute() || rel.starts_with('/') {
        return Err(bad());
    }
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => return Err(bad()),
        }
    }
    Ok(())
}

impl XvmRoot {
    /// 루트를 canonicalize하고 `xvm.xc`가 있는지 확인한다.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let canon = fs::canonicalize(path).map_err(|e| StoreError::io(path, e))?;
        if !canon.join("xvm.xc").is_file() {
            return Err(StoreError::NotXvmRoot(canon));
        }
        Ok(Self { path: canon })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `/` 구분 상대 경로를 루트 아래 실제 경로로 바꾼다.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, StoreError> {
        validate_rel(rel)?;
        let joined = self.path.join(rel);
        // 끊어진 심볼릭 링크/정션은 exists()가 false이므로 symlink_metadata로 따로 막는다.
        let canon = if fs::symlink_metadata(&joined).is_ok() {
            fs::canonicalize(&joined).map_err(|_| StoreError::OutsideRoot(rel.to_string()))?
        } else {
            let (Some(parent), Some(name)) = (joined.parent(), joined.file_name()) else {
                return Err(StoreError::OutsideRoot(rel.to_string()));
            };
            // 부모가 없으면 가장 가까운 존재하는 조상을 기준으로 검사한다.
            let mut anc = parent;
            while fs::symlink_metadata(anc).is_err() {
                match anc.parent() {
                    Some(p) => anc = p,
                    None => return Err(StoreError::OutsideRoot(rel.to_string())),
                }
            }
            let canon_anc =
                fs::canonicalize(anc).map_err(|_| StoreError::OutsideRoot(rel.to_string()))?;
            if !canon_anc.starts_with(&self.path) {
                return Err(StoreError::OutsideRoot(rel.to_string()));
            }
            let rest = parent.strip_prefix(anc).unwrap_or(Path::new(""));
            canon_anc.join(rest).join(name)
        };
        if !canon.starts_with(&self.path) {
            return Err(StoreError::OutsideRoot(rel.to_string()));
        }
        Ok(canon)
    }
}
