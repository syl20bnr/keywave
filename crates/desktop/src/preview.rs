//! The switch popup inside the settings window. It replays without sound for
//! as long as the window shows it, and like a real switch on request.
use std::{
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use relay_keyboard::{Clip, Vibe, play_sound};
use tiny_skia::Pixmap;

use crate::{
    artwork::{HEIGHT, MARGIN, Renderer},
    wave::{Effect, LiveWave, Moves, Playhead, SETTLE, Wave},
};

/// Time from the start of one animation to the start of the next.
const REPLAY: Duration = Duration::from_secs(5);
/// A beat of the switch sounds, which no silent animation cuts short either.
const BEAT: Duration = Duration::from_millis(455);
/// An audio device can take this long to start.
const PATIENCE: Duration = Duration::from_secs(2);
/// A preview frame at 120 Hz, including the time spent drawing it.
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 120);
/// The moment of the first clip that a still shows.
const STILL_SECONDS: f32 = 0.13;

/// What the popup shows, and how wide it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewScene {
    pub name: String,
    pub accent: [u8; 3],
    pub light: bool,
    pub vibe: Vibe,
    /// Width of the image in points, with its margins.
    pub width: u32,
    /// Whether the animation plays. The popup rests otherwise.
    pub playing: bool,
}

/// Straight RGBA pixels at two pixels per point.
#[derive(Clone, Debug)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

type Frames = Arc<Mutex<Option<PreviewFrame>>>;

enum Request {
    Show(Option<PreviewScene>, Frames),
    /// Switch to the computer on the popup, as loud as the volume.
    Play(u8),
}

/// Draws the popup on a worker thread.
pub struct Preview {
    scene: Option<PreviewScene>,
    worker: Option<Sender<Request>>,
    frame: Frames,
}

impl Preview {
    /// Height of the image in points, with its margins.
    pub const HEIGHT: f32 = HEIGHT + 2. * MARGIN;
    /// Transparent space around the card in points, for its shadow and glow.
    pub const MARGIN: f32 = MARGIN;

    /// Wake once when a frame becomes available. Until [`Self::take`], a
    /// faster renderer replaces that frame without queuing further wakes.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (worker, requests) = mpsc::channel();
        thread::spawn(move || animate(&requests, wake));
        Self {
            scene: None,
            worker: Some(worker),
            frame: Arc::default(),
        }
    }

    /// Show one lively frame that is the same every time.
    pub fn still() -> Self {
        Self {
            scene: None,
            worker: None,
            frame: Arc::default(),
        }
    }

    /// Whether the scene changed and its last displayed frame should be
    /// discarded. `None` stops drawing while the popup is out of sight.
    pub fn show(&mut self, scene: Option<PreviewScene>) -> bool {
        if self.scene == scene {
            return false;
        }
        self.scene.clone_from(&scene);
        // A frame already being drawn can only reach the previous scene.
        self.frame = Arc::default();
        if let Some(worker) = &self.worker {
            let _ = worker.send(Request::Show(scene, self.frame.clone()));
        } else if let Some(scene) = scene {
            let mut wave = popup(&mut Renderer::new(), &scene, Effect::Hop);
            if scene.playing {
                let clip = scene.vibe.clips()[0];
                for seconds in [0., STILL_SECONDS] {
                    wave.draw(Some(Playhead { clip, seconds }), STILL_SECONDS);
                }
            }
            *lock(&self.frame) = Some(straight(wave.frame()));
        }
        true
    }

    /// Play the animation now, with a sound unless the volume is zero. Quick
    /// calls stay on beat as quick switches do.
    pub fn play(&self, volume: u8) {
        if let Some(worker) = &self.worker {
            let _ = worker.send(Request::Play(volume));
        }
    }

    /// The latest frame, unless it was taken before.
    pub fn take(&self) -> Option<PreviewFrame> {
        lock(&self.frame).take()
    }
}

fn lock(frame: &Mutex<Option<PreviewFrame>>) -> std::sync::MutexGuard<'_, Option<PreviewFrame>> {
    frame.lock().unwrap_or_else(PoisonError::into_inner)
}

fn popup(renderer: &mut Renderer, scene: &PreviewScene, effect: Effect) -> Wave {
    let width = Some(scene.width as f32);
    renderer.popup(&scene.name, scene.accent, scene.light, effect, width)
}

fn straight(image: &Pixmap) -> PreviewFrame {
    PreviewFrame {
        width: image.width(),
        height: image.height(),
        rgba: crate::artwork::rgba(image),
    }
}

/// One pass of the animation.
enum Play {
    /// Follows a clip that nobody hears.
    Silent {
        wave: Wave,
        clip: Clip,
        start: Instant,
        drawn: Instant,
    },
    /// Follows the sound, which starts a new clip on the next beat.
    Live { wave: LiveWave, start: Instant },
}

impl Play {
    /// Draw this moment, unless the popup is at rest.
    fn advance(&mut self) -> Option<PreviewFrame> {
        match self {
            Self::Live { wave, .. } => wave.advance().map(straight),
            Self::Silent {
                wave,
                clip,
                start,
                drawn,
            } => {
                let now = Instant::now();
                let seconds = (now - *start).as_secs_f32();
                if seconds > clip.duration().as_secs_f32() + 2. * SETTLE && wave.settled() {
                    return None;
                }
                let playhead = Playhead {
                    clip: *clip,
                    seconds,
                };
                let elapsed = (now - *drawn).as_secs_f32();
                wave.draw(Some(playhead).filter(|p| !p.finished()), elapsed);
                *drawn = now;
                Some(straight(wave.frame()))
            }
        }
    }
}

struct Animator {
    renderer: Renderer,
    scene: Option<PreviewScene>,
    effect: Option<Effect>,
    play: Option<Play>,
    /// The next silent animation.
    next: Instant,
}

impl Animator {
    fn popup(&mut self, scene: &PreviewScene) -> Wave {
        let effect = Effect::random(self.effect);
        self.effect = Some(effect);
        popup(&mut self.renderer, scene, effect)
    }

    fn play_silently(&mut self, scene: &PreviewScene) {
        let clips = scene.vibe.clips();
        let wave = self.popup(scene);
        let now = Instant::now();
        self.next = now + REPLAY;
        self.play = Some(Play::Silent {
            wave,
            clip: clips[fastrand::usize(..clips.len())],
            start: now,
            drawn: now,
        });
    }

    /// Show another scene. Returns a still if nothing moves on it yet.
    fn show(&mut self, scene: Option<PreviewScene>) -> Option<PreviewFrame> {
        let resized = matches!((&self.scene, &scene), (Some(old), Some(new))
            if old.width != new.width && *old == PreviewScene { width: old.width, ..new.clone() });
        self.play = None;
        self.scene = scene;
        let scene = self.scene.as_ref()?;
        if scene.playing && !resized {
            self.next = Instant::now();
            return None;
        }
        let mut wave = popup(&mut self.renderer, scene, Effect::Hop);
        wave.draw(None, SETTLE);
        Some(straight(wave.frame()))
    }

    fn play(&mut self, volume: u8) {
        let Some(scene) = self.scene.clone().filter(|scene| scene.playing) else {
            return;
        };
        let now = Instant::now();
        if let Some(sound) = play_sound(scene.vibe, volume) {
            self.next = now + REPLAY;
            self.play = Some(Play::Live {
                wave: LiveWave::new(self.popup(&scene), Some(sound)),
                start: now,
            });
            return;
        }
        match &self.play {
            Some(Play::Silent { start, .. }) if *start + BEAT > now => self.next = *start + BEAT,
            _ => self.play_silently(&scene),
        }
    }
}

/// Keep a steady phase through small wake-up delays. After a pause or a
/// missed frame, start afresh without trying to catch up.
fn next_frame(due: Instant, now: Instant) -> Instant {
    let next = due + FRAME;
    if next > now { next } else { now + FRAME }
}

fn publish(output: &Frames, frame: PreviewFrame, wake: &impl Fn()) {
    if lock(output).replace(frame).is_none() {
        wake();
    }
}

fn animate(requests: &Receiver<Request>, wake: impl Fn()) {
    let mut animator = Animator {
        renderer: Renderer::new(),
        scene: None,
        effect: None,
        play: None,
        next: Instant::now(),
    };
    let mut due = Instant::now();
    let mut output = Frames::default();
    loop {
        let replays = (animator.scene.as_ref()).is_some_and(|scene| scene.playing);
        let request = if animator.play.is_some() {
            // As in the switch popup, use the high-resolution sleep on
            // Windows. Sample pending input just before drawing each frame.
            if let Some(left) = due.checked_duration_since(Instant::now()) {
                thread::sleep(left);
            }
            requests.recv_timeout(Duration::ZERO)
        } else if replays {
            requests.recv_timeout(animator.next.saturating_duration_since(Instant::now()))
        } else {
            requests.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if matches!(request, Err(RecvTimeoutError::Disconnected)) {
            return;
        }
        // Resizing sends a burst of scenes, and quick clicks one of plays.
        // Only the last ones count.
        let (mut scene, mut volume) = (None, None);
        for request in request.into_iter().chain(requests.try_iter()) {
            match request {
                Request::Show(change, frames) => {
                    scene = Some(change);
                    output = frames;
                    volume = None;
                }
                Request::Play(loudness) => volume = Some(loudness),
            }
        }
        let mut frame = scene.and_then(|scene| animator.show(scene));
        if let Some(volume) = volume {
            animator.play(volume);
        }
        if Instant::now() >= animator.next
            && let Some(scene) = animator.scene.clone().filter(|scene| scene.playing)
        {
            // Nobody collects frames while the window is minimized.
            let unseen = animator.play.is_none() && lock(&output).is_some();
            if unseen || matches!(animator.play, Some(Play::Live { .. })) {
                animator.next = Instant::now() + REPLAY;
            } else {
                animator.play_silently(&scene);
            }
        }
        if let Some(play) = &mut animator.play {
            due = next_frame(due, Instant::now());
            match play.advance() {
                Some(next) => frame = Some(next),
                None if matches!(play, Play::Live { start, .. } if start.elapsed() < PATIENCE) => {}
                None => animator.play = None,
            }
        }
        if let Some(frame) = frame {
            publish(&output, frame, &wake);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> PreviewScene {
        PreviewScene {
            name: "Studio".into(),
            accent: crate::artwork::SIGNAL,
            light: false,
            vibe: Vibe::default(),
            width: 492,
            playing: true,
        }
    }

    #[test]
    fn drawing_and_wake_delays_do_not_add_to_the_preview_period() {
        let start = Instant::now();
        let mut due = start;
        for _ in 0..120 {
            due = next_frame(due, due + Duration::from_micros(250));
        }
        assert!((due - start).abs_diff(Duration::from_secs(1)) < Duration::from_micros(1));
        let late = due + 3 * FRAME;
        assert_eq!(next_frame(due, late), late + FRAME);
    }

    #[test]
    fn wakes_coalesce_and_a_new_scene_supersedes_in_flight_frames() {
        let (worker, requests) = mpsc::channel();
        let mut preview = Preview {
            worker: Some(worker),
            ..Preview::still()
        };
        let output = || match requests.try_recv().unwrap() {
            Request::Show(_, frames) => frames,
            Request::Play(_) => panic!("expected a scene"),
        };
        let wakes = std::cell::Cell::new(0);
        let wake = || wakes.set(wakes.get() + 1);
        let pixel = |red| PreviewFrame {
            width: 1,
            height: 1,
            rgba: vec![red, 0, 0, 255],
        };

        assert!(preview.show(Some(scene())));
        let first = output();
        publish(&first, pixel(1), &wake);
        publish(&first, pixel(2), &wake);
        assert!(!preview.show(Some(scene())));
        assert_eq!(wakes.get(), 1);
        assert_eq!(preview.take().unwrap().rgba[0], 2);
        publish(&first, pixel(3), &wake);
        assert_eq!(wakes.get(), 2);

        assert!(preview.show(Some(PreviewScene {
            name: "Desk".into(),
            ..scene()
        })));
        assert!(preview.take().is_none());
        publish(&output(), pixel(4), &wake);
        publish(&first, pixel(5), &wake);
        assert_eq!(preview.take().unwrap().rgba[0], 4);
        assert!(preview.take().is_none());
    }

    #[test]
    fn replays_silently_until_it_is_hidden() {
        let (tx, rx) = mpsc::channel();
        let mut preview = Preview::start(move || {
            let _ = tx.send(());
        });
        preview.show(Some(scene()));
        let mut frames = vec![];
        while frames.len() < 5 {
            rx.recv_timeout(Duration::from_secs(20)).unwrap();
            frames.extend(preview.take());
        }
        assert_eq!((frames[0].width, frames[0].height), (984, 272));
        assert!(frames.windows(2).any(|pair| pair[0].rgba != pair[1].rgba));
        preview.show(None);
        while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
        preview.take();
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn quick_plays_wait_for_the_beat() {
        let mut animator = Animator {
            renderer: Renderer::new(),
            scene: None,
            effect: None,
            play: None,
            next: Instant::now(),
        };
        animator.play(0);
        assert!(animator.play.is_none(), "nothing to play");
        animator.show(Some(scene()));
        animator.play(0);
        let Some(Play::Silent { start, .. }) = animator.play else {
            panic!("no animation");
        };
        for _ in 0..3 {
            animator.play(0);
            assert_eq!(animator.next, start + BEAT);
            assert!(matches!(animator.play, Some(Play::Silent { start: s, .. }) if s == start));
        }
        animator.show(Some(PreviewScene {
            playing: false,
            ..scene()
        }));
        animator.play(0);
        assert!(animator.play.is_none(), "paused");
    }

    #[test]
    fn stills_are_reproducible_and_long_names_fit() {
        let draw = |name: &str, width| {
            let mut preview = Preview::still();
            preview.show(Some(PreviewScene {
                name: name.into(),
                width,
                ..scene()
            }));
            preview.take().unwrap()
        };
        assert_eq!(draw("Studio", 492).rgba, draw("Studio", 492).rgba);
        for width in [412, 712] {
            assert_eq!(draw(&"W".repeat(24), width).width, 2 * width);
        }
    }
}
