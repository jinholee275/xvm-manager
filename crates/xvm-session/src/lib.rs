//! UI와 무관한 앱 상태. 프로필을 로드하고, 편집을 원문과 따로 보관하며, undo/redo·검색·diff와
//! 저장·프로필 전환을 제공한다.
//!
//! 원문은 저장 전까지 바꾸지 않는다. 편집은 span 기준 맵이고 서로 겹치지 않으므로
//! span 재조정이 필요 없다.

mod error;
mod restore;
mod save;
mod session;

pub use error::SessionError;
pub use restore::{RestoreCandidate, RestoreReport, RestoreState};
pub use save::{FileSaveResult, SaveFailReason, SaveReport};
pub use session::{FileDiff, LoadedFile, Session, ValueChange};
