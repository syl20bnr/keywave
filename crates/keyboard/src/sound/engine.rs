//! Clock the arpeggios from audio frames, independent of thread wakeups and buffer size.

use std::time::{Duration, Instant};

use super::{Cue, Sound, Vibe};

const SOURCE_RATE: u64 = super::RATE as u64;
const SIXTEENTHS_PER_BEAT: u32 = 4;
const SIXTEENTHS_PER_MINUTE: u32 = 132 * SIXTEENTHS_PER_BEAT;
const FADE_FRAMES: u64 = SOURCE_RATE * 8 / 1000;

pub(super) struct Engine {
    rate: u32,
    current: Option<Voice>,
    outgoing: Option<Voice>,
    phase: u32,
    sixteenths: u32,
    pending: Option<Cue>,
    /// Phrases of this vibe go on beat after beat, at this volume.
    held: Option<(Vibe, u8)>,
    rng: fastrand::Rng,
}

impl Engine {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            current: None,
            outgoing: None,
            phase: 0,
            sixteenths: 0,
            pending: None,
            held: None,
            rng: fastrand::Rng::new(),
        }
    }

    pub(super) fn hold(&mut self, held: Option<(Vibe, u8)>) {
        self.held = held;
    }

    pub(super) fn trigger(&mut self, cue: Cue) {
        if self.current.is_none() {
            self.phase = 0;
            self.start(cue);
        } else {
            self.pending = Some(cue);
        }
    }

    fn start(&mut self, cue: Cue) {
        self.outgoing = self.current.replace(Voice::new(cue));
        self.sixteenths = 0;
    }

    /// Tell the popup when the clip started. The next frame is heard at `next`.
    pub(super) fn publish(&self, sound: &Sound, next: Instant) {
        sound.publish(self.current.as_ref().and_then(|voice| {
            let frames = voice.position as f64 / f64::from(self.rate);
            let played = Duration::from_secs_f64(frames / SOURCE_RATE as f64);
            Some((voice.cue, next.checked_sub(played)?))
        }));
    }

    pub(super) fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.phase >= 60 * self.rate {
            // Carry the fractional frame across handoffs. A beat at 132 BPM
            // spans 21,818.18… frames at 48 kHz.
            self.phase -= 60 * self.rate;
            self.sixteenths += 1;
            // Keep the four-note run intact. Once only the release is left,
            // the next sixteenth is enough to bring the kick back in time.
            if self.sixteenths >= SIXTEENTHS_PER_BEAT
                && let Some(cue) = self.pending.take().or_else(|| {
                    let (vibe, volume) = self.held?;
                    Some(Cue::random(&mut self.rng, vibe, volume))
                })
            {
                self.start(cue);
            }
        }

        let voice = self.current.as_mut()?;
        self.phase += SIXTEENTHS_PER_MINUTE;
        let position = voice.position;
        let mut frame = voice.next(self.rate);
        if let Some(previous) = &mut self.outgoing {
            // Smoothly trade the old resolution for the new kick, with the
            // same complementary gains on both channels to preserve stereo.
            let t = position as f32 / (FADE_FRAMES * self.rate as u64) as f32;
            if t >= 1.0 {
                self.outgoing = None;
            } else {
                let mix = t * t * (3.0 - 2.0 * t);
                let old = previous.next(self.rate);
                for (new, old) in frame.iter_mut().zip(old) {
                    *new = old + (*new - old) * mix;
                }
            }
        }
        if voice.position >= voice.cue.clip().frames() as u64 * self.rate as u64 {
            self.current = None;
        }
        Some(frame)
    }
}

struct Voice {
    cue: Cue,
    gain: f32,
    // Source frame index times the output rate, for fractional resampling.
    position: u64,
}

impl Voice {
    fn new(cue: Cue) -> Self {
        Self {
            cue,
            // Preserve the slider's quadratic curve on both sides of a fade.
            gain: (f32::from(cue.volume.min(100)) / 100.).powi(2),
            position: 0,
        }
    }

    fn next(&mut self, rate: u32) -> [f32; 2] {
        let rate = u64::from(rate);
        let index = (self.position / rate) as isize;
        let fraction = (self.position % rate) as f32 / rate as f32;
        self.position += SOURCE_RATE;
        let clip = self.cue.clip();
        let mut frame = clip.frame(index);
        if fraction != 0.0 {
            let next = clip.frame(index + 1);
            for (value, next) in frame.iter_mut().zip(next) {
                *value += (next - *value) * fraction;
            }
        }
        frame.map(|value| value * self.gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Cue = Cue {
        index: 0,
        volume: 100,
    };
    const SECOND: Cue = Cue {
        index: 1,
        volume: 50,
    };

    #[test]
    fn isolated_switches_play_the_original_stereo_cue_through_the_release() {
        let mut engine = Engine::new(48_000);
        for cue in [FIRST, SECOND] {
            assert!(engine.next_frame().is_none());
            engine.trigger(cue);
            let gain = if cue == FIRST { 1. } else { 0.25 };
            for i in 0..cue.clip().frames() {
                assert_eq!(
                    engine.next_frame(),
                    Some(cue.clip().frame(i as isize).map(|v| v * gain))
                );
            }
            assert!(engine.next_frame().is_none());
        }
    }

    #[test]
    fn rapid_switches_share_one_pending_handoff_and_crossfade_on_the_beat() {
        let mut engine = Engine::new(48_000);
        let mut first = Voice::new(FIRST);
        let mut second = Voice::new(SECOND);
        for i in 0..21_819 {
            if i % 300 == 0 {
                engine.trigger(if i == 0 { FIRST } else { SECOND });
            }
            assert_eq!(engine.next_frame(), Some(first.next(48_000)));
        }
        for i in 0..65_455 {
            let old = first.next(48_000);
            let new = second.next(48_000);
            let played = engine.next_frame().unwrap();
            match i {
                0 => assert_eq!(played, old),
                192 => {
                    for ch in 0..2 {
                        assert_eq!(played[ch], (old[ch] + new[ch]) * 0.5);
                    }
                }
                384.. => assert_eq!(played, new),
                _ => {}
            }
        }
        assert!(engine.next_frame().is_none());
    }

    #[test]
    fn popup_tracks_the_playing_clip_until_the_latest_request_takes_over() {
        let sound = Sound::default();
        let shown = sound.clone();
        let mut engine = Engine::new(48_000);
        assert!(shown.playhead().is_none());
        engine.trigger(FIRST);
        for _ in 0..12_000 {
            engine.next_frame().unwrap();
        }
        sound.request(FIRST);
        sound.request(SECOND);
        engine.trigger(sound.take_request().unwrap());
        assert!(sound.take_request().is_none());
        let next = Instant::now() + Duration::from_millis(20);
        engine.publish(&sound, next);
        let (clip, start) = shown.playing().unwrap();
        assert_eq!(clip, FIRST.clip());
        let played = next - start;
        assert!(played.abs_diff(Duration::from_millis(250)) < Duration::from_micros(2));
        for _ in 12_000..21_820 {
            engine.next_frame().unwrap();
        }
        engine.publish(&sound, next);
        let (clip, start) = shown.playing().unwrap();
        assert_eq!(clip, SECOND.clip());
        assert!((next - start).as_micros() < 23);
        while engine.next_frame().is_some() {}
        engine.publish(&sound, next);
        assert!(shown.playing().is_none());
    }

    #[test]
    fn switches_during_the_release_wait_only_for_the_next_sixteenth() {
        let mut engine = Engine::new(48_000);
        engine.trigger(FIRST);
        for _ in 0..24_000 {
            engine.next_frame().unwrap();
        }
        engine.trigger(FIRST);
        for _ in 24_000..27_273 {
            engine.next_frame().unwrap();
            assert!(engine.pending.is_some());
        }
        engine.next_frame().unwrap();
        assert!(engine.pending.is_none());
        assert_eq!(engine.current.unwrap().position, SOURCE_RATE);
    }

    #[test]
    fn a_held_sound_goes_on_and_ends_with_a_whole_phrase() {
        let sound = Sound::default();
        assert_eq!(sound.held(), None);
        sound.hold(Some((Vibe::Groove, 80)));
        assert_eq!(sound.held(), Some((Vibe::Groove, 80)));
        let mut engine = Engine::new(48_000);
        engine.trigger(FIRST);
        engine.hold(sound.held());
        // Let go in the middle of the third beat.
        for _ in 0..55_000 {
            engine.next_frame().unwrap();
        }
        let cue = engine.current.as_ref().unwrap().cue;
        assert!(Vibe::Groove.clips().contains(&cue.clip()));
        assert_eq!(cue.volume, 80);
        sound.hold(None);
        engine.hold(sound.held());
        let mut rest = 0;
        while engine.next_frame().is_some() {
            rest += 1;
            assert!(engine.current.as_ref().is_none_or(|voice| voice.cue == cue));
        }
        // The third phrase started after two beats.
        assert_eq!(rest, 43_637 + cue.clip().frames() - 55_000);
    }

    #[test]
    fn sustained_tapping_stays_on_the_132_bpm_grid_at_device_sample_rates() {
        for rate in [44_100, 48_000, 96_000] {
            let mut engine = Engine::new(rate);
            let mut starts = vec![];
            // 22 beats at 132 BPM last exactly ten seconds.
            for i in 0..=10 * rate {
                if i % 2048 == 0 {
                    engine.trigger(FIRST);
                }
                let frame = engine.next_frame().unwrap();
                assert!(frame.iter().all(|s| s.abs() <= 1.0));
                if engine.current.as_ref().unwrap().position == SOURCE_RATE {
                    starts.push(i);
                }
            }
            let expected: Vec<_> = (0..=22).map(|i| (i * rate * 60).div_ceil(132)).collect();
            assert_eq!(starts, expected);
        }
    }
}
