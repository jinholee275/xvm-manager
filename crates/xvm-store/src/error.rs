use std::io;
use std::path::PathBuf;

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
}

impl StoreError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
