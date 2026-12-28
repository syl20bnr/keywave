//! One tray mark. AppKit tints its template, other trays get a square
//! with the same strokes painted for the taskbar background.
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::artwork::Direction;

pub(crate) const WIDTH: u32 = 42;
#[cfg(any(target_os = "macos", test))]
pub(crate) const HEIGHT: u32 = 36;

#[cfg(any(target_os = "macos", test))]
pub(crate) fn bitmap(direction: Direction, paused: bool, update_available: bool) -> Pixmap {
    draw(direction, paused, update_available, WIDTH, HEIGHT, true)
}

#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn square(status: Option<&crate::Status>, size: u32) -> Pixmap {
    draw(
        status.map_or(Direction::Local, |s| s.icon().0),
        status.is_some_and(|s| s.paused),
        status.is_some_and(crate::Status::update_available),
        size,
        size,
        status.is_some_and(|s| s.tray_light),
    )
}

fn draw(
    direction: Direction,
    paused: bool,
    update_available: bool,
    width: u32,
    height: u32,
    black: bool,
) -> Pixmap {
    let mut image = Pixmap::new(width, height).unwrap();
    let mut path = PathBuilder::new();
    let mut line = |points: &[(f32, f32)]| {
        path.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            path.line_to(x, y);
        }
    };
    // The same letter fits the 21 × 18 point AppKit template and the
    // square tray. Give it a heavier stroke than the surrounding waves
    // so it stays legible when a tray scales the whole mark to 12 pixels.
    let square = width == height;
    let middle = if square { 10.5 } else { 9. };
    let scale = width as f32 / (WIDTH as f32 / 2.);
    let upright = Transform::from_scale(scale, scale);
    let mut transform = upright;
    let show_letter = paused || direction == Direction::Local;
    let stroke = Stroke {
        width: if square && !show_letter { 2. } else { 1.5 },
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut ink = Paint::default();
    if !black {
        ink.set_color(tiny_skia::Color::WHITE);
    }
    if show_letter {
        // Omarchy fits the entire square into its 12 px slot, including
        // padding. Let the round caps reach both edges. AppKit's wider
        // template keeps its one-pixel margin at 2×.
        let half_letter = if square { 9. } else { 7. };
        let x = if paused { 2. } else { 6.75 };
        let right = x + 7.5;
        let (top, bottom) = (middle - half_letter, middle + half_letter);
        let mut letter = PathBuilder::new();
        letter.move_to(x, top);
        letter.line_to(x, bottom);
        letter.move_to(right, top);
        letter.line_to(x + 0.75, middle);
        letter.line_to(right, bottom);
        let bold = Stroke {
            width: 3.,
            ..stroke.clone()
        };
        image.stroke_path(&letter.finish().unwrap(), &ink, &bold, upright, None);

        let inset = (bold.width - stroke.width) / 2.;
        if paused {
            // Make room for the pause badge.
            let inner = right - inset;
            line(&[(inner, middle - 1.), (inner, middle + 1.)]);
        } else {
            // Step two bars into the K. Grow the bars with the letter
            // while keeping their caps round and the gaps one point wide.
            let step = stroke.width + 1.;
            let left = x - inset;
            let inner = right + inset;
            for (x, half) in [
                (left - 2. * step, 2.),
                (left - step, 4.5),
                (inner - step, 0.875),
                (inner, 3.25),
                (inner + step, 4.5),
                (inner + 2. * step, 2.),
            ] {
                let half = half * (half_letter / 7.);
                line(&[(x, middle - half), (x, middle + half)]);
            }
        }
    } else {
        let bars = if square {
            [(1.125, 2.25), (4.375, 4.25), (7.75, 6.25)]
        } else {
            [(1.75, 1.), (4.75, 2.), (7.75, 3.)]
        };
        for (x, half) in bars {
            line(&[(x, middle - half), (x, middle + half)]);
        }
        let (tip, half) = if square { (19.875, 6.25) } else { (19.25, 4.) };
        line(&[(10.75, middle), (tip, middle)]);
        line(&[
            (15.25, middle - half),
            (tip, middle),
            (15.25, middle + half),
        ]);
        if direction == Direction::Receiving {
            transform = Transform::from_row(-scale, 0., 0., scale, width as f32, 0.);
        }
    }
    let clear = Paint {
        blend_mode: BlendMode::Clear,
        ..Paint::default()
    };
    image.stroke_path(&path.finish().unwrap(), &ink, &stroke, transform, None);
    if paused {
        // Knock out the pause bars so the badge works on any wallpaper.
        let y = middle + 3.;
        let badge = PathBuilder::from_circle(15.25, y, 4.75).unwrap();
        image.fill_path(&badge, &ink, FillRule::Winding, transform, None);
        let mut bars = PathBuilder::new();
        for x in [13.75, 16.75] {
            bars.move_to(x, y - 1.5);
            bars.line_to(x, y + 1.5);
        }
        image.stroke_path(&bars.finish().unwrap(), &clear, &stroke, transform, None);
    }
    if update_available {
        // Leave a transparent halo so the system can tint the whole template.
        // The dot stays at the top right even when the arrow is mirrored.
        for (radius, paint) in [(3.25, &clear), (2.25, &ink)] {
            let dot = PathBuilder::from_circle(18.25, 2.75, radius).unwrap();
            image.fill_path(&dot, paint, FillRule::Winding, upright, None);
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    #[test]
    fn the_letter_is_bolder_than_the_waves_and_keeps_the_inner_bar_separate() {
        let image = square(None, 84);
        let alpha = |x, y| image.pixel(x, y).unwrap().alpha();
        for y in [6, 77] {
            assert_eq!(alpha(28, y), 255);
            assert_eq!(alpha(56, y), 255);
        }
        assert_eq!(alpha(44, 42), 0);
        assert_eq!(alpha(50, 42), 255);
        assert_eq!(alpha(60, 30), 255);
        let weight =
            |range: std::ops::Range<u32>| range.map(|x| u32::from(alpha(x, 34))).sum::<u32>();
        assert!(weight(21..34) * 2 > weight(10..21) * 3);
        assert_eq!(alpha(50, 29), 0);
    }

    #[test]
    fn vertical_bars_have_equal_clear_space_on_both_sides_of_the_letter() {
        let image = square(None, 84);
        // At four pixels per point every gap is four transparent pixels.
        for x in [7, 17, 53, 63, 73] {
            assert_eq!(image.pixel(x - 1, 42).unwrap().alpha(), 255);
            for gap in x..x + 4 {
                assert_eq!(image.pixel(gap, 42).unwrap().alpha(), 0);
            }
            assert_eq!(image.pixel(x + 4, 42).unwrap().alpha(), 255);
        }
    }

    #[test]
    fn the_mark_fills_the_omarchy_slot_and_keeps_the_mac_template_margin() {
        let tray = square(None, 12);
        for edge in [0, 11] {
            assert!((0..12).any(|x| tray.pixel(x, edge).unwrap().alpha() > 100));
            assert!((0..12).any(|y| tray.pixel(edge, y).unwrap().alpha() > 100));
        }
        let mac = bitmap(Local, false, false);
        for y in [1, HEIGHT - 2] {
            assert!((0..WIDTH).any(|x| mac.pixel(x, y).unwrap().alpha() > 0));
        }
    }

    #[test]
    fn square_masks_follow_the_tray_contrast_at_every_size() {
        let mut status = crate::menu::tests::sample();
        for size in [16, 20, 32, 64] {
            for light in [true, false] {
                status.tray_light = light;
                let image = square(Some(&status), size);
                assert!(image.pixels().iter().any(|p| p.alpha() > 100));
                for p in image.pixels() {
                    let value = if light { 0 } else { p.alpha() };
                    assert_eq!([p.red(), p.green(), p.blue()], [value; 3]);
                }
            }
        }
    }

    #[test]
    fn all_states_are_distinct_black_masks_with_transparent_margins() {
        if let Some(dir) = std::env::var_os("KEYWAVE_PREVIEW_DIR") {
            square(None, 64)
                .save_png(std::path::Path::new(&dir).join("tray-local.png"))
                .unwrap();
            for (name, direction, paused, update) in [
                ("local", Local, false, false),
                ("sending", Sending, false, false),
                ("receiving", Receiving, false, true),
                ("paused", Local, true, false),
            ] {
                let file = std::path::Path::new(&dir).join(format!("menu-bar-{name}.png"));
                bitmap(direction, paused, update).save_png(file).unwrap();
            }
        }
        let images = [
            bitmap(Local, false, false),
            bitmap(Sending, false, false),
            bitmap(Receiving, false, false),
            bitmap(Local, true, false),
            bitmap(Local, false, true),
            bitmap(Sending, false, true),
            bitmap(Receiving, false, true),
            bitmap(Local, true, true),
        ];
        for (i, image) in images.iter().enumerate() {
            assert!(!images[..i].contains(image));
            // Sample the center of the update dot, clear of the taller wave.
            assert_eq!(
                image.pixel(36, 5).unwrap().alpha(),
                if i >= 4 { 255 } else { 0 }
            );
            let pixels = image.pixels();
            assert!(pixels.iter().any(|p| p.alpha() == 255));
            assert!(
                pixels
                    .iter()
                    .all(|p| [p.red(), p.green(), p.blue()] == [0; 3])
            );
            for y in [0, HEIGHT - 1] {
                assert!((0..WIDTH).all(|x| image.pixel(x, y).unwrap().alpha() == 0));
            }
        }
    }
}
