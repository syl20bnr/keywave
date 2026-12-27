//! The numbers of the shader that draws the light on the cards.
use super::flight::{Flight, Grid, Point};
use super::strands::Strands;
use super::switch::{Highlight, Look, Switch};

/// As many as the shader has room for.
pub const MOST_CARDS: usize = 16;
/// Numbers in the scene of the shader.
pub const SCENE: usize = 32 + 9 * MOST_CARDS + 2 * super::strands::COUNT * super::strands::POINTS;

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
            0.74 * plain(grid.height),
            1.05 * plain(grid.card),
            plain(flight.flown()),
            time,
            f32::from(u8::from(switch.light)),
            switch.highlight as u8 as f32,
            flight.cards.len().min(MOST_CARDS) as f32,
            plain(grid.reach()),
            0.,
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
        scene.extend(cards().flat_map(|card| card.map_or([0.; 2], |card| card.beam())));
        scene.extend(strands.curves.iter().flatten().flatten());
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
