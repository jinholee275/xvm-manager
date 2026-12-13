use std::io;
use std::path::PathBuf;

use crate::save::SaveError;

/// 프로필 전환 결과가 저장 조건을 만족하지 못한 이유.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchCheckReason {
    #[error("활성 프로필이 목표와 다릅니다")]
    WrongProfile,
    #[error("경로 문자열 밖의 내용이 바뀌었습니다")]
    OutsideChanged,
}

/// xvm.xc를 읽거나 프로필 전환 결과를 확인하지 못한 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootFileProblem {
    NotUtf8,
    Lex(String),
    Macro(String),
    NoString,
    Unclosed,
    NotProfilePath(String),
    SwitchCheck(SwitchCheckReason),
}

impl std::fmt::Display for BootFileProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotUtf8 => f.write_str("UTF-8이 아닙니다"),
            Self::Lex(detail) | Self::Macro(detail) => f.write_str(detail),
            Self::NoString => f.write_str("매크로에 문자열이 없습니다"),
            Self::Unclosed => f.write_str("문자열이 닫히지 않았습니다"),
            Self::NotProfilePath(path) => write!(f, "프로필 경로가 아닙니다: {path}"),
            Self::SwitchCheck(why) => write!(f, "프로필 전환 결과를 확인하지 못했습니다: {why}"),
        }
    }
}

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
    BadBootFile(BootFileProblem),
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
