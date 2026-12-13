use std::io;
use std::path::PathBuf;

use crate::save::SaveError;

/// 저장소 계층 오류.
#[derive(thiserror::Error, Debug)]
pub enum StoreError {
    #[error("XVM 루트 밖의 경로입니다: {0}")]
    OutsideRoot(String),
    #[error("XVM 루트가 아닙니다(xvm.xc 없음): {0}")]
    NotXvmRoot(PathBuf),
    #[error("입출력 오류 ({path}): {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("JSON 오류 ({path}): {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("xvm.xc의 활성 프로필 매크로가 정확히 1개여야 하는데 {0}개입니다")]
    ActiveMacroCount(usize),
    #[error("존재하지 않는 프로필입니다: {0}")]
    UnknownProfile(String),
    #[error("올바르지 않은 프로필 이름입니다: {0}")]
    InvalidProfileName(String),
    #[error("xvm.xc를 해석할 수 없습니다: {0}")]
    BadBootFile(String),
    #[error("{0}")]
    Save(Box<SaveError>),
    #[error("백업 폴더가 XVM 폴더 안에 있어 사용할 수 없습니다: {0}")]
    BackupInsideRoot(PathBuf),
    #[error("백업 파일이 손상되었습니다: {0}")]
    BackupCorrupt(String),
}

impl StoreError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
