use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

#[allow(dead_code, reason = "saving.rs에서만 쓴다")]
pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for ent in fs::read_dir(from).unwrap() {
        let ent = ent.unwrap();
        let dest = to.join(ent.file_name());
        if ent.file_type().unwrap().is_dir() {
            copy_dir(&ent.path(), &dest);
        } else {
            fs::copy(ent.path(), dest).unwrap();
        }
    }
}

/// fixture XVM 폴더를 임시 디렉터리로 복사해 그 경로를 돌려준다.
pub fn temp_xvm() -> (TempDir, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/xvm");
    let tmp = TempDir::new().unwrap();
    let dst = tmp.path().join("xvm");
    copy_dir(&src, &dst);
    (tmp, dst)
}
