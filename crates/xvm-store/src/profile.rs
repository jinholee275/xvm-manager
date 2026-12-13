//! 프로필 목록과 활성 프로필 전환. 전환은 `xvm.xc`의 경로 문자열 하나만 바꾼다.

use std::fs;

use xc_core::lexer::{TokenKind, lex, parse_macro};

use crate::{
    BackupStore, BootFileProblem, StoreError, SwitchCheckReason, XvmRoot, read_with_fingerprint,
    save_file,
};

const BOOT_FILE: &str = "xvm.xc";
const PROFILE_FILE: &str = "@xvm.xc";

/// 선택 가능한 프로필.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    pub name: String,
}

/// `@xvm.xc`가 있는 바로 아래 하위 폴더를 이름순으로 나열한다(링크는 따라가지 않는다).
pub fn list_profiles(root: &XvmRoot) -> Result<Vec<ProfileInfo>, StoreError> {
    let dir = root.path();
    let mut names = Vec::new();
    for ent in fs::read_dir(dir).map_err(|e| StoreError::io(dir, e))? {
        let ent = ent.map_err(|e| StoreError::io(dir, e))?;
        let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let is_file = fs::symlink_metadata(ent.path().join(PROFILE_FILE))
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
        if is_file && let Some(name) = ent.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names.into_iter().map(|name| ProfileInfo { name }).collect())
}

/// 활성 매크로의 첫 문자열 리터럴 바이트 구간(따옴표 포함)과 해석된 경로.
fn active_path(src: &str) -> Result<(std::ops::Range<usize>, String), StoreError> {
    let tokens =
        lex(src).map_err(|e| StoreError::BadBootFile(BootFileProblem::Lex(e.to_string())))?;
    let macros: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind == TokenKind::Macro)
        .collect();
    let [tok] = macros.as_slice() else {
        return Err(StoreError::ActiveMacroCount(macros.len()));
    };
    let text = &src[tok.span.start..tok.span.end];
    let parsed = parse_macro(text)
        .map_err(|e| StoreError::BadBootFile(BootFileProblem::Macro(e.to_string())))?;
    let path = parsed.file.unwrap_or(parsed.path);
    // 첫 문자열 리터럴의 구간을 직접 찾는다(`\"` 이스케이프 존중).
    let bytes = text.as_bytes();
    let open = text
        .find('"')
        .ok_or(StoreError::BadBootFile(BootFileProblem::NoString))?;
    let mut i = open + 1;
    while i < bytes.len() && bytes[i] != b'"' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    if i >= bytes.len() {
        return Err(StoreError::BadBootFile(BootFileProblem::Unclosed));
    }
    let base = tok.span.start;
    Ok((base + open..base + i + 1, path))
}

fn profile_of(path: &str) -> Result<String, StoreError> {
    path.strip_suffix("/@xvm.xc")
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']))
        .map(str::to_string)
        .ok_or_else(|| StoreError::BadBootFile(BootFileProblem::NotProfilePath(path.to_string())))
}

/// 주석이 아닌 `Macro` 토큰이 정확히 1개이고 경로가 `<name>/@xvm.xc`이면 `name`을 돌려준다.
pub fn active_profile(xvm_xc_src: &str) -> Result<String, StoreError> {
    let (_, path) = active_path(xvm_xc_src)?;
    profile_of(&path)
}

/// 활성 매크로의 첫 문자열만 `"<target>/@xvm.xc"`로 바꾼 전체 텍스트를 돌려준다.
pub fn plan_switch(xvm_xc_src: &str, target: &str) -> Result<String, StoreError> {
    validate_name(target)?;
    let (range, path) = active_path(xvm_xc_src)?;
    profile_of(&path)?;
    let mut out = String::with_capacity(xvm_xc_src.len() + target.len());
    out.push_str(&xvm_xc_src[..range.start]);
    out.push_str(&format!("\"{target}/@xvm.xc\""));
    out.push_str(&xvm_xc_src[range.end..]);
    Ok(out)
}

/// `plan_switch` 결과를 쓰기 전에 다시 확인한다. 새 텍스트의 활성 프로필이 `target`이고,
/// 경로 리터럴 앞뒤 바이트가 원본과 같아야 한다. 아니면 `BadBootFile`.
fn check_switch(src: &str, new_src: &str, target: &str) -> Result<(), StoreError> {
    let bad = |why| StoreError::BadBootFile(BootFileProblem::SwitchCheck(why));
    if active_profile(new_src)? != target {
        return Err(bad(SwitchCheckReason::WrongProfile));
    }
    let (range, _) = active_path(src)?;
    let (prefix, suffix) = (&src[..range.start], &src[range.end..]);
    let literal_len = format!("\"{target}/@xvm.xc\"").len();
    if new_src.len() != prefix.len() + literal_len + suffix.len()
        || !new_src.starts_with(prefix)
        || !new_src.ends_with(suffix)
    {
        return Err(bad(SwitchCheckReason::OutsideChanged));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), StoreError> {
    if name.is_empty() || name.contains(['/', '\\', '"']) || name.contains("..") {
        return Err(StoreError::InvalidProfileName(name.to_string()));
    }
    Ok(())
}

/// 목록에 있는 프로필로 `xvm.xc`를 바꿔 저장한다. 이미 활성이면 쓰지 않는다.
pub fn switch_profile(
    root: &XvmRoot,
    backups: &BackupStore,
    target: &str,
) -> Result<(), StoreError> {
    validate_name(target)?;
    if !list_profiles(root)?.iter().any(|p| p.name == target) {
        return Err(StoreError::UnknownProfile(target.to_string()));
    }
    let (bytes, fp) = read_with_fingerprint(root, BOOT_FILE)?;
    let src =
        String::from_utf8(bytes).map_err(|_| StoreError::BadBootFile(BootFileProblem::NotUtf8))?;
    if active_profile(&src)? == target {
        return Ok(());
    }
    let new_src = plan_switch(&src, target)?;
    check_switch(&src, &new_src, target)?;
    let mut session = backups.begin(root)?;
    if let Err(e) = save_file(root, BOOT_FILE, &fp, new_src.as_bytes(), &mut session) {
        // 주된 실패는 저장 오류이므로 close의 오류는 무시한다.
        let _ = session.close();
        return Err(StoreError::Save(Box::new(e)));
    }
    session.finish()?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const SRC: &str = "\u{feff}// c\r\n${\"default/@xvm.xc\":\".\"}\r\n";

    #[test]
    fn check_switch_accepts_planned_text() {
        let out = plan_switch(SRC, "alt").unwrap();
        check_switch(SRC, &out, "alt").unwrap();
    }

    #[test]
    fn check_switch_rejects_wrong_profile_or_changed_bytes() {
        let out = plan_switch(SRC, "alt").unwrap();
        // 활성 프로필이 목표와 다르다.
        assert!(matches!(
            check_switch(SRC, &out, "other"),
            Err(StoreError::BadBootFile(BootFileProblem::SwitchCheck(
                SwitchCheckReason::WrongProfile
            )))
        ));
        // 경로 리터럴 앞 바이트가 바뀌었다.
        let prefix = out.replacen("// c", "// x", 1);
        assert!(matches!(
            check_switch(SRC, &prefix, "alt"),
            Err(StoreError::BadBootFile(BootFileProblem::SwitchCheck(
                SwitchCheckReason::OutsideChanged
            )))
        ));
        // 경로 리터럴 뒤 바이트가 바뀌었다.
        let suffix = out.replacen("\".\"", "\"..\"", 1);
        assert!(matches!(
            check_switch(SRC, &suffix, "alt"),
            Err(StoreError::BadBootFile(BootFileProblem::SwitchCheck(
                SwitchCheckReason::OutsideChanged
            )))
        ));
    }
}
