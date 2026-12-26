//! Follows the clips that play, for the popup and for the wave in the settings.
use std::rc::Rc;

use keywave_popup::strands::{self, COUNT, STEP, Strands};
use relay_keyboard::Clip;

/// Two starts further apart than this are two plays of a clip.
const REPLAY: f64 = 0.06;
/// Clips that stay split. A sound hands over to the next one.
const KEPT: usize = 4;

#[derive(Clone, Copy)]
struct Playing {
    clip: Clip,
    /// Seconds on the clock of the listener's owner.
    start: f64,
}

#[derive(Default)]
pub struct Listener {
    clips: Vec<(usize, Rc<strands::Clip>)>,
    playing: Option<Playing>,
    /// Plays once its own start comes, so the clip before it can end.
    next: Option<Playing>,
}

impl Listener {
    /// Forget what plays, but not the clips.
    pub fn rest(&mut self) {
        self.playing = None;
        self.next = None;
    }

    pub fn hear(&mut self, clip: Clip, start: f64) {
        for known in [&mut self.playing, &mut self.next].into_iter().flatten() {
            if known.clip == clip && (known.start - start).abs() < REPLAY {
                // Follow the audio clock without copying its jitter.
                known.start += (start - known.start) * 0.12;
                return;
            }
        }
        self.split(clip);
        self.next = Some(Playing { clip, start });
    }

    /// The bands of a clip.
    fn split(&mut self, clip: Clip) -> Rc<strands::Clip> {
        let index = clip.index();
        if let Some((_, bands)) = self.clips.iter().find(|(known, _)| *known == index) {
            return bands.clone();
        }
        let bands = Rc::new(strands::Clip::from_wav(clip.wav()));
        self.clips.insert(0, (index, bands.clone()));
        self.clips.truncate(KEPT);
        bands
    }

    /// The clip and the second of it that is heard at a moment.
    pub fn playhead(&mut self, now: f64) -> Option<(Rc<strands::Clip>, f32)> {
        if self.next.is_some_and(|next| now >= next.start) {
            self.playing = self.next.take();
        }
        let playing = self.playing?;
        let clip = self.split(playing.clip);
        let seconds = (now - playing.start) as f32;
        (seconds >= 0. && seconds < clip.seconds() + 0.5).then_some((clip, seconds))
    }
}

/// The waveform of the popup, for drawings elsewhere.
#[derive(Default)]
pub struct SoundWave {
    listener: Listener,
    strands: Strands,
    last: Option<f64>,
}

impl SoundWave {
    /// Points between two values of a strand.
    pub const STEP: f32 = STEP;

    /// Follow the clip that started at a moment, both in seconds.
    pub fn follow(&mut self, heard: Option<(Clip, f64)>, now: f64) {
        let elapsed = self.last.map_or(0., |last| now - last);
        if !(0. ..0.5).contains(&elapsed) {
            self.strands = Strands::default();
            self.listener.rest();
        }
        self.last = Some(now);
        if let Some((clip, start)) = heard {
            self.listener.hear(clip, start);
        }
        let playhead = self.listener.playhead(now);
        let sound = playhead.as_ref().map(|(clip, at)| (clip.as_ref(), *at));
        self.strands.follow(sound, elapsed.min(0.05) as f32, 0.);
    }

    /// The bass, the middle and the treble. Each has the height from -1 to 1
    /// and the loudness from 0 to 1 of its points, the latest sound first.
    pub fn strands(&self) -> [&[[f32; 2]]; COUNT] {
        self.strands.curves.each_ref().map(|curve| &curve[..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_keyboard::Vibe;

    #[test]
    fn a_live_wave_follows_each_clip_and_then_lies_flat() {
        let [first, second, ..] = Vibe::SingleSaw.clips();
        let mut wave = SoundWave::default();
        let high = |wave: &SoundWave| {
            let points = wave.strands().into_iter().flatten();
            points.fold(0f32, |high, [height, _]| high.max(height.abs()))
        };
        let mut shapes = vec![];
        for i in 0..90 {
            let now = f64::from(i) / 30.;
            // The second one waits for its start.
            let heard = if i < 10 {
                (*first, 0.)
            } else {
                (*second, 0.45)
            };
            wave.follow(Some(heard), now);
            if i == 9 || i == 20 {
                assert!(high(&wave) > 0.2, "frame {i}");
                shapes.push(wave.strands()[1].to_vec());
            }
        }
        assert_ne!(shapes[0], shapes[1]);
        assert!(high(&wave) < 0.02);
    }
}
