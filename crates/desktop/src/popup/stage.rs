//! Works out and draws each frame of the popup.
use std::{
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use relay_keyboard::{Clip, Sound};
use tiny_skia::Pixmap;

use super::desk::{self, Card, Desk, INK, WHITE};
use super::fit;
use super::flight::{self, Flight, Grid};
use super::gpu::Gpu;
use super::letters::UNLIT;
use super::light::{Light, MOST_CARDS};
use super::listener::Listener;
use super::name::{Colors, Moving, Names, Pen, Place, Text};
use super::strands::{self, COUNT, POINTS, STEP, Strands};
use super::switch::{HEIGHT, Highlight, Look, Switch};

/// Seconds to appear and to disappear.
const RISE: f32 = 0.12;
const FALL: f32 = 0.4;
/// Points on both sides of the cards for their light, at a size of 100%.
const MARGIN: f32 = 118.;

/// What the waveform follows.
pub enum Track {
    Sound(Sound),
    /// The wave still moves without the sound.
    Silent(Clip, Instant),
}

pub struct Stage {
    gpu: Gpu,
    window: super::Window,
    pen: Pen,
    /// The names of the computers, each at rest and ready to move.
    texts: HashMap<(String, u32, bool), Arc<Text>>,
    listener: Listener,
    strands: Strands,
    flight: Flight,
    switch: Option<(Switch, Track)>,
    /// The names that move: the one in use, and the ones just left.
    moving: Vec<Moving>,
    clock: Instant,
    /// When the latest switch came.
    since: Instant,
    shown: f32,
    last: Option<Instant>,
}

/// A frame and its opacity.
pub struct Picture {
    pub image: Pixmap,
    pub opacity: u8,
    /// Pixels per point.
    pub scale: f32,
}

impl Stage {
    pub fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        let window = desk::open(&gpu);
        let now = Instant::now();
        let mut stage = Self {
            gpu,
            window,
            pen: Pen::new(),
            texts: HashMap::new(),
            listener: Listener::default(),
            strands: Strands::default(),
            flight: Flight::default(),
            switch: None,
            moving: vec![],
            clock: now,
            since: now,
            shown: 0.,
            last: None,
        };
        stage.rehearse()?;
        Ok(stage)
    }

    /// The first frame prepares the graphics card and the text, which takes a
    /// while.
    fn rehearse(&mut self) -> Result<(), String> {
        let computers = ["windows", "macos", "linux"].map(|os| (os.into(), Some(os.into())));
        for look in [Look::Glow, Look::Keywave] {
            let switch = Switch {
                computers: computers.clone().into(),
                look,
                size: 100,
                page: [1280., 720.],
                scale: 1.,
                ..Default::default()
            };
            let clip = Clip::at(0).ok_or("There is no sound")?;
            let now = Instant::now();
            self.show(switch, Track::Silent(clip, now));
            self.frame(now)?;
            self.hide();
        }
        Ok(())
    }

    pub fn show(&mut self, mut switch: Switch, track: Track) {
        let resting = self.last.is_none();
        switch.computers.truncate(MOST_CARDS);
        switch.to = switch.to.min(switch.computers.len().saturating_sub(1));
        let (grid, _) = place(&switch);
        // The names stay only while nothing around them changes.
        let same = self.switch.as_ref().is_some_and(|(old, _)| {
            (&old.computers, &old.cells, old.margin)
                == (&switch.computers, &switch.cells, switch.margin)
                && (old.look, old.light, old.size) == (switch.look, switch.light, switch.size)
                && (old.page, old.scale) == (switch.page, switch.scale)
        });
        if !resting && !same {
            // Another grid of cards puts the light somewhere else.
            if let Some((old, _)) = self.switch.as_ref()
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
        self.moving.retain(|name| name.card != switch.to);
        if resting {
            self.strands = Strands::default();
            self.listener.rest();
            self.shown = 0.;
        }
        if switch.look == Look::Keywave {
            self.write(&switch, &grid);
        }
        self.since = Instant::now();
        self.switch = Some((switch, track));
    }

    pub fn hide(&mut self) {
        self.switch = None;
        self.last = None;
        self.moving.clear();
    }

    /// Draw the names, or keep those that did not change.
    fn write(&mut self, switch: &Switch, grid: &Grid) {
        let size = fit::size(switch.computers.iter().map(|(name, _)| name.as_str()));
        let scale = (grid.card / Grid::CARD).max(0.6) * switch.scale;
        let em = size * scale;
        let mut old = std::mem::take(&mut self.texts);
        for (i, (name, _)) in switch.computers.iter().enumerate() {
            for glow in [false, true] {
                let key = (name.clone(), em.to_bits(), glow);
                let text = old.remove(&key);
                if (glow && i != switch.to && text.is_none()) || self.texts.contains_key(&key) {
                    continue;
                }
                let text = text.unwrap_or_else(|| {
                    let width = fit::width(name, size).map(|width| width * scale);
                    Arc::new(self.pen.write(name, em, width, glow))
                });
                self.texts.insert(key, text);
            }
        }
    }

    fn seconds(&self, at: Instant) -> f64 {
        let after = at.saturating_duration_since(self.clock).as_secs_f64();
        after - self.clock.saturating_duration_since(at).as_secs_f64()
    }

    fn hear(&mut self) {
        let heard = match &self.switch {
            Some((_, Track::Sound(sound))) => sound.playing(),
            Some((_, Track::Silent(clip, start))) => Some((*clip, *start)),
            None => None,
        };
        let Some((clip, start)) = heard else { return };
        self.listener.hear(clip, self.seconds(start));
    }

    /// The clip and the second of it that is heard at a moment.
    fn playhead(&mut self, at: Instant) -> Option<(Rc<strands::Clip>, f32)> {
        self.hear();
        self.listener.playhead(self.seconds(at))
    }

    /// Draw what is seen and heard `at` a moment. None once the popup is out of
    /// sight.
    pub fn frame(&mut self, at: Instant) -> Result<Option<Picture>, String> {
        let Some((switch, _)) = self.switch.as_ref() else {
            return Ok(None);
        };
        let switch = switch.clone();
        // After a pause the light goes on from where it was, without a jump.
        let elapsed = self.last.map_or(0., |last| {
            let step = at.saturating_duration_since(last);
            step.min(Duration::from_millis(34)).as_secs_f32()
        });
        self.last = Some(at);
        let (grid, size) = place(&switch);
        let before = self.flight.head;
        self.flight.advance(&grid, elapsed);
        let playhead = self.playhead(at);
        let sound = playhead.as_ref().map(|(clip, at)| (clip.as_ref(), *at));
        let travel = flight::length(flight::sub(self.flight.head, before)) / grid.zoom;
        self.strands.follow(sound, elapsed, travel);

        let leaving = at.saturating_duration_since(self.since) > switch.hold;
        self.shown = if leaving {
            (self.shown - elapsed / FALL).max(0.)
        } else {
            (self.shown + elapsed / RISE).min(1.)
        };
        if leaving && self.shown == 0. {
            self.hide();
            return Ok(None);
        }
        let shown = self.shown * self.shown * (3. - 2. * self.shown);

        let time = (self.seconds(at) % 1000.) as f32;
        let lamp = Light::new(
            size,
            &switch,
            &grid,
            &self.flight,
            before,
            &self.strands,
            time,
        );
        let (names, cards) = match switch.look {
            Look::Keywave => self.sing(&switch, &grid, elapsed),
            Look::Glow => (Names::default(), vec![]),
        };
        let cards = match switch.look {
            Look::Keywave => cards,
            Look::Glow => (self.flight.cards.iter())
                .map(|card| Card {
                    lit: 0.5 + 0.5 * card.lit,
                    ..Default::default()
                })
                .collect(),
        };
        let beat = at.saturating_duration_since(self.since).as_secs_f32() / 1.06;
        let desk = Desk {
            size,
            grid,
            computers: switch.computers,
            to: switch.to,
            accent: switch.accent,
            light: switch.light,
            look: switch.look,
            cards,
            caret: beat.fract() < 0.55,
            lamp: Some(lamp),
            names,
        };
        if self.window.size() != size.into() {
            self.window.resize(size.into());
        }
        self.window.dispatch().send(desk);
        self.window.wake();
        Ok(Some(Picture {
            image: self.gpu.picture(&mut self.window, switch.scale)?,
            opacity: (255. * shown).round() as u8,
            scale: switch.scale,
        }))
    }

    /// Move the name of the computer in use with the sound, and let the one
    /// before it come to rest.
    fn sing(&mut self, switch: &Switch, grid: &Grid, elapsed: f32) -> (Names, Vec<Card>) {
        let to = switch.to;
        let find = |texts: &HashMap<(String, u32, bool), Arc<Text>>, i: usize, glow: bool| {
            let name = &switch.computers.get(i)?.0;
            let mut texts = texts.iter();
            let text = texts.find(|((text, _, glows), _)| text == name && *glows == glow);
            text.map(|(_, text)| text.clone())
        };
        if self.flight.landed
            && !self.moving.iter().any(|name| name.card == to)
            && let Some(text) = find(&self.texts, to, true)
        {
            self.moving.push(Moving::new(text, to, switch.effect));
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
            let used = name.card == to;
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
                let share = if i == to { 1. } else { card.lit };
                name.draw(&mut names, &place(colors), card.lit, |at| trace(at) * share);
            } else if let Some(text) = find(&self.texts, i, false) {
                // Its letters light up one by one when the light arrives.
                let shows = if i == to { UNLIT } else { shows };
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
fn place(switch: &Switch) -> (Grid, [f32; 2]) {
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

#[cfg(test)]
mod tests {
    use super::super::switch::Effect;
    use super::*;
    use relay_keyboard::Vibe;

    const FRAME: Duration = Duration::from_micros(16_667);

    fn switch(look: Look, highlight: Highlight, effect: Effect, light: bool) -> Switch {
        let computers = [
            ("Windows 11", "windows"),
            ("M4 Pro", "macos"),
            ("Orion", "linux"),
        ];
        Switch {
            computers: computers.map(|(n, os)| (n.into(), Some(os.into()))).into(),
            cells: vec![],
            margin: 28,
            from: 0,
            to: 1,
            accent: crate::artwork::SIGNAL,
            light,
            look,
            size: 130,
            effect,
            highlight,
            hold: Duration::from_millis(1350),
            page: [1512., 982.],
            scale: 2.,
        }
    }

    /// The first computers of a switch, in these cells.
    fn arranged(mut switch: Switch, cells: &[[i32; 2]]) -> Switch {
        switch.cells = cells.to_vec();
        switch.computers.truncate(cells.len());
        switch
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    #[test]
    fn the_light_goes_to_a_computer_in_any_direction() {
        use Highlight::*;
        let Some(mut stage) = stage() else { return };
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        let (keywave, glow) = (Look::Keywave, Look::Glow);
        let shows: [(_, _, _, _, &[[i32; 2]]); 9] = [
            ("home", keywave, Beacon, false, &[[0, 0]]),
            ("home-light", keywave, Heartbeat, true, &[[0, 0]]),
            ("glow-home", glow, Beacon, false, &[[0, 0]]),
            ("diagonal-up", keywave, Beacon, false, &[[0, 1], [1, 0]]),
            (
                "diagonal-down",
                keywave,
                Heartbeat,
                false,
                &[[0, 0], [1, 1]],
            ),
            (
                "below",
                keywave,
                Spotlight,
                false,
                &[[0, 0], [0, 1], [1, 0]],
            ),
            ("back", keywave, Beacon, true, &[[1, 0], [0, 1], [2, 1]]),
            ("glow-diagonal", glow, Beacon, false, &[[0, 1], [1, 0]]),
            ("glow-below", glow, Beacon, true, &[[0, 0], [0, 1], [1, 1]]),
        ];
        let clips = Vibe::SingleSaw.clips();
        for (n, (name, look, highlight, light, cells)) in shows.into_iter().enumerate() {
            let start = Instant::now();
            let track = Track::Silent(clips[n % clips.len()], start);
            let switch = arranged(switch(look, highlight, Effect::Hop, light), cells);
            let (grid, size) = place(&switch);
            stage.show(switch, track);
            for frame in 0..=40 {
                let picture = stage.frame(start + frame * FRAME).unwrap().unwrap();
                let image = picture.image;
                assert_eq!([image.width(), image.height()], size.map(|s| 2 * s as u32));
                assert_eq!(
                    image.pixels()[0].alpha(),
                    0,
                    "The light fades before the end"
                );
                for i in 0..cells.len() {
                    let [x, y] = grid.middle(i).map(|side| 2 * side as u32);
                    assert!(image.pixel(x, y).unwrap().alpha() > 150, "{name} {i}");
                }
                if let Some(folder) = &preview
                    && [4, 8, 18, 40].contains(&frame)
                {
                    let file = folder.join(format!("{name}-{frame}.png"));
                    image.save_png(file).unwrap();
                }
            }
            assert!(stage.flight.landed, "{name}");
            stage.hide();
        }
    }

    /// Not every machine that runs the tests has a graphics card.
    fn stage() -> Option<Stage> {
        Stage::new().map_err(|e| eprintln!("Skipped: {e}")).ok()
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    #[test]
    fn every_look_lights_up_moves_and_leaves() {
        use Effect::*;
        use Highlight::*;
        let Some(mut stage) = stage() else { return };
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        let shows = [
            ("beacon-hop", Look::Keywave, Beacon, Hop, false),
            ("heartbeat-neon", Look::Keywave, Heartbeat, Neon, false),
            ("spotlight-glitch", Look::Keywave, Spotlight, Glitch, false),
            ("beacon-ripple", Look::Keywave, Beacon, Ripple, true),
            ("spotlight-swell", Look::Keywave, Spotlight, Swell, true),
            ("heartbeat-fill", Look::Keywave, Heartbeat, Fill, false),
            ("glow", Look::Glow, Beacon, Hop, false),
            ("glow-light", Look::Glow, Beacon, Hop, true),
        ];
        for (n, (name, look, highlight, effect, light)) in shows.into_iter().enumerate() {
            let start = Instant::now();
            let track = Track::Silent(Vibe::Groove.clips()[n], start);
            stage.show(switch(look, highlight, effect, light), track);
            let mut frames = 0;
            let mut before = None;
            let mut slowest = Duration::ZERO;
            loop {
                let drawing = Instant::now();
                let picture = stage.frame(start + frames * FRAME).unwrap();
                slowest = slowest.max(drawing.elapsed());
                let Some(picture) = picture else { break };
                let pixels = picture.image.pixels();
                assert_eq!(pixels[0].alpha(), 0, "The light fades before the end");
                let middle = pixels[pixels.len() / 2 + picture.image.width() as usize / 2];
                assert!(middle.alpha() > 150, "{name} has a card in the middle");
                assert_ne!(before, Some(picture.image.clone()), "{name} {frames}");
                if let Some(folder) = &preview
                    && [4, 18, 36, 54, 72].contains(&frames)
                {
                    let file = folder.join(format!("{name}-{frames:02}.png"));
                    picture.image.save_png(file).unwrap();
                }
                // The empty end of the last card, away from the light.
                let x = picture.image.width() * 4 / 5;
                let corner = picture.image.pixel(x, picture.image.height() * 5 / 8);
                let corner = corner.unwrap().demultiply();
                if corner.alpha() > 200 {
                    assert_eq!(corner.green() > 120, light, "{name} {frames} {corner:?}");
                }
                before = Some(picture.image);
                frames += 1;
            }
            eprintln!(
                "{name}: {:?} for each of {frames} frames, {slowest:?} at most",
                start.elapsed() / frames
            );
            // The hold, the fall and at most one frame around each.
            assert!((104..=108).contains(&frames), "{name} {frames}");
        }
    }
}
