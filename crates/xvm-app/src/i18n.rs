//! 앱에 포함된 언어별 UI 문구를 찾아 자리표시자를 채운다.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ko,
    En,
    Ru,
    Ja,
    ZhCn,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Self::Ko, Self::En, Self::Ru, Self::Ja, Self::ZhCn];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Ko => 0,
            Self::En => 1,
            Self::Ru => 2,
            Self::Ja => 3,
            Self::ZhCn => 4,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ko => "ko",
            Self::En => "en",
            Self::Ru => "ru",
            Self::Ja => "ja",
            Self::ZhCn => "zh-CN",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Self::ALL.into_iter().find(|lang| lang.code() == code)
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Self::Ko => "한국어",
            Self::En => "English",
            Self::Ru => "Русский",
            Self::Ja => "日本語",
            Self::ZhCn => "简体中文",
        }
    }

    fn ui_source(self) -> &'static str {
        match self {
            Self::Ko => include_str!("../locales/ko/ui.toml"),
            Self::En => include_str!("../locales/en/ui.toml"),
            Self::Ru => include_str!("../locales/ru/ui.toml"),
            Self::Ja => include_str!("../locales/ja/ui.toml"),
            Self::ZhCn => include_str!("../locales/zh-CN/ui.toml"),
        }
    }
}

/// 호출부가 제공한 시스템 로캘에서 지원 언어를 고른다.
pub fn detect_system_lang(locale: Option<&str>) -> Lang {
    match locale.and_then(|locale| locale.split(['-', '_']).next()) {
        Some("ko") => Lang::Ko,
        Some("ru") => Lang::Ru,
        Some("ja") => Lang::Ja,
        Some("zh") => Lang::ZhCn,
        _ => Lang::En,
    }
}

type UiTable = BTreeMap<String, String>;

pub struct Catalog {
    lang: Lang,
    own: Arc<UiTable>,
    en: Arc<UiTable>,
    ko: Arc<UiTable>,
}

impl Catalog {
    pub fn get(lang: Lang) -> &'static Catalog {
        static CATALOGS: OnceLock<[Catalog; Lang::ALL.len()]> = OnceLock::new();

        let catalogs = CATALOGS.get_or_init(|| {
            let tables = Lang::ALL.map(|lang| {
                let table = match toml::from_str(lang.ui_source()) {
                    Ok(table) => table,
                    Err(error) => {
                        tracing::error!(lang = lang.code(), %error, "UI 문구를 읽지 못했습니다");
                        UiTable::new()
                    }
                };
                Arc::new(table)
            });
            Lang::ALL.map(|lang| Catalog {
                lang,
                own: Arc::clone(&tables[lang.index()]),
                en: Arc::clone(&tables[Lang::En.index()]),
                ko: Arc::clone(&tables[Lang::Ko.index()]),
            })
        });
        &catalogs[lang.index()]
    }

    pub fn from_tables(lang: Lang, own: UiTable, en: UiTable, ko: UiTable) -> Self {
        Self {
            lang,
            own: Arc::new(own),
            en: Arc::new(en),
            ko: Arc::new(ko),
        }
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    pub fn ui<'a>(&'a self, key: &'a str) -> &'a str {
        let text = self
            .own
            .get(key)
            .or_else(|| self.en.get(key))
            .or_else(|| self.ko.get(key));
        debug_assert!(text.is_some(), "UI 문구 키가 없습니다: {key}");
        text.map_or(key, String::as_str)
    }

    pub fn fmt(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut tail = self.ui(key);
        let mut result = String::with_capacity(tail.len());
        while let Some(open) = tail.find('{') {
            let Some(close) = tail[open + 1..].find('}') else {
                break;
            };
            let close = open + 1 + close;
            let name = &tail[open + 1..close];
            let placeholder = &tail[open..=close];
            let value = args
                .iter()
                .find(|(arg, _)| *arg == name)
                .map_or(placeholder, |(_, value)| *value);
            result.push_str(&tail[..open]);
            result.push_str(value);
            tail = &tail[close + 1..];
        }
        result.push_str(tail);
        result
    }

    /// 현재 언어에 직접 정의된 키 목록을 돌려준다.
    pub fn ui_keys(&self) -> Vec<&str> {
        self.own.keys().map(String::as_str).collect()
    }
}
