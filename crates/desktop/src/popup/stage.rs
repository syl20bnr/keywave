//! Draws each frame of the popup.
use std::{rc::Rc, time::Instant};

use super::gpu::Image;
use keywave_popup::show::Show;
use keywave_popup::strands;
use keywave_popup::switch::{Look, Switch};
use relay_keyboard::{Clip, Sound, Vibe};

use super::desk::{self, Desk};
use super::gpu::Gpu;
use super::light::Lamp;
use super::listener::Listener;
use super::name::{Letters, Pen};

/// What the waveform follows.
pub enum Track {
    Sound(Sound),
    /// The wave still moves without the sound.
    Silent(Clip, Instant),
    /// One clip after the other, for as long as the popup is open.
    Endless(Clip, Instant),
}

pub struct Stage {
    gpu: Gpu,
    window: super::Window,
    pen: Pen,
    listener: Listener,
    show: Show,
    track: Option<Track>,
    clock: Instant,
}

/// A frame and its opacity.
pub struct Picture {
    pub image: Image,
    pub opacity: u8,
    /// Pixels per point.
    pub scale: f32,
}

impl Stage {
    pub fn new() -> Result<Self, String> {
        let gpu = Gpu::new()?;
        let window = desk::open(&gpu);
        let mut stage = Self {
            gpu,
            window,
            pen: Pen::new(),
            listener: Listener::default(),
            show: Show::default(),
            track: None,
            clock: Instant::now(),
        };
        stage.rehearse()?;
        Ok(stage)
    }

    /// The first frame prepares the graphics card and the text, which takes a
    /// while.
    fn rehearse(&mut self) -> Result<(), String> {
        let computers = ["windows", "macos", "linux"].map(|os| (os.into(), Some(os.into())));
        for look in [Look::Glow, Look::Keywave] {
            let switch = Switch {
                computers: computers.clone().into(),
                look,
                size: 100,
                page: [1280., 720.],
                scale: 1.,
                ..Default::default()
            };
            let clip = Clip::at(0).ok_or("There is no sound")?;
            let now = Instant::now();
            self.show(switch, Track::Silent(clip, now));
            self.frame(now, None)?;
            self.hide();
        }
        Ok(())
    }

    pub fn show(&mut self, switch: Switch, track: Track) {
        if self.show.resting() {
            self.listener.rest();
        }
        let now = self.seconds(Instant::now());
        self.show.show(switch, now, &mut self.pen);
        self.track = Some(track);
    }

    /// Show a list of computers, or another state of it.
    pub fn pick(&mut self, switch: Switch, sound: Option<Sound>) {
        let track = match (sound, self.track.take()) {
            (Some(sound), _) => Track::Sound(sound),
            (None, Some(track @ Track::Endless(..))) => track,
            _ => Track::Endless(any(), Instant::now()),
        };
        self.show(switch, track);
    }

    pub fn leave(&mut self) {
        self.show.leave();
    }

    pub fn hide(&mut self) {
        self.show.hide();
        self.track = None;
    }

    fn seconds(&self, at: Instant) -> f64 {
        let after = at.saturating_duration_since(self.clock).as_secs_f64();
        after - self.clock.saturating_duration_since(at).as_secs_f64()
    }

    fn hear(&mut self) {
        if let Some(Track::Endless(clip, start)) = &mut self.track
            && start.elapsed() > clip.duration()
        {
            (*clip, *start) = (any(), Instant::now());
        }
        let heard = match &self.track {
            Some(Track::Sound(sound)) => sound.playing(),
            Some(Track::Silent(clip, start) | Track::Endless(clip, start)) => Some((*clip, *start)),
            None => None,
        };
        let Some((clip, start)) = heard else { return };
        self.listener.hear(clip, self.seconds(start));
    }

    /// The clip and the second of it that is heard at a moment.
    fn playhead(&mut self, at: Instant) -> Option<(Rc<strands::Clip>, f32)> {
        self.hear();
        self.listener.playhead(self.seconds(at))
    }

    /// Draw what is seen and heard `at` a moment. None once the popup is out of
    /// sight.
    pub fn frame(&mut self, at: Instant, spare: Option<Image>) -> Result<Option<Picture>, String> {
        let playhead = self.playhead(at);
        let sound = playhead.as_ref().map(|(clip, at)| (clip.as_ref(), *at));
        let now = self.seconds(at);
        let Some(frame) = self.show.frame(now, sound) else {
            self.hide();
            return Ok(None);
        };
        let switch = self.show.switch().unwrap();
        let size = frame.size;
        let used = (0..switch.computers.len())
            .map(|i| switch.uses(i))
            .collect();
        let mut computers = switch.computers.clone();
        if switch.clipboard(0) {
            // It has no logo.
            computers[0].1 = None;
        }
        let desk = Desk {
            size,
            grid: frame.grid,
            computers,
            used,
            accent: switch.accent,
            light: switch.light,
            look: switch.look,
            cards: frame.cards,
            caret: (frame.age / 1.06).fract() < 0.55,
            lamp: Some(Lamp(frame.light.into())),
            names: Letters(frame.names.into()),
        };
        if self.window.size() != size.into() {
            self.window.resize(size.into());
        }
        self.window.dispatch().send(desk);
        self.window.wake();
        Ok(Some(Picture {
            image: self.gpu.picture(&mut self.window, switch.scale, spare)?,
            opacity: (255. * frame.opacity).round() as u8,
            scale: switch.scale,
        }))
    }
}

fn any() -> Clip {
    let clips = Vibe::SingleSaw.clips();
    clips[fastrand::usize(..clips.len())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywave_popup::show::place;
    use keywave_popup::switch::{Effect, Highlight};
    use std::time::Duration;

    const FRAME: Duration = Duration::from_micros(16_667);

    fn switch(look: Look, highlight: Highlight, effect: Effect, light: bool) -> Switch {
        let computers = [
            ("Windows 11", "windows"),
            ("M4 Pro", "macos"),
            ("Orion", "linux"),
        ];
        Switch {
            computers: computers.map(|(n, os)| (n.into(), Some(os.into()))).into(),
            cells: vec![],
            ring: false,
            margin: 28,
            from: 0,
            to: 1,
            accent: crate::artwork::SIGNAL,
            light,
            look,
            size: 130,
            effect,
            highlight,
            hold: Duration::from_millis(1350),
            page: [1512., 982.],
            scale: 2.,
        }
    }

    /// The first computers of a switch, in these cells.
    fn arranged(mut switch: Switch, cells: &[[i32; 2]]) -> Switch {
        switch.cells = cells.to_vec();
        switch.computers.truncate(cells.len());
        switch
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn changing_screen_width_replaces_the_mapped_buffer_and_preserves_row_padding() {
        let Some(mut stage) = stage() else { return };
        let mut spare: Option<Image> = None;
        for width in [1512, 390] {
            let mut list = switch(Look::Keywave, Highlight::Beacon, Effect::Hop, false);
            list.page = [width as f32, 844.];
            let (grid, size) = place(&list);
            let start = Instant::now();
            stage.show(list, Track::Silent(Vibe::SingleSaw.clips()[0], start));
            let old = spare.as_ref().map(Image::buffer);
            let frame = stage.frame(start + 18 * FRAME, spare).unwrap().unwrap();
            assert_ne!(old, Some(frame.image.buffer()));
            let image = frame.image.snapshot();
            assert_eq!([image.width(), image.height()], size.map(|s| 2 * s as u32));
            assert!(image.width() <= 2 * width);
            for i in 0..3 {
                let [x, y] = grid.middle(i).map(|side| 2 * side as u32);
                assert!(image.pixel(x, y).unwrap().alpha() > 150);
            }
            if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
                image
                    .save_png(std::path::PathBuf::from(path).join(format!("screen-{width}.png")))
                    .unwrap();
            }
            spare = Some(frame.image);
        }
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    #[test]
    fn the_light_goes_to_a_computer_in_any_direction() {
        use Highlight::*;
        let Some(mut stage) = stage() else { return };
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        let (keywave, glow) = (Look::Keywave, Look::Glow);
        let shows: [(_, _, _, _, &[[i32; 2]]); 9] = [
            ("home", keywave, Beacon, false, &[[0, 0]]),
            ("home-light", keywave, Heartbeat, true, &[[0, 0]]),
            ("glow-home", glow, Beacon, false, &[[0, 0]]),
            ("diagonal-up", keywave, Beacon, false, &[[0, 1], [1, 0]]),
            (
                "diagonal-down",
                keywave,
                Heartbeat,
                false,
                &[[0, 0], [1, 1]],
            ),
            (
                "below",
                keywave,
                Spotlight,
                false,
                &[[0, 0], [0, 1], [1, 0]],
            ),
            ("back", keywave, Beacon, true, &[[1, 0], [0, 1], [2, 1]]),
            ("glow-diagonal", glow, Beacon, false, &[[0, 1], [1, 0]]),
            ("glow-below", glow, Beacon, true, &[[0, 0], [0, 1], [1, 1]]),
        ];
        let clips = Vibe::SingleSaw.clips();
        for (n, (name, look, highlight, light, cells)) in shows.into_iter().enumerate() {
            let start = Instant::now();
            let track = Track::Silent(clips[n % clips.len()], start);
            let switch = arranged(switch(look, highlight, Effect::Hop, light), cells);
            let (grid, size) = place(&switch);
            stage.show(switch, track);
            for frame in 0..=40 {
                let picture = stage.frame(start + frame * FRAME, None).unwrap().unwrap();
                let image = picture.image;
                #[cfg(target_os = "macos")]
                let image = image.snapshot();
                assert_eq!([image.width(), image.height()], size.map(|s| 2 * s as u32));
                assert_eq!(
                    image.pixels()[0].alpha(),
                    0,
                    "The light fades before the end"
                );
                for i in 0..cells.len() {
                    let [x, y] = grid.middle(i).map(|side| 2 * side as u32);
                    assert!(image.pixel(x, y).unwrap().alpha() > 150, "{name} {i}");
                }
                if let Some(folder) = &preview
                    && [4, 8, 18, 40].contains(&frame)
                {
                    let file = folder.join(format!("{name}-{frame}.png"));
                    image.save_png(file).unwrap();
                }
            }
            assert!(stage.show.landed(), "{name}");
            stage.hide();
        }
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    #[test]
    fn a_ring_stays_open_moves_on_and_leaves() {
        let Some(mut stage) = stage() else { return };
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        for (look, others, light, highlight) in [
            (Look::Glow, 4, true, Highlight::Beacon),
            (Look::Glow, 2, false, Highlight::Beacon),
            (Look::Glow, 9, false, Highlight::Beacon),
            (Look::Keywave, 1, false, Highlight::Beacon),
            (Look::Keywave, 4, true, Highlight::Heartbeat),
            (Look::Keywave, 5, false, Highlight::Spotlight),
            (Look::Keywave, 16, false, Highlight::Beacon),
        ] {
            let names = ["Orion", "Studio", "M4 Pro", "Atelier", "Server"];
            let systems = ["linux", "macos", "windows"];
            let mut ring = switch(look, highlight, Effect::Hop, light);
            ring.computers.truncate(1);
            for i in 1..=others {
                let os = systems[i % 3].into();
                ring.computers.push((names[i % 5].into(), Some(os)));
            }
            ring.ring = true;
            ring.hold = Duration::MAX;
            let start = Instant::now();
            let mut frame = 0;
            let mut slowest = Duration::ZERO;
            // Replace a buffer of the wrong size once, then reuse it through
            // changes of selection, just like the overlay.
            #[cfg(not(target_os = "macos"))]
            let mut spare = Some(Image::new(1, 1).unwrap());
            #[cfg(target_os = "macos")]
            let mut spare: Option<Image> = None;
            let selections: &[usize] = if others == 1 { &[1] } else { &[0, 1, 2] };
            for &to in selections {
                ring.to = to;
                stage.pick(ring.clone(), None);
                let (grid, _) = place(&ring);
                for n in 0..80 {
                    #[cfg(not(target_os = "macos"))]
                    let buffer = spare.as_ref().unwrap().data().as_ptr();
                    #[cfg(target_os = "macos")]
                    let buffer = spare.as_ref().map(Image::buffer);
                    let drawing = Instant::now();
                    let picture = stage.frame(start + frame * FRAME, spare).unwrap();
                    slowest = slowest.max(drawing.elapsed());
                    let image = picture.unwrap().image;
                    spare = Some(image);
                    let image = spare.as_ref().unwrap();
                    #[cfg(not(target_os = "macos"))]
                    if frame > 0 {
                        assert_eq!(image.data().as_ptr(), buffer);
                    }
                    #[cfg(target_os = "macos")]
                    let image = {
                        if frame > 0 {
                            assert_eq!(Some(image.buffer()), buffer);
                        }
                        image.snapshot()
                    };
                    frame += 1;
                    assert_eq!(image.pixels()[0].alpha(), 0);
                    for i in 0..=others {
                        let [x, y] = grid.middle(i).map(|side| 2 * side as u32);
                        assert!(image.pixel(x, y).unwrap().alpha() > 150, "{others} {i}");
                    }
                    if let Some(folder) = &preview
                        && [6, 24, 79].contains(&n)
                    {
                        let file = folder.join(format!("ring-{look:?}-{others}-{to}-{n:02}.png"));
                        image.save_png(file).unwrap();
                    }
                }
                assert!(stage.show.landed());
            }
            eprintln!(
                "{others}: {:?} a frame, {slowest:?} at most",
                start.elapsed() / frame
            );
            stage.leave();
            let left = (0..60).position(|n| {
                let at = start + (frame + n) * FRAME;
                stage.frame(at, None).unwrap().is_none()
            });
            assert!((20..30).contains(&left.unwrap()), "{left:?}");
        }
    }

    /// Not every machine that runs the tests has a graphics card.
    fn stage() -> Option<Stage> {
        Stage::new().map_err(|e| eprintln!("Skipped: {e}")).ok()
    }

    /// Set `KEYWAVE_PREVIEW_DIR` to look at some of the frames.
    #[test]
    fn every_look_lights_up_moves_and_leaves() {
        use Effect::*;
        use Highlight::*;
        let Some(mut stage) = stage() else { return };
        let preview = std::env::var_os("KEYWAVE_PREVIEW_DIR").map(std::path::PathBuf::from);
        let shows = [
            ("beacon-hop", Look::Keywave, Beacon, Hop, false),
            ("heartbeat-neon", Look::Keywave, Heartbeat, Neon, false),
            ("spotlight-glitch", Look::Keywave, Spotlight, Glitch, false),
            ("beacon-ripple", Look::Keywave, Beacon, Ripple, true),
            ("spotlight-swell", Look::Keywave, Spotlight, Swell, true),
            ("heartbeat-fill", Look::Keywave, Heartbeat, Fill, false),
            ("glow", Look::Glow, Beacon, Hop, false),
            ("glow-light", Look::Glow, Beacon, Hop, true),
        ];
        for (n, (name, look, highlight, effect, light)) in shows.into_iter().enumerate() {
            let start = Instant::now();
            let track = Track::Silent(Vibe::Groove.clips()[n], start);
            stage.show(switch(look, highlight, effect, light), track);
            let mut frames = 0;
            let mut before = None;
            let mut slowest = Duration::ZERO;
            loop {
                let drawing = Instant::now();
                let picture = stage.frame(start + frames * FRAME, None).unwrap();
                slowest = slowest.max(drawing.elapsed());
                let Some(picture) = picture else { break };
                let image = picture.image;
                #[cfg(target_os = "macos")]
                let image = image.snapshot();
                let pixels = image.pixels();
                assert_eq!(pixels[0].alpha(), 0, "The light fades before the end");
                let middle = pixels[pixels.len() / 2 + image.width() as usize / 2];
                assert!(middle.alpha() > 150, "{name} has a card in the middle");
                assert_ne!(before, Some(image.clone()), "{name} {frames}");
                if let Some(folder) = &preview
                    && [4, 18, 36, 54, 72].contains(&frames)
                {
                    let file = folder.join(format!("{name}-{frames:02}.png"));
                    image.save_png(file).unwrap();
                }
                // The empty end of the last card, away from the light.
                let x = image.width() * 4 / 5;
                let corner = image.pixel(x, image.height() * 5 / 8);
                let corner = corner.unwrap().demultiply();
                if corner.alpha() > 200 {
                    assert_eq!(corner.green() > 120, light, "{name} {frames} {corner:?}");
                }
                before = Some(image);
                frames += 1;
            }
            eprintln!(
                "{name}: {:?} for each of {frames} frames, {slowest:?} at most",
                start.elapsed() / frames
            );
            // The hold, the fall and at most one frame around each.
            assert!((104..=108).contains(&frames), "{name} {frames}");
        }
    }
}
