//! 경로, 설정, 실행 모드, 로그 초기화. GPUI에 의존하지 않는다.
//! XVM 루트에는 쓰지 않는다. 샌드박스 복사는 앱 데이터 폴더에만 쓴다.
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::i18n::Lang;
use crate::prefs::ThemePref;

/// 설정 파일이 없을 때 쓰는 기본 XVM 루트. 경로 값으로만 쓴다.
pub const DEFAULT_ROOT: &str = r"C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm";

#[derive(Debug, Error)]
pub enum EnvError {
    #[error("APPDATA environment variable is missing")]
    NoAppData,
    #[error("Invalid config at {path}: {message}")]
    BadConfig { path: PathBuf, message: String },
    #[error("Invalid config at {path}: root must be a non-empty absolute path: '{value}'")]
    BadRoot { path: PathBuf, value: String },
    #[error("App data folder is inside the XVM folder: {base} (XVM root: {root})")]
    BaseInsideRoot { base: PathBuf, root: PathBuf },
    #[error("xvm.xc not found in XVM root: {0}")]
    MissingRoot(PathBuf),
    #[error("File operation failed at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Could not initialize logging: {0}")]
    Logging(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub base: PathBuf,
    pub config_file: PathBuf,
    pub backups_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub sandbox_root: PathBuf,
}

impl AppPaths {
    pub fn new(base: PathBuf) -> AppPaths {
        AppPaths {
            config_file: base.join("config.toml"),
            backups_dir: base.join("backups"),
            logs_dir: base.join("logs"),
            sandbox_root: base.join("sandbox").join("xvm"),
            base,
        }
    }

    /// `XVM_MANAGER_HOME`이 있으면 그것을, 없으면 `%APPDATA%\XvmManager`를 base로 쓴다.
    pub fn from_env() -> Result<AppPaths, EnvError> {
        if let Some(home) = std::env::var_os("XVM_MANAGER_HOME") {
            return Ok(AppPaths::new(PathBuf::from(home)));
        }
        let appdata = std::env::var_os("APPDATA").ok_or(EnvError::NoAppData)?;
        Ok(AppPaths::new(PathBuf::from(appdata).join("XvmManager")))
    }

    /// 실행 모드에 맞는 백업 폴더. 실제 폴더는 `<base>\backups`, 샌드박스는
    /// `<base>\sandbox\backups`다. 샌드박스 백업이 실제 폴더의 첫 스냅샷(`initial`)을
    /// 차지하거나 보관 개수에 섞여 실제 백업을 지우지 않게 나눈다.
    /// 샌드박스 백업 폴더는 샌드박스 XVM 루트(`<base>\sandbox\xvm`) 밖에 있다.
    pub fn backups_dir_for(&self, mode: RunMode) -> PathBuf {
        match mode {
            RunMode::Real => self.backups_dir.clone(),
            RunMode::Sandbox => self.base.join("sandbox").join("backups"),
        }
    }
}

/// base가 XVM 루트(루트 자신 포함) 밖에 있는지 읽기 전용으로 확인한다.
pub fn check_base_outside_root(base: &Path, root: &Path) -> Result<(), EnvError> {
    let normalized_base = normalize_location(base)?;
    let normalized_root = normalize_location(root)?;
    let inside_root = if cfg!(windows) {
        let mut base_components = normalized_base.components();
        normalized_root.components().all(|root| {
            base_components.next().is_some_and(|base| {
                base.as_os_str().to_string_lossy().to_lowercase()
                    == root.as_os_str().to_string_lossy().to_lowercase()
            })
        })
    } else {
        normalized_base.starts_with(&normalized_root)
    };
    if inside_root {
        return Err(EnvError::BaseInsideRoot {
            base: base.to_path_buf(),
            root: root.to_path_buf(),
        });
    }
    Ok(())
}

/// 백업 폴더 검사와 같이 존재하는 상위 폴더를 정규화한 뒤 없는 부분을 붙인다.
fn normalize_location(path: &Path) -> Result<PathBuf, EnvError> {
    let absolute = std::path::absolute(path).map_err(io_err(path))?;
    let mut ancestor = absolute.as_path();
    while std::fs::symlink_metadata(ancestor).is_err() {
        let Some(parent) = ancestor.parent() else {
            break;
        };
        ancestor = parent;
    }
    let mut full = std::fs::canonicalize(ancestor).map_err(io_err(ancestor))?;
    let rest = absolute.strip_prefix(ancestor).unwrap_or(Path::new(""));
    for component in rest.components() {
        match component {
            Component::ParentDir => {
                full.pop();
            }
            Component::Normal(name) => full.push(name),
            _ => {}
        }
    }
    Ok(full)
}

#[derive(serde::Deserialize)]
struct RawConfig {
    root: Option<String>,
    theme: Option<toml::Value>,
    language: Option<toml::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub root: PathBuf,
    pub theme: ThemePref,
    pub language: Option<Lang>,
}

impl AppConfig {
    /// 파일이 없으면 기본 루트를 쓰고, 형식이 깨졌으면 `BadConfig`다.
    pub fn load(path: &Path) -> Result<AppConfig, EnvError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(AppConfig {
                    root: PathBuf::from(DEFAULT_ROOT),
                    theme: ThemePref::System,
                    language: None,
                });
            }
            Err(source) => {
                return Err(EnvError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let raw: RawConfig = toml::from_str(&text).map_err(|e| EnvError::BadConfig {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        let root = match raw.root {
            None => PathBuf::from(DEFAULT_ROOT),
            Some(r) => {
                let root = PathBuf::from(&r);
                if r.trim().is_empty() || !root.is_absolute() {
                    return Err(EnvError::BadRoot {
                        path: path.to_path_buf(),
                        value: r,
                    });
                }
                root
            }
        };
        Ok(AppConfig {
            root,
            theme: read_preference(raw.theme, "theme", ThemePref::from_code).unwrap_or_default(),
            language: read_preference(raw.language, "language", Lang::from_code),
        })
    }
}

fn read_preference<T>(
    value: Option<toml::Value>,
    key: &str,
    from_code: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    let value = value?;
    let preference = value.as_str().and_then(from_code);
    if preference.is_none() {
        tracing::warn!(key, %value, "Unknown setting value, using the default");
    }
    preference
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Sandbox,
    Real,
}

pub fn resolve_root(
    args: &[String],
    paths: &AppPaths,
    config: &AppConfig,
    debug_build: bool,
) -> Result<(PathBuf, RunMode), EnvError> {
    let real = !debug_build || args.iter().any(|a| a == "--real");
    if real {
        return check_root(&config.root, RunMode::Real);
    }
    if !paths.sandbox_root.join("xvm.xc").exists() {
        if !config.root.join("xvm.xc").exists() {
            return Err(EnvError::MissingRoot(config.root.clone()));
        }
        prepare_sandbox(&config.root, &paths.sandbox_root)?;
    }
    check_root(&paths.sandbox_root, RunMode::Sandbox)
}

fn check_root(root: &Path, mode: RunMode) -> Result<(PathBuf, RunMode), EnvError> {
    if root.join("xvm.xc").exists() {
        Ok((root.to_path_buf(), mode))
    } else {
        Err(EnvError::MissingRoot(root.to_path_buf()))
    }
}

/// `*.xc`만 재귀로 바이트 그대로 복사한다. `py_macro`와 링크는 건너뛰고, 원본은 읽기만 한다.
/// 샌드박스가 있는지는 `sandbox_root/xvm.xc`로 판단하므로, 루트의 `xvm.xc`를 맨 마지막에
/// 복사한다. 중간에 실패해도 반쯤 복사된 폴더가 완성된 샌드박스로 보이지 않고,
/// 다음 실행에서 처음부터 다시 복사한다.
pub fn prepare_sandbox(src_root: &Path, dst_root: &Path) -> Result<(), EnvError> {
    let plan = sandbox_copy_plan(src_root, dst_root)?;
    std::fs::create_dir_all(dst_root).map_err(io_err(dst_root))?;
    for (from, to) in &plan {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        std::fs::copy(from, to).map_err(io_err(to))?;
    }
    Ok(())
}

/// 샌드박스로 복사할 `(원본, 대상)` 목록. 읽기만 하고 아무것도 쓰지 않는다.
/// 루트의 `xvm.xc`(있으면)는 언제나 마지막 항목이다.
pub fn sandbox_copy_plan(
    src_root: &Path,
    dst_root: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>, EnvError> {
    let mut plan = Vec::new();
    collect_xc_tree(src_root, dst_root, &mut plan)?;
    // Windows 파일 이름은 대소문자를 가리지 않으므로 이름은 대소문자 무시로 비교한다.
    let is_boot = |from: &PathBuf| {
        from.parent() == Some(src_root)
            && from
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("xvm.xc"))
    };
    if let Some(i) = plan.iter().position(|(from, _)| is_boot(from)) {
        let item = plan.remove(i);
        plan.push(item);
    }
    Ok(plan)
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> EnvError + '_ {
    move |source| EnvError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// `*.xc`만 재귀로 모은다. `py_macro`와 링크는 건너뛴다.
fn collect_xc_tree(
    src: &Path,
    dst: &Path,
    plan: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), EnvError> {
    for entry in std::fs::read_dir(src).map_err(io_err(src))? {
        let entry = entry.map_err(io_err(src))?;
        let from = entry.path();
        let ft = std::fs::symlink_metadata(&from)
            .map_err(io_err(&from))?
            .file_type();
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let to = dst.join(&name);
        if ft.is_dir() {
            if name.to_string_lossy().eq_ignore_ascii_case("py_macro") {
                continue;
            }
            collect_xc_tree(&from, &to, plan)?;
        } else if ft.is_file() {
            let is_xc = from
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xc"));
            if is_xc {
                plan.push((from, to));
            }
        }
    }
    Ok(())
}

pub fn init_logging(
    logs_dir: &Path,
) -> Result<tracing_appender::non_blocking::WorkerGuard, EnvError> {
    std::fs::create_dir_all(logs_dir).map_err(io_err(logs_dir))?;
    let appender = tracing_appender::rolling::daily(logs_dir, "xvm-manager.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .try_init()
        .map_err(|e| EnvError::Logging(e.to_string()))?;
    Ok(guard)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn base_inside_root_is_rejected() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("xvm");
        std::fs::create_dir(&root).unwrap();
        let base = root.join("sub");
        assert!(matches!(
            check_base_outside_root(&base, &root),
            Err(EnvError::BaseInsideRoot { base: rejected, root: xvm })
                if rejected == base && xvm == root
        ));
    }

    #[test]
    fn base_equal_root_is_rejected() {
        let tmp = TempDir::new().unwrap();
        assert!(matches!(
            check_base_outside_root(tmp.path(), tmp.path()),
            Err(EnvError::BaseInsideRoot { .. })
        ));
    }

    #[test]
    fn base_outside_root_is_ok() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("xvm");
        std::fs::create_dir(&root).unwrap();
        assert!(check_base_outside_root(&tmp.path().join("home"), &root).is_ok());
    }

    #[test]
    fn base_with_sibling_prefix_is_outside_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("xvm");
        std::fs::create_dir(&root).unwrap();
        assert!(check_base_outside_root(&tmp.path().join("xvm2"), &root).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn base_inside_root_with_different_case_is_rejected() {
        let tmp = TempDir::new().unwrap();
        // 아직 없는 폴더는 canonicalize로 대소문자가 통일되지 않는다.
        let root = tmp.path().join("xvm");
        let base = tmp.path().join("XVM/sub");
        assert!(matches!(
            check_base_outside_root(&base, &root),
            Err(EnvError::BaseInsideRoot { .. })
        ));
    }

    #[test]
    fn base_inside_root_after_parent_component_is_rejected() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("xvm");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(tmp.path().join("other")).unwrap();
        let base = tmp.path().join("other/../xvm/sub");
        assert!(matches!(
            check_base_outside_root(&base, &root),
            Err(EnvError::BaseInsideRoot { .. })
        ));
    }

    fn copy_dir(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let to = dst.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_dir(&e.path(), &to);
            } else {
                std::fs::copy(e.path(), to).unwrap();
            }
        }
    }

    /// 픽스처를 TempDir로 복사한다. (tmp, 복사본 루트)
    fn fixture_copy() -> (TempDir, PathBuf) {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/xvm");
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("src");
        copy_dir(&src, &root);
        (tmp, root)
    }

    fn setup() -> (TempDir, PathBuf, AppPaths, AppConfig) {
        let (tmp, root) = fixture_copy();
        let paths = AppPaths::new(tmp.path().join("app"));
        let config = AppConfig {
            root: root.clone(),
            theme: ThemePref::System,
            language: None,
        };
        (tmp, root, paths, config)
    }

    #[test]
    fn paths_from_base() {
        let b = PathBuf::from("base");
        let p = AppPaths::new(b.clone());
        assert_eq!(p.config_file, b.join("config.toml"));
        assert_eq!(p.backups_dir, b.join("backups"));
        assert_eq!(p.logs_dir, b.join("logs"));
        assert_eq!(p.sandbox_root, b.join("sandbox").join("xvm"));
        assert_eq!(p.base, b);
    }

    #[test]
    fn missing_config_uses_default_root() {
        let tmp = TempDir::new().unwrap();
        let c = AppConfig::load(&tmp.path().join("none.toml")).unwrap();
        assert_eq!(c.root, PathBuf::from(DEFAULT_ROOT));
    }

    #[test]
    fn config_reads_literal_root() {
        let tmp = TempDir::new().unwrap();
        let f = tmp.path().join("config.toml");
        std::fs::write(&f, "root = 'D:\\x\\xvm'\n").unwrap();
        assert_eq!(
            AppConfig::load(&f).unwrap().root,
            PathBuf::from(r"D:\x\xvm")
        );
    }

    #[test]
    fn malformed_config_is_error() {
        let tmp = TempDir::new().unwrap();
        let f = tmp.path().join("config.toml");
        std::fs::write(&f, "root = ").unwrap();
        assert!(matches!(
            AppConfig::load(&f),
            Err(EnvError::BadConfig { .. })
        ));
    }

    #[test]
    fn debug_defaults_to_sandbox() {
        let (_tmp, src, paths, config) = setup();
        let before = std::fs::metadata(src.join("xvm.xc"))
            .unwrap()
            .modified()
            .unwrap();
        let (root, mode) = resolve_root(&[], &paths, &config, true).unwrap();
        assert_eq!(root, paths.sandbox_root);
        assert_eq!(mode, RunMode::Sandbox);
        let a = std::fs::read(root.join("default").join("hangar.xc")).unwrap();
        let b = std::fs::read(src.join("default").join("hangar.xc")).unwrap();
        assert_eq!(a, b);
        let after = std::fs::metadata(src.join("xvm.xc"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn real_flag_or_release_uses_config_root() {
        let (_tmp, src, paths, config) = setup();
        let args = vec!["app.exe".to_string(), "--real".to_string()];
        assert_eq!(
            resolve_root(&args, &paths, &config, true).unwrap(),
            (src.clone(), RunMode::Real)
        );
        assert_eq!(
            resolve_root(&[], &paths, &config, false).unwrap(),
            (src, RunMode::Real)
        );
        assert!(!paths.sandbox_root.exists());
    }

    #[test]
    fn missing_root_is_error() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::new(tmp.path().join("app"));
        let config = AppConfig {
            root: tmp.path().join("empty"),
            theme: ThemePref::System,
            language: None,
        };
        std::fs::create_dir_all(&config.root).unwrap();
        assert!(matches!(
            resolve_root(&[], &paths, &config, false),
            Err(EnvError::MissingRoot(_))
        ));
        assert!(matches!(
            resolve_root(&[], &paths, &config, true),
            Err(EnvError::MissingRoot(_))
        ));
    }

    #[test]
    fn existing_sandbox_is_not_overwritten() {
        let (_tmp, _src, paths, config) = setup();
        resolve_root(&[], &paths, &config, true).unwrap();
        let f = paths.sandbox_root.join("default").join("hangar.xc");
        std::fs::write(&f, b"edited").unwrap();
        resolve_root(&[], &paths, &config, true).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"edited");
    }

    #[test]
    fn sandbox_copies_only_xc_and_skips_py_macro() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("s");
        std::fs::create_dir_all(src.join("py_macro")).unwrap();
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("xvm.xc"), b"\xEF\xBB\xBFa\r\n").unwrap();
        std::fs::write(src.join("py_macro").join("m.xc"), b"x").unwrap();
        std::fs::write(src.join("py_macro").join("m.py"), b"x").unwrap();
        std::fs::write(src.join("sub").join("B.XC"), b"b").unwrap();
        std::fs::write(src.join("sub").join("note.txt"), b"t").unwrap();
        let dst = tmp.path().join("d");
        prepare_sandbox(&src, &dst).unwrap();
        assert_eq!(
            std::fs::read(dst.join("xvm.xc")).unwrap(),
            b"\xEF\xBB\xBFa\r\n"
        );
        assert!(dst.join("sub").join("B.XC").exists());
        assert!(!dst.join("sub").join("note.txt").exists());
        assert!(!dst.join("py_macro").exists());
    }

    #[test]
    fn backups_dir_depends_on_mode() {
        let b = PathBuf::from("base");
        let p = AppPaths::new(b.clone());
        assert_eq!(p.backups_dir_for(RunMode::Real), b.join("backups"));
        assert_eq!(
            p.backups_dir_for(RunMode::Sandbox),
            b.join("sandbox").join("backups")
        );
        assert!(
            !p.backups_dir_for(RunMode::Sandbox)
                .starts_with(&p.sandbox_root)
        );
    }

    #[test]
    fn empty_or_relative_root_is_bad_config() {
        let tmp = TempDir::new().unwrap();
        let f = tmp.path().join("config.toml");
        for text in ["root = ''\n", "root = '   '\n", "root = 'relative\\xvm'\n"] {
            std::fs::write(&f, text).unwrap();
            match AppConfig::load(&f) {
                Err(EnvError::BadRoot { path, .. }) => assert_eq!(path, f),
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn sandbox_copy_plan_puts_root_xvm_xc_last() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("s");
        std::fs::create_dir_all(src.join("a")).unwrap();
        std::fs::create_dir_all(src.join("z")).unwrap();
        std::fs::write(src.join("xvm.xc"), b"root").unwrap();
        std::fs::write(src.join("a").join("xvm.xc"), b"a").unwrap();
        std::fs::write(src.join("z").join("z.xc"), b"z").unwrap();
        std::fs::write(src.join("zz.xc"), b"zz").unwrap();
        let dst = tmp.path().join("d");
        let plan = sandbox_copy_plan(&src, &dst).unwrap();
        assert_eq!(plan.len(), 4);
        assert_eq!(
            plan.last().unwrap(),
            &(src.join("xvm.xc"), dst.join("xvm.xc"))
        );
        assert!(plan.contains(&(src.join("a").join("xvm.xc"), dst.join("a").join("xvm.xc"))));
        // 계획만 세우고 아무것도 쓰지 않는다.
        assert!(!dst.exists());
    }

    #[test]
    fn init_logging_creates_dir() {
        let tmp = TempDir::new().unwrap();
        let logs = tmp.path().join("logs");
        let _guard = init_logging(&logs).unwrap();
        assert!(logs.is_dir());
    }
}
