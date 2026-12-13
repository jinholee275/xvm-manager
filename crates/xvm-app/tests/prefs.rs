#![allow(clippy::unwrap_used)]

use std::fs;

use tempfile::TempDir;
use xvm_app::env::AppConfig;
use xvm_app::i18n::Lang;
use xvm_app::prefs::{PrefsError, ThemePref, save_prefs};

const ROOT: &str = r"root = 'D:\x\xvm'";

#[test]
fn defaults_when_keys_missing() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    fs::write(&path, ROOT).unwrap();

    let config = AppConfig::load(&path).unwrap();
    assert_eq!(config.theme, ThemePref::System);
    assert_eq!(config.language, None);
}

#[test]
fn reads_valid_values() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    fs::write(&path, "theme = \"dark\"\nlanguage = \"ja\"\n").unwrap();

    let config = AppConfig::load(&path).unwrap();
    assert_eq!(config.theme, ThemePref::Dark);
    assert_eq!(config.language, Some(Lang::Ja));
}

#[test]
fn unknown_values_fall_back() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    for text in [
        "theme = \"blue\"\nlanguage = \"de\"\n",
        "theme = true\nlanguage = [\"en\"]\n",
    ] {
        fs::write(&path, text).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.theme, ThemePref::System);
        assert_eq!(config.language, None);
    }
}

#[test]
fn save_keeps_root_and_comments() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    let original =
        format!("# 내 설정\n{ROOT}  # 경로\ntheme  = 'light' # 테마\n[extra]\nsaved = true\n");
    fs::write(&path, original).unwrap();

    save_prefs(&path, ThemePref::Dark, Some(Lang::En)).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(&format!("# 내 설정\n{ROOT}  # 경로\n")));
    assert!(text.contains("theme  = \"dark\" # 테마\n"));
    assert!(text.contains("[extra]\nsaved = true\n"));
    let config = AppConfig::load(&path).unwrap();
    assert_eq!(config.theme, ThemePref::Dark);
    assert_eq!(config.language, Some(Lang::En));
}

#[test]
fn save_keeps_bom_and_crlf() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    fs::write(&path, format!("\u{feff}# 설정\r\n{ROOT}\r\n")).unwrap();

    save_prefs(&path, ThemePref::Dark, Some(Lang::En)).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        format!("\u{feff}# 설정\r\n{ROOT}\r\ntheme = \"dark\"\r\nlanguage = \"en\"\r\n")
    );
    assert_eq!(AppConfig::load(&path).unwrap().language, Some(Lang::En));
}

#[test]
fn save_creates_missing_file() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("data").join("config.toml");

    save_prefs(&path, ThemePref::Light, Some(Lang::Ko)).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    let table: toml::Table = toml::from_str(&text).unwrap();
    assert_eq!(table.len(), 2);
    assert_eq!(table["theme"].as_str(), Some("light"));
    assert_eq!(table["language"].as_str(), Some("ko"));
}

#[test]
fn save_refuses_unparseable_file() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    let original = b"root = [";
    fs::write(&path, original).unwrap();

    assert!(matches!(
        save_prefs(&path, ThemePref::Dark, Some(Lang::En)),
        Err(PrefsError::Parse { .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[cfg(windows)]
#[test]
fn save_to_readonly_file_errors_without_panic() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.toml");
    let original = b"theme = 'light'\n";
    fs::write(&path, original).unwrap();
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut readonly = writable.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();

    let result = save_prefs(&path, ThemePref::Dark, Some(Lang::En));
    fs::set_permissions(&path, writable).unwrap();

    assert!(matches!(result, Err(PrefsError::Io { .. })));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}
