//! Device snapshots are public. Discovery Keys travel only in explicit
//! commands and replies on the settings window's private pipes.
pub mod chrome;
mod controls;
mod places;
pub mod update;
mod view;
pub use controls::{Controls, Mode, Recipients, Rule};
pub use relay_desktop::{Highlight, Language, Look};
pub use relay_keyboard::{Shortcut, Vibe};
pub use relay_links::{DiscoveryIssue, DiscoveryKey, Layout, MOST_PLACES};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf, time::Duration};
pub use view::{Panel, language_selector, run_panel, set_language};

pub type Id = [u8; 32];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Signal,
    Mint,
    Iris,
    Sunset,
    Sky,
}

impl Accent {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Signal => [226, 37, 56],
            Self::Mint => [98, 245, 202],
            Self::Iris => [184, 160, 255],
            Self::Sunset => [255, 157, 121],
            Self::Sky => [100, 200, 255],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    pub name: String,
    #[serde(default = "enabled")]
    pub start_at_login: bool,
    pub accent: Accent,
    /// Of the accent in percent. 0 is gray, 100 is the accent as it comes.
    #[serde(default = "full_saturation")]
    pub saturation: u8,
    /// The background unless `system_theme` is on. Earlier releases know
    /// only this field, so it always holds a usable choice.
    pub light: bool,
    /// Follow the light or dark mode of the desktop.
    #[serde(default)]
    pub system_theme: bool,
    pub duration_ms: u32,
    /// How the switch popup looks on Windows.
    #[serde(default)]
    pub look: Look,
    /// How the computer in use stands out in the Keywave look.
    #[serde(default)]
    pub highlight: Highlight,
    /// Size of the switch popup and of the clipboard list in percent.
    #[serde(default = "overlay_size")]
    pub overlay_size: u32,
    #[serde(default = "enabled")]
    pub show_focus: bool,
    #[serde(default = "relay_desktop::default_monochrome_tray")]
    pub monochrome_tray: bool,
    #[serde(default)]
    pub controls: Controls,
    #[serde(default)]
    pub sound: bool,
    #[serde(default)]
    pub vibe: Vibe,
    /// Loudness of the switch sound in percent.
    #[serde(default = "full_volume")]
    pub volume: u8,
    /// French instead of English, the only languages of older versions.
    #[serde(default)]
    french: bool,
    /// Any other language.
    #[serde(default)]
    language: Option<Language>,
    /// Where to save clipboards from other computers, unless in the default
    /// folder.
    #[serde(default)]
    pub clipboard_folder: Option<PathBuf>,
    /// When to delete clipboards from other computers, if ever.
    #[serde(default)]
    pub clipboard_expiry: Option<Expiry>,
}

/// How long to keep a received clipboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Expiry {
    pub amount: u32,
    pub unit: TimeUnit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeUnit {
    Minutes,
    Hours,
    Days,
}

impl Expiry {
    pub const LIMIT: u32 = 999;

    pub fn duration(self) -> Duration {
        let unit = match self.unit {
            TimeUnit::Minutes => 60,
            TimeUnit::Hours => 60 * 60,
            TimeUnit::Days => 24 * 60 * 60,
        };
        Duration::from_secs(u64::from(self.amount) * unit)
    }
}

fn enabled() -> bool {
    true
}

/// Longest name of a computer in characters.
pub const NAME_LIMIT: usize = 12;
/// Names from before that limit stay valid until someone changes them.
const OLD_NAME_LIMIT: usize = 24;

fn overlay_size() -> u32 {
    130
}

fn full_saturation() -> u8 {
    100
}

fn full_volume() -> u8 {
    100
}

impl Preferences {
    pub fn new(name: String) -> Self {
        Self {
            name,
            start_at_login: enabled(),
            accent: Accent::Signal,
            saturation: full_saturation(),
            light: true,
            system_theme: true,
            duration_ms: 1350,
            look: Look::default(),
            highlight: Highlight::default(),
            overlay_size: overlay_size(),
            show_focus: true,
            monochrome_tray: relay_desktop::default_monochrome_tray(),
            controls: Controls::default(),
            sound: false,
            vibe: Vibe::default(),
            volume: full_volume(),
            french: false,
            language: None,
            clipboard_folder: None,
            clipboard_expiry: None,
        }
    }

    pub const MOST_SATURATION: u8 = 200;

    /// The accent with its saturation. It stays about as bright.
    pub fn accent_rgb(&self) -> [u8; 3] {
        let rgb = self.accent.rgb().map(f32::from);
        let gray = 0.3 * rgb[0] + 0.59 * rgb[1] + 0.11 * rgb[2];
        let saturation = f32::from(self.saturation) / 100.;
        rgb.map(|c| (gray + (c - gray) * saturation).round() as u8)
    }

    pub fn language(&self) -> Language {
        self.language.unwrap_or(if self.french {
            Language::French
        } else {
            Language::English
        })
    }

    pub fn set_language(&mut self, language: Language) {
        self.french = language == Language::French;
        let old = matches!(language, Language::English | Language::French);
        self.language = (!old).then_some(language);
    }

    /// The chosen folder, or Keywave in the downloads.
    pub fn clipboard_folder(&self) -> PathBuf {
        self.clipboard_folder.clone().unwrap_or_else(|| {
            let folders = directories::UserDirs::new();
            let home = |f: &directories::UserDirs| {
                f.download_dir().unwrap_or(f.home_dir()).join("Keywave")
            };
            folders.as_ref().map_or_else(|| "Keywave".into(), home)
        })
    }

    /// Show a folder for clipboards. It only appears with the first of them.
    pub fn open_folder(folder: &std::path::Path) -> io::Result<()> {
        std::fs::create_dir_all(folder)?;
        open::that_detached(folder)
    }

    /// Whether to show light colors on a desktop that is light or not.
    pub fn is_light(&self, system: bool) -> bool {
        if self.system_theme {
            system
        } else {
            self.light
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.controls.options().validate()?;
        if self
            .controls
            .rules
            .iter()
            .any(|(_, r)| !(25..=300).contains(&r.speed))
        {
            return Err("Pointer speed must be between 25% and 300%.".into());
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > OLD_NAME_LIMIT
            || self.name.chars().any(char::is_control)
        {
            return Err("Use 1 to 12 characters for the computer name.".into());
        }
        if !matches!(self.duration_ms, 750 | 1350 | 2500) {
            return Err("Choose a display duration.".into());
        }
        if !(50..=300).contains(&self.overlay_size) {
            return Err("Choose an overlay size.".into());
        }
        if (self.clipboard_folder.as_ref()).is_some_and(|folder| !folder.is_absolute()) {
            return Err("Choose a folder for received clipboards.".into());
        }
        if (self.clipboard_expiry).is_some_and(|e| !(1..=Expiry::LIMIT).contains(&e.amount)) {
            return Err("Choose a time from 1 to 999.".into());
        }
        if self.saturation > Self::MOST_SATURATION {
            return Err("Saturation must be between 0% and 200%.".into());
        }
        if self.volume > 100 {
            return Err("Volume must be between 0% and 100%.".into());
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Computer {
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    pub trusted: bool,
    pub online: bool,
    pub ready: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub local: Id,
    pub preferences: Preferences,
    pub target: Id,
    /// Other recipients can see the active display even without a direct
    /// link to that machine. This field never authorizes an input route.
    #[serde(default)]
    pub announced_name: String,
    pub peers: Vec<Computer>,
    pub notice: Option<String>,
    /// Shared by all computers. See [`Snapshot::places`].
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub runtime: Runtime,
}

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Runtime {
    pub paused: bool,
    pub receiving: Option<Id>,
    pub receive_only: Vec<Id>,
    pub update: UpdateStatus,
    #[serde(default)]
    pub dismissed_update: Option<String>,
    pub check_id: u64,
    /// Whether to show the one invitation to sponsor Keywave.
    #[serde(default)]
    pub support: bool,
    pub setup: bool,
    #[serde(default)]
    pub input_blocked: bool,
    pub permissions: Vec<String>,
    pub last_connected: Vec<(Id, u64)>,
    pub lan: Option<bool>,
    #[serde(default)]
    pub discovery_issue: Option<DiscoveryIssue>,
    pub incompatible: bool,
    pub private: bool,
    /// Whether the desktop uses light windows.
    #[serde(default)]
    pub system_light: bool,
    /// The answer to the last [`Command::Record`], with its number. Without a
    /// shortcut, the person pressed Esc or nothing at all.
    #[serde(default)]
    pub recorded: Option<(u64, Option<Shortcut>)>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Current,
    Available(update::Release),
    Installing,
    Failed(String),
}

impl Snapshot {
    pub fn is_light(&self) -> bool {
        self.preferences.is_light(self.runtime.system_light)
    }

    pub fn can_send(&self, id: Id) -> bool {
        !self.runtime.receive_only.contains(&id)
    }

    /// The computers that the shortcut goes through, from this one on.
    pub fn cycle(&self) -> Vec<Id> {
        let mut ids = self.ordered(|id| self.can_send(id));
        let here = ids.iter().position(|id| *id == self.local).unwrap();
        ids.rotate_left(here);
        ids
    }

    /// The computers that share a keyboard and mouse with this one, by place.
    /// Some only control this one, so the shortcut skips them here.
    pub fn sharing(&self) -> Vec<Id> {
        let controls = &self.preferences.controls;
        self.ordered(|id| self.can_send(id) || controls.rule(id).receive)
    }

    fn ordered(&self, keep: impl Fn(Id) -> bool) -> Vec<Id> {
        let here = |id| self.peers.iter().any(|p| p.id == id && p.ready && keep(id));
        let mut ids = self.by_place();
        ids.retain(|id| *id == self.local || here(*id));
        ids
    }

    pub fn target_name(&self) -> &str {
        if self.target == self.local {
            return &self.preferences.name;
        }
        self.peers
            .iter()
            .find(|peer| peer.ready && peer.id == self.target)
            .map_or(&self.announced_name, |peer| &peer.name)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    Trust(Id, bool),
    PairOutbound(Id),
    Preview(Preferences),
    Save(Preferences),
    /// Move the first computer to a side of the second one, or swap them. See
    /// [`Snapshot::arranged`].
    Arrange(Id, Id, [i8; 2]),
    /// Change the space between the tiles of the switch popup.
    Space(u8),
    RequestDiscoveryKey,
    SetDiscoveryKey(DiscoveryKey),
    RegenerateDiscoveryKey,
    CheckUpdate,
    DismissUpdate(String),
    InstallUpdate(String),
    /// Report the next shortcut pressed in [`Runtime::recorded`].
    Record(u64),
    StopRecording,
    Pause,
    CheckAccess,
    Retry,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DiscoveryReply {
    Current(DiscoveryKey),
    Changed(DiscoveryKey),
    Error(String),
}

pub fn pairing_code(a: Id, b: Id) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(b"keywave/pair/v1")
        .chain_update(a.min(b))
        .chain_update(a.max(b))
        .finalize();
    digest[..16]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_survive_a_round_trip_and_old_profiles_keep_theirs() {
        let mut p = Preferences::new("Desk".into());
        let fresh = p.clone();
        for &language in Language::ALL {
            p.set_language(language);
            let json = serde_json::to_string(&p).unwrap();
            let read: Preferences = serde_json::from_str(&json).unwrap();
            assert_eq!(read.language(), language);
        }
        p.set_language(Language::English);
        assert_eq!(p, fresh);
        p.set_language(Language::French);
        let mut old = serde_json::to_value(&p).unwrap();
        old.as_object_mut().unwrap().remove("language");
        let old: Preferences = serde_json::from_value(old).unwrap();
        assert_eq!(old.language(), Language::French);
    }

    #[test]
    fn panel_cannot_issue_switch_commands() {
        for action in ["Next", "Home"] {
            assert!(serde_json::from_value::<Command>(action.into()).is_err());
        }
    }

    #[test]
    fn pair_code_is_symmetric_and_bound_to_both_keys() {
        assert_eq!(
            pairing_code([1; 32], [2; 32]),
            pairing_code([2; 32], [1; 32])
        );
        assert_ne!(
            pairing_code([1; 32], [2; 32]),
            pairing_code([3; 32], [2; 32])
        );
    }
    #[test]
    fn shortcuts_must_be_distinct_even_for_offline_computers() {
        let mut p = Preferences::new("Desk".into());
        p.controls.set_rule(
            [1; 32],
            Rule {
                shortcut: Shortcut::function(8),
                ..Default::default()
            },
        );
        assert!(p.validate().is_err());
        p.controls.next = Shortcut::function(1).unwrap();
        assert!(p.validate().is_ok());
    }

    #[test]
    fn the_clipboard_goes_to_none_all_or_the_selected_computers() {
        let (a, b) = ([1; 32], [2; 32]);
        let mut p = Preferences::new("Desk".into());
        let send = Rule {
            send: true,
            ..Default::default()
        };
        p.controls.set_rule(a, send);
        for (recipients, expected) in [
            (Recipients::None, [false, false]),
            (Recipients::All, [true, true]),
            (Recipients::Selected, [true, false]),
        ] {
            p.controls.recipients = recipients;
            assert_eq!([a, b].map(|id| p.controls.sends_to(id)), expected);
        }
        // Older profiles may use F7 for something else.
        p.controls.next = Shortcut::function(7).unwrap();
        assert!(p.validate().is_err());
        p.controls.recipients = Recipients::None;
        assert!(p.validate().is_ok());
        assert!(p.clipboard_folder().ends_with("Keywave"));
        let unit = TimeUnit::Days;
        for (amount, valid) in [(0, false), (1, true), (999, true), (1000, false)] {
            p.clipboard_expiry = Some(Expiry { amount, unit });
            assert_eq!(p.validate().is_ok(), valid, "{amount}");
        }
        p.clipboard_expiry = Some(Expiry { amount: 2, unit });
        assert_eq!(
            p.clipboard_expiry.unwrap().duration(),
            Duration::from_secs(172_800)
        );
        p.clipboard_folder = Some("relative".into());
        assert!(p.validate().is_err());
    }

    #[test]
    fn the_background_follows_the_desktop_unless_another_is_chosen() {
        let mut p = Preferences::new("Desk".into());
        let mut saved = serde_json::to_value(&p).unwrap();
        // Profiles from before this choice keep their background.
        saved.as_object_mut().unwrap().remove("system_theme");
        let old: Preferences = serde_json::from_value(saved).unwrap();
        assert!(p.system_theme && !old.system_theme);
        for light in [true, false] {
            p.light = light;
            p.system_theme = false;
            assert_eq!([true, false].map(|system| p.is_light(system)), [light; 2]);
            p.system_theme = true;
            assert_eq!(
                [true, false].map(|system| p.is_light(system)),
                [true, false]
            );
        }
    }

    #[test]
    fn old_profiles_use_the_platform_tray_default_until_overridden() {
        let mut profile = serde_json::to_value(Preferences::new("Desk".into())).unwrap();
        profile.as_object_mut().unwrap().remove("monochrome_tray");
        let mut p: Preferences = serde_json::from_value(profile).unwrap();
        assert_eq!(p.monochrome_tray, relay_desktop::default_monochrome_tray());
        p.monochrome_tray = !p.monochrome_tray;
        let saved: Preferences = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(saved.monochrome_tray, p.monochrome_tray);
    }

    #[test]
    fn validates_names_by_character_count() {
        for wrong in [" ", "line\nbreak", &"x".repeat(25)] {
            assert!(Preferences::new(wrong.into()).validate().is_err());
        }
        assert!(Preferences::new("鍵".repeat(24)).validate().is_ok());
    }
}
