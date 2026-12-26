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
/// The window repaints on the CPU, so draw fewer frames than the popup does.
const FRAME: Duration = Duration::from_millis(33);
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

enum Request {
    Show(Option<PreviewScene>),
    /// Switch to the computer on the popup, as loud as the volume.
    Play(u8),
}

/// Draws the popup on a worker thread.
pub struct Preview {
    scene: Option<PreviewScene>,
    worker: Option<Sender<Request>>,
    frame: Arc<Mutex<Option<PreviewFrame>>>,
}

impl Preview {
    /// Height of the image in points, with its margins.
    pub const HEIGHT: f32 = HEIGHT + 2. * MARGIN;
    /// Transparent space around the card in points, for its shadow and glow.
    pub const MARGIN: f32 = MARGIN;

    /// Call `wake` whenever [`Self::take`] has a new frame.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (worker, requests) = mpsc::channel();
        let frame = Arc::new(Mutex::new(None));
        let output = frame.clone();
        thread::spawn(move || animate(&requests, &output, wake));
        Self {
            scene: None,
            worker: Some(worker),
            frame,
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

    /// Change the popup. `None` stops drawing while it is out of sight.
    pub fn show(&mut self, scene: Option<PreviewScene>) {
        if self.scene == scene {
            return;
        }
        self.scene.clone_from(&scene);
        if let Some(worker) = &self.worker {
            let _ = worker.send(Request::Show(scene));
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
        let now = Instant::now();
        self.next = now + REPLAY;
        self.play = Some(Play::Silent {
            wave: self.popup(scene),
            clip: clips[fastrand::usize(..clips.len())],
            start: now,
            drawn: now,
        });
    }

    /// Show another scene. Returns a still if nothing moves on it yet.
    fn show(&mut self, scene: Option<PreviewScene>) -> Option<PreviewFrame> {
        let resized = matches!((&self.scene, &scene), (Some(old), Some(new))
            if *old == PreviewScene { width: old.width, ..new.clone() });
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

fn animate(requests: &Receiver<Request>, output: &Mutex<Option<PreviewFrame>>, wake: impl Fn()) {
    let mut animator = Animator {
        renderer: Renderer::new(),
        scene: None,
        effect: None,
        play: None,
        next: Instant::now(),
    };
    loop {
        let replays = (animator.scene.as_ref()).is_some_and(|scene| scene.playing);
        let waiting = match animator.play {
            Some(_) => Some(Instant::now() + FRAME),
            None => replays.then_some(animator.next),
        };
        let request = match waiting {
            Some(at) => requests.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if matches!(request, Err(RecvTimeoutError::Disconnected)) {
            return;
        }
        // Resizing sends a burst of scenes, and quick clicks one of plays.
        // Only the last ones count.
        let (mut scene, mut volume) = (None, None);
        for request in request.into_iter().chain(requests.try_iter()) {
            match request {
                Request::Show(change) => scene = Some(change),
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
            let unseen = animator.play.is_none() && lock(output).is_some();
            if unseen || matches!(animator.play, Some(Play::Live { .. })) {
                animator.next = Instant::now() + REPLAY;
            } else {
                animator.play_silently(&scene);
            }
        }
        if let Some(play) = &mut animator.play {
            match play.advance() {
                Some(next) => frame = Some(next),
                None if matches!(play, Play::Live { start, .. } if start.elapsed() < PATIENCE) => {}
                None => animator.play = None,
            }
        }
        if let Some(frame) = frame {
            *lock(output) = Some(frame);
            wake();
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
