//! Optional switch cues. No file, audio device or player is needed to route input.

use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU16, AtomicU64, Ordering::Relaxed},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

mod engine;
use engine::Engine;

#[cfg_attr(target_os = "linux", path = "sound/linux.rs")]
mod player;

/// Each vibe plays the same ten phrases with a different synth sound.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Vibe {
    Groove,
    #[default]
    SingleSaw,
    Supersaw,
    Overdrive,
    Buzzsaw,
}

impl Vibe {
    pub const ALL: [Self; 5] = [
        Self::Groove,
        Self::SingleSaw,
        Self::Supersaw,
        Self::Overdrive,
        Self::Buzzsaw,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Groove => "Groove",
            Self::SingleSaw => "Single Saw",
            Self::Supersaw => "Supersaw",
            Self::Overdrive => "Overdrive",
            Self::Buzzsaw => "Buzzsaw",
        }
    }

    pub fn clips(self) -> &'static [Clip; PHRASES] {
        &BANKS[self as usize]
    }
}

const PHRASES: usize = 10;

macro_rules! bank {
    ($folder:literal) => {
        bank!($folder, "01-afterburn", "02-prism", "03-flux", "04-skylift",
            "05-velvet", "06-ricochet", "07-undertow", "08-halo", "09-vector", "10-orbit")
    };
    ($folder:literal, $($name:literal),+) => {
        [$(Clip(include_bytes!(concat!("../../../brand/sounds/", $folder, "/", $name, ".wav")))),+]
    };
}

static BANKS: [[Clip; PHRASES]; Vibe::ALL.len()] = [
    bank!("groove"),
    bank!("single-saw"),
    bank!("supersaw"),
    bank!("overdrive"),
    bank!("buzzsaw"),
];

/// Frames per second of every clip.
pub const RATE: f32 = 48_000.;

const HEADER: usize = 44;

/// One embedded WAV file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip(&'static [u8]);

impl Clip {
    /// Left and right amplitude from -1 to 1, silent outside the clip.
    #[inline]
    pub fn frame(self, index: isize) -> [f32; 2] {
        let (frames, _) = self.0[HEADER..].as_chunks::<4>();
        let frame = usize::try_from(index).ok().and_then(|i| frames.get(i));
        frame.map_or([0.; 2], |&[a, b, c, d]| {
            [[a, b], [c, d]].map(|sample| f32::from(i16::from_le_bytes(sample)) / 32_768.)
        })
    }

    /// The WAV file.
    pub fn wav(self) -> &'static [u8] {
        self.0
    }

    /// Its place among the clips of every vibe.
    pub fn index(self) -> usize {
        let all = BANKS.as_flattened();
        all.iter()
            .position(|clip| clip.0.as_ptr() == self.0.as_ptr())
            .unwrap()
    }

    pub fn at(index: usize) -> Option<Self> {
        BANKS.as_flattened().get(index).copied()
    }

    fn frames(self) -> usize {
        (self.0.len() - HEADER) / 4
    }

    pub fn duration(self) -> Duration {
        Duration::from_secs_f32(self.frames() as f32 / RATE)
    }
}

/// One slot for the latest request and one for the clip that plays with the
/// moment it starts. The audio callback never needs to lock or allocate.
#[derive(Default, Debug)]
struct Playback {
    request: AtomicU16,
    /// The vibe and the volume that go on beat after beat.
    held: AtomicU16,
    /// The index of the clip plus one, then its start in microseconds.
    playing: AtomicU64,
}

const START_BITS: u32 = 56;

/// An hour before the first use, so a start is never negative.
fn epoch() -> Instant {
    static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
    *EPOCH
}

const BEFORE_EPOCH: Duration = Duration::from_secs(3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cue {
    index: u8,
    volume: u8,
}

impl Cue {
    fn random(rng: &mut fastrand::Rng, vibe: Vibe, volume: u8) -> Self {
        Self {
            index: (vibe as usize * PHRASES + rng.usize(..PHRASES)) as u8,
            volume,
        }
    }

    fn clip(self) -> Clip {
        BANKS.as_flattened()[usize::from(self.index)]
    }
}

/// The live audio stream shared by consecutive switch popups.
#[derive(Clone, Debug, Default)]
pub struct Sound(Arc<Playback>);

/// Whether both are the same stream.
impl PartialEq for Sound {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Sound {}

impl Sound {
    fn request(&self, cue: Cue) {
        self.0
            .request
            .store(u16::from_le_bytes([cue.index, cue.volume]), Relaxed);
    }

    fn take_request(&self) -> Option<Cue> {
        let [index, volume] = self.0.request.swap(0, Relaxed).to_le_bytes();
        (volume != 0).then_some(Cue { index, volume })
    }

    /// Phrases of this vibe follow each other, at this volume.
    fn hold(&self, held: Option<(Vibe, u8)>) {
        let held = held.map_or([0; 2], |(vibe, volume)| [vibe as u8, volume]);
        self.0.held.store(u16::from_le_bytes(held), Relaxed);
    }

    fn held(&self) -> Option<(Vibe, u8)> {
        let [vibe, volume] = self.0.held.load(Relaxed).to_le_bytes();
        let vibe = Vibe::ALL.get(usize::from(vibe)).copied()?;
        (volume != 0).then_some((vibe, volume))
    }

    /// Tell when the first frame of a clip is heard.
    fn publish(&self, playing: Option<(Cue, Instant)>) {
        let value = playing.map_or(0, |(cue, start)| {
            let after = start.saturating_duration_since(epoch());
            let before = epoch().saturating_duration_since(start);
            let start = (BEFORE_EPOCH + after).saturating_sub(before);
            ((u64::from(cue.index) + 1) << START_BITS) | start.as_micros() as u64
        });
        self.0.playing.store(value, Relaxed);
    }

    /// The clip that plays and when its first frame is heard, read together
    /// even during a handoff. The start may be a few milliseconds away.
    pub fn playing(&self) -> Option<(Clip, Instant)> {
        let value = self.0.playing.load(Relaxed);
        let index = ((value >> START_BITS) as usize).checked_sub(1)?;
        let start = Duration::from_micros(value & ((1 << START_BITS) - 1));
        let start = if start >= BEFORE_EPOCH {
            epoch() + (start - BEFORE_EPOCH)
        } else {
            epoch().checked_sub(BEFORE_EPOCH - start)?
        };
        Some((Clip::at(index)?, start))
    }

    /// The clip that plays and how much of it has been heard.
    pub fn playhead(&self) -> Option<(Clip, Duration)> {
        let (clip, start) = self.playing()?;
        Some((clip, start.elapsed()))
    }
}

/// The thread that owns the audio device while something plays.
fn player() -> Option<&'static (SyncSender<()>, Sound)> {
    static PLAYER: LazyLock<Option<(SyncSender<()>, Sound)>> = LazyLock::new(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        let sound = Sound::default();
        let worker = sound.clone();
        thread::Builder::new()
            .name("switch sound".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    player::play(&rx, &worker);
                    worker.publish(None);
                }
            })
            .ok()
            .map(|_| (tx, sound))
    });
    PLAYER.as_ref()
}

/// Only the sound waits for the beat. Input routing never waits on the audio device.
pub fn play_sound(vibe: Vibe, volume: u8) -> Option<Sound> {
    if volume == 0 {
        return None;
    }
    let (wake, sound) = player()?;
    sound.request(Cue::random(&mut fastrand::Rng::new(), vibe, volume));
    let _ = wake.try_send(());
    Some(sound.clone())
}

/// Plays one phrase after the other on the beat, as if someone hammered the
/// switch shortcut. The last phrase plays to its end after the drop.
#[derive(Debug)]
pub struct HeldSound(Sound);

pub fn hold_sound(vibe: Vibe, volume: u8) -> Option<HeldSound> {
    let sound = play_sound(vibe, volume)?;
    sound.hold(Some((vibe, volume)));
    Some(HeldSound(sound))
}

impl HeldSound {
    pub fn sound(&self) -> &Sound {
        &self.0
    }
}

impl Drop for HeldSound {
    fn drop(&mut self) {
        self.0.hold(None);
        if let Some((wake, _)) = player() {
            // The device stays open for the rest of the phrase.
            let _ = wake.try_send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_switches_draw_all_ten_phrases_from_only_the_selected_vibe() {
        let mut rng = fastrand::Rng::with_seed(42);
        for vibe in Vibe::ALL {
            let mut heard = [false; PHRASES];
            for _ in 0..256 {
                let cue = Cue::random(&mut rng, vibe, 100);
                let phrase = vibe.clips().iter().position(|&c| c == cue.clip()).unwrap();
                heard[phrase] = true;
            }
            assert!(heard.into_iter().all(|played| played));
        }
    }

    #[test]
    fn embedded_wavs_have_complete_stereo_pcm_frames() {
        for &Clip(wav) in BANKS.as_flattened() {
            let word = |i| u32::from_le_bytes(wav[i..i + 4].try_into().unwrap()) as usize;
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(word(4) + 8, wav.len());
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            assert_eq!(word(16), 16);
            assert_eq!(&wav[20..24], &[1, 0, 2, 0]); // PCM, two channels
            assert_eq!(word(24), 48_000);
            assert_eq!(word(28), 48_000 * 4);
            assert_eq!(&wav[32..36], &[4, 0, 16, 0]); // Four bytes per 16-bit stereo frame
            assert_eq!(&wav[36..40], b"data");
            assert_eq!(word(40) + 44, wav.len());
            let (frames, remainder) = wav[44..].as_chunks::<4>();
            assert!(remainder.is_empty());
            assert_eq!(frames.len(), 65_455);
            assert!(frames.iter().any(|f| f[..2] != f[2..]));
        }
    }

    #[test]
    fn frames_are_silent_outside_the_clip() {
        for &clip in BANKS.as_flattened() {
            let frames = (clip.duration().as_secs_f32() * RATE).round() as isize;
            assert!((0..frames).any(|i| clip.frame(i) != [0.; 2]));
            for outside in [-1, frames, isize::MAX] {
                assert_eq!(clip.frame(outside), [0.; 2]);
            }
        }
    }

    #[test]
    fn silent_switches_do_not_start_playback() {
        assert!(play_sound(Vibe::Groove, 0).is_none());
    }
}
