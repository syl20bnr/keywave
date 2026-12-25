//! Turns the sound around the playhead into the curves of the wave.
use relay_keyboard::{Clip, RATE};
use std::f32::consts::TAU;

/// The traces show this many seconds, a little more than one frame, so no
/// part of a clip plays without being drawn.
const WINDOW: f32 = 0.018;
/// The trigger moves the window by at most this many samples, or 4 ms.
const TRIGGER: isize = 192;
/// Amplitude of the loudest peak in the ten clips.
const FULL_SCALE: f32 = 0.34;

const BANDS: usize = 72;
const LOWEST_HZ: f32 = 100.;
const HIGHEST_HZ: f32 = 5_000.;
const QUIETEST_DB: f32 = -70.;
const LOUDEST_DB: f32 = -18.;
/// Low bands need long windows to tell notes apart, high ones react faster.
const BAND_CYCLES: f32 = 14.;
const BAND_SAMPLES: [f32; 2] = [480., 2_400.];

/// A moment of a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playhead {
    pub clip: Clip,
    pub seconds: f32,
}

impl Playhead {
    pub fn finished(self) -> bool {
        // The longest window still reaches back into the clip for a moment.
        self.seconds > self.clip.duration().as_secs_f32() + BAND_SAMPLES[1] / RATE
    }
}

/// The left and right channels at one moment.
pub struct Shape {
    /// Waveform over time, where the loudest point spans `level`.
    pub traces: [Vec<f32>; 2],
    /// Loudness of each pitch from 0 to 1, from low to high.
    pub spectrum: [Vec<f32>; 2],
    /// Overall loudness from 0 to 1.
    pub level: f32,
}

/// Holds the waveform still between frames like an oscilloscope trigger.
#[derive(Default)]
pub struct Scope {
    previous: Vec<f32>,
}

impl Scope {
    pub fn read(&mut self, playhead: Option<Playhead>, points: usize) -> Shape {
        let Some(Playhead { clip, seconds }) = playhead else {
            self.previous.clear();
            return Shape {
                traces: [vec![0.; points], vec![0.; points]],
                spectrum: [vec![0.; BANDS], vec![0.; BANDS]],
                level: 0.,
            };
        };
        let sound = |i| clip.frame(i);
        let mut traces = self.traces(sound, seconds * RATE, points);
        let peak = traces.iter().flatten().fold(0f32, |p, v| p.max(v.abs()));
        // Scale the window as a whole. Quiet tails stay visible, the way they
        // are heard, and the shape of the waveform is not distorted.
        let level = (peak / FULL_SCALE).min(1.).sqrt();
        let gain = level / peak.max(1e-6);
        traces.iter_mut().flatten().for_each(|v| *v *= gain);
        Shape {
            traces,
            spectrum: spectrum(sound, (seconds * RATE) as isize),
            level,
        }
    }

    fn traces(
        &mut self,
        sound: impl Fn(isize) -> [f32; 2],
        center: f32,
        points: usize,
    ) -> [Vec<f32>; 2] {
        let step = WINDOW * RATE / (points - 1) as f32;
        let time = |i: usize| center + (i as f32 - (points - 1) as f32 / 2.) * step;
        let score = |shift: isize| -> f32 {
            let points = self.previous.iter().enumerate().step_by(3);
            points
                .map(|(i, v)| v * sound(time(i).floor() as isize + shift).iter().sum::<f32>())
                .sum()
        };
        let mut best = (0, 0.);
        if self.previous.len() == points {
            for shift in -TRIGGER..=TRIGGER {
                let score = score(shift);
                if score > best.1 {
                    best = (shift, score);
                }
            }
        }
        let mut traces = [Vec::with_capacity(points), Vec::with_capacity(points)];
        self.previous.clear();
        for i in 0..points {
            let first = time(i).floor() as isize + best.0;
            let (a, b, t) = (sound(first), sound(first + 1), time(i).rem_euclid(1.));
            for (channel, trace) in traces.iter_mut().enumerate() {
                trace.push(a[channel] + (b[channel] - a[channel]) * t);
            }
            self.previous.push(traces[0][i] + traces[1][i]);
        }
        traces
    }
}

/// Correlate a Hann window of the sound with evenly spaced pitches.
fn spectrum(sound: impl Fn(isize) -> [f32; 2], center: isize) -> [Vec<f32>; 2] {
    let mut bands = [Vec::with_capacity(BANDS), Vec::with_capacity(BANDS)];
    for band in 0..BANDS {
        let pitch = band_hz(band);
        let length = (BAND_CYCLES * RATE / pitch).clamp(BAND_SAMPLES[0], BAND_SAMPLES[1]) as isize;
        let (sin, cos) = (TAU * pitch / RATE).sin_cos();
        let (window_sin, window_cos) = (TAU / length as f32).sin_cos();
        let (mut tone, mut hann) = ([1f32, 0f32], [1f32, 0f32]);
        let mut sums = [[0f32; 2]; 2];
        for i in 0..length {
            let weight = 0.5 - 0.5 * hann[0];
            for (sum, v) in sums.iter_mut().zip(sound(center - length / 2 + i)) {
                sum[0] += v * weight * tone[0];
                sum[1] += v * weight * tone[1];
            }
            // Rotating both oscillators is much cheaper than sin and cos.
            tone = [tone[0] * cos - tone[1] * sin, tone[0] * sin + tone[1] * cos];
            hann = [
                hann[0] * window_cos - hann[1] * window_sin,
                hann[0] * window_sin + hann[1] * window_cos,
            ];
        }
        for (channel, [re, im]) in bands.iter_mut().zip(sums) {
            let amplitude = 4. * re.hypot(im) / length as f32;
            let db = 20. * amplitude.max(1e-6).log10();
            channel.push(((db - QUIETEST_DB) / (LOUDEST_DB - QUIETEST_DB)).clamp(0., 1.));
        }
    }
    bands
}

fn band_hz(band: usize) -> f32 {
    LOWEST_HZ * (HIGHEST_HZ / LOWEST_HZ).powf(band as f32 / (BANDS - 1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_keyboard::Vibe;

    const POINTS: usize = 365;

    #[test]
    fn traces_are_the_samples_of_every_clip_around_the_playhead() {
        for &clip in Vibe::ALL.into_iter().flat_map(Vibe::clips) {
            let mut scope = Scope::default();
            for frame in 1..40 {
                let seconds = frame as f32 / 60.;
                let shape = scope.read(Some(Playhead { clip, seconds }), POINTS);
                let step = WINDOW * RATE / (POINTS - 1) as f32;
                let matches = |shift: isize| {
                    let samples: Vec<[f32; 2]> = (0..POINTS)
                        .map(|i| {
                            let at = seconds * RATE + (i as f32 - (POINTS - 1) as f32 / 2.) * step;
                            let first = at.floor() as isize + shift;
                            let (a, b) = (clip.frame(first), clip.frame(first + 1));
                            [0, 1].map(|c| a[c] + (b[c] - a[c]) * at.rem_euclid(1.))
                        })
                        .collect();
                    let peak = samples
                        .iter()
                        .flatten()
                        .fold(1e-6f32, |p, v| p.max(v.abs()));
                    let [left, right] = &shape.traces;
                    samples
                        .iter()
                        .zip(left.iter().zip(right))
                        .all(|(s, (l, r))| {
                            let error = |s: f32, drawn: f32| (s / peak * shape.level - drawn).abs();
                            error(s[0], *l) < 1e-3 && error(s[1], *r) < 1e-3
                        })
                };
                assert!((-TRIGGER..=TRIGGER).any(matches), "{seconds} s");
            }
        }
    }

    #[test]
    fn spectrum_places_a_tone_at_its_pitch_loudness_and_side() {
        for band in [10, 35, 60] {
            let tone = |i: isize| [0.05 * (TAU * band_hz(band) * i as f32 / RATE).sin(), 0.];
            let [left, right] = spectrum(tone, 5_000);
            let loudest = (0..BANDS).max_by(|&a, &b| left[a].total_cmp(&left[b]));
            assert_eq!(loudest, Some(band));
            let expected = (20. * 0.05f32.log10() - QUIETEST_DB) / (LOUDEST_DB - QUIETEST_DB);
            assert!((left[band] - expected).abs() < 0.02);
            assert!(right.iter().all(|&v| v == 0.));
        }
    }

    #[test]
    fn every_clip_uses_most_of_the_height_and_ends_flat() {
        for &clip in Vibe::ALL.into_iter().flat_map(Vibe::clips) {
            let mut scope = Scope::default();
            let mut read = |seconds| scope.read(Some(Playhead { clip, seconds }), POINTS);
            let loudest = (0..60)
                .map(|i| read(i as f32 / 60.).level)
                .fold(0., f32::max);
            assert!((0.75..=1.).contains(&loudest), "{loudest}");
            let end = clip.duration().as_secs_f32() + 0.051;
            assert!(Playhead { clip, seconds: end }.finished());
            let rest = read(end);
            assert_eq!(rest.level, 0.);
            assert!(
                rest.traces
                    .iter()
                    .chain(&rest.spectrum)
                    .flatten()
                    .all(|&v| v == 0.)
            );
        }
    }
}
