//! 언어와 무관한 문자열 선택 목록.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;
use xc_core::{NodePath, Seg};

use crate::describe::matching_entry;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Table {
    keys: BTreeMap<String, Vec<String>>,
    file: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    entry: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: Vec<String>,
    values: Vec<String>,
}

pub struct Choices {
    table: &'static Table,
}

impl Choices {
    pub fn builtin() -> &'static Self {
        static CHOICES: OnceLock<Choices> = OnceLock::new();
        static TABLE: OnceLock<Table> = OnceLock::new();
        CHOICES.get_or_init(|| Self {
            table: TABLE.get_or_init(|| {
                toml::from_str(include_str!("../locales/choices.toml")).unwrap_or_else(|error| {
                    tracing::error!(%error, "Could not load bundled choices");
                    Table::default()
                })
            }),
        })
    }

    /// 정적 테스트 TOML로 카탈로그를 만든다. 행에서 빌려 쓰는 목록은 프로세스 수명 동안 유지한다.
    pub fn from_toml(source: &'static str) -> Result<Self, toml::de::Error> {
        let table = toml::from_str(source)?;
        Ok(Self {
            table: Box::leak(Box::new(table)),
        })
    }

    pub fn lookup(&self, file: &str, path: &NodePath) -> Option<&'static [String]> {
        let entries = self
            .table
            .file
            .iter()
            .filter(|entry| entry.name.eq_ignore_ascii_case(file))
            .flat_map(|file| &file.entry);
        if let Some(entry) = matching_entry(entries, |entry| &entry.path, path) {
            return Some(&entry.values);
        }
        let Some(Seg::Key(key)) = path.0.last() else {
            return None;
        };
        self.table.keys.get(key).map(Vec::as_slice)
    }

    /// 파일 패턴과 그 패턴이 제공하는 목록을 기재 순서대로 순회한다.
    pub fn patterns(&self) -> impl Iterator<Item = (&str, &[String], &'static [String])> {
        self.table.file.iter().flat_map(|file| {
            file.entry.iter().map(|entry| {
                (
                    file.name.as_str(),
                    entry.path.as_slice(),
                    entry.values.as_slice(),
                )
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceItem {
    pub value: String,
    pub unknown: bool,
}

/// 현재 표시값이 목록에 없으면 맨 앞에 unknown=true로 둔다.
pub fn choice_items(values: &[String], current: &str) -> Vec<ChoiceItem> {
    let unknown = (!values.iter().any(|value| value == current)).then(|| ChoiceItem {
        value: current.to_string(),
        unknown: true,
    });
    unknown
        .into_iter()
        .chain(values.iter().map(|value| ChoiceItem {
            value: value.clone(),
            unknown: false,
        }))
        .collect()
}
