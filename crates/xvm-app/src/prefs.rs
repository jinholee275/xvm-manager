//! 앱 설정 파일의 테마와 언어를 저장한다.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use thiserror::Error;
use toml_edit::{DocumentMut, Item, Value};

use crate::i18n::Lang;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
pub enum PrefsError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path}: {message}")]
    Parse { path: PathBuf, message: String },
}

pub fn save_prefs(
    config_path: &Path,
    theme: ThemePref,
    language: Option<Lang>,
) -> Result<(), PrefsError> {
    let io_error = |source| PrefsError::Io {
        path: config_path.to_path_buf(),
        source,
    };
    let text = match fs::read_to_string(config_path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(io_error(error)),
    };
    let has_bom = text.starts_with('\u{feff}');
    let has_crlf = text.contains("\r\n");
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|error| PrefsError::Parse {
            path: config_path.to_path_buf(),
            message: error.to_string(),
        })?;
    set_preference(&mut doc["theme"], theme.code());
    if let Some(lang) = language {
        set_preference(&mut doc["language"], lang.code());
    }

    let parent = config_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(io_error)?;
    let mut temp = NamedTempFile::new_in(parent).map_err(io_error)?;
    let output = doc.to_string();
    let output = if has_crlf {
        output.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        output
    };
    if has_bom {
        temp.write_all("\u{feff}".as_bytes()).map_err(io_error)?;
    }
    temp.write_all(output.as_bytes()).map_err(io_error)?;
    temp.as_file().sync_all().map_err(io_error)?;
    // 이름 변경이 실패하면 오류가 소유한 임시 파일을 버리면서 지운다.
    temp.persist(config_path)
        .map_err(|error| io_error(error.error))?;
    Ok(())
}

fn set_preference(item: &mut Item, code: &str) {
    if item.as_str() == Some(code) {
        return;
    }
    let mut replacement = Value::from(code);
    if let Some(old) = item.as_value() {
        *replacement.decor_mut() = old.decor().clone();
    }
    *item = Item::Value(replacement);
}
