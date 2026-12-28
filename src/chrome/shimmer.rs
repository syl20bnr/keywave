//! A light that runs around the frame of a card or window. Ueye's own animated
//! border follows round corners and would leave the bevel.
use std::{
    f32::consts::{FRAC_PI_2, PI},
    time::Duration,
};
use ueye::{
    core::theme::{ColorRole, Paint},
    prelude::*,
    primitives::{
        Canvas, CanvasPicture, DrawCmd, DrawingFrame, Length as Extent, PointerTarget,
        SizedDrawing, Stack,
    },
};

/// Matches the corner marks of a surface in theme.json, and the corners that
/// Windows cuts off the window.
const CUT: f32 = 12.;
/// Seconds that the light takes around a picture.
const TURN: f64 = 4.;
/// Lines that draw one round corner.
const BENDS: usize = 6;
/// Lines that draw a circle.
const CIRCLE: usize = 48;
/// Speed of the light around a card in points per second.
const SPEED: f32 = 150.;
/// Seconds that the light takes around the window. A speed would make it jump
/// while the window is resized.
const LAP: f64 = 15.;
/// Share of the frame that the light covers, with its tail.
const TAIL: f32 = 0.42;
/// Longest stretch of one shade in points.
const STEP: f32 = 7.;
const EDGE: f32 = 1.25;
const GLOW: f32 = 4.;

pub fn shimmer<M: Clone + 'static>(card: Surface<M>) -> Element<M> {
    Stack::z()
        .width(Extent::FILL)
        .child(card)
        .child(light(Light::Card))
        .into()
}

/// The same light around the round picture at `place` in a row of them.
pub fn ring<M: Clone + 'static>(place: usize) -> Element<M> {
    light(Light::Ring(place))
}

/// The light around the whole window.
pub(super) fn window<M: Clone + 'static>(shell: impl Into<Element<M>>) -> Element<M> {
    Stack::z()
        .width(Extent::FILL)
        .height(Extent::FILL)
        .child(shell)
        .child(light(Light::Window))
        .into()
}

fn light<M: Clone + 'static>(light: Light) -> Element<M> {
    let revision = match light {
        Light::Card => 0,
        Light::Window => 1,
        Light::Ring(place) => 2 + place as u64,
    };
    Canvas::sized(light, revision)
        .animate(Duration::ZERO)
        .decorative()
        // The canvas covers the whole card or window, including text fields.
        .pointer(PointerTarget::PassesThrough)
        .width(Extent::FILL)
        .height(Extent::FILL)
        .into()
}

#[derive(Clone, Copy)]
enum Light {
    Card,
    Window,
    Ring(usize),
}

impl SizedDrawing for Light {
    fn draw(&self, frame: &DrawingFrame) -> CanvasPicture {
        let (outline, head) = match self {
            Self::Card => {
                let outline = Outline::new(frame.size, 1);
                // Keep the light attached to the card as it scrolls.
                let laps = frame.time * f64::from(SPEED / outline.length);
                (outline, laps.fract() as f32)
            }
            Self::Window => {
                // Other systems have round windows.
                let bends = if cfg!(windows) { 1 } else { BENDS };
                let head = (frame.time / LAP).fract() as f32;
                (Outline::new(frame.size, bends), head)
            }
            Self::Ring(place) => {
                // The light passes from one picture to the next.
                let head = (frame.time / TURN).fract() as f32;
                (Outline::circle(frame.size), head - *place as f32 * 0.13)
            }
        };
        let border = ColorRef::Role(ColorRole::Border).alpha(0.55);
        let mut commands = vec![DrawCmd::Path {
            points: outline.corners.clone(),
            closed: true,
            fill: Paint::None,
            stroke: Some((1., border.into())),
        }];
        let steps = (outline.length * TAIL / STEP).ceil() as usize;
        for i in 0..steps {
            let [from, to] = [i, i + 1].map(|i| head - TAIL * i as f32 / steps as f32);
            // Swell quickly behind the head and die down along the tail.
            let age = (i as f32 + 0.5) / steps as f32;
            let power = (PI * age.powf(0.45)).sin().powi(2);
            let points = outline.between(to, from);
            for (width, alpha) in [(GLOW, 0.22), (EDGE, 1.)] {
                let accent = ColorRef::Intent(Intent::Primary, IntentSlot::Text);
                commands.push(DrawCmd::Path {
                    points: points.clone(),
                    closed: false,
                    fill: Paint::None,
                    stroke: Some((width, accent.alpha(alpha * power).into())),
                });
            }
        }
        commands.into()
    }
}

/// The edge of a card or window, clockwise from the left end of its top.
struct Outline {
    corners: Vec<[f32; 2]>,
    /// Distance along the edge to each corner.
    reached: Vec<f32>,
    length: f32,
}

impl Outline {
    /// One line per corner cuts it off. More of them make it round.
    fn new([width, height]: [f32; 2], bends: usize) -> Self {
        let inset = EDGE / 2.;
        let cut = CUT.min(width / 2.).min(height / 2.);
        // Move the slanted edges inward by the same distance as the others.
        let near = if bends == 1 {
            cut + inset * (std::f32::consts::SQRT_2 - 1.)
        } else {
            cut
        };
        let radius = near - inset;
        let centers = [
            [width - near, near],
            [width - near, height - near],
            [near, height - near],
            [near, near],
        ];
        let mut corners: Vec<_> = (0..4)
            .flat_map(|side| {
                (0..=bends).map(move |bend| {
                    let turn = side as f32 - 1. + bend as f32 / bends as f32;
                    let (sin, cos) = (turn * FRAC_PI_2).sin_cos();
                    let [x, y] = centers[side];
                    [x + radius * cos, y + radius * sin]
                })
            })
            .collect();
        // The last corner ends where the top starts.
        corners.rotate_right(1);
        Self::through(corners)
    }

    fn circle([width, height]: [f32; 2]) -> Self {
        let radius = (width.min(height) - GLOW) / 2.;
        let points = (0..CIRCLE).map(|i| {
            let (sin, cos) = (i as f32 / CIRCLE as f32 * 2. * PI).sin_cos();
            [width / 2. + radius * sin, height / 2. - radius * cos]
        });
        Self::through(points.collect())
    }

    fn through(corners: Vec<[f32; 2]>) -> Self {
        let mut length = 0.;
        let reached = (0..corners.len())
            .map(|i| {
                let start = length;
                let ([x, y], [next_x, next_y]) = (corners[i], corners[(i + 1) % corners.len()]);
                length += (next_x - x).hypot(next_y - y);
                start
            })
            .collect();
        Self {
            corners,
            reached,
            length: length.max(1.),
        }
    }

    /// The point at a `distance` below the length of the edge.
    fn at(&self, distance: f32) -> [f32; 2] {
        let i = self.reached.partition_point(|d| *d <= distance).max(1) - 1;
        let end = self.reached.get(i + 1).copied().unwrap_or(self.length);
        let share = (distance - self.reached[i]) / (end - self.reached[i]).max(f32::EPSILON);
        let (from, to) = (self.corners[i], self.corners[(i + 1) % self.corners.len()]);
        std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * share)
    }

    /// The edge from one share of its length to a later one, around corners.
    fn between(&self, from: f32, to: f32) -> Vec<[f32; 2]> {
        let start = from.rem_euclid(1.) * self.length;
        let end = start + (to - from) * self.length;
        let mut points = vec![self.at(start)];
        for lap in [0., self.length] {
            for (corner, reached) in self.corners.iter().zip(&self.reached) {
                if (start..end).contains(&(reached + lap)) {
                    points.push(*corner);
                }
            }
        }
        points.push(self.at(end % self.length));
        points
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_a_card_does_not_advance_its_light() {
        let mut frame = DrawingFrame::new([380., 120.], 0.7);
        let before = Light::Card.draw(&frame);
        frame.window[1] += 70.;
        assert_eq!(Light::Card.draw(&frame), before);
        frame.time += 1. / 120.;
        assert_ne!(Light::Card.draw(&frame), before);
    }

    #[test]
    fn the_light_follows_the_edge_all_the_way_around() {
        // How close the light comes to a corner of the box, along both axes.
        for (bends, nearest) in [(1, CUT), (BENDS, 7.)] {
            let outline = Outline::new([400., 80.], bends);
            for i in 0..200 {
                let share = i as f32 / 200. - 0.5;
                for [x, y] in outline.between(share, share + 0.01) {
                    assert!((0. ..=400.).contains(&x) && (0. ..=80.).contains(&y));
                    let corner = x.min(400. - x) + y.min(80. - y);
                    assert!(corner >= nearest, "{x} {y}");
                }
            }
            let whole = outline.between(0., 0.999);
            assert_eq!(whole.len(), 4 * (bends + 1) + 2);
        }
        let circle = Outline::circle([56., 56.]);
        for [x, y] in circle.between(0.3, 1.2) {
            assert!(((x - 28.).hypot(y - 28.) - 26.).abs() < 0.1);
        }
    }
}
