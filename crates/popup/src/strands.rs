//! Turns the sound at the playhead into the three strands of light.
//!
//! The strands are the bass, the middle and the treble of the sample that
//! plays. Each one draws the last cycles of its band behind the light, as high
//! as the band was loud when the light left that point. Like the trigger of an
//! oscilloscope, a strand starts each frame where the waveform fits the frame
//! before, so it flows and morphs without a jump.
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

pub const RATE: f32 = 48_000.;
pub const COUNT: usize = 3;
/// Points of a strand, and the distance between two of them.
pub const POINTS: usize = 384;
pub const STEP: f32 = 2.;

/// Seconds of loudness for each point behind the light. A sixteenth note is as
/// long as 126 points.
const HISTORY: f32 = 0.000_9;
/// Points per second that a strand flows away from a light at rest.
const DRIFT: f32 = 170.;
/// Seconds for the waveform to change into the next one.
const MORPH: f32 = 0.045;

struct Band {
    /// Limits in hertz. `None` is open.
    above: Option<f32>,
    below: Option<f32>,
    /// Samples for each point, so that the notes of every band are waves of a
    /// similar width.
    pace: f32,
    /// Longest cycle in samples, and the steps to search it with.
    cycle: usize,
    stride: usize,
    height: f32,
}

const BANDS: [Band; COUNT] = [
    Band {
        above: None,
        below: Some(150.),
        pace: 6.,
        cycle: 1_200,
        stride: 8,
        height: 1.,
    },
    Band {
        above: Some(150.),
        below: Some(900.),
        pace: 0.9,
        cycle: 300,
        stride: 2,
        height: 0.86,
    },
    Band {
        above: Some(900.),
        below: Some(3_200.),
        pace: 0.42,
        cycle: 64,
        stride: 1,
        height: 0.62,
    },
];

/// A sound split into its bands.
pub struct Clip {
    /// Samples of each band.
    waves: [Vec<f32>; COUNT],
    /// Loudness of each band from 0 to 1, once per [`LEVEL_STEP`] samples.
    levels: [Vec<f32>; COUNT],
}

const LEVEL_STEP: usize = 48;

impl Clip {
    /// Read a WAV file with 16-bit stereo samples.
    pub fn from_wav(wav: &[u8]) -> Self {
        let (frames, _) = wav.get(44..).unwrap_or_default().as_chunks::<4>();
        Self::new(
            frames
                .iter()
                .map(|&[a, b, c, d]| {
                    let [l, r] = [[a, b], [c, d]].map(|s| f32::from(i16::from_le_bytes(s)));
                    (l + r) / 65_536.
                })
                .collect(),
        )
    }

    /// Split samples from -1 to 1, [`RATE`] of them for each second.
    pub fn new(sound: Vec<f32>) -> Self {
        let waves = BANDS.each_ref().map(|band| {
            let mut wave = sound.clone();
            // Two passes of each filter keep the bands well apart.
            for _ in 0..2 {
                if let Some(hz) = band.above {
                    Filter::new(hz, true).run(&mut wave);
                }
                if let Some(hz) = band.below {
                    Filter::new(hz, false).run(&mut wave);
                }
            }
            wave
        });
        let levels = waves.each_ref().map(|wave| loudness(wave));
        Self { waves, levels }
    }

    pub fn seconds(&self) -> f32 {
        self.waves[0].len() as f32 / RATE
    }

    fn sample(&self, band: usize, at: f32) -> f32 {
        read(&self.waves[band], at)
    }

    fn level(&self, band: usize, seconds: f32) -> f32 {
        read(&self.levels[band], seconds * RATE / LEVEL_STEP as f32) * BANDS[band].height
    }
}

/// Read between two values. There is silence around them.
fn read(values: &[f32], at: f32) -> f32 {
    if at < 0. {
        return 0.;
    }
    let (i, t) = (at as usize, at.fract());
    let get = |i: usize| values.get(i).copied().unwrap_or(0.);
    get(i) + (get(i + 1) - get(i)) * t
}

/// Follow the loudness: quick to rise and slower to fall, as it is heard.
fn loudness(wave: &[f32]) -> Vec<f32> {
    let (rise, fall) = (0.35, 0.028);
    let mut level = 0f32;
    let mut levels: Vec<f32> = wave
        .chunks(LEVEL_STEP)
        .map(|chunk| {
            let peak = chunk.iter().fold(0f32, |p, v| p.max(v.abs()));
            level += (peak - level) * if peak > level { rise } else { fall };
            level
        })
        .collect();
    let most = levels.iter().copied().fold(1e-4, f32::max);
    for level in &mut levels {
        // Quiet tails stay visible, the way they are heard.
        *level = (*level / most).powf(0.62);
    }
    levels
}

/// A second-order Butterworth filter.
struct Filter {
    feed: [f32; 3],
    back: [f32; 2],
}

impl Filter {
    fn new(hz: f32, high: bool) -> Self {
        let (sin, cos) = (TAU * hz / RATE).sin_cos();
        let alpha = sin * FRAC_1_SQRT_2;
        let scale = 1. / (1. + alpha);
        let side = if high { 1. + cos } else { 1. - cos } / 2. * scale;
        Self {
            feed: [side, if high { -2. } else { 2. } * side, side],
            back: [-2. * cos * scale, (1. - alpha) * scale],
        }
    }

    fn run(&self, wave: &mut [f32]) {
        let mut state = [0f32; 2];
        for v in wave {
            let x = *v;
            let y = self.feed[0] * x + state[0];
            state[0] = self.feed[1] * x - self.back[0] * y + state[1];
            state[1] = self.feed[2] * x - self.back[1] * y;
            *v = y;
        }
    }
}

/// The strands of one frame. Index 0 is at the light.
pub struct Strands {
    /// Waveforms from -1 to 1, before they get their height.
    shapes: [[f32; POINTS]; COUNT],
    fresh: [f32; POINTS],
    /// Height from -1 to 1 and loudness from 0 to 1 of every point.
    pub curves: [[[f32; 2]; POINTS]; COUNT],
    /// Loudness of the moment from 0 to 1.
    pub level: f32,
}

impl Default for Strands {
    fn default() -> Self {
        Self {
            shapes: [[0.; POINTS]; COUNT],
            fresh: [0.; POINTS],
            curves: [[[0.; 2]; POINTS]; COUNT],
            level: 0.,
        }
    }
}

impl Strands {
    /// Draw the sound at `playhead`, `elapsed` seconds after the last frame,
    /// while the light moved `travel` points.
    pub fn follow(&mut self, playhead: Option<(&Clip, f32)>, elapsed: f32, travel: f32) {
        // The strands stay where the light left them on the screen.
        let flow = (travel.abs() + DRIFT * elapsed) / STEP;
        let blend = 1. - (-elapsed / MORPH).exp();
        self.level = 0.;
        for k in 0..COUNT {
            slide(&mut self.shapes[k], flow);
            if let Some((clip, seconds)) = playhead {
                self.lock(clip, k, seconds);
                // What enters at the light has no past to change from.
                let entered = flow.ceil() as usize;
                for (i, (shape, fresh)) in self.shapes[k].iter_mut().zip(&self.fresh).enumerate() {
                    let share = if i < entered { 1. } else { blend };
                    *shape += (fresh - *shape) * share;
                }
                self.level = self.level.max(clip.level(k, seconds));
            }
            for (i, curve) in self.curves[k].iter_mut().enumerate() {
                let level = playhead.map_or(0., |(clip, seconds)| {
                    clip.level(k, seconds - i as f32 * STEP * HISTORY)
                });
                // Settle instead of dropping when a new clip takes over.
                let settle = 1. - (-elapsed / 0.03).exp();
                curve[1] += (level - curve[1]) * settle;
                curve[0] = self.shapes[k][i] * curve[1];
            }
        }
    }

    /// Fill `fresh` with the last cycles of a band, from the start that fits
    /// the shape on screen best.
    fn lock(&mut self, clip: &Clip, k: usize, seconds: f32) {
        let band = &BANDS[k];
        let now = seconds * RATE;
        let shape = &self.shapes[k];
        let at = |shift: usize, i: usize| now - shift as f32 - i as f32 * STEP * band.pace;
        let mut best = (0, 0.);
        for shift in (0..band.cycle).step_by(band.stride) {
            let (mut fit, mut power) = (0., 1e-9);
            // The part near the light is the brightest, so it counts most.
            for i in (0..POINTS / 2).step_by(6) {
                let v = clip.sample(k, at(shift, i));
                fit += v * shape[i];
                power += v * v;
            }
            let score = fit / power.sqrt();
            if score > best.1 {
                best = (shift, score);
            }
        }
        for (i, v) in self.fresh.iter_mut().enumerate() {
            *v = clip.sample(k, at(best.0, i));
        }
        // Round off what is narrower than the strand itself.
        for _ in 0..3 {
            soften(&mut self.fresh);
        }
        // Even out the loudness of the window. The levels bring it back.
        let mut peak = 0f32;
        let hold = 0.992f32;
        let mut peaks = [0f32; POINTS];
        for i in 0..POINTS {
            peak = (peak * hold).max(self.fresh[i].abs());
            peaks[i] = peak;
        }
        peak = 0.;
        for i in (0..POINTS).rev() {
            peak = (peak * hold).max(self.fresh[i].abs());
            self.fresh[i] /= peaks[i].max(peak).max(1e-4);
        }
    }
}

/// Average each point with the two next to it on either side.
fn soften(shape: &mut [f32; POINTS]) {
    let old = *shape;
    let get = |i: usize| old[i.min(POINTS - 1)];
    for (i, v) in shape.iter_mut().enumerate() {
        let sides = get(i.saturating_sub(1)) + get(i + 1);
        let ends = get(i.saturating_sub(2)) + get(i + 2);
        *v = (6. * old[i] + 4. * sides + ends) / 16.;
    }
}

/// Move a shape away from the light by a fraction of its points.
fn slide(shape: &mut [f32; POINTS], flow: f32) {
    for i in (0..POINTS).rev() {
        let from = i as f32 - flow;
        shape[i] = if from <= 0. {
            shape[0]
        } else {
            read(shape, from)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clips() -> Vec<Clip> {
        ["groove", "single-saw", "supersaw", "overdrive", "buzzsaw"]
            .iter()
            .flat_map(|vibe| std::fs::read_dir(format!("../../brand/sounds/{vibe}")).unwrap())
            .map(|file| Clip::from_wav(&std::fs::read(file.unwrap().path()).unwrap()))
            .collect()
    }

    #[test]
    fn a_tone_lands_on_the_strand_of_its_pitch() {
        for (hz, strand) in [(50., 0), (440., 1), (1_800., 2)] {
            let mut wav = vec![0; 44];
            for i in 0..24_000 {
                let v = (8_000. * (TAU * hz * i as f32 / RATE).sin()) as i16;
                wav.extend([v.to_le_bytes(), v.to_le_bytes()].concat());
            }
            let clip = Clip::from_wav(&wav);
            let power = |k: usize| clip.waves[k].iter().map(|v| v * v).sum::<f32>();
            let loudest = (0..COUNT).max_by(|&a, &b| power(a).total_cmp(&power(b)));
            assert_eq!(loudest, Some(strand), "{hz} Hz");
        }
    }

    #[test]
    fn every_clip_flows_without_a_jump_then_rests() {
        for clip in clips() {
            let mut strands = Strands::default();
            let elapsed = 1. / 120.;
            let mut before = strands.curves;
            let mut highest = 0f32;
            let mut frame = 0;
            while frame as f32 * elapsed < clip.seconds() + 0.5 {
                let playhead = Some((&clip, frame as f32 * elapsed));
                strands.follow(playhead, elapsed, 0.);
                let flow = DRIFT * elapsed / STEP;
                for k in 0..COUNT {
                    let points = strands.curves[k].iter().enumerate();
                    for (i, &[height, level]) in points.take(POINTS - 2).skip(1) {
                        assert!(height.abs() <= 1. && (0. ..=1.).contains(&level));
                        highest = highest.max(height.abs());
                        // Compare with the same point of the flowing strand.
                        let from = (i as f32 - flow).max(0.);
                        let (j, t) = (from as usize, from.fract());
                        let [a, b] = [before[k][j][0], before[k][j + 1][0]];
                        let jump = (height - (a + (b - a) * t)).abs();
                        // The first frames rise with the attack of the sound.
                        assert!(frame < 6 || jump < 0.36, "{jump} at {frame} {k} {i}");
                    }
                }
                before = strands.curves;
                frame += 1;
            }
            assert!(highest > 0.6, "{highest}");
            assert!(strands.level < 0.01);
            assert!(strands.curves.iter().flatten().all(|c| c[0].abs() < 0.02));
        }
    }

    #[test]
    fn strands_show_the_samples_of_the_clip() {
        for clip in clips().iter().step_by(7) {
            let mut strands = Strands::default();
            for frame in 1..90 {
                let seconds = frame as f32 / 120.;
                for (k, band) in BANDS.iter().enumerate() {
                    strands.lock(clip, k, seconds);
                    // The strand is the sound from some start within a cycle.
                    let fit = |shift: usize| {
                        let (mut fit, mut a, mut b) = (0., 1e-9, 1e-9);
                        for (i, &shown) in strands.fresh[..POINTS / 4].iter().enumerate() {
                            let at = seconds * RATE - shift as f32 - i as f32 * STEP * band.pace;
                            let v = clip.sample(k, at);
                            fit += v * shown;
                            a += v * v;
                            b += shown * shown;
                        }
                        fit / (a * b).sqrt()
                    };
                    let shifts = (0..band.cycle).step_by(band.stride);
                    let best = shifts.map(fit).fold(0., f32::max);
                    assert!(best > 0.8, "strand {k} at {seconds} s: {best}");
                }
                strands.follow(Some((clip, seconds)), 1. / 120., 0.);
            }
        }
    }
}
