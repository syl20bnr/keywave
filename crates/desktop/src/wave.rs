//! The live sound wave behind the name on the switch popup.
//!
//! Two bright traces show the waveform of the left and right channels. The
//! outline around them is their spectrum, low notes on the left, with the left
//! channel above and the right channel below. Their light falls on the card,
//! its rim and the letters, which move with the sound too. Everything runs on
//! the CPU in physical 2× pixels.
mod effect;
mod light;
mod name;
mod signal;

use std::{f32::consts::FRAC_PI_2, time::Instant};

pub(crate) use effect::{Effect, Moves};
use light::Light;
use rayon::prelude::*;
use relay_keyboard::Sound;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, Pixmap, PremultipliedColorU8, Stroke,
    Transform,
};

pub(crate) use name::Letter;
use name::Name;
pub(crate) use signal::Playhead;
use signal::{Scope, Shape};

/// Distance from either end of the wave to the edge of the image.
const INSET: f32 = 2. * crate::artwork::MARGIN + 36.;
/// Distance from the highest peak to the rim of the card.
const HEADROOM: f32 = 14.;
const STEP: usize = 2;
/// Distance in pixels that the loudest sound splits the colors of the name.
const SPLIT: f32 = 6.;
/// Seconds for the glow to fade to a third, like the phosphor of a scope.
const AFTERGLOW: f32 = 0.05;
/// The glow is gone after this many silent seconds. Stop drawing then.
pub(crate) const SETTLE: f32 = 0.5;

/// The popup artwork that the wave shines on. Both images have the same size.
pub(crate) struct Scene {
    pub card: Pixmap,
    /// The bevel of the card in white on black.
    pub rim: Pixmap,
    pub name: Vec<Letter>,
    pub effect: Effect,
    pub accent: [u8; 3],
    pub light: bool,
}

pub(crate) struct Wave {
    card: Pixmap,
    name: Name,
    effect: Effect,
    tint: [f32; 3],
    /// Color of the traces and of the brightest light.
    hot: [f32; 3],
    /// The opposite of the accent, for the right side of split colors.
    split: [f32; 3],
    /// Color of the light around the letters.
    shine: [f32; 3],
    /// Strength of the light that reaches past the curves. It would stain a
    /// light card.
    ambient: f32,
    /// Share of the light that each pixel of the card catches.
    exposure: Vec<f32>,
    scope: Scope,
    glow: Light,
    halo: Light,
    frame: Pixmap,
}

impl Wave {
    pub fn new(scene: Scene) -> Self {
        let (width, height) = (scene.card.width() as usize, scene.card.height() as usize);
        let (columns, rows) = (scene.card.width(), scene.card.height());
        let name = Name::new(scene.name, scene.effect, columns, rows);
        let shadow = Light::from_mask(&name.mask(), width).blur(2);
        let mut exposure = vec![0.; width * height];
        for y in 0..height {
            let row = y * width..(y + 1) * width;
            shadow.row(y, &mut exposure[row.clone()]);
            for (x, i) in row.enumerate() {
                let cover = (1.8 * exposure[i]).min(1.);
                exposure[i] = if scene.card.pixels()[i].alpha() < 255 {
                    // Light spills over the edge and ends before the image does.
                    let border = x.min(width - 1 - x).min(y).min(height - 1 - y) as f32;
                    1.2 * (border / (2. * crate::artwork::MARGIN)).min(1.).powi(2)
                } else {
                    1. - 0.8 * cover + 2.2 * f32::from(scene.rim.pixels()[i].red()) / 255.
                };
            }
        }
        let tint = scene.accent.map(|c| f32::from(c) / 255.);
        let (tint, hot) = if scene.light {
            (tint, tint.map(|c| c * 0.66))
        } else {
            (tint, tint.map(|c| c + (1. - c) * 0.75))
        };
        let least = tint.iter().copied().fold(1., f32::min);
        let mut wave = Self {
            tint,
            hot,
            split: tint.map(|c| (1. - c) / (1. - least).max(0.01)),
            // A darker glow would look like dirt on a light card.
            shine: if scene.effect.blooms() && !scene.light {
                hot
            } else {
                tint
            },
            ambient: if scene.light { 0.08 } else { 0.35 },
            exposure,
            scope: Scope::default(),
            glow: Light::dark(width, height),
            halo: Light::dark(width, height),
            frame: scene.card.clone(),
            card: scene.card,
            name,
            effect: scene.effect,
        };
        wave.draw(None, 0.);
        wave
    }

    pub fn frame(&self) -> &Pixmap {
        &self.frame
    }

    /// Whether the name is lit and at rest.
    pub fn settled(&self) -> bool {
        self.name.lit()
    }

    /// Draw the sound at `playhead`, `elapsed` seconds after the last frame.
    pub fn draw(&mut self, playhead: Option<Playhead>, elapsed: f32) {
        let points = (self.frame.width() as usize - 2 * INSET as usize) / STEP + 1;
        let shape = self.scope.read(playhead, points);
        let (width, height) = (self.frame.width(), self.frame.height());
        let mut masks = [(); 3].map(|()| Mask::new(width, height).unwrap());
        let [traces, outline, body] = &mut masks;
        let fill = |mask: &mut Mask, path: &Path| {
            mask.fill_path(path, FillRule::Winding, true, Transform::identity());
        };
        rayon::join(
            || {
                for channel in 0..2 {
                    fill(traces, &line(&self.trace(&shape, channel), 2.6));
                }
            },
            || {
                for channel in 0..2 {
                    let spectrum = self.spectrum(&shape, channel);
                    fill(outline, &line(&spectrum, 1.8));
                    fill(body, &spectrum);
                }
            },
        );
        // The louder the sound, the brighter the lamp.
        let power = 0.3 + 0.7 * shape.level;
        self.shine(traces.data(), body.data(), power, elapsed);
        self.sing(&shape, elapsed);
        let split = shape.traces.each_ref().map(|trace| {
            let peak = trace.iter().fold(0f32, |p, v| p.max(v.abs()));
            (self.effect.split() * SPLIT * peak).round() as usize
        });
        self.paint(traces.data(), outline.data(), body.data(), power, split);
    }

    fn curve(&self, values: &[f32], index: usize, sign: f32) -> (f32, f32) {
        let last = (values.len() - 1) as f32;
        let middle = self.frame.height() as f32 / 2.;
        let reach = middle - 2. * crate::artwork::MARGIN - HEADROOM;
        // Bring both ends of the wave to a point.
        let end = (index as f32).min(last - index as f32) / (last * 0.16);
        let height = values[index] * (FRAC_PI_2 * end.min(1.)).sin() * reach;
        let span = self.frame.width() as f32 - 2. * INSET;
        (INSET + index as f32 / last * span, middle + sign * height)
    }

    fn trace(&self, shape: &Shape, channel: usize) -> Path {
        let values = &shape.traces[channel];
        let mut path = PathBuilder::new();
        for i in 0..values.len() {
            let (x, y) = self.curve(values, i, -1.);
            match i {
                0 => path.move_to(x, y),
                _ => path.line_to(x, y),
            }
        }
        path.finish().unwrap()
    }

    fn spectrum(&self, shape: &Shape, channel: usize) -> Path {
        let values = &shape.spectrum[channel];
        let at = |i| self.curve(values, i, if channel == 0 { -1. } else { 1. });
        let mut path = PathBuilder::new();
        let (x, y) = at(0);
        path.move_to(x, y);
        for i in 0..values.len() - 1 {
            let ((x, y), (next_x, next_y)) = (at(i), at(i + 1));
            path.quad_to(x, y, (x + next_x) / 2., (y + next_y) / 2.);
        }
        let (x, y) = at(values.len() - 1);
        path.line_to(x, y);
        path.finish().unwrap()
    }

    /// Spread the light of the curves over the popup.
    fn shine(&mut self, traces: &[u8], body: &[u8], power: f32, elapsed: f32) {
        let width = self.frame.width() as usize;
        let lamp = Light::from_mask(traces, width);
        let (near, around, far) = (lamp.blur(1), lamp.blur(4), lamp.blur(14));
        let body = Light::from_mask(body, width).blur(7);
        // Old light also shows more on a light card.
        let fade = (-elapsed / (AFTERGLOW * self.ambient.sqrt())).exp();
        for (i, glow) in self.glow.cells.iter_mut().enumerate() {
            let wide = 1.7 * around.cells[i] + 3.2 * far.cells[i];
            let lamp = 1.1 * near.cells[i] + self.ambient * wide;
            let body = 0.3 * self.ambient * body.cells[i];
            *glow = (power * lamp + body).max(*glow * fade);
        }
    }

    /// Move the name with the waveform and the notes of the spectrum behind it.
    fn sing(&mut self, shape: &Shape, elapsed: f32) {
        let span = self.frame.width() as f32 - 2. * INSET;
        let loudness = |x: f32| {
            let share = ((x - INSET) / span).clamp(0., 1.);
            let band = (share * (shape.spectrum[0].len() - 1) as f32) as usize;
            shape.spectrum[0][band].max(shape.spectrum[1][band])
        };
        let trace = |share: f32| {
            let [left, right] = &shape.traces;
            let point = (share.clamp(0., 1.) * (left.len() - 1) as f32) as usize;
            (left[point] + right[point]) / 2.
        };
        self.name.animate(shape.level, loudness, trace, elapsed);
        self.halo.cells.fill(0.);
        self.name.halo(&mut self.halo);
        self.halo = self.halo.blur(2);
    }

    fn paint(&mut self, traces: &[u8], outline: &[u8], body: &[u8], power: f32, split: [usize; 2]) {
        let width = self.frame.width() as usize;
        let paint = |[glow, halo]: &mut [Vec<f32>; 2], (y, frame): (usize, &mut [_])| {
            self.glow.row(y, glow);
            self.halo.row(y, halo);
            let row = y * width..(y + 1) * width;
            let card = &self.card.pixels()[row.clone()];
            let name = &self.name.face.pixels()[row.clone()];
            let edges = &self.name.edges.pixels()[row.clone()];
            let exposure = &self.exposure[row.clone()];
            let traces = &traces[row.clone()];
            let (outline, body) = (&outline[row.clone()], &body[row]);
            for x in 0..width {
                let light = glow[x] * exposure[x];
                let clear = exposure[x].min(1.);
                let alpha = f32::from(card[x].alpha());
                let alpha = alpha + (255. - alpha) * 0.55 * absorb(light);
                let lit = absorb(1.3 * light);
                let lit = lit + (1. - lit) * 0.1 * self.ambient * clear * f32::from(body[x]) / 255.;
                let flare = (0.4 * (light - 0.9)).clamp(0., 0.6);
                let clear = 0.15 + 0.85 * clear;
                let outline = 0.5 * clear * f32::from(outline[x]) / 255.;
                let trace = clear * power * f32::from(traces[x]) / 255.;
                let rim = (0.9 * glow[x]).min(0.8) * f32::from(edges[x].alpha()) / 255.;
                let cover = f32::from(name[x].alpha());
                // Copies of the name peek out on the side of each channel.
                let left = name[(x + split[0]).min(width - 1)].alpha();
                let right = name[x.saturating_sub(split[1])].alpha();
                let (left, right) = (f32::from(left) / 340., f32::from(right) / 340.);
                let halo = 0.8 * absorb(1.6 * halo[x]);
                let mix = |card: u8, name: u8, tint: f32, hot: f32, split: f32, shine: f32| {
                    let c = f32::from(card);
                    let c = c + ((tint + (hot - tint) * flare) * alpha - c) * lit;
                    let c = c + (tint * alpha - c) * outline;
                    let c = c + (hot * alpha - c) * trace;
                    let c = c + (shine * alpha - c) * halo;
                    let c = c + (tint * alpha - c) * left;
                    let c = c + (split * alpha - c) * right;
                    let name = f32::from(name);
                    let name = name + (tint * cover - name) * rim;
                    name + c * (1. - cover / 255.)
                };
                let ([r, g, b], [hot_r, hot_g, hot_b]) = (self.tint, self.hot);
                let [split_r, split_g, split_b] = self.split;
                let [shine_r, shine_g, shine_b] = self.shine;
                let (c, n) = (card[x], name[x]);
                let alpha = alpha as u8;
                let color = [
                    mix(c.red(), n.red(), r, hot_r, split_r, shine_r),
                    mix(c.green(), n.green(), g, hot_g, split_g, shine_g),
                    mix(c.blue(), n.blue(), b, hot_b, split_b, shine_b),
                ]
                .map(|v| (v as u8).min(alpha));
                frame[x] =
                    PremultipliedColorU8::from_rgba(color[0], color[1], color[2], alpha).unwrap();
            }
        };
        // Independent rows, in at most four bands sharing the renderer's
        // worker pool. Reuse the two light rows for the whole band.
        let rows = (self.frame.height() as usize).div_ceil(4);
        self.frame
            .pixels_mut()
            .par_chunks_exact_mut(width)
            .enumerate()
            .with_min_len(rows)
            .for_each_init(|| [vec![0.; width], vec![0.; width]], paint);
    }
}

/// A surface approaches the color of the light but never exceeds it.
/// This stays close to `1 - exp(-light)` and costs far less.
fn absorb(light: f32) -> f32 {
    1. - 1. / (1. + light + 0.6 * light * light)
}

fn line(path: &Path, width: f32) -> Path {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    path.stroke(&stroke, 1.).unwrap()
}

/// Follows the playback of one switch sound.
pub(crate) struct LiveWave {
    wave: Wave,
    sound: Option<Sound>,
    drawn: Instant,
    /// Seconds without sound.
    quiet: f32,
}

impl LiveWave {
    pub fn new(wave: Wave, sound: Option<Sound>) -> Self {
        Self {
            wave,
            sound,
            drawn: Instant::now(),
            quiet: SETTLE,
        }
    }

    pub fn frame(&self) -> &Pixmap {
        self.wave.frame()
    }

    /// Draw the sound that is playing now. `None` while the popup is at rest.
    pub fn advance(&mut self) -> Option<&Pixmap> {
        let now = Instant::now();
        let elapsed = (now - self.drawn).as_secs_f32();
        self.drawn = now;
        let playhead = self.sound.as_ref().and_then(|sound| {
            let (clip, position) = sound.playhead()?;
            Some(Playhead {
                clip,
                seconds: position.as_secs_f32(),
            })
        });
        let playhead = playhead.filter(|p| !p.finished());
        if playhead.is_some() {
            self.quiet = 0.;
        } else if self.quiet >= SETTLE && self.wave.settled() {
            return None;
        } else {
            self.quiet += elapsed;
        }
        self.wave.draw(playhead, elapsed);
        Some(self.wave.frame())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::Renderer;
    use relay_keyboard::Vibe;

    fn popup(light: bool, effect: Effect) -> Wave {
        Renderer::new().popup("Studio", crate::artwork::SIGNAL, light, effect, None)
    }

    fn play(wave: &mut Wave, clip: relay_keyboard::Clip, file: &str) -> Vec<Pixmap> {
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        let frame = |i| {
            let seconds = i as f32 / 60.;
            let playhead = Playhead { clip, seconds };
            wave.draw(Some(playhead).filter(|p| !p.finished()), 1. / 60.);
            if let Some(dir) = &preview {
                let file = dir.join(format!("{file}-{i:02}.png"));
                wave.frame().save_png(file).unwrap();
            }
            wave.frame().clone()
        };
        let end = ((clip.duration().as_secs_f32() + SETTLE) * 60.).ceil() as usize;
        (0..=end).map(frame).collect()
    }

    #[test]
    fn each_clip_moves_and_lights_the_popup_then_settles() {
        for light in [false, true] {
            let theme = if light { "light" } else { "dark" };
            let mut rest = popup(light, Effect::Hop);
            rest.draw(None, 1.);
            let rest = rest.frame();
            for (n, &clip) in Vibe::Groove.clips().iter().enumerate() {
                let effect = Effect::ALL[n % Effect::ALL.len()];
                let file = format!("wave-{theme}-{:02}", n + 1);
                let frames = play(&mut popup(light, effect), clip, &file);
                // Sound redraws every frame from the start.
                assert!(frames[1..40].windows(2).all(|pair| pair[0] != pair[1]));
                // The rim only reflects light. No curve reaches it.
                let rim = |image: &Pixmap| {
                    let row = &image.pixels()[(82 * image.width()) as usize..];
                    let row = &row[..image.width() as usize];
                    row.iter()
                        .map(|p| u32::from(p.red()) - u32::from(p.blue().min(p.red())))
                        .sum::<u32>()
                };
                let brightest = frames.iter().map(rim).max().unwrap();
                assert!(brightest > rim(rest), "clip {}", n + 1);
                let settled = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 1;
                let last = frames.last().unwrap();
                assert!(last.data().iter().zip(rest.data()).all(settled));
            }
        }
    }

    #[test]
    fn preview_every_effect_with_the_same_clip() {
        if std::env::var_os("KEYWAVE_PREVIEW_DIR").is_some() {
            for (light, theme) in [(false, "dark"), (true, "light")] {
                for effect in Effect::ALL {
                    let file = format!("effect-{theme}-{effect:?}").to_lowercase();
                    play(&mut popup(light, effect), Vibe::Groove.clips()[4], &file);
                }
            }
        }
    }

    #[test]
    fn popup_without_sound_stops_drawing_once_the_name_is_lit() {
        let mut live = LiveWave::new(popup(false, Effect::Hop), None);
        assert!(live.advance().is_some());
        live.wave.draw(None, 1.);
        assert!(live.advance().is_none());
    }
}
