//! 파일별 경로 패턴과 공통 용어집에서 항목 설명을 찾는다.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use xc_core::{NodePath, Seg};
use xvm_session::Session;

use crate::i18n::Lang;
use crate::tree_model::{FileView, RowKind, TreeState, rows};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Table {
    glossary: BTreeMap<String, String>,
    file: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    title: Option<String>,
    summary: Option<String>,
    #[serde(default)]
    entry: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: Vec<String>,
    text: String,
}

impl Entry {
    fn matches(&self, path: &NodePath) -> bool {
        self.path.len() == path.0.len()
            && self.path.iter().zip(&path.0).all(|(pattern, segment)| {
                pattern == "*"
                    || match segment {
                        Seg::Key(key) => pattern == key,
                        Seg::Index(index) => *pattern == index.to_string(),
                    }
            })
    }

    fn wildcards(&self) -> usize {
        self.path.iter().filter(|segment| *segment == "*").count()
    }
}

pub struct Descriptions {
    own: Arc<Table>,
    en: Arc<Table>,
    ko: Arc<Table>,
}

impl Descriptions {
    pub fn get(lang: Lang) -> &'static Self {
        static CATALOGS: OnceLock<[Descriptions; Lang::ALL.len()]> = OnceLock::new();

        let catalogs = CATALOGS.get_or_init(|| {
            let tables = Lang::ALL.map(|lang| Arc::new(parse(lang, bundled_toml(lang))));
            Lang::ALL.map(|lang| Self {
                own: Arc::clone(&tables[lang.index()]),
                en: Arc::clone(&tables[Lang::En.index()]),
                ko: Arc::clone(&tables[Lang::Ko.index()]),
            })
        });
        &catalogs[lang.index()]
    }

    /// 테스트에서 직접 제공한 TOML로 언어별 카탈로그를 만든다.
    pub fn from_toml(lang: Lang, own: &str, en: &str, ko: &str) -> Self {
        Self {
            own: Arc::new(parse(lang, own)),
            en: Arc::new(parse(Lang::En, en)),
            ko: Arc::new(parse(Lang::Ko, ko)),
        }
    }

    pub fn describe(&self, file: &str, path: &NodePath) -> Option<(String, DescSource)> {
        // 와일드카드 수가 같으면 언어 우선순위와 각 카탈로그의 기재 순서를 따른다.
        let entry = self
            .matching_files(file)
            .flat_map(|file| &file.entry)
            .filter(|entry| entry.matches(path))
            .min_by_key(|entry| entry.wildcards());
        if let Some(entry) = entry {
            return Some((entry.text.clone(), DescSource::FilePath));
        }

        let Some(Seg::Key(key)) = path.0.last() else {
            return None;
        };
        self.tables()
            .into_iter()
            .find_map(|table| table.glossary.get(key))
            .map(|text| (text.clone(), DescSource::Glossary))
    }

    pub fn file_title(&self, file: &str) -> Option<&str> {
        self.matching_files(file)
            .find_map(|file| file.title.as_deref())
    }

    pub fn file_summary(&self, file: &str) -> Option<&str> {
        self.matching_files(file)
            .find_map(|file| file.summary.as_deref())
    }

    /// 다른 언어에서 가져온 항목을 제외하고 이 언어에 직접 적힌 패턴을 순회한다.
    pub fn patterns(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.own.file.iter().flat_map(|file| {
            file.entry
                .iter()
                .map(|entry| (file.name.as_str(), entry.path.as_slice()))
        })
    }

    fn tables(&self) -> [&Table; 3] {
        [&self.own, &self.en, &self.ko]
    }

    fn matching_files(&self, name: &str) -> impl Iterator<Item = &File> {
        self.tables()
            .into_iter()
            .flat_map(|table| &table.file)
            .filter(move |file| file.name.eq_ignore_ascii_case(name))
    }
}

fn parse(lang: Lang, source: &str) -> Table {
    match toml::from_str(source) {
        Ok(table) => table,
        Err(error) => {
            tracing::error!(lang = lang.code(), %error, "Could not read the description catalog");
            Table::default()
        }
    }
}

fn bundled_toml(lang: Lang) -> &'static str {
    match lang {
        Lang::Ko => include_str!("../locales/ko/xvm.toml"),
        Lang::En => include_str!("../locales/en/xvm.toml"),
        Lang::Ru => include_str!("../locales/ru/xvm.toml"),
        Lang::Ja => include_str!("../locales/ja/xvm.toml"),
        Lang::ZhCn => include_str!("../locales/zh-CN/xvm.toml"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescSource {
    FilePath,
    Glossary,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub described: usize,
    pub total: usize,
}

/// 카탈로그에서 설명을 찾을 수 있는 값 행의 수를 센다.
pub fn coverage(session: &Session, d: &Descriptions) -> Coverage {
    let mut counts = Coverage::default();
    for file in session.files() {
        if file.name.eq_ignore_ascii_case("vehicleNames.xc") || file.doc.is_err() {
            continue;
        }
        let mut state = TreeState::default();
        state.expand_all(session, &file.name);
        let FileView::Rows(rows) = rows(session, &file.name, &state, None) else {
            continue;
        };
        for row in rows {
            let (file, path) = match &row.kind {
                RowKind::Editable { .. } => (file.name.as_str(), &row.path),
                RowKind::Inherited { source, .. } => (source.file.as_str(), &source.path),
                _ => continue,
            };
            counts.total += 1;
            counts.described += usize::from(d.describe(file, path).is_some());
        }
    }
    counts
}
