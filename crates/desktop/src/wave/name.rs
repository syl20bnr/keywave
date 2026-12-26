//! The computer name on the switch popup. Its letters light up one after the
//! other, then follow the sound with one of several effects.
use tiny_skia::{ColorU8, FilterQuality, Pixmap, PixmapPaint, Transform};

use super::{
    effect::{Effect, Moves, Pose, drain},
    light::Light,
};

/// Seconds between the first and the last letter lighting up, however long
/// the name is. It stays readable from the first frame.
const IGNITION: f32 = 0.2;
const WARM_UP: f32 = 0.08;
/// Brightness of a letter before it lights up.
const UNLIT: f32 = 0.5;
/// Seconds for a letter to fall back and cool to a third.
const RELEASE: f32 = 0.09;
/// Every effect has settled after this many seconds without sound.
const SETTLED: f32 = 0.8;
/// Notes quieter than this do not move a letter.
const THRESHOLD: f32 = 0.35;
/// Clear border for the edges and for drawing between pixels.
const PAD: usize = 6;

/// One rendered letter and its place on the popup.
pub struct Letter {
    pub image: Pixmap,
    pub x: i32,
    pub y: i32,
}

struct Glyph {
    letter: Letter,
    /// White where the letter catches the light of the wave.
    edge: Pixmap,
    /// Loudness of the notes behind the letter, which fades with time.
    energy: f32,
}

pub struct Name {
    glyphs: Vec<Glyph>,
    effect: Effect,
    age: f32,
    /// Loudness of the sound, which fades with time.
    level: f32,
    pub face: Pixmap,
    pub edges: Pixmap,
}

impl Name {
    pub fn new(letters: Vec<Letter>, effect: Effect, width: u32, height: u32) -> Self {
        let mut name = Self {
            glyphs: letters.into_iter().map(Glyph::new).collect(),
            effect,
            age: 0.,
            level: 0.,
            face: Pixmap::new(width, height).unwrap(),
            edges: Pixmap::new(width, height).unwrap(),
        };
        name.draw(|_| 0.);
        name
    }

    /// The letters move only while they light up or sound plays.
    pub fn lit(&self) -> bool {
        self.age >= SETTLED
    }

    /// Coverage of the fully lit name at rest.
    pub fn mask(&self) -> Vec<u8> {
        let mut layer = Pixmap::new(self.face.width(), self.face.height()).unwrap();
        for glyph in &self.glyphs {
            glyph.stamp(&glyph.letter.image, &mut layer, 0., 1., 1.);
        }
        layer.pixels().iter().map(|p| p.alpha()).collect()
    }

    /// Follow a sound of loudness `level`. `loudness` tells how loud the notes
    /// at a horizontal position are, and `trace` is its waveform from 0 to 1.
    pub fn animate(
        &mut self,
        level: f32,
        loudness: impl Fn(f32) -> f32,
        trace: impl Fn(f32) -> f32,
        elapsed: f32,
    ) {
        self.age += elapsed;
        let release = (-elapsed / RELEASE).exp();
        // Come to a full stop once the movement is too small to see.
        let fade = |value: f32| Some(value * release).filter(|v| *v > 0.02).unwrap_or(0.);
        for glyph in &mut self.glyphs {
            let center = glyph.letter.x as f32 + glyph.letter.image.width() as f32 / 2.;
            let heard = ((loudness(center) - THRESHOLD) / (1. - THRESHOLD)).clamp(0., 1.);
            glyph.energy = heard.max(fade(glyph.energy));
        }
        self.level = level.max(fade(self.level));
        self.draw(trace);
    }

    fn pose(&self, index: usize) -> Pose {
        let since = self.age - ignites(index, self.glyphs.len());
        let warmth = (since / WARM_UP).clamp(0., 1.);
        let energy = self.glyphs[index].energy;
        let pose = Pose {
            lift: 0.,
            scale: 1.,
            bright: UNLIT + (1. - UNLIT) * warmth,
            halo: energy.max(warmth * (-since / RELEASE).exp()),
            fill: 1.,
        };
        self.effect.pose(pose, index, self.age, energy)
    }

    fn draw(&mut self, trace: impl Fn(f32) -> f32) {
        let poses: Vec<Pose> = (0..self.glyphs.len()).map(|i| self.pose(i)).collect();
        for layer in [&mut self.face, &mut self.edges] {
            layer.fill(tiny_skia::Color::TRANSPARENT);
        }
        for (i, glyph) in self.glyphs.iter().enumerate() {
            let pose = &poses[i];
            let drained = (pose.fill < 1.).then(|| drain(&glyph.letter.image, pose.fill));
            let face = drained.as_ref().unwrap_or(&glyph.letter.image);
            glyph.stamp(face, &mut self.face, pose.lift, pose.scale, pose.bright);
            let glint = (0.45 + 0.55 * glyph.energy) * pose.bright;
            glyph.stamp(&glyph.edge, &mut self.edges, pose.lift, pose.scale, glint);
        }
        for layer in [&mut self.face, &mut self.edges] {
            self.effect.warp(layer, self.age, self.level, &trace);
        }
    }

    /// Light given off by the letters, brightest as each one lights up.
    pub fn halo(&self, light: &mut Light) {
        for (i, glyph) in self.glyphs.iter().enumerate() {
            let pose = self.pose(i);
            let (x, y) = (glyph.letter.x, glyph.letter.y - pose.lift as i32);
            light.add(&glyph.letter.image, x, y, pose.halo);
        }
    }
}

fn ignites(index: usize, count: usize) -> f32 {
    IGNITION * index as f32 / count.max(2) as f32
}

impl Glyph {
    fn new(letter: Letter) -> Self {
        let source = &letter.image;
        let (width, height) = (source.width() as usize, source.height() as usize);
        let (wide, high) = (width + 2 * PAD, height + 2 * PAD);
        let mut image = Pixmap::new(wide as u32, high as u32).unwrap();
        for (y, row) in source.pixels().chunks_exact(width).enumerate() {
            image.pixels_mut()[(y + PAD) * wide + PAD..][..width].copy_from_slice(row);
        }
        let mut edge = Pixmap::new(wide as u32, high as u32).unwrap();
        for y in PAD..PAD + height {
            for x in PAD..PAD + width {
                let i = y * wide + x;
                let cover = image.pixels()[i].alpha();
                let near = self::near(&image, x, y);
                let light = (f32::from(cover) * (1. - near)) as u8;
                edge.pixels_mut()[i] = ColorU8::from_rgba(255, 255, 255, light).premultiply();
            }
        }
        Self {
            letter: Letter {
                image,
                x: letter.x - PAD as i32,
                y: letter.y - PAD as i32,
            },
            edge,
            energy: 0.,
        }
    }

    /// Draw an image of the letter, enlarged around its center.
    fn stamp(&self, image: &Pixmap, layer: &mut Pixmap, lift: f32, scale: f32, opacity: f32) {
        let paint = PixmapPaint {
            opacity,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        let grow = |size: u32| size as f32 * (1. - scale) / 2.;
        let x = self.letter.x as f32 + grow(image.width());
        let y = self.letter.y as f32 + grow(image.height()) - lift;
        let place = Transform::from_row(scale, 0., 0., scale, x, y);
        layer.draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
    }
}

/// Share of the letter that covers the two points around a pixel.
fn near(image: &Pixmap, x: usize, y: usize) -> f32 {
    const RADIUS: usize = 4;
    const SIDE: usize = 2 * RADIUS + 1;
    let width = image.width() as usize;
    let mut sum = 0;
    for row in image.pixels()[(y - RADIUS) * width..]
        .chunks(width)
        .take(SIDE)
    {
        let row = &row[x - RADIUS..][..SIDE];
        sum += row.iter().map(|p| u32::from(p.alpha())).sum::<u32>();
    }
    sum as f32 / (255 * SIDE * SIDE) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(effect: Effect) -> Name {
        let mut image = Pixmap::new(30, 40).unwrap();
        image.fill(tiny_skia::Color::WHITE);
        let letter = |x| Letter {
            image: image.clone(),
            x,
            y: 40,
        };
        Name::new(vec![letter(20), letter(120)], effect, 170, 120)
    }

    /// First row and brightness of the letter around column `x`.
    fn letter(name: &Name, x: u32) -> (u32, u8) {
        let alpha = |y| name.face.pixel(x, y).unwrap().alpha();
        ((0..120).find(|&y| alpha(y) > 0).unwrap(), alpha(60))
    }

    #[test]
    fn letters_light_up_in_reading_order() {
        let mut name = name(Effect::Hop);
        assert_eq!(letter(&name, 35), letter(&name, 135));
        name.animate(0., |_| 0., |_| 0., WARM_UP);
        assert!(letter(&name, 35).1 > letter(&name, 135).1);
        assert!(!name.lit());
        name.animate(0., |_| 0., |_| 0., 1.);
        assert_eq!([letter(&name, 35), letter(&name, 135)], [(40, 255); 2]);
        assert!(name.lit());
    }

    #[test]
    fn only_letters_in_front_of_loud_notes_hop_and_fall_back() {
        let mut name = name(Effect::Hop);
        name.animate(1., |x| if x < 85. { 1. } else { THRESHOLD }, |_| 0., 1.);
        assert_eq!(letter(&name, 35).0, 29);
        assert_eq!(letter(&name, 135).0, 40);
        name.animate(0., |_| 0., |_| 0., 1.);
        assert_eq!(letter(&name, 35).0, 40);
    }

    #[test]
    fn every_effect_answers_the_sound_and_ends_with_the_name_at_rest() {
        for effect in Effect::ALL {
            let mut name = name(effect);
            name.animate(0., |_| 0., |_| 0., 2.);
            let rest = name.mask();
            let drawn = |name: &Name| -> Vec<u8> {
                let halo = |name: &Name| {
                    let mut light = Light::dark(170, 120);
                    name.halo(&mut light);
                    (light.cells.iter().sum::<f32>() * 10.) as u8
                };
                let face = name.face.pixels().iter().map(|p| p.alpha());
                face.chain([halo(name)]).collect()
            };
            let silent = drawn(&name);
            assert_eq!(silent[..rest.len()], rest, "{effect:?}");
            name.age = 0.3;
            name.animate(1., |_| 0.8, |x| (9. * x).sin(), 0.01);
            assert_ne!(drawn(&name), silent, "{effect:?}");
            name.animate(0., |_| 0., |_| 0., 2.);
            assert_eq!(drawn(&name), silent, "{effect:?}");
        }
    }
}
