//! The tray and panel live in separate processes. Each applies its own
//! copy of the saved language when it receives a preferences snapshot.
//!
//! Translations are gettext files under `po`, keyed by the English text.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

macro_rules! languages {
    ($($variant:ident $code:literal $name:literal,)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub enum Language {
            #[default]
            #[serde(rename = "en")]
            English,
            $(#[serde(rename = $code)] $variant,)*
        }

        impl Language {
            /// English first, then in the order of a language menu.
            pub const ALL: &[Self] = &[Self::English, $(Self::$variant,)*];

            pub fn code(self) -> &'static str {
                match self {
                    Self::English => "en",
                    $(Self::$variant => $code,)*
                }
            }

            /// The name that its speakers use.
            pub fn name(self) -> &'static str {
                match self {
                    Self::English => "English",
                    $(Self::$variant => $name,)*
                }
            }

            fn catalog(self) -> &'static str {
                match self {
                    Self::English => "",
                    $(Self::$variant => include_str!(concat!("../po/", $code, ".po")),)*
                }
            }
        }
    };
}

languages! {
    Indonesian "id" "Bahasa Indonesia",
    Czech "cs" "Čeština",
    Danish "da" "Dansk",
    German "de" "Deutsch",
    Spanish "es" "Español",
    French "fr" "Français",
    Italian "it" "Italiano",
    Hungarian "hu" "Magyar",
    Dutch "nl" "Nederlands",
    Norwegian "nb" "Norsk",
    Polish "pl" "Polski",
    Portuguese "pt" "Português",
    Romanian "ro" "Română",
    Finnish "fi" "Suomi",
    Swedish "sv" "Svenska",
    Vietnamese "vi" "Tiếng Việt",
    Turkish "tr" "Türkçe",
    Greek "el" "Ελληνικά",
    Russian "ru" "Русский",
    Ukrainian "uk" "Українська",
    Hindi "hi" "हिन्दी",
    Thai "th" "ไทย",
    Korean "ko" "한국어",
    Japanese "ja" "日本語",
    SimplifiedChinese "zh-Hans" "简体中文",
    TraditionalChinese "zh-Hant" "繁體中文",
}

impl Language {
    /// The language of the desktop, or English without a translation for it.
    pub fn system() -> Self {
        sys_locale::get_locale()
            .and_then(|locale| Self::from_locale(&locale))
            .unwrap_or_default()
    }

    /// The best match for a locale such as `fr-CA` or `zh_TW.UTF-8`.
    fn from_locale(locale: &str) -> Option<Self> {
        let locale = locale.to_lowercase();
        let mut parts = locale.split(['-', '_', '.', '@']);
        let language = match parts.next()? {
            "no" | "nn" => "nb",
            "zh" => {
                let traditional = parts.any(|part| matches!(part, "hant" | "tw" | "hk" | "mo"));
                return Some(if traditional {
                    Self::TraditionalChinese
                } else {
                    Self::SimplifiedChinese
                });
            }
            language => language,
        };
        Self::ALL.iter().copied().find(|l| l.code() == language)
    }

    /// The locale that picks the shape of characters which Chinese, Japanese
    /// and Korean share. Names in another alphabet follow the desktop.
    pub(crate) fn font_locale(self) -> &'static str {
        match self {
            Self::Japanese => "ja",
            Self::Korean => "ko",
            Self::TraditionalChinese => "zh-TW",
            Self::SimplifiedChinese => "zh-CN",
            _ => match Self::system() {
                system @ (Self::Japanese | Self::Korean | Self::TraditionalChinese) => {
                    system.font_locale()
                }
                _ => "zh-CN",
            },
        }
    }

    fn texts(self) -> &'static HashMap<&'static str, &'static str> {
        static TEXTS: [OnceLock<HashMap<&str, &str>>; Language::ALL.len()] =
            [const { OnceLock::new() }; Language::ALL.len()];
        TEXTS[self as usize].get_or_init(|| parse(self.catalog()))
    }
}

/// Read the part of the gettext format that the catalogs use. Every text is
/// on one line, without escapes.
fn parse(catalog: &'static str) -> HashMap<&'static str, &'static str> {
    let quoted = |line: &'static str| line.strip_prefix('"')?.strip_suffix('"');
    let mut texts = HashMap::new();
    let mut id = "";
    for line in catalog.lines() {
        if let Some(text) = line.strip_prefix("msgid ").and_then(quoted) {
            id = text;
        } else if let Some(text) = line.strip_prefix("msgstr ").and_then(quoted)
            && !id.is_empty()
            && !text.is_empty()
        {
            texts.insert(id, text);
        }
    }
    texts
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

pub fn set_language(language: Language) {
    CURRENT.store(language as usize, Relaxed);
}

pub fn language() -> Language {
    Language::ALL[CURRENT.load(Relaxed)]
}

/// Translate application copy only. User-assigned names, identifiers,
/// remote release notes and other external strings pass through unchanged.
pub fn tr(text: &str) -> &str {
    language().texts().get(text).copied().unwrap_or(text)
}

/// Translate a text with one `{}` and fill it in.
pub fn tr_with(text: &str, value: impl std::fmt::Display) -> String {
    tr(text).replacen("{}", &value.to_string(), 1)
}

pub fn connected_count(count: usize) -> String {
    if count == 1 {
        tr("1 connected").into()
    } else {
        tr_with("{} connected", count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_language_translates_the_same_texts() {
        let texts = |l: Language| l.texts().keys().copied().collect::<BTreeSet<_>>();
        let expected = texts(Language::French);
        assert!(expected.len() > 200);
        for &language in &Language::ALL[1..] {
            assert_eq!(texts(language), expected, "{language:?}");
            for (id, text) in language.texts() {
                let holes = |text: &str| text.matches("{}").count();
                assert_eq!(holes(id), holes(text), "{language:?} {id}");
                assert!(!text.contains('\\'), "{language:?} {id}");
            }
        }
    }

    #[test]
    fn unknown_texts_pass_through() {
        let french = |text| Language::French.texts().get(text).copied();
        assert_eq!(french("Next computer"), Some("Ordinateur suivant"));
        assert_eq!(french("Codes match"), Some("Codes identiques"));
        assert_eq!(french("F7"), None);
        assert!(Language::English.texts().is_empty());
        assert_eq!(tr_with("Clipboard from {}", "{}"), "Clipboard from {}");
    }

    #[test]
    fn locales_find_their_language() {
        for (locale, language) in [
            ("fr-CA", Some(Language::French)),
            ("de_DE.UTF-8", Some(Language::German)),
            ("nn-NO", Some(Language::Norwegian)),
            ("zh-Hans-SG", Some(Language::SimplifiedChinese)),
            ("zh", Some(Language::SimplifiedChinese)),
            ("zh_TW.UTF-8", Some(Language::TraditionalChinese)),
            ("zh-Hant-HK", Some(Language::TraditionalChinese)),
            ("en-US", Some(Language::English)),
            ("C", None),
            ("", None),
        ] {
            assert_eq!(Language::from_locale(locale), language, "{locale}");
        }
    }
}
