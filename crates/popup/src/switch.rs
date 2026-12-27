//! What the popup shows.
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Height of the picture of one row in points, at a size of 100%. The light needs about
/// 100 points around the cards.
pub const HEIGHT: f32 = 332.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    /// Letters hop with the notes behind them and their colors split.
    #[default]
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

impl Effect {
    pub const ALL: [Self; 6] = [
        Self::Hop,
        Self::Neon,
        Self::Glitch,
        Self::Ripple,
        Self::Swell,
        Self::Fill,
    ];
}

/// One switch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switch {
    /// Names, and `windows`, `macos` or `linux` when it is known.
    pub computers: Vec<(String, Option<String>)>,
    /// The column and the row of each. They are side by side without this.
    pub cells: Vec<[i32; 2]>,
    /// The first card is in the middle with the others around it, instead of in
    /// columns and rows. A wave goes from the middle to the card in use, or to all
    /// the others if that is the first one.
    pub ring: bool,
    /// Points between two cards of the Keywave look at a size of 100%.
    pub margin: u8,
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
    pub hold: Duration,
    /// The least width and the least height of all monitors in points.
    pub page: [f32; 2],
    /// Pixels per point of the sharpest monitor.
    pub scale: f32,
}

impl Switch {
    /// Whether a card is a clipboard, which stands for this computer in the ring
    /// of the Keywave look. It has no name.
    pub fn clipboard(&self, card: usize) -> bool {
        self.ring && card == 0 && self.look == Look::Keywave
    }

    /// Whether the light goes to a card.
    pub fn uses(&self, card: usize) -> bool {
        if self.ring && self.to == 0 {
            card != 0
        } else {
            card == self.to
        }
    }
}
