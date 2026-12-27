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

use crate::{Flash, Picker, TICK, platform};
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

enum Ask {
    Show(Box<(Switch, Track)>),
    /// Open a list of computers, or show another state of it.
    Pick(Box<(Switch, Option<Sound>)>),
    /// Fade out.
    Leave,
    Hide,
    /// The frame of this switch that is seen at a moment.
    Frame(u32, Instant),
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
}

impl Artist {
    fn new() -> Self {
        let (asks, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let work = move || {
            if let Err(error) = draw(&asked, &answer) {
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
        }
    }
}

fn draw(asked: &Receiver<Ask>, answer: &Sender<Answer>) -> Result<(), String> {
    let mut stage = Stage::new()?;
    let _ = answer.send(Answer::Ready);
    for ask in asked {
        match ask {
            Ask::Show(show) => stage.show(show.0, show.1),
            Ask::Pick(list) => stage.pick(list.0, list.1),
            Ask::Leave => stage.leave(),
            Ask::Hide => stage.hide(),
            Ask::Frame(id, at) => {
                let _ = answer.send(Answer::Frame(id, stage.frame(at)?));
            }
        }
    }
    Ok(())
}

pub struct Popup {
    /// None without a graphics card. The shell shows switches itself then.
    artist: Option<Artist>,
    /// The switch on screen.
    showing: bool,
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
}

impl Popup {
    pub fn new() -> Self {
        Self {
            artist: Some(Artist::new()),
            showing: false,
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
        self.showing = artist
            .asks
            .send(Ask::Show(Box::new((switch, track))))
            .is_ok();
        self.showing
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
        if self.showing && self.list.as_ref() == Some(&list) {
            return true;
        }
        self.id += 1;
        self.showing = artist
            .asks
            .send(Ask::Pick(Box::new((list.clone(), picker.sound.clone()))))
            .is_ok();
        self.list = self.showing.then_some(list);
        self.showing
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
        if std::mem::take(&mut self.showing)
            && let Some(artist) = &self.artist
        {
            let _ = artist.asks.send(Ask::Hide);
        }
        self.overlay = None;
    }

    /// Let the artist draw the next frame while we show the last one.
    pub fn tick(&mut self) -> Result<(), String> {
        let picture = self.listen();
        if self.showing
            && let Some(artist) = self.artist.as_mut().filter(|artist| !artist.busy)
        {
            let seen = Instant::now() + TICK + DISPLAY;
            artist.busy = artist.asks.send(Ask::Frame(self.id, seen)).is_ok();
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
                if self.showing && picture.is_none() && id == self.id {
                    self.showing = false;
                    self.overlay = None;
                }
                return picture.filter(|_| self.showing);
            }
            Err(TryRecvError::Empty) => (),
            Err(TryRecvError::Disconnected) => {
                // A new driver or a long sleep can end the graphics card. One
                // that never worked is not worth another try.
                self.artist = artist.ready.then(Artist::new);
                self.showing = false;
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
            return screen.overlay.update(picture.opacity);
        }
        let mut overlay = platform::Overlay::show(image, picture.scale)?;
        overlay.update(picture.opacity)?;
        self.overlay = Some(Screen {
            overlay,
            size,
            scale: picture.scale,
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
