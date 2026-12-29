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

/// The 46 × 58 outline from brand/mark.svg, scaled uniformly to half
/// the tray width. Coordinates are relative to the left edge at mid-height.
fn logo_k(left: f32, middle: f32) -> tiny_skia::Path {
    let unit = 10.5 / 46.;
    let mut k = PathBuilder::new();
    k.move_to(left, middle - 29. * unit);
    for (x, y) in [
        (14., -29.),
        (14., -7.),
        (29., -29.),
        (46., -29.),
        (26., 0.),
        (46., 29.),
        (29., 29.),
        (14., 7.),
        (14., 29.),
        (0., 29.),
    ] {
        k.line_to(left + x * unit, middle + y * unit);
    }
    k.close();
    k.finish().unwrap()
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
    // Center the same mark in the 21 × 18 point AppKit template and square tray.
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
        let left = if paused { 0.5 } else { 5.25 };
        let letter = logo_k(left, middle);
        image.fill_path(&letter, &ink, FillRule::Winding, upright, None);

        // Keep one short bar between the arms of the K. When paused,
        // shift the letter left and make room for the badge on the right.
        let bars: &[(f32, f32)] = if paused {
            &[(9.35, 0.9)]
        } else {
            &[(1., 2.), (20., 2.), (3.5, 4.5), (17.5, 4.5), (15., 1.65)]
        };
        for &(x, half) in bars {
            line(&[(x, middle - half), (x, middle + half)]);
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
        let (center, y) = (15.75, middle + 2.5);
        let badge = PathBuilder::from_circle(center, y, 4.75).unwrap();
        image.fill_path(&badge, &ink, FillRule::Winding, transform, None);
        let mut bars = PathBuilder::new();
        for x in [center - 1.5, center + 1.5] {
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
        // Both ends of the stem and arms are flat like the logo.
        for y in [16, 67] {
            assert!((21..33).all(|x| alpha(x, y) == 255));
            assert_eq!(alpha(40, y), 0);
            assert!((48..62).all(|x| alpha(x, y) == 255));
        }
        assert_eq!(alpha(50, 42), 0);
        assert_eq!(alpha(60, 42), 255);
        assert_eq!(alpha(60, 30), 0);
        let weight =
            |range: std::ops::Range<u32>| range.map(|x| u32::from(alpha(x, 34))).sum::<u32>();
        assert!(weight(21..34) * 2 > weight(10..21) * 3);
    }

    #[test]
    fn vertical_bars_have_equal_clear_space_on_both_sides_of_the_letter() {
        let image = square(None, 84);
        // At four pixels per point every gap is four transparent pixels.
        for x in [7, 17, 63, 73] {
            assert_eq!(image.pixel(x - 1, 42).unwrap().alpha(), 255);
            for gap in x..x + 4 {
                assert_eq!(image.pixel(gap, 42).unwrap().alpha(), 0);
            }
            assert_eq!(image.pixel(x + 4, 42).unwrap().alpha(), 255);
        }
    }

    #[test]
    fn the_waves_span_the_tray_and_the_shorter_k_is_centered() {
        for (image, margin) in [(square(None, 12), 2), (bitmap(Local, false, false), 4)] {
            let (w, h) = (image.width(), image.height());
            for x in [0, w - 1] {
                assert!(image.pixel(x, h / 2).unwrap().alpha() > 100);
            }
            let rows = margin..h - margin;
            for y in 0..h {
                let visible = (0..w).any(|x| image.pixel(x, y).unwrap().alpha() > 0);
                assert_eq!(visible, rows.contains(&y), "{w}×{h} row {y}");
            }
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
