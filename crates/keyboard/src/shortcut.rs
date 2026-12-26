//! A key that runs a command, alone or with modifiers.
use crate::{codes, platform};
use serde::{Deserialize, Serialize};
use std::fmt;

const CTRL: u8 = 1;
const ALT: u8 = 1 << 1;
const SHIFT: u8 = 1 << 2;
const META: u8 = 1 << 3;

/// Every modifier key, left before right.
const KEYS: [(u16, u8); 8] = [
    (29, CTRL),
    (97, CTRL),
    (56, ALT),
    (100, ALT),
    (42, SHIFT),
    (54, SHIFT),
    (125, META),
    (126, META),
];

#[cfg(target_os = "macos")]
const NAMES: [(u8, &str); 4] = [
    (CTRL, "Ctrl"),
    (ALT, "Option"),
    (SHIFT, "Shift"),
    (META, "Cmd"),
];
#[cfg(windows)]
const NAMES: [(u8, &str); 4] = [
    (CTRL, "Ctrl"),
    (ALT, "Alt"),
    (SHIFT, "Shift"),
    (META, "Win"),
];
#[cfg(target_os = "linux")]
const NAMES: [(u8, &str); 4] = [
    (CTRL, "Ctrl"),
    (ALT, "Alt"),
    (SHIFT, "Shift"),
    (META, "Super"),
];

/// The modifier keys that are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// Whether `code` is a modifier key.
    pub fn is_key(code: u16) -> bool {
        KEYS.iter().any(|(key, _)| *key == code)
    }

    /// Follow a key. Any other key changes nothing.
    pub fn key(&mut self, code: u16, down: bool) {
        if let Some(index) = KEYS.iter().position(|(key, _)| *key == code) {
            let bit = 1 << index;
            self.0 = if down { self.0 | bit } else { self.0 & !bit };
        }
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Which modifiers are down, no matter on which side.
    fn mask(self) -> u8 {
        KEYS.iter()
            .enumerate()
            .filter(|(index, _)| self.0 & (1 << index) != 0)
            .fold(0, |mask, (_, (_, modifier))| mask | modifier)
    }

    /// Whether releasing them alone would open a menu on Windows.
    #[cfg(windows)]
    pub fn opens_menu(self) -> bool {
        self.mask() & (ALT | META) != 0
    }

    /// The keys that are down.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn keys(self) -> impl Iterator<Item = u16> {
        KEYS.iter()
            .enumerate()
            .filter(move |(index, _)| self.0 & (1 << index) != 0)
            .map(|(_, (key, _))| *key)
    }
}

/// A physical key and the modifiers to hold with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Shortcut {
    modifiers: u8,
    key: u16,
}

impl Shortcut {
    /// `None` for a mouse button, a modifier alone or Caps Lock.
    pub fn new(key: u16, modifiers: Modifiers) -> Option<Self> {
        let shortcut = Self {
            modifiers: modifiers.mask(),
            key,
        };
        shortcut.is_valid().then_some(shortcut)
    }

    /// A key from F1 to F12 alone.
    pub fn function(number: u8) -> Option<Self> {
        let key = match number {
            1..=10 => 58 + u16::from(number),
            11 | 12 => 76 + u16::from(number),
            _ => return None,
        };
        Some(Self { modifiers: 0, key })
    }

    /// The number of a key from F1 to F12 alone.
    pub fn function_number(self) -> Option<u8> {
        (1..=12).find(|number| Self::function(*number) == Some(self))
    }

    /// Whether this is Esc alone, which leaves a list or a prompt.
    pub fn is_escape(self) -> bool {
        self.modifiers == 0 && self.key == 1
    }

    pub(crate) fn is_valid(self) -> bool {
        self.modifiers < 16
            && codes::known(self.key)
            && !codes::button(self.key)
            && !Modifiers::is_key(self.key)
            && self.key != codes::CAPS_LOCK
    }

    /// Whether `key` runs this. A modifier stuck or held by accident must not
    /// get in the way of a function key, so [`Self::is_exact`] decides
    /// between two that match.
    pub(crate) fn matches(self, key: u16, held: Modifiers) -> bool {
        self.is_exact(key, held) || (self.key == key && self.function_number().is_some())
    }

    /// Whether this is held with Shift, which it does not have itself.
    pub(crate) fn is_shifted(self, key: u16, held: Modifiers) -> bool {
        self.modifiers & SHIFT == 0 && self.key == key && self.modifiers | SHIFT == held.mask()
    }

    pub(crate) fn is_exact(self, key: u16, held: Modifiers) -> bool {
        self.key == key && self.modifiers == held.mask()
    }
}

/// The name of the key on the current keyboard layout.
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in NAMES {
            if self.modifiers & modifier != 0 {
                write!(f, "{name}+")?;
            }
        }
        if let Some(name) = codes::name(self.key) {
            return f.write_str(name);
        }
        if let Some(character) = platform::character(self.key) {
            return write!(f, "{}", character.to_uppercase());
        }
        match codes::american(self.key) {
            Some(character) => write!(f, "{character}"),
            None => write!(f, "Key {}", self.key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(codes: &[u16]) -> Modifiers {
        let mut held = Modifiers::default();
        codes.iter().for_each(|code| held.key(*code, true));
        held
    }

    #[test]
    fn both_sides_of_a_modifier_count_until_the_last_one_is_up() {
        let mut keys = held(&[42, 54]);
        let shortcut = Shortcut::new(37, held(&[54])).unwrap();
        assert!(shortcut.is_exact(37, keys));
        keys.key(42, false);
        assert!(shortcut.is_exact(37, keys));
        keys.key(54, false);
        assert!(keys.is_empty() && !shortcut.matches(37, keys));
    }

    #[test]
    fn only_function_keys_ignore_extra_modifiers() {
        let k = Shortcut::new(37, held(&[29])).unwrap();
        assert!(!k.matches(37, held(&[29, 42])));
        let f8 = Shortcut::function(8).unwrap();
        assert!(f8.matches(66, held(&[42])) && !f8.is_exact(66, held(&[42])));
    }

    #[test]
    fn modifiers_buttons_and_unknown_keys_are_no_shortcuts() {
        for code in [0, 29, 126, codes::CAPS_LOCK, codes::LEFT, 200] {
            assert_eq!(Shortcut::new(code, Modifiers::default()), None);
        }
        assert!(
            !Shortcut {
                modifiers: 16,
                key: 37
            }
            .is_valid()
        );
        assert_eq!(Shortcut::function(0), None);
        assert_eq!(Shortcut::function(13), None);
    }

    #[test]
    fn every_key_has_a_name_of_its_own() {
        let mut names = std::collections::BTreeSet::new();
        for code in 0..=codes::MAX {
            if Shortcut::new(code, Modifiers::default()).is_some() {
                let name = codes::name(code).map(str::to_owned);
                let name = name.or_else(|| codes::american(code).map(String::from));
                assert!(names.insert(name.unwrap_or_else(|| panic!("no name for {code}"))));
            }
        }
        for number in 1..=12 {
            let shortcut = Shortcut::function(number).unwrap();
            assert_eq!(shortcut.function_number(), Some(number));
            assert_eq!(shortcut.to_string(), format!("F{number}"));
        }
        let all = Shortcut::new(57, held(&[29, 56, 42, 125])).unwrap();
        assert!(all.to_string().ends_with("+Space"));
        assert_eq!(all.to_string().matches('+').count(), 4);
    }
}
