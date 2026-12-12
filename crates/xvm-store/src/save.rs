//! 충돌 감지와 원자적 저장. 실제 사용자 설정 파일을 덮어쓰는 유일한 경로다.
//!
//! 원본이 사라지거나 반쯤 쓰인 상태로 남지 않도록, 새 내용은 같은 폴더의 임시 파일에
//! 끝까지 쓰고 디스크에 내린 뒤 `ReplaceFileW`로 한 번에 바꾼다.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::backup::BackupSession;
use crate::error::StoreError;
use crate::root::XvmRoot;

/// 공유/잠금 위반 등 일시적인 실패를 다시 시도하는 횟수와 간격.
const RETRIES: u32 = 5;
const RETRY_DELAY: Duration = Duration::from_millis(100);

const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;
/// 원본을 지우지 못했다. 원본과 교체 파일 모두 그대로다.
const ERROR_UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
/// 교체 파일의 이름을 바꾸지 못했다. 백업 이름을 줬으면 두 파일 모두 이름이 그대로다.
const ERROR_UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
/// 원본은 백업 이름으로 옮겨졌고 교체 파일은 이름이 그대로다. 대상 경로가 비어 있다.
const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: i32 = 1177;

const TMP_SUFFIX: &str = ".xvm-tmp";
const OLD_SUFFIX: &str = ".xvm-old";

/// 로드 시점의 파일 상태. 저장 직전에 다시 계산해 비교한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub sha256: [u8; 32],
    pub len: u64,
    pub mtime: SystemTime,
}

impl Fingerprint {
    fn of(bytes: &[u8], mtime: SystemTime) -> Self {
        Self {
            sha256: Sha256::digest(bytes).into(),
            len: bytes.len() as u64,
            mtime,
        }
    }
}

/// 저장 실패. 모든 변형은 원본이 그대로인지(`original_untouched`) 알려 준다.
#[derive(thiserror::Error, Debug)]
pub enum SaveError {
    #[error("다른 프로그램이 파일을 바꿨습니다({rel}). 원본 파일은 변경되지 않았습니다")]
    Conflict { rel: String },
    #[error(
        "다른 프로그램이 파일을 사용 중이라 저장하지 못했습니다({rel}). 원본 파일은 변경되지 않았습니다"
    )]
    Locked { rel: String },
    #[error("{0}. 원본 파일은 변경되지 않았습니다")]
    Store(#[source] StoreError),
    #[error("{}", io_message(.rel, .source, *.original_untouched))]
    Io {
        rel: String,
        source: io::Error,
        original_untouched: bool,
    },
}

fn io_message(rel: &str, source: &io::Error, original_untouched: bool) -> String {
    if original_untouched {
        format!(
            "저장 중 입출력 오류가 발생했습니다({rel}): {source}. 원본 파일은 변경되지 않았습니다"
        )
    } else {
        format!(
            "저장 중 입출력 오류가 발생했습니다({rel}): {source}. 원본 파일이 변경되었을 수 있습니다. 원본 내용은 백업 폴더에 남아 있습니다"
        )
    }
}

impl SaveError {
    /// 원본 파일이 저장 시도 전과 같은 상태로 남아 있으면 true.
    pub fn original_untouched(&self) -> bool {
        match self {
            Self::Conflict { .. } | Self::Locked { .. } | Self::Store(_) => true,
            Self::Io {
                original_untouched, ..
            } => *original_untouched,
        }
    }
}

fn io_err(rel: &str, source: io::Error, original_untouched: bool) -> SaveError {
    SaveError::Io {
        rel: rel.to_string(),
        source,
        original_untouched,
    }
}

fn is_locked(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    )
}

/// 원본이 그대로인 상태의 실패를 `Locked` 또는 `Io`로 바꾼다.
fn lock_or_io(rel: &str, e: io::Error) -> SaveError {
    if is_locked(&e) {
        SaveError::Locked {
            rel: rel.to_string(),
        }
    } else {
        io_err(rel, e, true)
    }
}

/// 공유/잠금 위반이면 `RETRY_DELAY` 간격으로 최대 `RETRIES`번 다시 시도한다.
fn with_lock_retry<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut n = 0;
    loop {
        match f() {
            Err(e) if is_locked(&e) && n < RETRIES => {
                n += 1;
                thread::sleep(RETRY_DELAY);
            }
            r => return r,
        }
    }
}

fn read_fp(path: &Path) -> io::Result<(Vec<u8>, Fingerprint)> {
    let mut f = File::open(path)?;
    let mtime = f.metadata()?.modified()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let fp = Fingerprint::of(&bytes, mtime);
    Ok((bytes, fp))
}

/// 파일을 읽고 그 시점의 Fingerprint를 함께 돌려준다.
pub fn read_with_fingerprint(
    root: &XvmRoot,
    rel: &str,
) -> Result<(Vec<u8>, Fingerprint), StoreError> {
    let path = root.resolve(rel)?;
    with_lock_retry(|| read_fp(&path)).map_err(|e| StoreError::io(path, e))
}

/// 같은 폴더에 `<파일명><suffix>` 경로를 만든다.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn remove_quiet(path: &Path) {
    let _ = fs::remove_file(path);
}

fn write_tmp(tmp: &Path, bytes: &[u8]) -> io::Result<()> {
    // create는 남아 있던 임시 파일을 비우고 덮어쓴다.
    let mut f = File::create(tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

/// `rel` 파일을 `new_bytes`로 바꾼다. 다른 프로그램이 `expected` 이후에 파일을 바꿨으면
/// `Conflict`로 거절한다. 바꾸기 전 내용은 `backup`에 먼저 기록한다.
pub fn save_file(
    root: &XvmRoot,
    rel: &str,
    expected: &Fingerprint,
    new_bytes: &[u8],
    backup: &mut BackupSession,
) -> Result<Fingerprint, SaveError> {
    save_file_with(root, rel, expected, new_bytes, backup, win32::replace_file)
}

/// `save_file`의 본체. `replace`는 테스트에서 교체 동작을 바꾸기 위한 주입점이다.
fn save_file_with(
    root: &XvmRoot,
    rel: &str,
    expected: &Fingerprint,
    new_bytes: &[u8],
    backup: &mut BackupSession,
    replace: impl FnMut(&Path, &Path, &Path) -> io::Result<()>,
) -> Result<Fingerprint, SaveError> {
    let target = root.resolve(rel).map_err(SaveError::Store)?;

    // 1. 다시 읽어 로드 시점과 비교한다.
    let (current, actual) = with_lock_retry(|| read_fp(&target)).map_err(|e| lock_or_io(rel, e))?;
    if actual != *expected {
        return Err(SaveError::Conflict {
            rel: rel.to_string(),
        });
    }

    // 2. 바꾸기 전 내용을 백업한다.
    backup.record(rel, &current).map_err(SaveError::Store)?;

    // 3~4. 임시 파일에 쓰고 원본과 바꾼다.
    let tmp = sibling(&target, TMP_SUFFIX);
    let old = sibling(&target, OLD_SUFFIX);
    let result = write_tmp(&tmp, new_bytes)
        .map_err(|e| io_err(rel, e, true))
        .and_then(|()| commit(&target, &tmp, &old, &current, new_bytes, rel, replace));
    // 5. 어떤 경우에도 임시 파일은 남기지 않는다. 성공했으면 이미 없다.
    remove_quiet(&tmp);
    result?;

    // commit이 Ok를 돌려준 시점에 저장은 끝났다. ReplaceFileW가 남긴 원본 사본은 필요 없다.
    // 지우지 못해도 무시한다.
    remove_quiet(&old);
    Ok(committed_fingerprint(&target, new_bytes))
}

/// 교체가 끝난 뒤 세션에 넘길 Fingerprint. 우리가 쓴 `new_bytes`를 기준으로 만든다.
///
/// 디스크를 다시 읽어 해시를 내면, 교체와 재읽기 사이에 다른 프로그램이 쓴 내용의 해시를
/// 우리 텍스트에 붙이게 되어 다음 저장이 그 변경을 몰래 덮어쓴다. 그래서 sha256과 길이는
/// 항상 `new_bytes`에서 계산하고, 디스크에서는 수정 시각만 가져온다. 그사이 누가 파일을
/// 바꿨다면 해시가 달라 다음 저장이 `Conflict`로 거절된다.
///
/// 메타데이터조차 읽지 못해도 저장 자체는 성공했으므로 `Ok`로 다룬다. 이때 수정 시각을
/// `UNIX_EPOCH`로 두면 실제 파일과 절대 일치하지 않으므로, 다음 저장은 덮어쓰지 않고
/// `Conflict`를 보고한다.
fn committed_fingerprint(target: &Path, new_bytes: &[u8]) -> Fingerprint {
    let mtime = fs::metadata(target)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    Fingerprint::of(new_bytes, mtime)
}

/// `tmp`를 `target` 자리로 옮긴다. `old`는 `ReplaceFileW`의 백업 이름이다.
/// `replace`는 테스트에서 실패를 흉내 내기 위한 주입점이다.
fn commit(
    target: &Path,
    tmp: &Path,
    old: &Path,
    original: &[u8],
    new_bytes: &[u8],
    rel: &str,
    mut replace: impl FnMut(&Path, &Path, &Path) -> io::Result<()>,
) -> Result<(), SaveError> {
    match fs::remove_file(old) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(rel, e, true)),
    }

    let mut n = 0;
    let err = loop {
        match replace(target, tmp, old) {
            Ok(()) => return Ok(()),
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(
                        ERROR_UNABLE_TO_REMOVE_REPLACED
                            | ERROR_SHARING_VIOLATION
                            | ERROR_LOCK_VIOLATION
                    )
                ) && n < RETRIES =>
            {
                n += 1;
                thread::sleep(RETRY_DELAY);
            }
            Err(e) => break e,
        }
    };

    match err.raw_os_error() {
        // 원본과 교체 파일 모두 이름이 그대로다. 이름 바꾸기로 한 번 더 시도한다.
        Some(
            ERROR_UNABLE_TO_REMOVE_REPLACED
            | ERROR_SHARING_VIOLATION
            | ERROR_LOCK_VIOLATION
            | ERROR_UNABLE_TO_MOVE_REPLACEMENT,
        ) => win32::move_file(
            tmp,
            target,
            win32::MOVEFILE_REPLACE_EXISTING | win32::MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|e| lock_or_io(rel, e)),
        Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) => restore_original(target, old, rel, err),
        _ => inspect_unknown(target, old, original, new_bytes, rel, err),
    }
}

/// `old`로 옮겨진 원본을 `target`으로 되돌리고, 실패 원인 `err`를 담은 오류를 돌려준다.
fn restore_original(target: &Path, old: &Path, rel: &str, err: io::Error) -> Result<(), SaveError> {
    match win32::move_file(old, target, win32::MOVEFILE_REPLACE_EXISTING) {
        Ok(()) => Err(io_err(rel, err, true)),
        Err(restore) => Err(io_err(
            rel,
            io::Error::new(
                err.kind(),
                format!(
                    "원본이 {}(으)로 옮겨진 뒤 교체에 실패했고({err}) 되돌리지도 못했습니다({restore}). 원본 내용은 {} 파일에 남아 있습니다",
                    old.display(),
                    old.display()
                ),
            ),
            false,
        )),
    }
}

/// 알 수 없는 실패 뒤 대상 파일을 직접 확인해 원본 보존 여부를 정한다.
fn inspect_unknown(
    target: &Path,
    old: &Path,
    original: &[u8],
    new_bytes: &[u8],
    rel: &str,
    err: io::Error,
) -> Result<(), SaveError> {
    match fs::read(target) {
        Ok(b) if b == original => Err(io_err(rel, err, true)),
        // 오류를 돌려줬지만 교체는 끝났다.
        Ok(b) if b == new_bytes => Ok(()),
        Ok(_) => Err(io_err(rel, err, false)),
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && fs::read(old).is_ok_and(|b| b == original) =>
        {
            restore_original(target, old, rel, err)
        }
        Err(_) => Err(io_err(rel, err, false)),
    }
}

/// Win32 파일 교체 호출. 이 크레이트의 `unsafe`는 여기에만 둔다.
mod win32 {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    pub(super) use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    };

    /// NUL로 끝나는 UTF-16 경로.
    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// `replacement`의 내용으로 `target`을 바꾸고, 원본은 `backup` 이름으로 잠시 옮긴다.
    pub(super) fn replace_file(target: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
        let (t, r, b) = (wide(target), wide(replacement), wide(backup));
        // SAFETY: t, r, b는 NUL로 끝나는 UTF-16 버퍼이고 호출이 끝날 때까지 살아 있다.
        // lpExclude와 lpReserved는 문서대로 NULL이다.
        let ok = unsafe {
            ReplaceFileW(
                t.as_ptr(),
                r.as_ptr(),
                b.as_ptr(),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                ptr::null(),
                ptr::null(),
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// `from`을 `to`로 옮긴다.
    pub(super) fn move_file(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
        let (f, t) = (wide(from), wide(to));
        // SAFETY: f, t는 NUL로 끝나는 UTF-16 버퍼이고 호출이 끝날 때까지 살아 있다.
        let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), flags) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const ORIGINAL: &[u8] = b"{ \"a\": 1 }";
    const NEW: &[u8] = b"{ \"a\": 2 }";

    struct Fx {
        _t: TempDir,
        target: PathBuf,
        tmp: PathBuf,
        old: PathBuf,
    }

    fn fx() -> Fx {
        let t = TempDir::new().unwrap();
        let target = t.path().join("f.xc");
        fs::write(&target, ORIGINAL).unwrap();
        let tmp = sibling(&target, TMP_SUFFIX);
        let old = sibling(&target, OLD_SUFFIX);
        fs::write(&tmp, NEW).unwrap();
        Fx {
            _t: t,
            target,
            tmp,
            old,
        }
    }

    fn run(
        f: &Fx,
        replace: impl FnMut(&Path, &Path, &Path) -> io::Result<()>,
    ) -> Result<(), SaveError> {
        commit(&f.target, &f.tmp, &f.old, ORIGINAL, NEW, "f.xc", replace)
    }

    fn os(code: i32) -> io::Error {
        io::Error::from_raw_os_error(code)
    }

    #[test]
    fn real_replace_succeeds() {
        let f = fx();
        run(&f, win32::replace_file).unwrap();
        assert_eq!(fs::read(&f.target).unwrap(), NEW);
        assert!(!f.tmp.exists());
    }

    #[test]
    fn unable_to_move_replacement_falls_back_to_move() {
        let f = fx();
        run(&f, |_, _, _| Err(os(ERROR_UNABLE_TO_MOVE_REPLACEMENT))).unwrap();
        assert_eq!(fs::read(&f.target).unwrap(), NEW);
        assert!(!f.tmp.exists());
    }

    #[test]
    fn unable_to_remove_replaced_retries_then_falls_back() {
        let f = fx();
        let mut calls = 0;
        run(&f, |_, _, _| {
            calls += 1;
            Err(os(ERROR_UNABLE_TO_REMOVE_REPLACED))
        })
        .unwrap();
        assert_eq!(calls, RETRIES + 1);
        assert_eq!(fs::read(&f.target).unwrap(), NEW);
    }

    #[test]
    fn moved_original_is_restored() {
        let f = fx();
        let err = run(&f, |t, _, o| {
            fs::rename(t, o).unwrap();
            Err(os(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2))
        })
        .unwrap_err();
        assert!(err.original_untouched(), "{err}");
        assert!(err.to_string().contains("원본 파일은 변경되지 않았습니다"));
        assert_eq!(fs::read(&f.target).unwrap(), ORIGINAL);
        assert!(!f.old.exists());
    }

    #[test]
    fn failed_restore_reports_original_changed_and_keeps_old() {
        let f = fx();
        let err = run(&f, |t, _, o| {
            fs::rename(t, o).unwrap();
            // 대상 자리에 폴더를 만들어 되돌리기를 막는다.
            fs::create_dir(t).unwrap();
            Err(os(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2))
        })
        .unwrap_err();
        assert!(!err.original_untouched());
        let msg = err.to_string();
        assert!(msg.contains(".xvm-old"), "{msg}");
        assert!(msg.contains("백업 폴더"), "{msg}");
        assert_eq!(fs::read(&f.old).unwrap(), ORIGINAL);
    }

    #[test]
    fn unknown_error_with_original_intact_is_untouched() {
        let f = fx();
        let err = run(&f, |_, _, _| Err(os(5))).unwrap_err();
        assert!(err.original_untouched());
        assert_eq!(fs::read(&f.target).unwrap(), ORIGINAL);
    }

    #[test]
    fn unknown_error_with_new_bytes_in_place_is_success() {
        let f = fx();
        run(&f, |t, r, _| {
            fs::rename(r, t).unwrap();
            Err(os(5))
        })
        .unwrap();
        assert_eq!(fs::read(&f.target).unwrap(), NEW);
    }

    #[test]
    fn unknown_error_with_target_missing_restores_from_old() {
        let f = fx();
        let err = run(&f, |t, _, o| {
            fs::rename(t, o).unwrap();
            Err(os(5))
        })
        .unwrap_err();
        assert!(err.original_untouched());
        assert_eq!(fs::read(&f.target).unwrap(), ORIGINAL);
    }

    /// `save_file_with`를 돌릴 임시 루트와 백업 세션.
    fn save_fx() -> (TempDir, XvmRoot, BackupSession) {
        let t = TempDir::new().unwrap();
        let dir = t.path().join("xvm");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("xvm.xc"), ORIGINAL).unwrap();
        let root = XvmRoot::open(&dir).unwrap();
        let backup = crate::BackupStore::new(t.path().join("bk"))
            .begin(&root)
            .unwrap();
        (t, root, backup)
    }

    fn disk_fp(root: &XvmRoot) -> Fingerprint {
        read_with_fingerprint(root, "xvm.xc").unwrap().1
    }

    #[test]
    fn fingerprint_describes_written_bytes_even_if_overwritten_after_replace() {
        let (_t, root, mut backup) = save_fx();
        let fp = disk_fp(&root);
        let got = save_file_with(&root, "xvm.xc", &fp, NEW, &mut backup, |t, r, o| {
            win32::replace_file(t, r, o)?;
            // 교체 직후 다른 프로그램이 파일을 바꾼다.
            fs::write(t, b"external").unwrap();
            Ok(())
        })
        .unwrap();
        let want: [u8; 32] = Sha256::digest(NEW).into();
        assert_eq!(got.sha256, want);
        assert_eq!(got.len, NEW.len() as u64);
        // 다음 저장은 바뀐 내용을 덮어쓰지 않고 Conflict로 거절해야 한다.
        let err = save_file(&root, "xvm.xc", &got, b"{}", &mut backup).unwrap_err();
        assert!(matches!(err, SaveError::Conflict { .. }), "{err}");
        assert_eq!(fs::read(root.path().join("xvm.xc")).unwrap(), b"external");
    }

    #[test]
    fn unreadable_target_after_commit_is_still_success() {
        let (_t, root, mut backup) = save_fx();
        let fp = disk_fp(&root);
        let target = root.path().join("xvm.xc");
        let got = save_file_with(&root, "xvm.xc", &fp, NEW, &mut backup, |t, r, o| {
            win32::replace_file(t, r, o)?;
            // 교체 직후 대상이 사라져 메타데이터조차 읽을 수 없다.
            fs::remove_file(t).unwrap();
            Ok(())
        })
        .unwrap();
        let want: [u8; 32] = Sha256::digest(NEW).into();
        assert_eq!(got.sha256, want);
        assert_eq!(got.mtime, SystemTime::UNIX_EPOCH);
        assert!(!sibling(&target, OLD_SUFFIX).exists());
        assert!(!sibling(&target, TMP_SUFFIX).exists());
    }

    #[test]
    fn normal_save_fingerprint_matches_disk() {
        let (_t, root, mut backup) = save_fx();
        let fp = disk_fp(&root);
        let got = save_file(&root, "xvm.xc", &fp, NEW, &mut backup).unwrap();
        assert_eq!(got, disk_fp(&root));
    }

    #[test]
    fn unknown_error_with_other_bytes_is_not_untouched() {
        let f = fx();
        let err = run(&f, |t, _, _| {
            fs::write(t, b"garbage").unwrap();
            Err(os(5))
        })
        .unwrap_err();
        assert!(!err.original_untouched());
    }
}
