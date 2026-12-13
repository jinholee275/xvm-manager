//! 파일별 경로 패턴과 공통 용어집에서 항목 설명을 찾는다.

use std::collections::{BTreeMap, HashMap};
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
    #[serde(skip)]
    file_index: HashMap<String, Vec<usize>>,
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

pub(crate) fn matching_entry<'a, T: 'a>(
    entries: impl Iterator<Item = &'a T>,
    pattern: impl Fn(&T) -> &[String],
    path: &NodePath,
) -> Option<&'a T> {
    entries
        .filter(|entry| {
            let parts = pattern(entry);
            parts.len() == path.0.len()
                && parts.iter().zip(&path.0).all(|(pattern, segment)| {
                    pattern == "*"
                        || match segment {
                            Seg::Key(key) => pattern == key,
                            Seg::Index(index) => *pattern == index.to_string(),
                        }
                })
        })
        // 와일드카드 수가 같으면 먼저 나온 항목을 사용한다.
        .min_by_key(|entry| pattern(entry).iter().filter(|part| *part == "*").count())
}

pub struct Descriptions {
    lang: Lang,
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
                lang,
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
            lang,
            own: Arc::new(parse(lang, own)),
            en: Arc::new(parse(Lang::En, en)),
            ko: Arc::new(parse(Lang::Ko, ko)),
        }
    }

    pub(crate) fn lang(&self) -> Lang {
        self.lang
    }

    pub fn describe(&self, file: &str, path: &NodePath) -> Option<(&str, DescSource)> {
        // 와일드카드 수가 같으면 언어 우선순위와 각 카탈로그의 기재 순서를 따른다.
        let entry = matching_entry(
            self.matching_files(file).flat_map(|file| &file.entry),
            |entry| &entry.path,
            path,
        );
        if let Some(entry) = entry {
            return Some((&entry.text, DescSource::FilePath));
        }

        let Some(Seg::Key(key)) = path.0.last() else {
            return None;
        };
        self.tables()
            .into_iter()
            .find_map(|table| table.glossary.get(key))
            .map(|text| (text.as_str(), DescSource::Glossary))
    }

    /// 와일드카드 없이 객체 바로 아래를 설명하는 키를 카탈로그 순서대로 모은다.
    pub fn child_keys(&self, file: &str, object: &NodePath) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.matching_files(file)
            .flat_map(|file| &file.entry)
            .filter_map(|entry| {
                let (key, parent) = entry.path.split_last()?;
                (key != "*"
                    && parent.len() == object.0.len()
                    && parent.iter().zip(&object.0).all(|(part, seg)| {
                        part != "*"
                            && match seg {
                                Seg::Key(key) => key == part,
                                Seg::Index(index) => *part == index.to_string(),
                            }
                    })
                    && seen.insert(key))
                .then(|| key.clone())
            })
            .collect()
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
        let name = name.to_ascii_lowercase();
        self.tables().into_iter().flat_map(move |table| {
            table
                .file_index
                .get(&name)
                .into_iter()
                .flatten()
                .map(|&index| &table.file[index])
        })
    }
}

fn parse(lang: Lang, source: &str) -> Table {
    match toml::from_str::<Table>(source) {
        Ok(mut table) => {
            for (index, file) in table.file.iter().enumerate() {
                table
                    .file_index
                    .entry(file.name.to_ascii_lowercase())
                    .or_default()
                    .push(index);
            }
            table
        }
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
        let FileView::Rows(rows) = rows(session, &file.name, &state, None, d) else {
            continue;
        };
        for row in rows {
            if !matches!(
                row.kind,
                RowKind::Editable { .. } | RowKind::Inherited { .. }
            ) {
                continue;
            }
            counts.total += 1;
            counts.described += usize::from(row.help.is_some());
        }
    }
    counts
}
