//! A list of computers to choose from with the keyboard, for the Legacy look
//! and for computers without a graphics card. Every computer has a
//! card like the switch popup, and a live wave marks the selected one.
use crate::{
    Fade, Highlight, Look, POPUP_FALL, POPUP_RISE,
    artwork::{HEIGHT, MARGIN, Renderer},
    opacity, platform,
    wave::{Effect, Playhead, Wave},
};
use relay_keyboard::{Clip, Sound, Vibe};
use std::time::{Duration, Instant};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub title: String,
    /// The computers, with a final "All computers" entry if there are several.
    pub items: Vec<String>,
    /// Operating systems of the computers, such as `macos`.
    pub systems: Vec<Option<String>>,
    /// This computer and its operating system.
    pub here: (String, Option<String>),
    /// The Legacy look has a list, and the others have the computers around this
    /// one, if there is a graphics card.
    pub look: Look,
    pub highlight: Highlight,
    pub selected: usize,
    pub accent: [u8; 3],
    pub light: bool,
    /// In percent.
    pub size: u32,
    /// What plays while it is open. The wave moves without it too.
    pub sound: Option<Sound>,
}

/// Longer lists scroll.
const ROWS: usize = 5;
const GAP: f32 = 8.;
const TITLE: f32 = 46.;
const WIDTH: std::ops::RangeInclusive<f32> = 420. ..=760.;
const FRAME: Duration = Duration::from_millis(33);
/// Longer than any fade, which a list has to wait for.
const FOREVER: Duration = Duration::from_secs(60 * 60 * 24);

/// Artwork of one list. All sizes are in points.
pub(crate) struct Artwork {
    /// The title and every visible card at rest.
    still: Pixmap,
    /// The selected card, which replaces the one at rest.
    wave: Wave,
    /// Top of the selected card's image in pixels.
    top: i32,
}

impl Artwork {
    pub fn new(renderer: &mut Renderer, picker: &Picker) -> Self {
        let width = (picker.items.iter())
            .map(|name| renderer.popup_width(name))
            .fold(*WIDTH.start(), f32::max)
            .min(*WIDTH.end())
            .round();
        let rows = picker.items.len().min(ROWS);
        let first = (picker.selected.saturating_sub(ROWS / 2)).min(picker.items.len() - rows);
        let top = |row: usize| 2. * (TITLE + GAP + row as f32 * (HEIGHT + GAP));
        let height = TITLE + rows as f32 * (HEIGHT + GAP) + 2. * MARGIN;
        let mut still = Pixmap::new(2 * width as u32, (2. * height) as u32).unwrap();
        stack(&mut still, &renderer.picker_title(picker, width), 0);
        for row in (0..rows).filter(|row| first + row != picker.selected) {
            let card = renderer.picker_card(picker, first + row, width);
            stack(&mut still, &card, top(row) as i32);
        }
        let name = &picker.items[picker.selected];
        Self {
            still,
            wave: renderer.popup(name, picker.accent, picker.light, Effect::Hop, Some(width)),
            top: top(picker.selected - first) as i32,
        }
    }

    pub fn draw(&mut self, playhead: Playhead, elapsed: f32) -> Pixmap {
        self.wave.draw(Some(playhead), elapsed);
        let mut image = self.still.clone();
        stack(&mut image, self.wave.frame(), self.top);
        image
    }
}

fn stack(image: &mut Pixmap, layer: &Pixmap, top: i32) {
    let paint = PixmapPaint::default();
    image.draw_pixmap(0, top, layer.as_ref(), &paint, Transform::identity(), None);
}

pub(crate) struct LivePicker {
    picker: Picker,
    artwork: Artwork,
    overlay: platform::Overlay,
    clip: Clip,
    /// When the current clip started.
    start: Instant,
    drawn: Instant,
    shown: Instant,
    closed: Option<(Instant, f32)>,
}

impl LivePicker {
    pub fn new(renderer: &mut Renderer, picker: Picker) -> Result<Self, String> {
        let clip = Vibe::SingleSaw.clips()[0];
        let mut artwork = Artwork::new(renderer, &picker);
        let image = artwork.draw(Playhead { clip, seconds: 0. }, 0.);
        let now = Instant::now();
        let size = picker.size;
        Ok(Self {
            picker,
            artwork,
            overlay: platform::Overlay::show(image, 200. / size as f32)?,
            clip,
            start: now,
            drawn: now,
            shown: now,
            closed: None,
        })
    }

    /// Show another state of the list. Returns false if it needs a new overlay.
    pub fn show(&mut self, renderer: &mut Renderer, picker: &Picker) -> bool {
        if self.closed.is_some()
            || self.picker.items != picker.items
            || self.picker.size != picker.size
        {
            return false;
        }
        if self.picker != *picker {
            self.picker.clone_from(picker);
            self.artwork = Artwork::new(renderer, picker);
            self.start = Instant::now();
            self.drawn = self.start - FRAME;
        }
        true
    }

    pub fn is_open(&self) -> bool {
        self.closed.is_none()
    }

    pub fn close(&mut self) {
        if self.closed.is_none() {
            self.closed = Some((Instant::now(), self.progress()));
        }
    }

    fn progress(&self) -> f32 {
        if let Some((closed, from)) = self.closed {
            return (from - closed.elapsed().as_secs_f32() / POPUP_FALL).max(0.);
        }
        let fade = Fade {
            from: 0.,
            rise: POPUP_RISE,
            fall: POPUP_FALL,
        };
        fade.progress(self.shown.elapsed(), FOREVER)
    }

    /// False once the list has faded out.
    pub fn animate(&mut self) -> Result<bool, String> {
        let progress = self.progress();
        if self.closed.is_some() && progress <= 0. {
            return Ok(false);
        }
        let now = Instant::now();
        if now - self.drawn >= FRAME {
            if let Some((clip, start)) = self.picker.sound.as_ref().and_then(Sound::playing) {
                (self.clip, self.start) = (clip, start);
            } else if now.saturating_duration_since(self.start) > self.clip.duration() {
                let clips = Vibe::SingleSaw.clips();
                self.clip = clips[fastrand::usize(..clips.len())];
                self.start = now;
            }
            let playhead = Playhead {
                clip: self.clip,
                seconds: now.saturating_duration_since(self.start).as_secs_f32(),
            };
            let elapsed = (now - self.drawn).as_secs_f32();
            self.drawn = now;
            let image = self.artwork.draw(playhead, elapsed);
            self.overlay.draw(&image)?;
        }
        self.overlay.update(opacity(progress))?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(items: usize, selected: usize, light: bool) -> Picker {
        let names = [
            "Orion",
            "Studio",
            "Mélodie",
            "鍵盤",
            "WWWWWWWWWWWWWWWWWWWWWWWW",
        ];
        Picker {
            title: "Send clipboard to".into(),
            items: (0..items).map(|i| names[i % 5].into()).collect(),
            systems: vec![],
            here: Default::default(),
            look: Look::Legacy,
            highlight: Highlight::default(),
            selected,
            accent: [226, 37, 56],
            light,
            size: 100,
            sound: None,
        }
    }

    #[test]
    fn a_list_keeps_its_size_and_scrolls_to_the_selection() {
        let mut renderer = Renderer::new();
        let playhead = Playhead {
            clip: Vibe::SingleSaw.clips()[0],
            seconds: 0.45,
        };
        let mut frame = |picker: &Picker| {
            let mut artwork = Artwork::new(&mut renderer, picker);
            artwork.draw(playhead, 0.);
            artwork.draw(playhead, 0.45)
        };
        let lists = [
            picker(3, 0, false),
            picker(3, 2, true),
            picker(9, 0, false),
            picker(9, 8, false),
        ];
        let images: Vec<_> = lists.iter().map(&mut frame).collect();
        let size = |i: usize| (images[i].width(), images[i].height());
        assert_eq!(size(0), size(1));
        assert_eq!(size(2), size(3));
        assert!(size(2).1 < 1300);
        if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
            for (i, image) in images.iter().enumerate() {
                let file = std::path::Path::new(&path).join(format!("picker-{i}.png"));
                image.save_png(file).unwrap();
            }
        }
    }
}
