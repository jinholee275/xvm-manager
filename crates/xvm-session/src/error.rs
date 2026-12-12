use xc_core::{EncodeError, Location};
use xvm_store::StoreError;

/// 세션 계층 오류. 편집 오류는 모두 원문과 디스크를 건드리기 전에 난다.
#[derive(thiserror::Error, Debug)]
pub enum SessionError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("해석하지 못한 파일이라 읽기 전용입니다: {0}")]
    ReadOnlyFile(String),
    #[error("이 파일에 없는 경로입니다: {0}")]
    NoSuchPath(Location),
    #[error("직접 편집할 수 없는 값입니다(매크로, 객체/배열, null): {0}")]
    NotEditable(Location),
    #[error("값을 변환할 수 없습니다: {0}")]
    Encode(#[from] EncodeError),
    #[error("저장하지 않은 편집이 있습니다")]
    Dirty,
}
