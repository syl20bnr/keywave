//! Shows the switch popup, a page that Ueye draws, in one transparent window
//! for each monitor. See `popup/` at the root for the page itself. The windows
//! stay ready and hidden between switches.
use std::time::{Duration, Instant};

use relay_keyboard::{Clip, Sound};

use crate::{
    Flash, Look,
    protocol::{self, Computer, Effect, FromPage, Playing, Switch, ToPage},
};

#[cfg(target_os = "macos")]
#[path = "popup/macos.rs"]
mod host;
#[cfg(windows)]
#[path = "popup/windows.rs"]
mod host;
pub use host::Popup;

mod page {
    include!(concat!(env!("OUT_DIR"), "/page.rs"));
}

/// A page that stays silent for this long after a switch is gone.
const SILENCE: Duration = Duration::from_millis(1500);

/// None if Keywave draws this look without the page.
fn page_look(flash: &Flash) -> Option<protocol::Look> {
    if flash.row.computers.is_empty() {
        return None;
    }
    match flash.look {
        Look::Keywave => Some(protocol::Look::Keywave),
        Look::Glow => Some(protocol::Look::Glow),
        Look::Legacy => None,
    }
}

/// The switch on screen.
struct Show {
    id: u32,
    switch: Switch,
    shown: Instant,
    /// It ends by itself well before this.
    longest: Duration,
    sound: Option<Sound>,
    told: Option<Playing>,
}

enum End {
    /// Every page finished the switch.
    Done,
    /// A page stopped. It needs another one.
    Stuck,
}

impl Show {
    fn new(id: u32, flash: &Flash, look: protocol::Look, effect: Effect, clock: Instant) -> Self {
        let shown = Instant::now();
        let computers = flash.row.computers.iter().map(|(name, os)| Computer {
            name: name.clone(),
            os: os.clone(),
        });
        let mut show = Self {
            id,
            switch: Switch {
                id,
                computers: computers.collect(),
                from: flash.row.from,
                to: flash.row.to,
                accent: flash.accent,
                light: flash.light,
                look,
                size: flash.size,
                effect,
                highlight: flash.highlight,
                hold_ms: flash.duration_ms,
            },
            shown,
            longest: Duration::from_millis(flash.duration_ms.into()) + Duration::from_secs(3),
            sound: flash.sound.clone(),
            told: None,
        };
        if show.sound.is_none() {
            // The wave still moves without the sound.
            let clips = flash.vibe.clips();
            show.told = Some(Playing {
                clip: clips[fastrand::usize(..clips.len())].index(),
                start: millis(shown, clock),
            });
        }
        show
    }

    /// What the pages do not know yet about the sound.
    fn listen(&mut self, clock: Instant) -> Option<Playing> {
        let (clip, start) = self.sound.as_ref()?.playing()?;
        let playing = Playing {
            clip: clip.index(),
            start: millis(start, clock),
        };
        (self.told.replace(playing) != Some(playing)).then_some(playing)
    }

    /// Whether and how it ended, from what the page of each monitor said.
    fn end<'a>(&self, mut pages: impl Iterator<Item = &'a State> + Clone) -> Option<End> {
        let late = self.shown.elapsed();
        let silent = |page: &State| page.heard < self.shown && late > SILENCE;
        if pages.clone().any(silent) || late > self.longest {
            Some(End::Stuck)
        } else {
            pages
                .all(|page| page.hidden == self.id)
                .then_some(End::Done)
        }
    }
}

fn millis(at: Instant, clock: Instant) -> f64 {
    let after = at.saturating_duration_since(clock).as_secs_f64();
    let before = clock.saturating_duration_since(at).as_secs_f64();
    (after - before) * 1000.
}

/// What a page said.
#[derive(Clone, Copy)]
struct State {
    ready: bool,
    /// The last switch that it finished.
    hidden: u32,
    heard: Instant,
}

impl State {
    fn new(clock: Instant) -> Self {
        Self {
            ready: false,
            hidden: 0,
            heard: clock,
        }
    }

    /// Take a message of the page and give the answer to it, if any.
    fn hear(&mut self, message: &str, clock: Instant) -> Option<ToPage> {
        self.heard = Instant::now();
        match serde_json::from_str(message) {
            Ok(FromPage::Ready) => {
                let clips = (0..).take_while(|&clip| Clip::at(clip).is_some());
                return Some(ToPage::Load(clips.collect()));
            }
            Ok(FromPage::Loaded) => self.ready = true,
            Ok(FromPage::Clock(page)) => {
                let host = millis(self.heard, clock);
                return Some(ToPage::Clock { page, host });
            }
            Ok(FromPage::Hidden(id)) => self.hidden = id,
            Err(error) => eprintln!("The switch popup said {error}"),
        }
        None
    }
}

/// The script that gives a message to the page.
fn script(message: &ToPage) -> String {
    let text = serde_json::to_string(message).expect("plain data");
    // A JSON string is also a string in JavaScript.
    let text = serde_json::to_string(&text).expect("plain text");
    format!("window.keywave?.({text})")
}

/// The content type and the bytes of a file of the page, or of a clip.
fn file(path: &str) -> (&'static str, Option<&'static [u8]>) {
    let clip = path
        .strip_prefix("/clip/")
        .and_then(|clip| clip.parse().ok());
    let body = match clip {
        Some(clip) => Clip::at(clip).map(Clip::wav),
        None => (page::FILES.iter())
            .find(|(name, _)| *name == path)
            .map(|(_, body)| *body),
    };
    let kind = match path.rsplit_once('.').map(|(_, kind)| kind) {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        _ => "audio/wav",
    };
    (kind, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_and_its_clips_are_in_the_app() {
        for path in [
            "/index.html",
            "/keywave-popup.js",
            "/keywave-popup_bg.wasm",
            "/IBMPlexSans-Bold.woff2",
            "/clip/49",
        ] {
            assert!(file(path).1.is_some_and(|body| !body.is_empty()), "{path}");
        }
        for path in ["/", "/clip/50", "/clip/-1", "/../Cargo.toml"] {
            assert!(file(path).1.is_none(), "{path}");
        }
    }

    #[test]
    fn a_show_ends_once_every_page_is_done_or_one_is_silent() {
        let clock = Instant::now();
        let flash = Flash {
            name: "M4 Pro".into(),
            accent: [226, 37, 56],
            light: false,
            look: Look::Keywave,
            highlight: protocol::Highlight::default(),
            size: 130,
            duration_ms: 1350,
            sound: None,
            vibe: relay_keyboard::Vibe::default(),
            row: crate::Row {
                computers: vec![("M4 Pro".into(), Some("macos".into()))],
                from: 0,
                to: 0,
            },
        };
        let look = page_look(&flash).unwrap();
        let mut show = Show::new(7, &flash, look, Effect::Hop, clock);
        let mut pages = [State::new(clock); 2];
        let hidden = serde_json::to_string(&FromPage::Hidden(7)).unwrap();
        assert!(pages[0].hear(&hidden, clock).is_none());
        assert!(show.end(pages.iter()).is_none());
        pages[1].hear(&hidden, clock);
        assert!(matches!(show.end(pages.iter()), Some(End::Done)));

        pages[1] = State::new(clock);
        let Some(past) = show.shown.checked_sub(SILENCE * 2) else {
            return;
        };
        show.shown = past;
        pages[1].heard = past - Duration::from_millis(1);
        assert!(matches!(show.end(pages.iter()), Some(End::Stuck)));
    }

    #[test]
    fn legacy_and_an_empty_row_need_no_page() {
        let mut flash = Flash {
            name: String::new(),
            accent: [0; 3],
            light: false,
            look: Look::Glow,
            highlight: protocol::Highlight::default(),
            size: 100,
            duration_ms: 750,
            sound: None,
            vibe: relay_keyboard::Vibe::default(),
            row: crate::Row::default(),
        };
        assert!(page_look(&flash).is_none());
        flash.row.computers.push(("Orion".into(), None));
        assert_eq!(page_look(&flash), Some(protocol::Look::Glow));
        flash.look = Look::Legacy;
        assert!(page_look(&flash).is_none());
    }
}
