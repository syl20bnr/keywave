//! Render overlays at 2× resolution for all displays. The platform backends
//! only place, refresh and fade the bitmap, so a switch needs no GPU or
//! settings window.
use crate::{
    fonts,
    i18n::{self, Language},
};
use cosmic_text::{Attrs, Buffer, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use resvg::usvg;
use std::sync::{Arc, OnceLock};
use tiny_skia::{
    Color, ColorU8, FillRule, GradientStop, IntRect, LinearGradient, Paint, PathBuilder, Pixmap,
    Point, SpreadMode, Transform,
};
#[cfg(not(target_os = "macos"))]
use ueye::core::{glyphs::TRACED_AT, semantic::Icon};

use crate::wave::{Effect, Letter, Scene, Wave};

pub(crate) const SIGNAL: [u8; 3] = [226, 37, 56];
pub(crate) const INK: [u8; 3] = [25, 29, 37];
pub(crate) const SILVER: [u8; 3] = [240, 242, 245];
pub(crate) const WHITE: [u8; 3] = [255; 3];

/// Whether dark letters read better on this color.
pub fn bright([r, g, b]: [u8; 3]) -> bool {
    0.3 * f32::from(r) + 0.59 * f32::from(g) + 0.11 * f32::from(b) > 140.
}

pub(crate) fn on_accent(accent: [u8; 3]) -> [u8; 3] {
    if bright(accent) { INK } else { WHITE }
}

fn solid([r, g, b]: [u8; 3], alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, alpha);
    paint
}

fn metal(top: [u8; 3], bottom: [u8; 3], start: f32, end: f32) -> Paint<'static> {
    let stop =
        |offset, [r, g, b]: [u8; 3]| GradientStop::new(offset, Color::from_rgba8(r, g, b, 255));
    Paint {
        shader: LinearGradient::new(
            Point::from_xy(0., start),
            Point::from_xy(0., end),
            vec![stop(0., top), stop(1., bottom)],
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    }
}

fn chamfer(canvas: &mut Pixmap, bounds: [f32; 4], r: f32, paint: &Paint<'_>) {
    let [x, y, w, h] = bounds;
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.line_to(right, y + r);
    p.line_to(right, bottom - r);
    p.line_to(right - r, bottom);
    p.line_to(x + r, bottom);
    p.line_to(x, bottom - r);
    p.line_to(x, y + r);
    p.line_to(x + r, y);
    p.close();
    canvas.fill_path(
        &p.finish().unwrap(),
        paint,
        FillRule::Winding,
        Transform::from_scale(2.0, 2.0),
        None,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Local,
    Sending,
    Receiving,
}

/// The logo, a K over a glowing wave like a name on the switch popup.
const MARK: &str = include_str!("../../../brand/mark.svg");
const MARK_LIGHT: &str = include_str!("../../../brand/mark-light.svg");
// The parts of the logo that change with the accent and the direction.
const MARK_LETTER: &str = "M40 31H54V53L69 31H86L66 60L86 89H69L54 67V89H40Z";
const MARK_SHINE: &str = "#ff5a6b";
const MARK_ACCENT: &str = "#e22538";
const SEND: &str = "M30 51H60V32L91 60L60 88V69H30Z";
const RECEIVE: &str = "M90 51H60V32L29 60L60 88V69H90Z";
/// Smaller icons are drawn on the pixel grid to stay sharp.
const MARK_MIN: u32 = 48;

pub(crate) fn mix(from: [u8; 3], to: [u8; 3], amount: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        let [from, to] = [from[i], to[i]].map(f32::from);
        (from + (to - from) * amount).round() as u8
    })
}

/// The app icon. An arrow takes the place of the letter while input moves
/// from or to another computer.
pub(crate) fn icon_bitmap(
    direction: Direction,
    pixels: u32,
    accent: [u8; 3],
    light: bool,
) -> Pixmap {
    // Light tiles need deeper versions of the pastel accents.
    let accent = if light && bright(accent) {
        mix(accent, [0; 3], 0.33)
    } else {
        accent
    };
    if pixels < MARK_MIN {
        return small_icon(direction, pixels, accent, light);
    }
    let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
    let letter = match direction {
        Direction::Local => MARK_LETTER,
        Direction::Sending => SEND,
        Direction::Receiving => RECEIVE,
    };
    let svg = if light { MARK_LIGHT } else { MARK }
        .replace(MARK_SHINE, &hex(mix(accent, WHITE, 0.25)))
        .replace(MARK_ACCENT, &hex(accent))
        .replace(MARK_LETTER, letter);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("embedded logo");
    let mut image = Pixmap::new(pixels, pixels).unwrap();
    let scale = pixels as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    image
}

/// The logo with whole pixels for its rim, its wave and the stem of its K.
fn small_icon(direction: Direction, pixels: u32, accent: [u8; 3], light: bool) -> Pixmap {
    let mut image = Pixmap::new(pixels, pixels).unwrap();
    let size = pixels as f32;
    // Drawing at 2× puts whole pixels at multiples of 0.5.
    let tile = |inset: f32| {
        let side = size * 0.5 - inset;
        [inset * 0.5, inset * 0.5, side, side]
    };
    let cut = (size * 0.15).round() * 0.5;
    let (rim, glass, ink) = if light {
        (
            [[172, 181, 194], [122, 132, 147]],
            [WHITE, [221, 226, 233]],
            INK,
        )
    } else {
        (
            [[139, 149, 166], [66, 74, 91]],
            [[46, 53, 66], [14, 16, 22]],
            WHITE,
        )
    };
    let steel = metal(rim[0], rim[1], 0., size * 0.5);
    chamfer(&mut image, tile(0.), cut, &steel);
    let wave = if light {
        accent
    } else {
        mix(accent, WHITE, 0.15)
    };
    let [r, g, b] = wave;
    let shine = |from: [f32; 2], radius: f32, stops: [(f32, u8); 2]| Paint {
        shader: tiny_skia::RadialGradient::new(
            Point::from_xy(from[0], from[1]),
            Point::from_xy(from[0], from[1]),
            radius,
            stops
                .map(|(at, a)| GradientStop::new(at, Color::from_rgba8(r, g, b, a)))
                .to_vec(),
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap(),
        ..Default::default()
    };
    // The accent runs along the lower left rim like in the window.
    let shimmer = shine([0., size * 0.5], size * 0.45, [(0.3, 255), (1., 0)]);
    chamfer(&mut image, tile(0.), cut, &shimmer);
    let glass = metal(glass[0], glass[1], 0., size * 0.5);
    chamfer(&mut image, tile(1.), cut - 0.25, &glass);
    let strength = if light { 60 } else { 150 };
    let glow = shine([size * 0.25; 2], size * 0.26, [(0., strength), (1., 0)]);
    chamfer(&mut image, tile(1.), cut - 0.25, &glow);

    // An even height keeps the letter centered between two pixels.
    let half = (size * 0.29).round();
    let stem = (size * 0.12).round().max(2.);
    let width = 2. * (size * 0.2).round() + (pixels % 2) as f32;
    let (left, middle) = ((size - width) * 0.5, size * 0.5);
    let right = left + width;
    let (top, bottom) = (middle.floor() - half, middle.floor() + half);
    let mut glyph = PathBuilder::new();
    let mut outline = |points: &[(f32, f32)]| {
        glyph.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            glyph.line_to(x, y);
        }
        glyph.close();
    };
    let mut wings = [true; 2];
    match direction {
        Direction::Local => {
            let (inner, arm, center) = (left + stem, stem * 1.25, (top + bottom) * 0.5);
            let waist = left + width * 0.68;
            outline(&[(left, top), (inner, top), (inner, bottom), (left, bottom)]);
            outline(&[
                (inner, center - half * 0.25),
                (right - arm, top),
                (right, top),
                (waist, center),
                (right, bottom),
                (right - arm, bottom),
                (inner, center + half * 0.25),
            ]);
        }
        Direction::Sending | Direction::Receiving => {
            // The wave trails behind the arrow.
            wings[1] = false;
            let shaft = (size * 0.07).round().max(1.);
            let center = middle.floor();
            let (tail, tip) = (left, size - (size * 0.13).round());
            let neck = tip - half;
            outline(&[
                (tail, center - shaft),
                (neck, center - shaft),
                (neck, center - half),
                (tip, center),
                (neck, center + half),
                (neck, center + shaft),
                (tail, center + shaft),
            ]);
        }
    }
    let flip = if direction == Direction::Receiving {
        Transform::from_row(-1., 0., 0., 1., size, 0.)
    } else {
        Transform::identity()
    };
    let bar = (size / 20.).floor().max(1.);
    let wave = solid(wave, 255);
    for (i, height) in [0.4, 0.18, 0.28, 0.1].into_iter().enumerate() {
        // From the letter to the rim, with a gap as wide as a bar.
        let x = left - (2 * i + 2) as f32 * bar;
        let tall = (size * height * 0.5).round().max(1.);
        if x < (size / 12.).floor() {
            break;
        }
        for (x, shown) in [x, size - x - bar].into_iter().zip(wings) {
            if shown {
                let center = middle.floor();
                let bar = tiny_skia::Rect::from_xywh(x, center - tall, bar, 2. * tall).unwrap();
                image.fill_rect(bar, &wave, flip, None);
            }
        }
    }
    image.fill_path(
        &glyph.finish().unwrap(),
        &solid(ink, 255),
        FillRule::Winding,
        flip,
        None,
    );
    image
}

// Reuse the update dot across the tray, menu and desktop notification.
// A white keyline separates it from the tile even with a blue accent.
fn update_dot(image: &mut Pixmap, x: f32, y: f32, radius: f32) {
    for (r, color) in [(radius * 1.35, WHITE), (radius, [0, 110, 220])] {
        image.fill_path(
            &PathBuilder::from_circle(x, y, r).unwrap(),
            &solid(color, 255),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// The Computers view draws the SVG directly. Native menus reuse its rasterized mask.
pub struct OsLogo {
    pub label: &'static str,
    pub svg: &'static [u8],
    #[cfg(any(target_os = "macos", test))]
    mask: OnceLock<Pixmap>,
    pictures: [OnceLock<Arc<[u8]>>; 2],
}

impl OsLogo {
    const fn new(label: &'static str, svg: &'static [u8]) -> Self {
        Self {
            label,
            svg,
            #[cfg(any(target_os = "macos", test))]
            mask: OnceLock::new(),
            pictures: [const { OnceLock::new() }; 2],
        }
    }

    /// A PNG in the color of the text on a card.
    pub fn picture(&self, light: bool) -> Arc<[u8]> {
        const SIDE: u32 = 96;
        let draw = || {
            let [r, g, b] = if light { INK } else { WHITE };
            let svg = String::from_utf8_lossy(self.svg);
            let svg = svg.replace("<path", &format!("<path fill=\"rgb({r},{g},{b})\""));
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default());
            let tree = tree.expect("embedded OS logo");
            let mut image = Pixmap::new(SIDE, SIDE).unwrap();
            let scale = SIDE as f32 / tree.size().width();
            let scale = Transform::from_scale(scale, scale);
            resvg::render(&tree, scale, &mut image.as_mut());
            image.encode_png().expect("a small picture").into()
        };
        self.pictures[usize::from(light)].get_or_init(draw).clone()
    }

    pub fn for_os(os: Option<&str>) -> Option<&'static Self> {
        static WINDOWS: OsLogo = OsLogo::new("Windows", include_bytes!("../icons/windows.svg"));
        static MACOS: OsLogo = OsLogo::new("macOS", include_bytes!("../icons/macos.svg"));
        static LINUX: OsLogo = OsLogo::new("Linux", include_bytes!("../icons/linux.svg"));
        match os? {
            "windows" => Some(&WINDOWS),
            "macos" => Some(&MACOS),
            "linux" => Some(&LINUX),
            _ => None,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn os_logo(os: Option<&str>) -> Option<&'static Pixmap> {
    let logo = OsLogo::for_os(os)?;
    Some(logo.mask.get_or_init(|| {
        let tree =
            usvg::Tree::from_data(logo.svg, &usvg::Options::default()).expect("embedded OS logo");
        // AppKit uses two pixels per point.
        let size = if cfg!(target_os = "macos") { 32 } else { 16 };
        let mut image = Pixmap::new(size, size).unwrap();
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            Transform::from_scale(scale, scale),
            &mut image.as_mut(),
        );
        image
    }))
}

/// What stands before a row of the tray menu.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy)]
pub(crate) enum Picture {
    Symbol(Icon),
    System(&'static OsLogo),
}

#[cfg(not(target_os = "macos"))]
impl Picture {
    pub fn computer(os: Option<&str>) -> Self {
        OsLogo::for_os(os).map_or(Self::Symbol(Icon::Monitor), Self::System)
    }

    pub fn draw(self, side: u32, [r, g, b]: [u8; 3]) -> Pixmap {
        let color = format!("rgb({r},{g},{b})");
        let svg = match self {
            Self::System(logo) => String::from_utf8_lossy(logo.svg)
                .replace("<path", &format!("<path fill=\"{color}\"")),
            Self::Symbol(icon) => {
                let mut svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {TRACED_AT} {TRACED_AT}">"#
                );
                // A small mark in the margin has to stand out.
                let weight = if icon == Icon::Check { 1.8 } else { 1. };
                for line in icon.glyph() {
                    svg += &format!(
                        r#"<path d="{}" fill="{color}" fill-opacity="{}" stroke="{color}" stroke-width="{}" stroke-opacity="{}"/>"#,
                        line.d,
                        line.fill,
                        line.stroke * weight,
                        line.stroke_opacity
                    );
                }
                svg + "</svg>"
            }
        };
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("menu picture");
        let mut image = Pixmap::new(side, side).unwrap();
        let scale = side as f32 / tree.size().width();
        let scale = Transform::from_scale(scale, scale);
        resvg::render(&tree, scale, &mut image.as_mut());
        image
    }
}

/// An image for a menu that the system draws.
#[cfg(not(target_os = "macos"))]
pub(crate) fn native_icon(image: &Pixmap) -> tray_icon::menu::Icon {
    tray_icon::menu::Icon::from_rgba(rgba(image), image.width(), image.height())
        .expect("square RGBA menu icon")
}

fn tray_bitmap(status: Option<&crate::Status>, size: u32) -> Pixmap {
    #[cfg(not(target_os = "macos"))]
    if status.map_or_else(crate::default_monochrome_tray, |s| s.monochrome_tray) {
        return crate::monochrome::square(status, size);
    }
    let (direction, accent) = status.map_or((Direction::Local, SIGNAL), crate::Status::icon);
    let light = status.is_some_and(|s| s.tray_light);
    let mut image = icon_bitmap(direction, size, accent, light);
    if status.is_some_and(crate::Status::update_available) {
        let unit = size as f32 / 16.;
        update_dot(&mut image, 13.5 * unit, 2.5 * unit, 2.25 * unit);
    }
    image
}

pub fn icon(status: Option<&crate::Status>) -> tray_icon::Icon {
    #[cfg(windows)]
    let size = crate::platform::tray_icon_size();
    #[cfg(target_os = "linux")]
    let size = 64;
    #[cfg(target_os = "macos")]
    let size = 36;
    let scale = if cfg!(target_os = "macos") { 2.0 } else { 1.0 };
    tray_icon::Icon::from_rgba_with_scale(rgba(&tray_bitmap(status, size)), size, size, scale)
        .expect("square RGBA tray icon")
}

/// Straight alpha, unlike the pixels of `image`.
pub(crate) fn rgba(image: &Pixmap) -> Vec<u8> {
    image
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let c = pixel.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

pub struct Renderer {
    fonts: FontSystem,
    language: Language,
    cache: SwashCache,
}

/// The mark that tells one notification from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Joined,
    Left,
    Sent,
    Received,
    Failed,
}

fn center(card: &mut Pixmap, text: &Pixmap, width: f32, opacity: f32) {
    let paint = tiny_skia::PixmapPaint {
        opacity,
        ..Default::default()
    };
    let x = (2. * width) as i32 - text.width() as i32;
    let y = card.height() as i32 - text.height() as i32;
    let whole = Transform::identity();
    card.draw_pixmap(x / 2, y / 2, text.as_ref(), &paint, whole, None);
}

fn ink(image: &Pixmap) -> Option<IntRect> {
    let (mut left, mut top, mut right, mut bottom) = (image.width(), image.height(), 0, 0);
    for (i, pixel) in image.pixels().iter().enumerate() {
        if pixel.alpha() != 0 {
            let (x, y) = (i as u32 % image.width(), i as u32 / image.width());
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)
}

// Center the visible glyphs, including accents and descenders. Font metrics
// alone leave different amounts of air above and below different names.
fn trim_text(image: Pixmap) -> Pixmap {
    ink(&image)
        .and_then(|bounds| image.clone_rect(bounds))
        .unwrap_or(image)
}

// Letters of other scripts can join their neighbors, so keep those names whole.
fn separable(name: &str) -> bool {
    name.chars()
        .all(|c| c < '\u{590}' || ('\u{1e00}'..'\u{2000}').contains(&c) || c >= '\u{2e80}')
}

pub(crate) const MARGIN: f32 = 20.;

fn close_center(width: f32) -> (f32, f32) {
    (width - MARGIN - 28., MARGIN + 36.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeHit {
    Body,
    Close,
}

impl NoticeHit {
    /// Logical points from the top left, including the transparent margin.
    pub(crate) fn at(width: f32, x: f32, y: f32) -> Self {
        let (cx, cy) = close_center(width);
        if (x - cx).abs() <= 16. && (y - cy).abs() <= 16. {
            Self::Close
        } else {
            Self::Body
        }
    }
}
pub(crate) const HEIGHT: f32 = 96.;
const CUT: f32 = 16.;
// Keep this much of the wave clear on both sides of the name.
const WING: f32 = 136.;
// A card of a given width keeps at least this much instead.
const NARROW_WING: f32 = 68.;
/// Longest name in pixels.
const NAME: f32 = 720.;

impl Renderer {
    pub fn new() -> Self {
        let language = i18n::language();
        Self {
            fonts: fonts::load(language),
            language,
            cache: SwashCache::new(),
        }
    }

    pub fn splash(&self) -> Result<Pixmap, String> {
        self.svg(include_str!("../../../brand/keywave.svg"))
    }

    /// Draw an image whose text uses the fonts of the overlay.
    pub fn svg(&self, source: &str) -> Result<Pixmap, String> {
        let options = usvg::Options {
            fontdb: self.fonts.db().clone().into(),
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(source, &options).map_err(|e| e.to_string())?;
        let size = tree.size().to_int_size();
        let mut image = Pixmap::new(size.width(), size.height()).ok_or("Invalid image size")?;
        resvg::render(&tree, Transform::identity(), &mut image.as_mut());
        Ok(image)
    }

    fn layout(
        &mut self,
        text: &str,
        size: f32,
        height: f32,
        weight: Weight,
        limit: f32,
    ) -> (Buffer, Pixmap) {
        let language = i18n::language();
        if self.language != language {
            self.language = language;
            self.fonts = fonts::fonts(language, self.fonts.db().clone());
            // It knows glyphs by the fonts of the old system.
            self.cache = SwashCache::new();
        }
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, height));
        let mut line = buffer.borrow_with(&mut self.fonts);
        line.set_wrap(Wrap::None);
        let attrs = Attrs::new().weight(weight);
        line.set_text(text, &attrs, Shaping::Advanced, None);
        let measure = |line: &Buffer| line.layout_runs().next().map_or(0.0, |run| run.line_w);
        // Reduce the type size only for longer names, keeping the full label.
        let width = measure(&line);
        if width > limit {
            line.set_metrics(Metrics::new(size * limit / width, height));
        }
        let width = measure(&line).ceil() as u32 + 8;
        (buffer, Pixmap::new(width, height as u32).unwrap())
    }

    /// Render every letter of a name on its own, placed around the origin.
    fn letters(&mut self, name: &str, color: [u8; 3], limit: f32) -> (Vec<Letter>, IntRect) {
        let (buffer, blank) = self.layout(name, 72., 104., Weight::BOLD, limit);
        let [r, g, b] = color;
        let color = cosmic_text::Color::rgb(r, g, b);
        let mut clusters: Vec<(usize, Pixmap)> = vec![];
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let start = if separable(name) { glyph.start } else { 0 };
                if clusters.last().is_none_or(|(last, _)| *last != start) {
                    clusters.push((start, blank.clone()));
                }
                let image = &mut clusters.last_mut().unwrap().1;
                let place = glyph.physical((4., run.line_y), 1.);
                let draw = |x, y, c: cosmic_text::Color| {
                    let (x, y) = (place.x + x, place.y + y);
                    if (0..image.width() as i32).contains(&x)
                        && (0..image.height() as i32).contains(&y)
                    {
                        let i = y as usize * image.width() as usize + x as usize;
                        let pixel = &mut image.pixels_mut()[i];
                        // Joined strokes overlap.
                        if c.a() > pixel.alpha() {
                            *pixel = ColorU8::from_rgba(c.r(), c.g(), c.b(), c.a()).premultiply();
                        }
                    }
                };
                (self.cache).with_pixels(&mut self.fonts, place.cache_key, color, draw);
            }
        }
        let letters: Vec<Letter> = (clusters.iter())
            .filter_map(|(_, image)| {
                let bounds = ink(image)?;
                Some(Letter {
                    image: image.clone_rect(bounds)?,
                    x: bounds.x(),
                    y: bounds.y(),
                })
            })
            .collect();
        let ends = |start: fn(&Letter) -> i32, size: fn(&Letter) -> u32| {
            let first = letters.iter().map(start).min().unwrap_or(0);
            let last = letters.iter().map(|l| start(l) + size(l) as i32).max();
            (first, last.unwrap_or(1))
        };
        let (left, right) = ends(|l| l.x, |l| l.image.width());
        let (top, bottom) = ends(|l| l.y, |l| l.image.height());
        let bounds = IntRect::from_ltrb(left, top, right, bottom).unwrap();
        (letters, bounds)
    }

    fn text(
        &mut self,
        text: &str,
        size: f32,
        height: f32,
        color: [u8; 3],
        weight: Weight,
        limit: f32,
    ) -> Pixmap {
        let (buffer, mut image) = self.layout(text, size, height, weight, limit);
        let [r, g, b] = color;
        buffer.draw(
            &mut self.fonts,
            &mut self.cache,
            cosmic_text::Color::rgb(r, g, b),
            |x, y, _, _, c| {
                let x = x + 4;
                if (x as u32) < image.width() && (y as u32) < image.height() {
                    let i = y as usize * image.width() as usize + x as usize;
                    // Marks of some scripts overlap their letter.
                    let pixel = &mut image.pixels_mut()[i];
                    if c.a() > pixel.alpha() {
                        *pixel = ColorU8::from_rgba(c.r(), c.g(), c.b(), c.a()).premultiply();
                    }
                }
            },
        );
        trim_text(image)
    }

    fn card(width: f32, height: f32, cut: f32, light: bool) -> Pixmap {
        let (rim, surface) = if light {
            (
                metal(WHITE, [154, 164, 178], MARGIN, MARGIN + height),
                metal(WHITE, SILVER.map(|c| c - 16), MARGIN, MARGIN + height),
            )
        } else {
            (
                metal([103, 114, 130], [45, 51, 61], MARGIN, MARGIN + height),
                metal([45, 52, 65], [12, 15, 21], MARGIN, MARGIN + height),
            )
        };
        let mut image =
            Pixmap::new((width * 2.) as u32, ((2. * MARGIN + height) * 2.) as u32).unwrap();
        let bounds = [MARGIN, MARGIN, width - 2. * MARGIN, height];
        for spread in (1..=13).rev() {
            let s = spread as f32;
            chamfer(
                &mut image,
                [
                    MARGIN - s,
                    MARGIN + 4. - s,
                    bounds[2] + 2. * s,
                    height + 2. * s,
                ],
                cut + s,
                &solid([7, 10, 15], 15 - spread),
            );
        }
        chamfer(&mut image, bounds, cut, &rim);
        let inner = [MARGIN + 1., MARGIN + 1., bounds[2] - 2., height - 3.];
        chamfer(&mut image, inner, cut - 0.5, &surface);
        image
    }

    fn notification_card(
        &mut self,
        title: &str,
        subtitle: &str,
        accent: [u8; 3],
        light: bool,
        trailing: u32,
    ) -> Pixmap {
        let (fg, muted) = if light {
            (INK, [73, 85, 104])
        } else {
            (WHITE, [194, 204, 218])
        };
        let title = self.text(title, 34., 50., fg, Weight::BOLD, 560.);
        let subtitle = self.text(subtitle, 27., 42., muted, Weight::MEDIUM, 560.);
        let body = title.width().max(subtitle.width()).div_ceil(2) + trailing;
        let mut image = Self::card(2. * MARGIN + 90. + body.max(188) as f32, 74., 11., light);
        let tile = icon_bitmap(Direction::Local, 84, accent, false);
        // All artwork is rendered at twice its logical size.
        for (bitmap, left, center) in [(&tile, 16, 36), (&title, 72, 25), (&subtitle, 72, 48)] {
            image.draw_pixmap(
                2 * (MARGIN as i32 + left),
                2 * (MARGIN as i32 + center) - bitmap.height() as i32 / 2,
                bitmap.as_ref(),
                &Default::default(),
                Transform::identity(),
                None,
            );
        }
        image
    }

    pub fn notification(
        &mut self,
        title: &str,
        text: &str,
        badge: Badge,
        accent: [u8; 3],
        light: bool,
    ) -> Pixmap {
        let good = !matches!(badge, Badge::Left | Badge::Failed);
        let accent_or_gray = if good { accent } else { [143, 153, 168] };
        let mut image = self.notification_card(title, text, accent_or_gray, light, 0);
        // Keep the change legible without relying on accent color.
        let (fill, symbol) = if good {
            (accent, on_accent(accent))
        } else {
            ([82, 94, 112], WHITE)
        };
        let (x, y) = (MARGIN + 54., MARGIN + 52.);
        chamfer(
            &mut image,
            [x - 10., y - 10., 20., 20.],
            5.,
            &solid(if light { WHITE } else { INK }, 255),
        );
        chamfer(
            &mut image,
            [x - 9., y - 9., 18., 18.],
            4.,
            &solid(fill, 255),
        );
        let mark = solid(symbol, 255);
        let mut lines = PathBuilder::new();
        let mut line = |x0: f32, y0: f32, x1: f32, y1: f32| {
            lines.move_to(x + x0, y + y0);
            lines.line_to(x + x1, y + y1);
        };
        match badge {
            Badge::Joined | Badge::Left => {
                chamfer(&mut image, [x - 5., y - 1., 10., 2.], 0., &mark);
                if badge == Badge::Joined {
                    chamfer(&mut image, [x - 1., y - 5., 2., 10.], 0., &mark);
                }
                return image;
            }
            Badge::Sent | Badge::Received => {
                let tip = if badge == Badge::Sent { -5. } else { 5. };
                line(0., -tip, 0., tip);
                line(-4., 0.2 * tip, 0., tip);
                line(4., 0.2 * tip, 0., tip);
            }
            Badge::Failed => {
                line(-3.5, -3.5, 3.5, 3.5);
                line(3.5, -3.5, -3.5, 3.5);
            }
        }
        let stroke = tiny_skia::Stroke {
            width: 2.,
            line_cap: tiny_skia::LineCap::Round,
            ..Default::default()
        };
        let scale = Transform::from_scale(2., 2.);
        image.stroke_path(&lines.finish().unwrap(), &mark, &stroke, scale, None);
        image
    }

    /// Width of the popup that fits a name, margins included.
    pub fn popup_width(&mut self, name: &str) -> f32 {
        let (_, bounds) = self.letters(name, WHITE, NAME);
        2. * (MARGIN + WING) + bounds.width().div_ceil(2) as f32
    }

    /// The heading of a list, as wide as its cards.
    pub fn picker_title(&mut self, picker: &crate::Picker, width: f32) -> Pixmap {
        const TITLE: f32 = 46.;
        let fg = if picker.light { INK } else { WHITE };
        let limit = 2. * (width - 2. * MARGIN - 40.);
        let text = self.text(&picker.title, 34., 50., fg, Weight::BOLD, limit);
        let mut image = Self::card(width, TITLE, 11., picker.light);
        center(&mut image, &text, width, 1.);
        image
    }

    /// One computer of a list that is not selected.
    pub fn picker_card(&mut self, picker: &crate::Picker, index: usize, width: f32) -> Pixmap {
        let fg = if picker.light { INK } else { WHITE };
        let limit = (2. * (width - 2. * (MARGIN + NARROW_WING))).min(NAME);
        let text = self.text(&picker.items[index], 72., 104., fg, Weight::BOLD, limit);
        let mut image = Self::card(width, HEIGHT, CUT, picker.light);
        center(&mut image, &text, width, 0.45);
        image
    }

    pub fn update_notice(&mut self, version: &str, accent: [u8; 3], light: bool) -> Pixmap {
        let mut image = self.notification_card(
            crate::tr("Update available"),
            &format!("Keywave v{version}"),
            accent,
            light,
            36,
        );
        update_dot(&mut image, 2. * (MARGIN + 54.), 2. * (MARGIN + 19.), 11.);

        let (x, y) = close_center(image.width() as f32 / 2.);
        let fg = if light { INK } else { WHITE };
        chamfer(&mut image, [x - 12., y - 12., 24., 24.], 5., &solid(fg, 26));
        let mut cross = PathBuilder::new();
        for dx in [-5., 5.] {
            cross.move_to(x - dx, y - 5.);
            cross.line_to(x + dx, y + 5.);
        }
        image.stroke_path(
            &cross.finish().unwrap(),
            &solid(fg, 255),
            &tiny_skia::Stroke {
                width: 2.,
                line_cap: tiny_skia::LineCap::Round,
                ..Default::default()
            },
            Transform::from_scale(2., 2.),
            None,
        );
        image
    }

    /// The card fits the name unless its `width` is given, margins included.
    pub fn popup(
        &mut self,
        name: &str,
        accent: [u8; 3],
        light: bool,
        effect: Effect,
        width: Option<f32>,
    ) -> Wave {
        let fg = if light { INK } else { WHITE };
        let limit = width.map_or(NAME, |w| (2. * (w - 2. * (MARGIN + NARROW_WING))).min(NAME));
        let (mut name, bounds) = self.letters(name, fg, limit);
        let width = width.unwrap_or(2. * (MARGIN + WING) + bounds.width().div_ceil(2) as f32);
        let card = Self::card(width, HEIGHT, CUT, light);
        for letter in &mut name {
            letter.x += (card.width() - bounds.width()) as i32 / 2 - bounds.x();
            letter.y += (card.height() - bounds.height()) as i32 / 2 - bounds.y();
        }
        let mut rim = Pixmap::new(card.width(), card.height()).unwrap();
        for (inset, color) in [(0., WHITE), (1., [0; 3])] {
            let bounds = [
                MARGIN + inset,
                MARGIN + inset,
                width - 2. * (MARGIN + inset),
                HEIGHT - 2. * inset,
            ];
            chamfer(&mut rim, bounds, CUT - inset / 2., &solid(color, 255));
        }
        Wave::new(Scene {
            card,
            rim,
            name,
            effect,
            accent,
            light,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wave::Playhead;

    #[test]
    fn menu_logos_have_distinct_masks_and_unknown_systems_fall_back() {
        let size = if cfg!(target_os = "macos") { 32 } else { 16 };
        let logos = ["windows", "macos", "linux"].map(|os| os_logo(Some(os)).unwrap());
        for (index, logo) in logos.iter().enumerate() {
            assert_eq!((logo.width(), logo.height()), (size, size));
            assert!(logo.pixels().iter().any(|p| p.alpha() == 255));
            assert_eq!(logo.pixel(0, 0).unwrap().alpha(), 0);
            assert!(!logos[..index].contains(logo));
        }
        assert!(os_logo(None).is_none());
        assert!(os_logo(Some("unknown")).is_none());
    }

    #[test]
    fn splash_renders_the_hero_with_transparent_corners() {
        let image = Renderer::new().splash().unwrap();
        assert_eq!((image.width(), image.height()), (1120, 300));
        assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(image.pixel(560, 150).unwrap().alpha(), 255);
        // A missing font silently drops SVG text, leaving the title area blank.
        let white = |x| image.pixel(x, 150).unwrap().green() > 220;
        assert!((300..820).filter(|&x| white(x)).count() > 100);
        if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
            image
                .save_png(std::path::Path::new(&path).join("splash.png"))
                .unwrap();
        }
    }

    #[test]
    fn notifications_fit_long_names_and_distinguish_join_from_leave() {
        let mut renderer = Renderer::new();
        for (file, name, badge, light) in [
            ("joined", "Mélodie", Badge::Joined, true),
            ("left", "Studio", Badge::Left, false),
            ("sent", "Studio", Badge::Sent, true),
            ("received", "Studio", Badge::Received, false),
            ("failed", "Studio", Badge::Failed, true),
            ("marks", "स्टूडियो", Badge::Joined, false),
            ("long", "WWWWWWWWWWWWWWWWWWWWWWWW", Badge::Joined, false),
        ] {
            let text = "Joined the Keywave network";
            let image = renderer.notification(name, text, badge, SIGNAL, light);
            assert!(image.width() <= 824);
            assert_eq!(image.height(), 228);
            assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0);
            let white = ColorU8::from_rgba(255, 255, 255, 255).premultiply();
            let marked = |x, y| image.pixel(x, y) == Some(white);
            let signs = [marked(148, 144), marked(148, 137), marked(156, 144)];
            let expected = match badge {
                Badge::Joined => [true; 3],
                Badge::Left => [true, false, true],
                Badge::Sent | Badge::Received => [true, true, false],
                Badge::Failed => [true, false, false],
            };
            assert_eq!(signs, expected, "{file}");
            if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
                image
                    .save_png(std::path::Path::new(&path).join(format!("{file}.png")))
                    .unwrap();
            }
        }
    }

    #[test]
    fn update_notices_show_the_version_and_close_mark_in_both_themes() {
        let mut renderer = Renderer::new();
        for (file, accent, light) in [
            ("update-dark", SIGNAL, false),
            ("update-light", [98, 245, 202], true),
        ] {
            let image = renderer.update_notice("1.10.2", accent, light);
            assert_eq!(image.height(), 228);
            assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0);
            let blue = ColorU8::from_rgba(0, 110, 220, 255).premultiply();
            assert_eq!(image.pixel(148, 78), Some(blue));
            let [r, g, b] = if light { INK } else { WHITE };
            let close = ColorU8::from_rgba(r, g, b, 255).premultiply();
            let x = image.width() - 96;
            assert_eq!(image.pixel(x, 112), Some(close));
            assert_eq!(image.pixel(x + 8, 120), Some(close));
            assert_ne!(image.pixel(x, 120), Some(close));
            assert_ne!(image, renderer.update_notice("1.10.3", accent, light));
            if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
                image
                    .save_png(std::path::Path::new(&path).join(format!("{file}.png")))
                    .unwrap();
            }
        }
    }

    #[test]
    fn letters_together_match_the_whole_name() {
        let mut renderer = Renderer::new();
        for (name, count) in [
            ("Studio", 6),
            ("Atelier Zoé", 10),
            ("Привет", 6),
            ("مكتب", 1),
            ("नमस्ते", 1),
        ] {
            let (letters, bounds) = renderer.letters(name, INK, NAME);
            assert_eq!(letters.len(), count, "{name}");
            let whole = renderer.text(name, 72., 104., INK, Weight::BOLD, NAME);
            assert_eq!(
                (bounds.width(), bounds.height()),
                (whole.width(), whole.height())
            );
            let mut joined = Pixmap::new(whole.width(), whole.height()).unwrap();
            for letter in letters {
                let (x, y) = (letter.x - bounds.x(), letter.y - bounds.y());
                let image = letter.image.as_ref();
                let paint = tiny_skia::PixmapPaint::default();
                joined.draw_pixmap(x, y, image, &paint, Transform::identity(), None);
            }
            let mut pairs = joined.pixels().iter().zip(whole.pixels());
            assert!(
                pairs.all(|(a, b)| a.alpha().saturating_add(1) >= b.alpha()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_wave_crosses_the_popup_behind_each_centered_name() {
        let mut renderer = Renderer::new();
        for (name, accent, light) in [
            ("Studio", SIGNAL, false),
            ("Mélodie", [98, 245, 202], true),
            ("WWWWWWWWWWWWWWWWWWWWWWWW", [186, 166, 255], false),
        ] {
            let popup = renderer.popup(name, accent, light, Effect::Hop, None);
            let image = popup.frame();
            let (width, middle) = (image.width(), image.height() / 2);
            // Without sound the wave rests on the center line, from one inset
            // to the other.
            let contrast = |x| {
                let [line, card] = [middle, middle + 24].map(|y| image.pixel(x, y).unwrap());
                line.green().abs_diff(card.green())
            };
            let ends = contrast(56).max(contrast(width - 1 - 56));
            for x in 80..300 {
                assert!(contrast(x).min(contrast(width - 1 - x)) > ends + 8, "{x}");
            }

            let name = renderer.text(name, 72., 104., INK, Weight::BOLD, NAME);
            let wings = 4 * (MARGIN + WING) as u32;
            assert!(width.abs_diff(name.width() + wings) <= 1);
        }
    }

    #[test]
    fn the_logo_has_the_parts_that_icons_replace() {
        for (light, svg) in [(false, MARK), (true, MARK_LIGHT)] {
            for part in [MARK_LETTER, MARK_SHINE, MARK_ACCENT] {
                assert!(svg.contains(part), "{part}");
            }
            let red = |accent| {
                let image = icon_bitmap(Direction::Local, 256, accent, light);
                let red = |p: &tiny_skia::PremultipliedColorU8| p.red() > 150 && p.green() < 60;
                image.pixels().iter().any(red)
            };
            assert!(red(SIGNAL) && !red([98, 245, 202]));
        }
    }

    #[test]
    fn small_icons_have_a_sharp_white_letter_between_waves() {
        for (light, letter, wave) in [
            (false, WHITE, mix(SIGNAL, WHITE, 0.15)),
            (true, INK, SIGNAL),
        ] {
            let [letter, wave] =
                [letter, wave].map(|[r, g, b]| ColorU8::from_rgba(r, g, b, 255).premultiply());
            for size in 16..MARK_MIN {
                let image = icon_bitmap(Direction::Local, size, SIGNAL, light);
                let column = |x: u32, color| {
                    (size / 4..size - size / 4)
                        .filter(|&y| image.pixel(x, y) == Some(color))
                        .count() as u32
                };
                // The stem covers two or more whole columns, half of the height.
                let stems = (0..size / 2).filter(|&x| column(x, letter) >= size * 2 / 5);
                assert!(stems.count() >= 2, "{size}px");
                let bars =
                    |range: std::ops::Range<u32>| range.filter(|&x| column(x, wave) > 0).count();
                let wings = [bars(1..size / 2), bars(size / 2..size - 1)];
                assert!(wings[0] >= 2 && wings[0] == wings[1], "{size}px {wings:?}");
            }
        }
    }

    #[test]
    fn the_tray_icon_matches_the_taskbar() {
        let mut status = crate::menu::tests::sample();
        for size in [16, 20, 24, 32, 48, 64] {
            let [dark, light] = [false, true].map(|light| {
                status.tray_light = light;
                let tile = tray_bitmap(Some(&status), size);
                tile.pixel(size / 2, size / 8).unwrap().green()
            });
            assert!(dark < 80 && light > 200, "{size}px: {dark} {light}");
        }
    }

    #[test]
    fn available_update_marks_only_the_top_right_of_the_tray_icon() {
        let mut status = crate::menu::tests::sample();
        let dot = ColorU8::from_rgba(0, 110, 220, 255).premultiply();
        for size in [16, 20, 24, 32, 48, 64] {
            for mode in 0..4 {
                status.sending = (mode == 1).then_some([1; 32]);
                status.receiving = (mode == 2).then(|| "Office".into());
                status.paused = mode == 3;
                status.update_status = None;
                let plain = tray_bitmap(Some(&status), size);
                status.update_status = Some(crate::UpdateStatus::Available);
                let marked = tray_bitmap(Some(&status), size);
                assert_eq!(marked.pixel(13 * size / 16, 2 * size / 16), Some(dot));
                for y in 0..size {
                    for x in 0..size {
                        if x < size / 2 || y >= size / 2 {
                            assert_eq!(marked.pixel(x, y), plain.pixel(x, y));
                        }
                    }
                }
                status.update_status = Some(crate::UpdateStatus::Installing);
                assert_eq!(tray_bitmap(Some(&status), size), plain);
            }
        }
    }

    #[test]
    fn tray_arrows_mirror_each_other_on_the_same_tile() {
        for size in [16, 20, 24, 28, 32, 40, 48, 64] {
            let [local, send, receive] =
                [Direction::Local, Direction::Sending, Direction::Receiving].map(|direction| {
                    let image = icon_bitmap(direction, size, [98, 245, 202], false);
                    assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0);
                    assert_eq!(image.pixel(size / 2, size / 2).unwrap().alpha(), 255);
                    image
                });
            assert!(local != send && local != receive && send != receive);
            // The head is the tallest part of an arrow.
            let head = |image: &Pixmap| {
                let white = |x| {
                    (0..size)
                        .filter(|&y| image.pixel(x, y).unwrap().red() > 240)
                        .count()
                };
                (0..size).max_by_key(|&x| white(x)).unwrap()
            };
            assert!(head(&send) >= size / 2, "{size}px");
            assert!(head(&receive) < size / 2, "{size}px");
        }
    }

    #[test]
    fn overlay_has_transparent_margins_and_adapts_to_name() {
        let mut renderer = Renderer::new();
        // Capture both themes in the middle of a sound.
        let popup = |renderer: &mut Renderer, name: &str, light: bool| {
            let mut wave = renderer.popup(name, SIGNAL, light, Effect::Hop, None);
            wave.draw(None, 1.);
            wave.draw(
                Some(Playhead {
                    clip: relay_keyboard::Vibe::Groove.clips()[0],
                    seconds: 0.22,
                }),
                0.,
            );
            wave.frame().clone()
        };
        let dark = popup(&mut renderer, "Studio", false);
        assert_eq!(dark.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(dark.pixel(144, 144).unwrap().alpha(), 255);
        let light = popup(&mut renderer, "Atelier de Montréal", true);
        assert!(light.width() > dark.width());
        // Sample the clear inset between the beveled edge and the waveform.
        assert!(light.pixel(65, 132).unwrap().red() > dark.pixel(65, 132).unwrap().red());
        assert!(dark.pixel(65, 84).unwrap().red() > dark.pixel(65, 180).unwrap().red());
        if let Some(path) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
            for direction in [Direction::Local, Direction::Sending, Direction::Receiving] {
                for size in [16, 20, 24, 28, 32, 40, 48, 64, 256] {
                    for (light, mode) in [(false, ""), (true, "light-")] {
                        let file = format!("{direction:?}-{mode}{size}.png");
                        icon_bitmap(direction, size, SIGNAL, light)
                            .save_png(std::path::Path::new(&path).join(file))
                            .unwrap();
                    }
                }
            }
            dark.save_png(std::path::Path::new(&path).join("dark.png"))
                .unwrap();
            light
                .save_png(std::path::Path::new(&path).join("light.png"))
                .unwrap();
        }
    }
}
