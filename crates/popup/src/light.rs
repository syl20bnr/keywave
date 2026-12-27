//! The numbers of the shader that draws the light on the cards.
use super::flight::{Flight, Grid, Point, length, sub};
use super::strands::{COUNT, POINTS, Strands};
use super::switch::{Highlight, Look, Switch};

/// As many as the shader has room for.
pub const MOST_CARDS: usize = 16;
/// Numbers in the scene of the shader.
pub const SCENE: usize = 32 + 11 * MOST_CARDS + 2 * COUNT * POINTS;

/// The same space holds two numbers per point of a switch or four per crest
/// of the wave shared by every direction in the clipboard picker.
const CRESTS: usize = POINTS / 2;

/// One WGSL shader for each look. Its triangle `cover`s the picture and `paint`s it.
pub const SHADERS: [&str; 2] = [
    concat!(include_str!("light.wgsl"), include_str!("keywave.wgsl")),
    concat!(include_str!("light.wgsl"), include_str!("glow.wgsl")),
];

/// One frame of the light.
#[derive(Clone, Debug)]
pub struct Light {
    pub look: Look,
    scene: Vec<f32>,
}

impl Light {
    /// `size` is the picture in points. The light was at `before` one frame ago.
    pub fn new(
        size: [f32; 2],
        switch: &Switch,
        grid: &Grid,
        flight: &Flight,
        before: Point,
        strands: &Strands,
        time: f32,
    ) -> Self {
        // The shaders draw at the plain size, with more pixels per point.
        let plain = |v: f32| v / grid.zoom;
        let reach = 0.74 * plain(grid.height);
        let mut beams = [[0.; 4]; MOST_CARDS];
        let mut active = 0;
        let mut density = 0.;
        if switch.ring {
            let hub = grid.middle(0);
            let mut longest = 1.0_f32;
            for (i, card) in flight.cards.iter().enumerate().take(MOST_CARDS).skip(1) {
                let way = sub(grid.middle(i), hub).map(plain);
                let distance = length(way);
                longest = longest.max(distance);
                let [start, end] = card.beam();
                if end > start && distance > 0. {
                    let [x, y] = way.map(|v| v / distance);
                    beams[active] = [x, y, start * distance, end * distance];
                    active += 1;
                }
            }
            // Keep the sampling grid fixed even while the waves grow or recede.
            density = (CRESTS - 1) as f32 / longest;
        }
        let mut scene = Vec::with_capacity(SCENE);
        scene.extend(size.map(plain));
        // `scene` knows the pixels per point.
        scene.extend([grid.zoom, flight.energy]);
        scene.extend(flight.head.map(plain));
        scene.extend(before.map(plain));
        scene.extend(flight.way);
        scene.extend(flight.sides);
        scene.extend(flight.ends().map(plain));
        scene.extend([
            strands.level,
            reach,
            1.05 * plain(grid.card),
            plain(flight.flown()),
            time,
            f32::from(u8::from(switch.light)),
            switch.highlight as u8 as f32,
            flight.cards.len().min(MOST_CARDS) as f32,
            density,
            active as f32,
        ]);
        scene.extend(switch.accent.map(|c| f32::from(c) / 255.));
        scene.push(1.);
        let clipboard = match switch.clipboard(0) {
            true => grid.hub().map(plain),
            false => [0.; 2],
        };
        scene.extend([plain(grid.card), plain(grid.height)]);
        scene.extend(clipboard);
        for i in 0..MOST_CARDS {
            scene.extend(grid.middle(i).map(plain));
        }
        let busy = flight.busy();
        let cards = || {
            let cards = flight.cards.iter().copied().map(Some);
            cards.chain(std::iter::repeat(None)).take(MOST_CARDS)
        };
        for card in cards() {
            scene.extend(card.map_or([0.; 4], |card| {
                let pulse = match switch.highlight {
                    // The rings need the time itself.
                    Highlight::Beacon => card.age,
                    _ => card.beat(),
                };
                let scale = card.scale(switch.highlight, busy);
                [card.lit, card.burst, scale, pulse]
            }));
        }
        scene.extend(cards().map(|card| card.map_or(0., |card| card.dim)));
        scene.extend(beams.into_iter().flatten());
        if switch.ring {
            for k in 0..COUNT {
                for i in 0..CRESTS {
                    scene.extend(crest(k, i as f32 / density, time, reach, strands.level));
                }
            }
        } else {
            scene.extend(strands.curves.iter().flatten().flatten());
        }
        debug_assert_eq!(scene.len(), SCENE);
        Self {
            look: switch.look,
            scene,
        }
    }

    /// The uniform of the shader, for a renderer with `scale` pixels per point.
    pub fn scene(&self, scale: f32) -> Vec<f32> {
        let mut scene = self.scene.clone();
        scene[2] *= scale;
        scene
    }
}

/// Height, slope, loudness and maximum height before each beam narrows at
/// its own ends. All three strands flow out from the center of the ring.
fn crest(k: usize, s: f32, time: f32, reach: f32, level: f32) -> [f32; 4] {
    let n = k as f32;
    let q = 0.027 * 2.1_f32.powi(k as i32);
    let w = 4.6 * 1.75_f32.powi(k as i32);
    let loud = 0.66 + 0.34 * (0.016 * s - 3.6 * time + 2.1 * n).sin();
    let tall = 0.4 * reach * (0.75 + 0.4 * level) * loud * (1. - 0.27 * n);
    let (a, da) = (q * s - w * time + 1.7 * n).sin_cos();
    let (b, db) = (0.57 * q * s - 0.8 * w * time).sin_cos();
    [
        tall * (0.68 * a + 0.32 * b),
        tall * q * (0.68 * da + 0.182 * db),
        loud,
        tall,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show::place;

    #[test]
    fn the_same_wave_reaches_each_card_and_follows_a_change_of_selection() {
        for look in [Look::Keywave, Look::Glow] {
            let mut switch = Switch {
                computers: vec![Default::default(); MOST_CARDS],
                ring: true,
                look,
                size: 130,
                page: [1512., 982.],
                ..Switch::default()
            };
            let (grid, size) = place(&switch);
            let mut flight = Flight::default();
            let strands = Strands::default();
            let scene = |switch: &Switch, flight: &Flight| {
                Light::new(size, switch, &grid, flight, [0.; 2], &strands, 0.5).scene(2.)
            };
            flight.launch(&switch, &grid, true);
            flight.advance(&grid, 0.4);
            let all = scene(&switch, &flight);
            let beams = 32 + 7 * MOST_CARDS;
            let wave = beams + 4 * MOST_CARDS;
            assert_eq!(all.len(), SCENE);
            assert_eq!(all[23] as usize, MOST_CARDS - 1);
            for i in 1..MOST_CARDS {
                let at = beams + (i - 1) * 4;
                let end = all[at + 3];
                assert_eq!(all[at + 2], 0.);
                assert!(end * all[22] <= (CRESTS - 1) as f32 + 0.001);
                let tip = [all[at], all[at + 1]].map(|v| v * end * grid.zoom);
                let way = sub(grid.middle(i), grid.middle(0));
                assert!(length(sub(tip, way)) < 0.001);
            }

            switch.to = 3;
            flight.launch(&switch, &grid, false);
            flight.advance(&grid, 0.1);
            let leaving = scene(&switch, &flight);
            assert_eq!(leaving[23], all[23]);
            assert!(leaving[beams + 2] > 0.);
            flight.advance(&grid, 0.3);
            let one = scene(&switch, &flight);
            assert_eq!(one[23], 1.);
            assert_eq!(&one[beams..beams + 4], &all[beams + 8..beams + 12]);
            assert_eq!(&one[wave..], &all[wave..]);
        }
    }
}
