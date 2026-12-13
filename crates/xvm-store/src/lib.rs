//! XVM 폴더에 실제로 접근하는 유일한 계층. 루트 밖 경로를 거절하고 저장 전에 백업한다.

mod backup;
mod error;
mod profile;
mod root;
mod save;

pub use backup::{BackupEntry, BackupInfo, BackupKind, BackupSession, BackupStore};
pub use error::{BootFileProblem, StoreError, SwitchCheckReason};
pub use profile::{ProfileInfo, active_profile, list_profiles, plan_switch, switch_profile};
pub use root::XvmRoot;
pub use save::{Fingerprint, SaveError, read_with_fingerprint, save_file};
