//! Draws the animations of the README with the artwork of the app.
//!
//! `KEYWAVE_SHOWCASE_DIR=<folder> cargo test --release -p relay-desktop showcase`
//! writes the frames. `img2webp -loop 0 -lossy -q 72 -m 4 -d 40 <frames>` joins
//! them into `brand/switch.webp` and `brand/clipboard.webp`.
use std::{fmt::Write, path::Path};

use relay_keyboard::Vibe;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::{
    POPUP_FALL, POPUP_RISE, Picker,
    artwork::{OsLogo, Renderer, SIGNAL},
    picker::Artwork,
    wave::{Effect, Playhead},
};

const WIDTH: f32 = 1120.;
const HEIGHT: f32 = 430.;
/// Seconds between two frames.
const FRAME: f32 = 0.04;
/// Baseline of the names under the screens.
const NAMES: f32 = 302.;

/// Goes from 0 to 1 over `length` seconds, slow at both ends.
fn ease(time: f32, start: f32, length: f32) -> f32 {
    let t = ((time - start) / length).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// A plate with cut corners like every frame of Keywave.
fn plate([x, y, w, h]: [f32; 4], cut: f32, style: &str) -> String {
    let (l, r, t, b) = (x + cut, x + w - cut, y + cut, y + h - cut);
    let (right, bottom) = (x + w, y + h);
    format!(r#"<path d="M{l} {y}H{r}L{right} {t}V{b}L{r} {bottom}H{l}L{x} {b}V{t}Z" {style}/>"#)
}

struct Screen {
    name: &'static str,
    os: &'static str,
    bounds: [f32; 4],
}

impl Screen {
    /// `focus` lights up the screen that has the keyboard and mouse.
    fn draw(&self, focus: f32, content: &str) -> String {
        let [x, y, w, h] = self.bounds;
        let middle = x + w / 2.;
        let logo = std::str::from_utf8(OsLogo::for_os(Some(self.os)).unwrap().svg).unwrap();
        let logo = &logo[logo.find('>').unwrap() + 1..logo.rfind("</svg>").unwrap()];
        // About as wide as the logo and the bold name together.
        let left = middle - (self.name.len() as f32 * 12. + 28.) / 2.;
        let inner = [x + 5., y + 5., w - 10., h - 10.];
        let mut svg = plate(
            self.bounds,
            16.,
            r##"fill="#0b0d12" stroke="#4a5262" stroke-width="2""##,
        );
        svg += &plate(inner, 12., r#"fill="url(#desk)""#);
        svg += &plate(
            inner,
            12.,
            &format!(r#"fill="url(#lit)" opacity="{focus}""#),
        );
        svg += content;
        let style = format!(r##"fill="none" stroke="#ff5a6b" stroke-width="3" opacity="{focus}""##);
        svg += &plate(self.bounds, 16., &style);
        let (top, dim) = (NAMES - 16., 0.55 + 0.45 * focus);
        write!(
            svg,
            r##"<g fill="#fff" opacity="{dim}"><g transform="translate({left} {top}) scale(1.15)">{logo}</g>
            <text x="{}" y="{NAMES}" font-size="21" font-weight="700">{}</text></g>"##,
            left + 28.,
            self.name
        )
        .unwrap();
        svg
    }
}

/// A key that sinks and lights up while it is down.
fn key(x: f32, label: &str, action: &str, down: f32) -> String {
    let (y, w) = (346., if label.len() > 3 { 84. } else { 58. });
    let top = y + 5. * down;
    format!(
        r##"{}{}<g opacity="{down}">{}</g>
        <text x="{}" y="{}" font-size="20" font-weight="700" fill="#fff" text-anchor="middle">{label}</text>
        <text x="{}" y="{}" font-size="19" fill="#b9c2d0">{action}</text>"##,
        plate([x, y + 6., w, 42.], 8., r##"fill="#07080b""##),
        plate([x, top, w, 42.], 8., r##"fill="#343b49" stroke="#5a6375""##),
        plate([x, top, w, 42.], 8., r##"fill="#e22538" stroke="#ff5a6b""##),
        x + w / 2.,
        top + 28.,
        x + w + 14.,
        y + 28.,
    )
}

/// How far down a key is that is pressed at these times.
fn down(time: f32, presses: &[f32]) -> f32 {
    let press = |&at: &f32| ease(time, at - 0.08, 0.08) - ease(time, at + 0.16, 0.14);
    presses.iter().map(press).fold(0., f32::max)
}

fn pointer(x: f32, y: f32, opacity: f32) -> String {
    format!(
        r##"<path transform="translate({x} {y}) scale(1.3)" opacity="{opacity}" d="M0 0V17L4 13L7 19.5L10 18L7 12H12.5Z" fill="#fff" stroke="#0b0d12" stroke-width="1.3"/>"##
    )
}

fn stage(content: &str) -> String {
    let bounds = [1.5, 1.5, WIDTH - 3., HEIGHT - 3.];
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}"><defs>
        <linearGradient id="glass" x2="0" y2="1"><stop stop-color="#2b313e"/><stop offset="1" stop-color="#0e1016"/></linearGradient>
        <linearGradient id="desk" x2="1" y2="1"><stop stop-color="#1d222c"/><stop offset="1" stop-color="#12151c"/></linearGradient>
        <radialGradient id="lit" cy="1" r="1.1"><stop stop-color="#7a1c2a"/><stop offset="1" stop-color="#1d222c"/></radialGradient>
        <linearGradient id="sky" x2="0" y2="1"><stop stop-color="#ff5a6b"/><stop offset="1" stop-color="#ffc46b"/></linearGradient>
        <radialGradient id="rim" cx="60" cy="{HEIGHT}" r="620" gradientUnits="userSpaceOnUse"><stop stop-color="#ff5a6b"/><stop offset=".45" stop-color="#e22538"/><stop offset="1" stop-color="#4a5262"/></radialGradient>
        </defs><g font-family="Inter,Segoe UI,Helvetica Neue,Helvetica,Arial,Liberation Sans,Noto Sans,DejaVu Sans,sans-serif">{}{content}</g></svg>"##,
        plate(
            bounds,
            34.,
            r#"fill="url(#glass)" stroke="url(#rim)" stroke-width="3""#
        )
    )
}

/// Put an overlay on the middle of a screen.
fn overlay(image: &mut Pixmap, layer: &Pixmap, [x, y, w, h]: [f32; 4], scale: f32, opacity: f32) {
    let paint = PixmapPaint {
        opacity,
        quality: FilterQuality::Bicubic,
        ..Default::default()
    };
    let left = x + (w - layer.width() as f32 * scale) / 2.;
    let top = y + (h - layer.height() as f32 * scale) / 2.;
    // Halve first, since the filter reads only the closest pixels.
    let mut half = Pixmap::new(layer.width() / 2, layer.height() / 2).unwrap();
    let smooth = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    let by = Transform::from_scale(0.5, 0.5);
    half.draw_pixmap(0, 0, layer.as_ref(), &smooth, by, None);
    let place = Transform::from_row(2. * scale, 0., 0., 2. * scale, left, top);
    image.draw_pixmap(0, 0, half.as_ref(), &paint, place, None);
}

/// The opacity of an overlay that was opened `time` seconds ago.
fn shown(time: f32, length: f32) -> f32 {
    let fade = ease(time, 0., POPUP_RISE) - ease(time, length, POPUP_FALL);
    fade.max(0.)
}

fn frames(dir: &Path, name: &str, length: f32, mut draw: impl FnMut(f32) -> Pixmap) {
    for i in 0..(length / FRAME).round() as usize {
        let file = dir.join(format!("{name}-{i:03}.png"));
        draw(i as f32 * FRAME).save_png(file).unwrap();
    }
}

#[test]
fn showcase_switch() {
    let Some(dir) = std::env::var_os("KEYWAVE_SHOWCASE_DIR") else {
        return;
    };
    let mut renderer = Renderer::new();
    let screen = |i: usize, name, os| Screen {
        name,
        os,
        bounds: [40. + 357. * i as f32, 40., 326., 212.],
    };
    let screens = [
        screen(0, "Studio", "windows"),
        screen(1, "Zenith", "macos"),
        screen(2, "Orion", "linux"),
    ];
    let lines = ["One keyboard.", "One mouse.", "Your whole desk."];
    const LENGTH: f32 = 9.6;
    // When each computer gets the input and when its line is typed.
    let switches = [(1.4, 1), (4.1, 2), (6.8, 0)];
    let typing = [0.1, 2.7, 5.4];
    let clips = Vibe::SingleSaw.clips();
    let effects = [Effect::Hop, Effect::Glitch, Effect::Neon];
    let mut waves: Vec<_> = (switches.iter().zip(effects))
        .map(|(&(_, i), effect)| renderer.popup(screens[i].name, SIGNAL, false, effect, None))
        .collect();
    frames(Path::new(&dir), "switch", LENGTH, |time| {
        let mut svg = String::new();
        for (i, screen) in screens.iter().enumerate() {
            let mut focus = if i == 0 { 1. } else { 0. };
            for &(at, to) in &switches {
                let change = ease(time, at, 0.2);
                focus += (if to == i { 1. } else { 0. } - focus) * change;
            }
            let [x, y, ..] = screen.bounds;
            let typed = ((time - typing[i]).max(0.) / 0.065) as usize;
            let line: String = lines[i].chars().take(typed).collect();
            let caret = if focus > 0.5 && ((time * 2.) as usize).is_multiple_of(2) {
                "|"
            } else {
                ""
            };
            let gone = 1. - ease(time, LENGTH - 0.7, 0.5);
            // A slow loop that ends where it starts.
            let turn = time / LENGTH * std::f32::consts::TAU;
            let cursor = pointer(
                x + 225. + 45. * (turn * 2. + i as f32).cos() * focus,
                y + 140. + 22. * (turn * 3.).sin() * focus,
                0.25 + 0.75 * focus,
            );
            let window = [x + 24., y + 18., 278., 176.];
            let content = format!(
                r##"{}<text x="{}" y="{}" font-size="27" font-weight="700" fill="#fff"><tspan opacity="{gone}">{line}</tspan><tspan fill="#ff5a6b" font-weight="400">{caret}</tspan></text>{cursor}"##,
                plate(
                    window,
                    10.,
                    r##"fill="#0e1016" fill-opacity=".75" stroke="#343b49""##
                ),
                x + 42.,
                y + 64.,
            );
            svg += &screen.draw(focus, &content);
        }
        svg += &key(270., "F8", "Next computer", down(time, &[1.4, 4.1]));
        svg += &key(620., "F9", "Return home", down(time, &[6.8]));
        let mut image = renderer.svg(&stage(&svg)).unwrap();
        for ((at, _), (i, wave)) in switches.iter().zip(waves.iter_mut().enumerate()) {
            let opacity = shown(time - at, 1.35);
            if opacity > 0. {
                let clip = clips[i];
                let seconds = time - at;
                wave.draw(Some(Playhead { clip, seconds }), FRAME);
                for screen in &screens {
                    overlay(&mut image, wave.frame(), screen.bounds, 0.355, opacity);
                }
            }
        }
        image
    });
}

#[test]
fn showcase_clipboard() {
    let Some(dir) = std::env::var_os("KEYWAVE_SHOWCASE_DIR") else {
        return;
    };
    let mut renderer = Renderer::new();
    let screen = |x, name, os| Screen {
        name,
        os,
        bounds: [x, 40., 420., 212.],
    };
    let screens = [
        screen(70., "Studio", "windows"),
        screen(630., "Zenith", "macos"),
    ];
    let mut lists = [0, 1].map(|selected| {
        let picker = Picker {
            title: "Send clipboard to".into(),
            items: ["Orion", "Zenith", "All computers"]
                .map(Into::into)
                .to_vec(),
            systems: vec![],
            here: Default::default(),
            look: crate::Look::Legacy,
            highlight: crate::Highlight::default(),
            selected,
            accent: SIGNAL,
            light: false,
            size: 100,
            sound: None,
        };
        Artwork::new(&mut renderer, &picker)
    });
    const LENGTH: f32 = 6.;
    // Open the list, move to the second computer and send.
    let (open, next, send) = (0.8, 1.8, 2.8);
    frames(Path::new(&dir), "clipboard", LENGTH, |time| {
        let fly = ease(time, send + 0.1, 0.8);
        let gone = 1. - ease(time, LENGTH - 0.6, 0.5);
        // The copied picture stays, a second one crosses to the other screen.
        let photo = |x: f32, y: f32, scale: f32, opacity: f32| {
            format!(
                r##"<g opacity="{opacity}" transform="translate({x} {y}) scale({scale})">{}{}
                <circle cx="22" cy="-16" r="11" fill="#fff" opacity=".85"/>
                <path d="M-54 36L-22 -8L2 22L18 4L54 36Z" fill="#1b1f29"/></g>"##,
                plate([-62., -46., 124., 92.], 10., r##"fill="#fff""##),
                plate([-54., -38., 108., 76.], 6., r#"fill="url(#sky)""#),
            )
        };
        let mut svg = screens[0].draw(1., &photo(138., 146., 0.9, 1.));
        svg += &screens[1].draw(0.2 * fly * gone, "");
        svg += &key(250., "F7", "Send the clipboard", down(time, &[open, next]));
        svg += &key(620., "Enter", "Choose", down(time, &[send]));
        if fly > 0. {
            let arc = 30. * (fly * std::f32::consts::PI).sin();
            svg += &photo(138. + 702. * fly, 146. - arc, 0.9 + 0.5 * fly, gone);
        }
        let mut image = renderer.svg(&stage(&svg)).unwrap();
        let opacity = shown(time - open, send - open);
        if opacity > 0. {
            let list = &mut lists[usize::from(time >= next)];
            let clip = Vibe::SingleSaw.clips()[4];
            let seconds = time - if time >= next { next } else { open };
            let layer = list.draw(Playhead { clip, seconds }, FRAME);
            let bounds = [224., 40., 236., 212.];
            overlay(&mut image, &layer, bounds, 0.265, opacity);
        }
        image
    });
}
