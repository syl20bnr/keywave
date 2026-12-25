//! What Keywave and the page of its switch popup say to each other. Both sides
//! compile this file.
use serde::{Deserialize, Serialize};

/// Height of the page in points, at a size of 100%. It is as wide as its screen. The light needs
/// about 100 points around the cards.
pub const HEIGHT: f32 = 332.;

/// How the page looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// The cut metal cards of the app.
    #[default]
    Keywave,
    /// The round neon cards of the website.
    Glow,
}

/// How the card of the computer in use stands out in the Keywave look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Highlight {
    /// It beats like a heart, in size and color.
    Heartbeat,
    /// It fills with the accent while the others step back.
    Spotlight,
    /// Rings leave it and lights run around its edge.
    #[default]
    Beacon,
}

/// How the name of the computer in use moves with the sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Letters hop with the notes behind them and their colors split.
    Hop,
    /// Letters flicker on like neon tubes, then glow with the notes.
    Neon,
    /// Slices of the name slip sideways with the waveform.
    Glitch,
    /// A ripple runs through the name, as high as the sound is loud.
    Ripple,
    /// Letters grow with the notes behind them.
    Swell,
    /// Letters fill up like level meters.
    Fill,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub name: String,
    /// `windows`, `macos` or `linux` when it is known.
    pub os: Option<String>,
}

/// One switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    /// Counts the switches, so the page and Keywave agree on the latest one.
    pub id: u32,
    pub computers: Vec<Computer>,
    pub from: usize,
    pub to: usize,
    pub accent: [u8; 3],
    pub light: bool,
    pub look: Look,
    /// In percent.
    pub size: u32,
    /// Only the Keywave look moves the name.
    pub effect: Effect,
    pub highlight: Highlight,
    /// Time on screen before the popup fades out.
    pub hold_ms: u32,
}

/// The clip that plays, and when its first sample is heard on the clock of
/// Keywave in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playing {
    pub clip: usize,
    pub start: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToPage {
    /// Get clips ready before they play, then answer [`FromPage::Loaded`].
    Load(Vec<usize>),
    Switch(Switch),
    Playing(Playing),
    /// Answers [`FromPage::Clock`]: both clocks at one moment.
    Clock {
        page: f64,
        host: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromPage {
    /// The page listens.
    Ready,
    /// The clips are here and the first frame is behind it, so switches show
    /// without a hitch.
    Loaded,
    /// The time on the page, to compare the two clocks.
    Clock(f64),
    /// The popup of this switch is out of sight.
    Hidden(u32),
}
