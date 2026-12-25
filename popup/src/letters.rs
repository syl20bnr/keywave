//! The ways the name of the computer in use can move with the sound. Every
//! effect keeps the name readable and ends with it lit and at rest. The simple
//! popup of Keywave has the same ones in `crates/desktop/src/wave`.
use crate::protocol::Effect;

/// Brightness of a name at rest, before its letters light up.
pub const UNLIT: f32 = 0.62;
/// Seconds between the first and the last letter lighting up, however long
/// the name is.
const IGNITION: f32 = 0.2;
const WARM_UP: f32 = 0.08;
/// Seconds for a letter to fall back and cool to a third.
const RELEASE: f32 = 0.09;
/// Notes quieter than this do not move a letter.
const THRESHOLD: f32 = 0.22;

// Lengths are shares of the size of the text.
const HOP: f32 = 0.38;
const SWELL: f32 = 0.38;
const RIPPLE: f32 = 0.2;
const RIPPLE_LENGTH: f32 = 0.95;
const RIPPLE_SPEED: f32 = 15.;
const SLIP: f32 = 0.55;
/// Slices of a glitch hold still below this level of the waveform.
const GRIP: f32 = 0.25;
/// Seconds after which letters fill up for good, and how long that takes.
const FULL_AFTER: f32 = 0.45;
const FILLING: f32 = 0.3;
/// Seconds between two states of a flickering tube, and until it is steady.
const FLICKER: f32 = 0.035;
const STEADY: f32 = 0.42;

/// How one letter is drawn. Lengths are shares of the size of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Upwards.
    pub lift: f32,
    /// How much the letter leans to follow a ripple.
    pub slope: f32,
    pub scale: f32,
    pub bright: f32,
    /// Light given off around the letter.
    pub halo: f32,
    /// Share of the letter that is filled, from the bottom.
    pub fill: f32,
}

/// Follows the sound with the letters of one name.
#[derive(Clone, Debug)]
pub struct Letters {
    pub effect: Effect,
    /// Loudness of the notes at each letter, which fades with time.
    energy: Vec<f32>,
    /// Loudness of the sound, which fades with time.
    pub level: f32,
    age: f32,
}

impl Letters {
    pub fn new(effect: Effect, count: usize) -> Self {
        Self {
            effect,
            energy: vec![0.; count],
            level: 0.,
            age: 0.,
        }
    }

    /// `loudness` tells how loud the notes at a letter are.
    pub fn follow(&mut self, level: f32, loudness: impl Fn(usize) -> f32, elapsed: f32) {
        self.age += elapsed;
        let release = (-elapsed / RELEASE).exp();
        // Come to a full stop once the movement is too small to see.
        let fade = |v: f32| Some(v * release).filter(|v| *v > 0.004).unwrap_or(0.);
        for (i, energy) in self.energy.iter_mut().enumerate() {
            let heard = ((loudness(i) - THRESHOLD) / (1. - THRESHOLD)).clamp(0., 1.);
            // Rise within a few frames, so a letter never jumps.
            let rise = 1. - (-elapsed / 0.012).exp();
            *energy = fade(*energy).max(*energy + (heard - *energy) * rise);
        }
        self.level = level.max(fade(self.level));
    }

    /// The pose of a letter in the middle of its card's light `lit`, `x` sizes
    /// of the text from the start of the name.
    pub fn pose(&self, index: usize, x: f32, lit: f32) -> Pose {
        let since = self.age - IGNITION * index as f32 / self.energy.len().max(2) as f32;
        let warmth = (since / WARM_UP).clamp(0., 1.);
        let energy = self.energy[index];
        let mut pose = Pose {
            lift: 0.,
            slope: 0.,
            scale: 1.,
            bright: UNLIT + (1. - UNLIT) * warmth,
            halo: energy.max(warmth * (-since.max(0.) / RELEASE).exp()),
            fill: 1.,
        };
        match self.effect {
            Effect::Hop => pose.lift = HOP * energy,
            Effect::Neon => {
                let on = tube(index, self.age);
                pose.bright = 0.35 + 0.65 * on;
                pose.halo = on * (3. * energy).max(1.5 * (-self.age / STEADY).exp() - 0.1);
            }
            Effect::Swell => pose.scale = 1. + SWELL * energy,
            Effect::Fill => {
                let full = ((self.age - FULL_AFTER) / FILLING).clamp(0., 1.);
                pose.bright = 1.;
                pose.fill = energy + (1. - energy) * full;
            }
            Effect::Ripple => {
                let phase = x / RIPPLE_LENGTH - self.age * RIPPLE_SPEED;
                let height = RIPPLE * self.level;
                pose.lift = height * phase.sin();
                pose.slope = height / RIPPLE_LENGTH * phase.cos();
            }
            Effect::Glitch => (),
        }
        // A computer that was left goes back to rest.
        pose.bright = UNLIT + (pose.bright - UNLIT) * lit;
        pose.halo = pose.halo.min(1.) * lit;
        pose
    }

    /// How far a slice of the name slips sideways when the waveform is at
    /// `wave` there.
    pub fn slip(wave: f32) -> f32 {
        SLIP * wave.signum() * (wave.abs() - GRIP).max(0.)
    }

    /// How far loud sounds split the colors of the name.
    pub fn split(&self) -> f32 {
        self.level
            * match self.effect {
                Effect::Hop => 1.,
                Effect::Glitch => 1.5,
                _ => 0.,
            }
    }
}

/// Whether a neon tube is on, from 0 to 1. Each one starts in its own rhythm.
fn tube(index: usize, age: f32) -> f32 {
    if age >= STEADY {
        return 1.;
    }
    let step = (age / FLICKER) as u32;
    let mut noise = (index as u32 * 97 + step + 1).wrapping_mul(0x9E37_79B9);
    noise = (noise ^ (noise >> 15)).wrapping_mul(0x85EB_CA6B);
    noise ^= noise >> 13;
    f32::from(u8::from(
        noise as f32 / (u32::MAX as f32) < 0.25 + age / STEADY,
    ))
}

/// Whether each letter can be drawn on its own. The letters of some scripts
/// join, and accents may be letters of their own. Such a name moves as one.
pub fn separate(name: &str) -> bool {
    name.chars().all(|c| {
        matches!(c,
            ' '..='\u{24f}' | '\u{370}'..='\u{482}' | '\u{48a}'..='\u{52f}'
            | '\u{1e00}'..='\u{1fff}' | '\u{2010}'..='\u{2027}' | '\u{3000}'..='\u{3029}'
            | '\u{3030}'..='\u{3098}' | '\u{309b}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}'
            | '\u{ff01}'..='\u{ff9d}')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Effect; 6] = [
        Effect::Hop,
        Effect::Neon,
        Effect::Glitch,
        Effect::Ripple,
        Effect::Swell,
        Effect::Fill,
    ];

    #[test]
    fn every_effect_ends_with_the_name_lit_and_at_rest() {
        for effect in ALL {
            let mut letters = Letters::new(effect, 6);
            for _ in 0..60 {
                letters.follow(1., |_| 1., 1. / 120.);
            }
            for _ in 0..240 {
                letters.follow(0., |_| 0., 1. / 120.);
            }
            for i in 0..6 {
                let pose = letters.pose(i, i as f32, 1.);
                assert_eq!((pose.lift, pose.slope, pose.scale), (0., 0., 1.));
                assert_eq!((pose.bright, pose.fill), (1., 1.), "{effect:?}");
                assert!(pose.halo < 0.02, "{effect:?}");
                assert_eq!(letters.pose(i, 0., 0.).bright, UNLIT);
            }
            assert_eq!(letters.split(), 0.);
        }
    }

    #[test]
    fn letters_light_up_in_reading_order_and_follow_their_own_notes() {
        let mut letters = Letters::new(Effect::Hop, 6);
        letters.follow(1., |i| if i == 5 { 1. } else { THRESHOLD }, WARM_UP);
        assert!(letters.pose(0, 0., 1.).bright > letters.pose(5, 0., 1.).bright);
        assert_eq!(letters.pose(0, 0., 1.).lift, 0.);
        assert!(letters.pose(5, 0., 1.).lift > 0.2);
    }

    #[test]
    fn only_scripts_without_joined_letters_are_split() {
        for name in ["Studio", "Bureau d’été", "Мир", "日本語の名前", "컴퓨터"] {
            assert!(separate(name), "{name}");
        }
        for name in ["حاسوب", "कंप्यूटर", "e\u{301}", "PC 🎮"] {
            assert!(!separate(name), "{name}");
        }
    }
}
