use std::{
    collections::HashMap,
    sync::{
        LazyLock, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    source: &'static str,
}

pub const LANGUAGES: [Language; 5] = [
    Language {
        code: "en",
        name: "English",
        source: "{}",
    },
    Language {
        code: "es",
        name: "Español",
        source: include_str!("../../../assets/locales/es.json"),
    },
    Language {
        code: "pt",
        name: "Português",
        source: include_str!("../../../assets/locales/pt.json"),
    },
    Language {
        code: "ru",
        name: "Русский",
        source: include_str!("../../../assets/locales/ru.json"),
    },
    Language {
        code: "ja",
        name: "日本語",
        source: include_str!("../../../assets/locales/ja.json"),
    },
];

type Dictionary = HashMap<&'static str, &'static str>;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static LOADED: LazyLock<RwLock<Vec<Option<&'static Dictionary>>>> =
    LazyLock::new(|| RwLock::new(vec![None; LANGUAGES.len()]));

fn parse(source: &str) -> Dictionary {
    let value: serde_json::Value = serde_json::from_str(source).unwrap_or_default();
    let Some(entries) = value.as_object() else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(key, value)| {
            let text = value.as_str()?.trim();
            (!text.is_empty()).then(|| {
                (
                    &*Box::leak(key.clone().into_boxed_str()),
                    &*Box::leak(text.to_string().into_boxed_str()),
                )
            })
        })
        .collect()
}

fn dictionary(index: usize) -> &'static Dictionary {
    if let Some(dictionary) = LOADED.read().ok().and_then(|loaded| loaded[index]) {
        return dictionary;
    }
    let dictionary: &'static Dictionary = Box::leak(Box::new(parse(LANGUAGES[index].source)));
    if let Ok(mut loaded) = LOADED.write() {
        loaded[index] = Some(dictionary);
    }
    dictionary
}

pub fn language_index(code: &str) -> usize {
    LANGUAGES
        .iter()
        .position(|language| language.code.eq_ignore_ascii_case(code))
        .unwrap_or(0)
}

pub fn set_language(code: &str) {
    let index = language_index(code);
    if index != 0 {
        dictionary(index);
    }
    CURRENT.store(index, Ordering::Relaxed);
}

pub fn current() -> Language {
    LANGUAGES[CURRENT.load(Ordering::Relaxed).min(LANGUAGES.len() - 1)]
}

pub fn system_language() -> &'static str {
    let raw = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_default();
    let code = raw
        .split(['_', '.', '-'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    LANGUAGES[language_index(&code)].code
}

pub fn t(text: &'static str) -> &'static str {
    let index = CURRENT.load(Ordering::Relaxed);
    if index == 0 {
        return text;
    }
    dictionary(index).get(text).copied().unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_parse_and_switch() {
        for language in LANGUAGES {
            let parsed = parse(language.source);
            if language.code != "en" {
                assert!(!parsed.is_empty(), "{} has no entries", language.code);
            }
        }
        set_language("es");
        assert_eq!(current().code, "es");
        assert_eq!(t("zz missing key"), "zz missing key");
        set_language("en");
        assert_eq!(t("Cancel"), "Cancel");
    }
}
