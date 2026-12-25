//! System fonts for every interface language.
use crate::i18n::Language;
use cosmic_text::{
    Fallback, FontSystem, PlatformFallback, Stretch, Style, Weight,
    fontdb::{Database, FaceInfo},
};
use unicode_script::Script;

/// A plain font for Latin, Greek and Cyrillic, by preference.
const SANS: &[&str] = &["Segoe UI", "Helvetica Neue", "Noto Sans", "DejaVu Sans"];
const THAI: &[&str] = &["Thonburi", "Leelawadee UI", "Noto Sans Thai"];
const DEVANAGARI: &[&str] = &["Kohinoor Devanagari", "Nirmala UI", "Noto Sans Devanagari"];
const KOREAN: &[&str] = &[
    "Apple SD Gothic Neo",
    "Malgun Gothic",
    "Noto Sans CJK KR",
    "Noto Sans KR",
];
const JAPANESE: &[&str] = &[
    "Hiragino Sans",
    "Yu Gothic UI",
    "Yu Gothic",
    "Meiryo",
    "Noto Sans CJK JP",
    "Noto Sans JP",
];
const TRADITIONAL: &[&str] = &[
    "PingFang TC",
    "Heiti TC",
    "Microsoft JhengHei UI",
    "Noto Sans CJK TC",
    "Noto Sans TC",
];
const SIMPLIFIED: &[&str] = &[
    "PingFang SC",
    "Hiragino Sans GB",
    "Microsoft YaHei UI",
    "Noto Sans CJK SC",
    "Noto Sans SC",
];

/// Fonts for scripts that the main font lacks, on every platform.
struct Fallbacks;

impl Fallback for Fallbacks {
    fn common_fallback(&self) -> &[&'static str] {
        PlatformFallback.common_fallback()
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        match (script, locale) {
            (Script::Thai, _) => THAI,
            (Script::Devanagari, _) => DEVANAGARI,
            (Script::Hangul, _) | (Script::Han, "ko") => KOREAN,
            (Script::Hiragana | Script::Katakana, _) | (Script::Han, "ja") => JAPANESE,
            (Script::Han, "zh-TW") => TRADITIONAL,
            (Script::Han, _) => SIMPLIFIED,
            _ => PlatformFallback.script_fallback(script, locale),
        }
    }
}

/// Fonts for texts in `language` from an already loaded database.
pub fn fonts(language: Language, mut db: Database) -> FontSystem {
    for family in [
        SANS,
        THAI,
        DEVANAGARI,
        KOREAN,
        JAPANESE,
        TRADITIONAL,
        SIMPLIFIED,
    ]
    .concat()
    {
        fill_weights(&mut db, family);
    }
    let locale = language.font_locale().into();
    FontSystem::new_with_locale_and_db_and_fallback(locale, db, Fallbacks)
}

/// A fallback must have the exact weight of the text, or a word gets its
/// characters from any font that does. Offer the nearest face instead.
fn fill_weights(db: &mut Database, family: &str) {
    let faces: Vec<FaceInfo> = db
        .faces()
        .filter(|face| face.style == Style::Normal && face.stretch == Stretch::Normal)
        .filter(|face| face.families.iter().any(|(name, _)| name == family))
        .cloned()
        .collect();
    for weight in [
        Weight::NORMAL,
        Weight::MEDIUM,
        Weight::SEMIBOLD,
        Weight::BOLD,
    ] {
        let nearest = faces.iter().min_by_key(|f| f.weight.0.abs_diff(weight.0));
        if let Some(face) = nearest.filter(|face| face.weight != weight) {
            db.push_face_info(FaceInfo {
                weight,
                ..face.clone()
            });
        }
    }
}

/// Load the fonts of the system.
pub(crate) fn load(language: Language) -> FontSystem {
    let mut db = Database::new();
    db.load_system_fonts();
    let found = |name: &str| {
        db.faces()
            .any(|face| face.families.iter().any(|(family, _)| family == name))
    };
    if let Some(&sans) = SANS.iter().find(|name| found(name)) {
        db.set_sans_serif_family(sans);
    }
    fonts(language, db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_weights_use_the_nearest_face_once() {
        let mut db = Database::new();
        db.load_system_fonts();
        let mut weights = |family: &str| {
            fill_weights(&mut db, family);
            let count = db.len();
            fill_weights(&mut db, family);
            assert_eq!(db.len(), count);
            db.faces()
                .filter(|face| face.families.iter().any(|(name, _)| name == family))
                .map(|face| face.weight.0)
                .collect::<Vec<_>>()
        };
        for family in SANS.iter().chain(THAI).chain(SIMPLIFIED) {
            let weights = weights(family);
            // Not every system has every font.
            if !weights.is_empty() {
                assert!([400, 500, 600, 700].iter().all(|w| weights.contains(w)));
            }
        }
    }
}
