//! Works out what each frame of the popup shows.
use std::{collections::HashMap, sync::Arc, time::Duration};

use super::fit;
use super::flight::{self, Flight, Grid};
use super::letters::UNLIT;
use super::light::{Light, MOST_CARDS};
use super::name::{Colors, Moving, Names, Place, Text};
use super::strands::{COUNT, Clip, POINTS, STEP, Strands};
use super::switch::{HEIGHT, Highlight, Look, Switch};

/// Seconds to appear and to disappear.
const RISE: f32 = 0.12;
const FALL: f32 = 0.4;
/// Longest step between two frames in seconds. After a pause the light goes on
/// from where it was, without a jump.
const LONGEST: f64 = 0.034;
/// Points on both sides of the cards for their light, at a size of 100%.
const MARGIN: f32 = 118.;

pub const INK: [u8; 3] = [25, 29, 37];
pub const WHITE: [u8; 3] = [255; 3];

/// Draws the text of the names.
pub trait Pen {
    /// Draw a name of the size `em` in pixels, on lines of `width` if it takes
    /// more than one. Only a name that moves needs its `glow`.
    fn write(&mut self, name: &str, em: f32, width: Option<f32>, glow: bool) -> Text;
}

/// How the text and the logo of a card look.
#[derive(Clone, Copy, Debug, Default)]
pub struct Card {
    /// Opacity of what is on the card.
    pub lit: f32,
    pub ink: [u8; 3],
    /// How far the logo hops, in points.
    pub hop: f32,
}

/// What a frame shows, from the bottom to the top in the Keywave look: the
/// light with the cards, their logos and their names.
#[derive(Clone, Debug)]
pub struct Frame {
    /// Of the picture in points.
    pub size: [f32; 2],
    /// Of the whole picture, from 0 to 1.
    pub opacity: f32,
    pub grid: Grid,
    pub light: Light,
    pub cards: Vec<Card>,
    /// Only for the Keywave look.
    pub names: Names,
    /// Seconds since the switch came.
    pub age: f32,
}

/// Follows the switches. All moments are seconds on one clock.
#[derive(Default)]
pub struct Show {
    /// The names of the computers, each at rest and ready to move.
    texts: HashMap<(String, u32, bool), Arc<Text>>,
    strands: Strands,
    flight: Flight,
    switch: Option<Switch>,
    /// Placing the cards around the clipboard takes several passes. Nothing
    /// moves their centers between switches.
    layout: (Grid, [f32; 2]),
    /// The names that move: the one in use, and the ones just left.
    moving: Vec<Moving>,
    /// When the latest switch came.
    since: f64,
    shown: f32,
    last: Option<f64>,
}

impl Show {
    /// Nothing was on screen when the switch came.
    pub fn resting(&self) -> bool {
        self.last.is_none()
    }

    pub fn switch(&self) -> Option<&Switch> {
        self.switch.as_ref()
    }

    /// The light is on every card that it goes to.
    pub fn landed(&self) -> bool {
        self.flight.landed
    }

    pub fn show(&mut self, mut switch: Switch, now: f64, pen: &mut dyn Pen) {
        // A ring and a row have nothing in common.
        if self
            .switch
            .as_ref()
            .is_some_and(|old| old.ring != switch.ring)
        {
            self.hide();
        }
        let resting = self.resting();
        switch.computers.truncate(MOST_CARDS);
        switch.to = switch.to.min(switch.computers.len().saturating_sub(1));
        let (grid, size) = place(&switch);
        // The names stay only while nothing around them changes.
        let same = self.switch.as_ref().is_some_and(|old| {
            (&old.computers, &old.cells, old.margin)
                == (&switch.computers, &switch.cells, switch.margin)
                && (old.look, old.light, old.size) == (switch.look, switch.light, switch.size)
                && (old.page, old.scale) == (switch.page, switch.scale)
        });
        if !resting && !same {
            // Another grid of cards puts the light somewhere else.
            if let Some(old) = self.switch.as_ref()
                && switch.computers.len() == self.flight.cards.len()
            {
                self.flight.head = grid.middle(old.to);
            }
        }
        self.flight.launch(&switch, &grid, resting);
        if resting || !same {
            self.moving.clear();
        }
        // Coming back to a name starts it anew.
        self.moving.retain(|name| !switch.uses(name.card));
        if resting {
            self.strands = Strands::default();
            self.shown = 0.;
        }
        if switch.look == Look::Keywave {
            self.write(&switch, &grid, pen);
        }
        self.since = now;
        self.layout = (grid, size);
        self.switch = Some(switch);
    }

    /// Fade out from now on.
    pub fn leave(&mut self) {
        if let (Some(switch), Some(last)) = (&mut self.switch, self.last) {
            switch.hold = Duration::ZERO;
            self.since = last;
        } else {
            self.hide();
        }
    }

    pub fn hide(&mut self) {
        self.switch = None;
        self.last = None;
        self.moving.clear();
    }

    /// Draw the names, or keep those that did not change.
    fn write(&mut self, switch: &Switch, grid: &Grid, pen: &mut dyn Pen) {
        let named = || {
            switch
                .computers
                .iter()
                .enumerate()
                .filter(|(i, _)| !switch.clipboard(*i))
        };
        let size = fit::size(named().map(|(_, (name, _))| name.as_str()));
        let scale = (grid.card / Grid::CARD).max(0.6) * switch.scale;
        let em = size * scale;
        let mut old = std::mem::take(&mut self.texts);
        for (i, (name, _)) in named() {
            for glow in [false, true] {
                let key = (name.clone(), em.to_bits(), glow);
                let text = old.remove(&key);
                if (glow && !switch.uses(i) && text.is_none()) || self.texts.contains_key(&key) {
                    continue;
                }
                let text = text.unwrap_or_else(|| {
                    let width = fit::width(name, size).map(|width| width * scale);
                    Arc::new(pen.write(name, em, width, glow))
                });
                self.texts.insert(key, text);
            }
        }
    }

    /// Work out what is seen `at` a moment, with the clip that is heard and the
    /// second of it. None once the popup is out of sight.
    pub fn frame(&mut self, at: f64, sound: Option<(&Clip, f32)>) -> Option<Frame> {
        let switch = self.switch.clone()?;
        let elapsed = self.last.map_or(0., |last| at - last).clamp(0., LONGEST) as f32;
        self.last = Some(at);
        let (grid, size) = self.layout.clone();
        let before = self.flight.head;
        self.flight.advance(&grid, elapsed);
        let travel = flight::length(flight::sub(self.flight.head, before)) / grid.zoom;
        self.strands.follow(sound, elapsed, travel);

        let age = (at - self.since).max(0.);
        let leaving = age > switch.hold.as_secs_f64();
        self.shown = if leaving {
            (self.shown - elapsed / FALL).max(0.)
        } else {
            (self.shown + elapsed / RISE).min(1.)
        };
        if leaving && self.shown == 0. {
            self.hide();
            return None;
        }
        let light = Light::new(
            size,
            &switch,
            &grid,
            &self.flight,
            before,
            &self.strands,
            (at % 1000.) as f32,
        );
        let (names, cards) = match switch.look {
            Look::Keywave => self.sing(&switch, &grid, elapsed),
            Look::Glow => {
                let cards = self.flight.cards.iter().map(|card| Card {
                    lit: 0.5 + 0.5 * card.lit,
                    ..Default::default()
                });
                (Names::default(), cards.collect())
            }
        };
        Some(Frame {
            size,
            opacity: self.shown * self.shown * (3. - 2. * self.shown),
            grid,
            light,
            cards,
            names,
            age: age as f32,
        })
    }

    /// Move the name of the computer in use with the sound, and let the one
    /// before it come to rest.
    fn sing(&mut self, switch: &Switch, grid: &Grid, elapsed: f32) -> (Names, Vec<Card>) {
        let find = |texts: &HashMap<(String, u32, bool), Arc<Text>>, i: usize, glow: bool| {
            let name = &switch.computers.get(i)?.0;
            let mut texts = texts.iter();
            let text = texts.find(|((text, _, glows), _)| text == name && *glows == glow);
            text.map(|(_, text)| text.clone())
        };
        for (i, card) in self.flight.cards.iter().enumerate() {
            if card.on
                && !self.moving.iter().any(|name| name.card == i)
                && let Some(text) = find(&self.texts, i, true)
            {
                self.moving.push(Moving::new(text, i, switch.effect));
            }
        }
        let (strands, flight) = (&self.strands, &self.flight);
        // The sound runs from the light to both ends of the name, with the
        // low notes on its left and the high ones on its right.
        let loudness = |at: flight::Point, share: f32| {
            let away = flight::length(flight::sub(at, flight.head));
            let i = (away / (STEP * grid.zoom)) as usize;
            let level = |k: usize| strands.curves[k].get(i).map_or(0., |[_, level]| *level);
            let band = share.clamp(0., 1.) * (COUNT - 1) as f32;
            let low = (band as usize).min(COUNT - 2);
            let mix = band - low as f32;
            level(low) * (1. - mix) + level(low + 1) * mix
        };
        let trace = |at: f32| strands.curves[1][(at * 0.5 * POINTS as f32) as usize][0];
        let lit = |card: usize| flight.cards.get(card).map_or(0., |card| card.lit);
        self.moving.retain_mut(|name| {
            let used = switch.uses(name.card);
            // Fades out of the name that was left.
            let share = if used { 1. } else { 0. };
            let [left, top] = grid.middle(name.card);
            let loudness = |x: f32, at: f32| loudness([left + x / switch.scale, top], at) * share;
            name.follow(strands.level * share, loudness, elapsed);
            used || lit(name.card) > 0.01
        });

        let plain = if switch.light { INK } else { WHITE };
        // Dark letters read better on a bright card.
        let bright = bright(switch.accent);
        let on_accent = if bright { INK } else { WHITE };
        let spotlight = switch.highlight == Highlight::Spotlight;
        let mut names = Names::default();
        let mut cards = vec![];
        for (i, card) in flight.cards.iter().enumerate() {
            let mut colors = colors(switch, plain);
            // A light card gets darker as it steps back, and the outline too.
            if switch.light {
                colors.edge = WHITE.map(|c| (f32::from(c) * (1. - 0.28 * card.dim)) as u8);
            }
            let place = |colors| Place {
                middle: grid.middle(i),
                scale: switch.scale,
                colors,
            };
            let shows = (UNLIT + (1. - UNLIT) * card.lit) * (1. - 0.45 * card.dim);
            let moving = self.moving.iter().find(|name| name.card == i);
            if let Some(name) = moving {
                if spotlight {
                    colors.ink = on_accent;
                    colors.edge = opposite(on_accent);
                }
                let share = if switch.uses(i) { 1. } else { card.lit };
                name.draw(&mut names, &place(colors), card.lit, |at| trace(at) * share);
            } else if let Some(text) = find(&self.texts, i, false).filter(|_| !switch.clipboard(i))
            {
                // Its letters light up one by one when the light arrives.
                let shows = if switch.uses(i) { UNLIT } else { shows };
                names.still(&text, &place(colors), shows);
            }
            let dark = spotlight && bright && card.grown > 0.5;
            cards.push(Card {
                lit: shows,
                ink: if dark { INK } else { plain },
                hop: moving.map_or(0., Moving::hop) / switch.scale,
            });
        }
        (names, cards)
    }
}

/// The cards in the middle of the picture, and the size of it in points.
pub fn place(switch: &Switch) -> (Grid, [f32; 2]) {
    let mut grid = Grid::new(switch);
    let [wide, high] = grid.size();
    // The picture never leaves a narrow monitor.
    let width = (wide + 2. * MARGIN * grid.zoom).min(switch.page[0]).ceil();
    let height = (HEIGHT * grid.zoom + high - grid.height).ceil();
    grid.origin = [0.5 * (width - wide), 0.5 * (height - high)];
    (grid, [width, height])
}

fn colors(switch: &Switch, ink: [u8; 3]) -> Colors {
    let accent = switch.accent;
    // The sound splits a name into the accent and its opposite.
    let least = accent.into_iter().min().unwrap_or(0).min(254);
    let split = |c: u8| (255. * f32::from(255 - c) / f32::from(255 - least)) as u8;
    let near = |c: u8| c + (f32::from(255 - c) * 0.35) as u8;
    Colors {
        ink,
        near: if switch.light {
            accent
        } else {
            accent.map(near)
        },
        wide: accent,
        split: accent.map(split),
        edge: opposite(ink),
    }
}

/// The outline of letters in this color.
fn opposite(ink: [u8; 3]) -> [u8; 3] {
    if ink == INK { WHITE } else { INK }
}

/// Whether dark letters read better on this color.
fn bright([r, g, b]: [u8; 3]) -> bool {
    0.3 * f32::from(r) + 0.59 * f32::from(g) + 0.11 * f32::from(b) > 140.
}
