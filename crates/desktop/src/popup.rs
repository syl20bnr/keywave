//! The switch popup: every computer has a card, and a light carries the
//! keyboard and mouse from one to the next. Its trail is the waveform of the
//! switch sound that plays.
//!
//! The crate `keywave-popup` works out what each frame shows, for any renderer.
//! Ueye draws it on its Iced backend, out of sight and on a thread of its own.
//! The overlays of each system show the frames.
use std::{
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use crate::platform::Pixels;
use crate::{Flash, Picker, TICK, platform};
use gpu::Image;
use relay_keyboard::Sound;
use stage::{Picture, Stage, Track};
use switch::Switch;

use keywave_popup::light::MOST_CARDS;
pub use keywave_popup::{fit, flight, switch};

mod desk;
mod gpu;
mod light;
pub mod listener;
mod name;
mod stage;

type Window = ueye_iced::headless::HeadlessWindow<desk::Desk, iced_wgpu::Renderer>;

/// Time from handing a frame to the system to seeing it: one frame to be shown,
/// and half of one while the display draws it.
const DISPLAY: Duration = Duration::from_millis(25);
const FAST_FRAME: Duration = Duration::from_nanos(1_000_000_000 / 120);

enum Ask {
    Show(Box<(Switch, Track)>),
    /// Open a list of computers, or show another state of it.
    Pick(Box<(Switch, Option<Sound>)>),
    /// Fade out.
    Leave,
    Hide,
    Frame {
        id: u32,
        /// When the tray should present it, and when it will be seen.
        due: Instant,
        seen: Instant,
        spare: Option<Image>,
    },
}

enum Answer {
    /// The first frame is behind it, so switches show without a hitch.
    Ready,
    /// None once the switch is out of sight.
    Frame(u32, Option<Picture>),
}

struct Artist {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
    ready: bool,
    /// It still draws the last frame that it was asked for.
    busy: bool,
    due: Instant,
}

impl Artist {
    fn new() -> Self {
        let (asks, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        #[cfg(any(windows, target_os = "macos"))]
        let wake = platform::wake_tray();
        #[cfg(not(any(windows, target_os = "macos")))]
        let wake = || {};
        let work = move || {
            if let Err(error) = draw(&asked, &answer, wake) {
                eprintln!("Cannot draw the switch popup: {error}");
            }
        };
        let thread = thread::Builder::new().name("popup".into());
        // Views of Ueye nest deeply.
        if let Err(error) = thread.stack_size(8 << 20).spawn(work) {
            eprintln!("Cannot start the switch popup: {error}");
        }
        Self {
            asks,
            answers,
            ready: false,
            busy: false,
            due: Instant::now(),
        }
    }
}

fn draw(asked: &Receiver<Ask>, answer: &Sender<Answer>, wake: impl Fn()) -> Result<(), String> {
    let mut stage = Stage::new()?;
    let _ = answer.send(Answer::Ready);
    for ask in asked {
        match ask {
            Ask::Show(show) => stage.show(show.0, show.1),
            Ask::Pick(list) => stage.pick(list.0, list.1),
            Ask::Leave => stage.leave(),
            Ask::Hide => stage.hide(),
            Ask::Frame {
                id,
                due,
                seen,
                spare,
            } => {
                let picture = stage.frame(seen, spare)?;
                // The main thread can present as soon as we wake the tray. Only the
                // renderer waits, and a late frame goes out immediately.
                if cfg!(any(windows, target_os = "macos"))
                    && let Some(left) = due.checked_duration_since(Instant::now())
                {
                    thread::sleep(left);
                }
                if answer.send(Answer::Frame(id, picture)).is_ok() {
                    wake();
                }
            }
        }
    }
    Ok(())
}

pub struct Popup {
    /// None without a graphics card. The shell shows switches itself then.
    artist: Option<Artist>,
    /// Frame interval of the popup on screen, including its fade-out.
    period: Option<Duration>,
    /// The list of computers on screen.
    list: Option<Switch>,
    /// Counts the switches.
    id: u32,
    overlay: Option<Screen>,
}

struct Screen {
    overlay: platform::Overlay,
    size: [u32; 2],
    scale: f32,
    /// Alternate two images while the renderer and tray work in parallel.
    spare: Option<Image>,
}

impl Popup {
    pub fn new() -> Self {
        Self {
            artist: Some(Artist::new()),
            period: None,
            list: None,
            id: 0,
            overlay: None,
        }
    }

    /// False if the shell has to show the switch itself.
    pub fn show(&mut self, flash: &Flash, effect: switch::Effect) -> bool {
        let Some(look) = look(flash.look).filter(|_| !flash.row.computers.is_empty()) else {
            return false;
        };
        self.listen();
        let Some(artist) = self.artist.as_ref().filter(|artist| artist.ready) else {
            return false;
        };
        let (page, scale) = platform::screens();
        let switch = Switch {
            computers: flash.row.computers.clone(),
            cells: flash.row.cells.clone(),
            ring: false,
            margin: flash.row.margin,
            from: flash.row.from,
            to: flash.row.to,
            accent: flash.accent,
            light: flash.light,
            look,
            size: flash.size,
            effect,
            highlight: flash.highlight,
            hold: Duration::from_millis(flash.duration_ms.into()),
            page,
            scale,
        };
        let track = flash.sound.clone().map_or_else(
            || {
                let clips = flash.vibe.clips();
                Track::Silent(clips[fastrand::usize(..clips.len())], Instant::now())
            },
            Track::Sound,
        );
        self.id += 1;
        self.list = None;
        self.period = artist
            .asks
            .send(Ask::Show(Box::new((switch, track))))
            .is_ok()
            .then_some(if cfg!(target_os = "macos") {
                FAST_FRAME
            } else {
                TICK
            });
        self.period.is_some()
    }

    /// Show a list with the computers around this one. False if the shell has
    /// to show the list itself.
    pub fn pick(&mut self, picker: &Picker) -> bool {
        let Some(look) = look(picker.look).filter(|_| picker.items.len() <= MOST_CARDS) else {
            return false;
        };
        self.listen();
        let Some(artist) = self.artist.as_ref().filter(|artist| artist.ready) else {
            return false;
        };
        let (page, scale) = platform::screens();
        // The entry for all the computers has no card. This one stands for it.
        let others = picker
            .items
            .iter()
            .cloned()
            .zip(picker.systems.iter().cloned());
        let count = picker.systems.len();
        let list = Switch {
            computers: std::iter::once(picker.here.clone()).chain(others).collect(),
            ring: true,
            look,
            to: (picker.selected + 1) % (count + 1),
            accent: picker.accent,
            light: picker.light,
            size: picker.size,
            highlight: picker.highlight,
            hold: Duration::MAX,
            page,
            scale,
            ..Switch::default()
        };
        // The same list again must not start anew.
        if self.period.is_some() && self.list.as_ref() == Some(&list) {
            return true;
        }
        self.id += 1;
        self.period = artist
            .asks
            .send(Ask::Pick(Box::new((list.clone(), picker.sound.clone()))))
            .is_ok()
            .then_some(if cfg!(any(windows, target_os = "macos")) {
                FAST_FRAME
            } else {
                TICK
            });
        self.list = self.period.is_some().then_some(list);
        self.period.is_some()
    }

    /// Close the list, if it is open.
    pub fn close(&mut self) {
        if self.list.take().is_some()
            && let Some(artist) = &self.artist
        {
            let _ = artist.asks.send(Ask::Leave);
        }
    }

    pub fn hide(&mut self) {
        self.list = None;
        if self.period.take().is_some()
            && let Some(artist) = &self.artist
        {
            let _ = artist.asks.send(Ask::Hide);
        }
        self.overlay = None;
    }

    /// Let the artist draw the next frame while we show the last one.
    pub fn tick(&mut self) -> Result<(), String> {
        let picture = self.listen();
        if let Some(period) = self.period
            && let Some(artist) = self.artist.as_mut().filter(|artist| !artist.busy)
        {
            let now = Instant::now();
            // Keep the cadence through small variations in wake-up time. After
            // a missed frame or a pause, start afresh without queueing a burst.
            let next = artist.due + period;
            artist.due = if cfg!(any(windows, target_os = "macos")) && next > now {
                next
            } else {
                now + period
            };
            let display = if period == FAST_FRAME {
                period + period / 2
            } else {
                DISPLAY
            };
            let ask = Ask::Frame {
                id: self.id,
                due: artist.due,
                seen: artist.due + display,
                spare: self.overlay.as_mut().and_then(|screen| screen.spare.take()),
            };
            artist.busy = artist.asks.send(ask).is_ok();
        }
        if let Some(picture) = picture {
            self.present(picture)?;
        }
        Ok(())
    }

    /// Hear what the artist has done.
    fn listen(&mut self) -> Option<Picture> {
        let artist = self.artist.as_mut()?;
        match artist.answers.try_recv() {
            Ok(Answer::Ready) => artist.ready = true,
            Ok(Answer::Frame(id, picture)) => {
                artist.busy = false;
                // A frame of the switch before this one can still be seen, but
                // its end is not the end of this one.
                if picture.is_none() && id == self.id {
                    self.period = None;
                    self.overlay = None;
                }
                return picture.filter(|_| self.period.is_some());
            }
            Err(TryRecvError::Empty) => (),
            Err(TryRecvError::Disconnected) => {
                // A new driver or a long sleep can end the graphics card. One
                // that never worked is not worth another try.
                self.artist = artist.ready.then(Artist::new);
                self.period = None;
                self.overlay = None;
            }
        }
        None
    }

    fn present(&mut self, picture: Picture) -> Result<(), String> {
        let image = picture.image;
        let size = [image.width(), image.height()];
        let fits = |screen: &&mut Screen| screen.size == size && screen.scale == picture.scale;
        if let Some(screen) = self.overlay.as_mut().filter(fits) {
            screen.overlay.draw(&image)?;
            screen.spare = Some(image);
            return screen.overlay.update(picture.opacity);
        }
        let mut overlay = platform::Overlay::show(image, picture.scale)?;
        overlay.update(picture.opacity)?;
        self.overlay = Some(Screen {
            overlay,
            size,
            scale: picture.scale,
            spare: None,
        });
        Ok(())
    }
}

/// None if the shell draws this look itself.
fn look(look: crate::Look) -> Option<switch::Look> {
    match look {
        crate::Look::Keywave => Some(switch::Look::Keywave),
        crate::Look::Glow => Some(switch::Look::Glow),
        crate::Look::Legacy => None,
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn the_picker_targets_120_fps_without_queueing_frames_when_the_artist_is_busy() {
        let (asks, requests) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let mut popup = Popup {
            artist: Some(Artist {
                asks,
                answers,
                ready: true,
                busy: false,
                due: Instant::now() - Duration::from_secs(1),
            }),
            period: Some(FAST_FRAME),
            list: Some(Switch::default()),
            id: 1,
            overlay: None,
        };
        let start = Instant::now();
        popup.tick().unwrap();
        let Ask::Frame { due, seen, .. } = requests.try_recv().unwrap() else {
            panic!("expected the first frame");
        };
        assert!(due >= start + FAST_FRAME);
        assert_eq!(seen - due, FAST_FRAME + FAST_FRAME / 2);
        popup.tick().unwrap();
        assert!(requests.try_recv().is_err());

        // Keep that pace through the fade, even when a previous selection ends.
        popup.close();
        assert!(matches!(requests.try_recv(), Ok(Ask::Leave)));
        popup.id = 2;
        answer.send(Answer::Frame(1, None)).unwrap();
        popup.tick().unwrap();
        let Ask::Frame {
            id,
            due: next,
            seen,
            ..
        } = requests.try_recv().unwrap()
        else {
            panic!("expected the next frame");
        };
        assert_eq!(id, 2);
        assert_eq!(seen - next, FAST_FRAME + FAST_FRAME / 2);
        assert!(next >= due + Duration::from_nanos(1_000_000_000 / 120));
    }
}
