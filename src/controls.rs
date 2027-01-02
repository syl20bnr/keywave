//! Shortcuts and what each computer may do.
use crate::Id;
use relay_keyboard::Shortcut;
use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;

fn function(number: u8) -> Shortcut {
    Shortcut::function(number).expect("a key from F1 to F12")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct Controls {
    pub next: Shortcut,
    pub home: Shortcut,
    pub mode: Mode,
    /// Stable udev links disabled in Keywave, independent of Linux grants.
    #[cfg(target_os = "linux")]
    pub ignored_inputs: BTreeSet<String>,
    /// Shortcut that sends the clipboard, while `recipients` allows any.
    pub share: Shortcut,
    pub recipients: Recipients,
    pub order: Vec<Id>,
    pub rules: Vec<(Id, Rule)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Both,
    Keyboard,
    Mouse,
}

/// Computers that can get the clipboard of this one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recipients {
    #[default]
    None,
    All,
    /// Those with [`Rule::send`].
    Selected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub shortcut: Option<Shortcut>,
    pub receive: bool,
    pub speed: u16,
    pub clipboard: bool,
    pub clipboard_files: bool,
    pub send: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            shortcut: None,
            receive: true,
            speed: 100,
            clipboard: false,
            clipboard_files: false,
            send: false,
        }
    }
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            next: function(8),
            home: function(9),
            mode: Mode::Both,
            #[cfg(target_os = "linux")]
            ignored_inputs: BTreeSet::new(),
            share: function(7),
            recipients: Recipients::None,
            order: vec![],
            rules: vec![],
        }
    }
}

impl Controls {
    pub fn options(&self) -> relay_keyboard::Options {
        relay_keyboard::Options {
            next: self.next,
            home: self.home,
            direct: self.rules.iter().filter_map(|(_, r)| r.shortcut).collect(),
            // Leave the key to other applications while it has no use here.
            share: (self.recipients != Recipients::None).then_some(self.share),
            keyboard: self.mode != Mode::Mouse,
            mouse: self.mode != Mode::Keyboard,
            #[cfg(target_os = "linux")]
            ignored_inputs: self.ignored_inputs.clone(),
        }
    }

    pub fn sends_to(&self, peer: Id) -> bool {
        match self.recipients {
            Recipients::None => false,
            Recipients::All => true,
            Recipients::Selected => self.rule(peer).send,
        }
    }

    pub fn rule(&self, peer: Id) -> Rule {
        self.rules
            .iter()
            .find(|(id, _)| *id == peer)
            .map(|(_, r)| *r)
            .unwrap_or_default()
    }

    pub fn set_rule(&mut self, peer: Id, rule: Rule) {
        self.rules.retain(|(id, _)| *id != peer);
        if rule != Rule::default() {
            self.rules.push((peer, rule));
        }
    }
}

/// [`Controls`] in the profile. Versions before 1.1.2 know only the numbers of
/// function keys and must still open it, as a failed update returns to them.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    next: u8,
    home: u8,
    mode: Mode,
    #[cfg(target_os = "linux")]
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    ignored_inputs: BTreeSet<String>,
    share: u8,
    recipients: Recipients,
    order: Vec<Id>,
    rules: Vec<(Id, StoredRule)>,
    /// What the numbers stand for, unless an earlier version wrote them.
    keys: Option<Keys>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Keys {
    next: Shortcut,
    home: Shortcut,
    share: Shortcut,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
struct StoredRule {
    shortcut: Option<u8>,
    receive: bool,
    speed: u16,
    clipboard: bool,
    clipboard_files: bool,
    send: bool,
    key: Option<Shortcut>,
}

/// The clipboard key of versions 1.1.0 and 1.1.1.
const OLD_SHARE: u8 = 10;

impl Default for Stored {
    fn default() -> Self {
        Self {
            share: OLD_SHARE,
            keys: None,
            ..Controls::default().into()
        }
    }
}

impl Default for StoredRule {
    fn default() -> Self {
        Rule::default().into()
    }
}

impl From<Controls> for Stored {
    fn from(controls: Controls) -> Self {
        let keys = Keys {
            next: controls.next,
            home: controls.home,
            share: controls.share,
        };
        let shortcuts = [keys.next, keys.home, keys.share];
        let mut taken: Vec<_> = (shortcuts.iter())
            .chain(
                controls
                    .rules
                    .iter()
                    .filter_map(|(_, r)| r.shortcut.as_ref()),
            )
            .filter_map(|shortcut| shortcut.function_number())
            .collect();
        // Earlier versions refuse a key that does two things.
        let [next, home, share] = shortcuts.map(|shortcut| {
            shortcut.function_number().unwrap_or_else(|| {
                let free = (1..=12).rev().find(|n| !taken.contains(n)).unwrap_or(12);
                taken.push(free);
                free
            })
        });
        Self {
            next,
            home,
            share,
            keys: Some(keys),
            mode: controls.mode,
            #[cfg(target_os = "linux")]
            ignored_inputs: controls.ignored_inputs,
            recipients: controls.recipients,
            order: controls.order,
            rules: (controls.rules.into_iter())
                .map(|(id, rule)| (id, rule.into()))
                .collect(),
        }
    }
}

impl TryFrom<Stored> for Controls {
    type Error = &'static str;

    fn try_from(stored: Stored) -> Result<Self, Self::Error> {
        let rules = (stored.rules.into_iter())
            .map(|(id, rule)| Rule::try_from(rule).map(|rule| (id, rule)))
            .collect::<Result<Vec<_>, _>>()?;
        let keys = match stored.keys {
            Some(keys) => keys,
            None => {
                let (next, home) = (number(stored.next)?, number(stored.home)?);
                let used = |s| {
                    [next, home].contains(&s) || rules.iter().any(|(_, r)| r.shortcut == Some(s))
                };
                // Nobody chose the old default.
                let share = Some(function(7))
                    .filter(|share| stored.share == OLD_SHARE && !used(*share))
                    .map_or_else(|| number(stored.share), Ok)?;
                Keys { next, home, share }
            }
        };
        Ok(Self {
            next: keys.next,
            home: keys.home,
            share: keys.share,
            mode: stored.mode,
            #[cfg(target_os = "linux")]
            ignored_inputs: stored.ignored_inputs,
            recipients: stored.recipients,
            order: stored.order,
            rules,
        })
    }
}

impl From<Rule> for StoredRule {
    fn from(rule: Rule) -> Self {
        Self {
            shortcut: rule.shortcut.and_then(Shortcut::function_number),
            receive: rule.receive,
            speed: rule.speed,
            clipboard: rule.clipboard,
            clipboard_files: rule.clipboard_files,
            send: rule.send,
            key: rule.shortcut,
        }
    }
}

impl TryFrom<StoredRule> for Rule {
    type Error = &'static str;

    fn try_from(stored: StoredRule) -> Result<Self, Self::Error> {
        Ok(Self {
            shortcut: match stored.key {
                Some(key) => Some(key),
                None => stored.shortcut.map(number).transpose()?,
            },
            receive: stored.receive,
            speed: stored.speed,
            clipboard: stored.clipboard,
            clipboard_files: stored.clipboard_files,
            send: stored.send,
        })
    }
}

fn number(number: u8) -> Result<Shortcut, &'static str> {
    Shortcut::function(number).ok_or("Choose another shortcut.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_keyboard::Modifiers;
    use serde_json::json;

    fn ctrl(key: u16) -> Shortcut {
        let mut held = Modifiers::default();
        held.key(29, true);
        Shortcut::new(key, held).unwrap()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn ignored_inputs_survive_a_profile_reload_without_changing_old_profiles() {
        let mut controls: Controls = serde_json::from_value(json!({})).unwrap();
        assert!(controls.options().ignored_inputs.is_empty());
        assert!(
            serde_json::to_value(&controls)
                .unwrap()
                .get("ignored_inputs")
                .is_none()
        );
        controls.ignored_inputs.insert("usb-board-event-kbd".into());
        let saved = serde_json::to_value(&controls).unwrap();
        let restored: Controls = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.options().ignored_inputs, controls.ignored_inputs);
    }

    #[test]
    fn any_shortcut_survives_a_round_trip_and_leaves_numbers_for_older_versions() {
        let mut controls = Controls {
            next: ctrl(37),
            share: ctrl(46),
            home: function(12),
            ..Controls::default()
        };
        for (id, shortcut) in [(1, function(11)), (2, ctrl(30))] {
            let shortcut = Some(shortcut);
            controls.set_rule(
                [id; 32],
                Rule {
                    shortcut,
                    ..Rule::default()
                },
            );
        }
        let saved = serde_json::to_value(&controls).unwrap();
        assert_eq!(
            serde_json::from_value::<Controls>(saved.clone()).unwrap(),
            controls
        );
        assert_eq!(
            [&saved["next"], &saved["home"], &saved["share"]],
            [10, 12, 9]
        );
        assert_eq!(saved["rules"][0][1]["shortcut"], 11);
        assert_eq!(saved["rules"][1][1]["shortcut"], json!(null));
    }

    #[test]
    fn file_sharing_requires_a_separate_opt_in() {
        let mut controls: Controls = serde_json::from_value(json!({
            "rules": [[vec![1; 32], {"clipboard": true}]]
        }))
        .unwrap();
        let id = [1; 32];
        let rule = controls.rule(id);
        assert!(rule.clipboard && !rule.clipboard_files);
        controls.set_rule(
            id,
            Rule {
                clipboard_files: true,
                ..rule
            },
        );
        let saved = serde_json::to_value(&controls).unwrap();
        assert_eq!(serde_json::from_value::<Controls>(saved).unwrap(), controls);
    }

    #[test]
    fn the_clipboard_key_moves_to_f7_unless_someone_chose_or_needs_another() {
        let read = |value| serde_json::from_value::<Controls>(value).unwrap();
        assert_eq!(read(json!({})), Controls::default());
        assert_eq!(read(json!({"share": 10})).share, function(7));
        assert_eq!(read(json!({"share": 5})).share, function(5));
        assert_eq!(read(json!({"share": 10, "next": 7})).share, function(10));
        let rules = json!([[vec![1; 32], {"shortcut": 7}]]);
        let direct = read(json!({"share": 10, "rules": rules}));
        assert_eq!(direct.share, function(10));
        assert_eq!(direct.rule([1; 32]).shortcut, Some(function(7)));
        let chosen = Controls {
            share: function(10),
            ..Controls::default()
        };
        assert_eq!(read(serde_json::to_value(&chosen).unwrap()), chosen);
        assert!(serde_json::from_value::<Controls>(json!({"next": 13})).is_err());
    }
}
