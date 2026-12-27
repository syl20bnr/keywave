//! The ways the name on the switch popup can move with the sound. Every
//! effect keeps the name readable and ends with it lit and at rest.
use tiny_skia::{Pixmap, PremultipliedColorU8};

pub(crate) use crate::popup::switch::Effect;

/// Height of the highest hop in pixels.
const HOP: f32 = 11.;
/// Share by which the loudest note enlarges a letter.
const SWELL: f32 = 0.34;
/// Height of the highest ripple in pixels, its length and its speed.
const RIPPLE: f32 = 9.;
const RIPPLE_LENGTH: f32 = 34.;
const RIPPLE_SPEED: f32 = 15.;
/// Height of the slices of a glitch and their longest slip in pixels.
const SLICE: usize = 9;
const SLIP: f32 = 18.;
/// Slices hold still below this level of the waveform.
const GRIP: f32 = 0.25;
/// Brightness of a letter above its fill line.
const EMPTY: f32 = 0.45;
/// Seconds after which letters fill up for good, and how long that takes.
const FULL_AFTER: f32 = 0.45;
const FILLING: f32 = 0.3;
/// Seconds between two states of a flickering tube, and until it is steady.
const FLICKER: f32 = 0.035;
const STEADY: f32 = 0.42;

/// How one letter is drawn.
pub struct Pose {
    pub lift: f32,
    pub scale: f32,
    pub bright: f32,
    /// Light given off around the letter.
    pub halo: f32,
    /// Share of the letter that is filled, from the bottom.
    pub fill: f32,
}

/// What an effect does to the name of the Legacy popup.
pub trait Moves: Sized {
    /// Any effect but the `previous` one.
    fn random(previous: Option<Self>) -> Self;

    /// How far loud sounds split the colors of the name.
    fn split(self) -> f32;

    /// Whether the letters shine in the bright color of the traces instead of
    /// the accent.
    fn blooms(self) -> bool;

    /// Change the `pose` of letter `index` at `age` seconds, with notes of
    /// loudness `energy` behind it.
    fn pose(self, pose: Pose, index: usize, age: f32, energy: f32) -> Pose;

    /// Distort the drawn name. `trace` is the waveform from 0 to 1 across the
    /// popup, and `level` the loudness of the sound.
    fn warp(self, layer: &mut Pixmap, age: f32, level: f32, trace: impl Fn(f32) -> f32);
}

impl Moves for Effect {
    fn random(previous: Option<Self>) -> Self {
        let mut others = Self::ALL.to_vec();
        others.retain(|effect| Some(*effect) != previous);
        others[fastrand::usize(..others.len())]
    }

    fn split(self) -> f32 {
        match self {
            Self::Hop => 1.,
            Self::Glitch => 1.5,
            _ => 0.,
        }
    }

    fn blooms(self) -> bool {
        self == Self::Neon
    }

    fn pose(self, pose: Pose, index: usize, age: f32, energy: f32) -> Pose {
        match self {
            Self::Hop => Pose {
                lift: HOP * energy,
                ..pose
            },
            Self::Neon => {
                let on = tube(index, age);
                Pose {
                    bright: 0.35 + 0.65 * on,
                    halo: on * (3. * energy).max(1.5 * (-age / STEADY).exp() - 0.1),
                    ..pose
                }
            }
            Self::Swell => Pose {
                scale: 1. + SWELL * energy,
                ..pose
            },
            Self::Fill => {
                let full = ((age - FULL_AFTER) / FILLING).clamp(0., 1.);
                Pose {
                    bright: 1.,
                    fill: energy + (1. - energy) * full,
                    ..pose
                }
            }
            Self::Glitch | Self::Ripple => pose,
        }
    }

    fn warp(self, layer: &mut Pixmap, age: f32, level: f32, trace: impl Fn(f32) -> f32) {
        match self {
            Self::Ripple if level > 0. => ripple(layer, age, level),
            Self::Glitch => slip(layer, trace),
            _ => (),
        }
    }
}

/// Whether a neon tube is on, from 0 to 1. Each one starts in its own rhythm.
fn tube(index: usize, age: f32) -> f32 {
    if age >= STEADY {
        return 1.;
    }
    let step = (age / FLICKER) as u64;
    let on = fastrand::Rng::with_seed(index as u64 * 97 + step).f32() < 0.25 + age / STEADY;
    f32::from(u8::from(on))
}

fn ripple(layer: &mut Pixmap, age: f32, level: f32) {
    let (width, height) = (layer.width() as usize, layer.height() as usize);
    // A ripple moves letters vertically by at most RIPPLE pixels. Leave
    // the transparent rows beyond their reach alone.
    let source = layer.pixels();
    let Some(first) = source.iter().position(|p| p.alpha() != 0) else {
        return;
    };
    let last = source.iter().rposition(|p| p.alpha() != 0).unwrap();
    let top = (first / width).saturating_sub(RIPPLE as usize);
    let bottom = (last / width + 1 + RIPPLE as usize).min(height);
    let band = top * width..bottom * width;
    let source = source[band.clone()].to_vec();
    let shifts: Vec<f32> = (0..width)
        .map(|x| RIPPLE * level * (x as f32 / RIPPLE_LENGTH - age * RIPPLE_SPEED).sin())
        .collect();
    let at = |x: usize, y: isize| {
        if (top as isize..bottom as isize).contains(&y) {
            source[(y as usize - top) * width + x]
        } else {
            PremultipliedColorU8::TRANSPARENT
        }
    };
    let rows = layer.pixels_mut()[band].chunks_exact_mut(width);
    for (row, pixels) in (top..).zip(rows) {
        for (x, pixel) in pixels.iter_mut().enumerate() {
            let y = row as f32 + shifts[x];
            let share = y - y.floor();
            let (a, b) = (at(x, y.floor() as isize), at(x, y.floor() as isize + 1));
            if a.alpha() | b.alpha() == 0 {
                *pixel = PremultipliedColorU8::TRANSPARENT;
                continue;
            }
            let mix = |a: u8, b: u8| (f32::from(a) * (1. - share) + f32::from(b) * share) as u8;
            *pixel = PremultipliedColorU8::from_rgba(
                mix(a.red(), b.red()),
                mix(a.green(), b.green()),
                mix(a.blue(), b.blue()),
                mix(a.alpha(), b.alpha()),
            )
            .unwrap();
        }
    }
}

fn slip(layer: &mut Pixmap, trace: impl Fn(f32) -> f32) {
    let (width, height) = (layer.width() as usize, layer.height() as usize);
    for (y, row) in layer.pixels_mut().chunks_exact_mut(width).enumerate() {
        let slice = (y / SLICE * SLICE) as f32 / height as f32;
        let wave = trace(slice);
        let slip = SLIP * wave.signum() * (wave.abs() - GRIP).max(0.);
        // Nothing is drawn near the ends of a row, so none of it wraps around.
        row.rotate_right((slip.round() as isize).rem_euclid(width as isize) as usize);
    }
}

/// Dim the part of a letter above its fill line.
pub fn drain(image: &Pixmap, fill: f32) -> Pixmap {
    let mut image = image.clone();
    let width = image.width() as usize;
    let line = image.height() as f32 * (1. - fill);
    for (y, row) in image.pixels_mut().chunks_exact_mut(width).enumerate() {
        let bright = EMPTY + (1. - EMPTY) * (y as f32 + 1. - line).clamp(0., 1.);
        for p in row {
            let dim = |c: u8| (f32::from(c) * bright) as u8;
            let [r, g, b, a] = [p.red(), p.green(), p.blue(), p.alpha()].map(dim);
            *p = PremultipliedColorU8::from_rgba(r, g, b, a).unwrap();
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_effects_never_repeat_and_all_come_up() {
        let mut previous = None;
        let mut seen = vec![];
        for _ in 0..500 {
            let effect = Effect::random(previous);
            assert_ne!(Some(effect), previous);
            if !seen.contains(&effect) {
                seen.push(effect);
            }
            previous = Some(effect);
        }
        assert_eq!(seen.len(), Effect::ALL.len());
    }

    #[test]
    fn a_ripple_reaches_into_empty_rows_without_leaving_the_previous_letter() {
        use std::f32::consts::FRAC_PI_2;
        for (phase, offset) in [(1., RIPPLE), (3., -RIPPLE)] {
            let mut layer = Pixmap::new(1, 64).unwrap();
            let ink = PremultipliedColorU8::from_rgba(255, 255, 255, 255).unwrap();
            layer.pixels_mut()[32] = ink;
            ripple(&mut layer, phase * FRAC_PI_2 / RIPPLE_SPEED, 1.);
            assert_eq!(layer.pixels()[(32. + offset) as usize], ink);
            assert_eq!(layer.pixels()[32], PremultipliedColorU8::TRANSPARENT);
        }
    }

    #[test]
    fn warps_leave_a_silent_name_in_place() {
        let mut layer = Pixmap::new(60, 40).unwrap();
        for (i, pixel) in layer.pixels_mut().iter_mut().enumerate() {
            let c = (i % 200) as u8;
            *pixel = PremultipliedColorU8::from_rgba(c, c, c, c).unwrap();
        }
        for effect in Effect::ALL {
            let mut warped = layer.clone();
            effect.warp(&mut warped, 1., 0., |_| 0.);
            assert_eq!(warped, layer, "{effect:?}");
        }
        for effect in [Effect::Glitch, Effect::Ripple] {
            let mut warped = layer.clone();
            effect.warp(&mut warped, 1., 1., |_| 1.);
            assert_ne!(warped, layer, "{effect:?}");
        }
    }
}
