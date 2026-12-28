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
    // AppKit has a wide 21 × 18 point slot. In a square tray the old
    // 11.5-point letter only used half the available height. Draw taller
    // stems there while keeping the badges circular and the stroke uniform.
    let square = width == height;
    let middle = if square { 10.5 } else { 8.75 };
    let half_letter = if square { 8. } else { 5. };
    let letter = |x: f32| {
        let (top, bottom) = (middle - half_letter, middle + half_letter);
        let right = x + 5.5;
        [
            vec![(x, top), (x, bottom)],
            vec![(right, top), (x + 0.75, middle), (right, bottom)],
            // A short wave inside the open side of the K.
            vec![(right, middle - 1.), (right, middle + 1.)],
        ]
    };
    let scale = width as f32 / (WIDTH as f32 / 2.);
    let upright = Transform::from_scale(scale, scale);
    let mut transform = upright;
    if paused {
        letter(2.75).iter().for_each(|points| line(points));
    } else if direction == Direction::Local {
        letter(7.75).iter().for_each(|points| line(points));
        let bars = if square {
            [(1.125, 2.25), (4.375, 5.25), (16.625, 5.25), (19.875, 2.25)]
        } else {
            [(1.75, 1.), (4.75, 3.), (16.25, 3.), (19.25, 1.)]
        };
        for (x, half) in bars {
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
    let stroke = Stroke {
        width: if square { 2. } else { 1.5 },
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut ink = Paint::default();
    if !black {
        ink.set_color(tiny_skia::Color::WHITE);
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
    fn the_square_mark_fills_the_tray_and_keeps_the_inner_bar_separate() {
        let image = square(None, 84);
        let alpha = |x, y| image.pixel(x, y).unwrap().alpha();
        for y in [10, 42, 74] {
            assert_eq!(alpha(31, y), 255);
        }
        assert_eq!(alpha(53, 42), 255);
        for x in [43, 60] {
            assert_eq!(alpha(x, 42), 0);
        }
        assert_eq!(alpha(53, 26), 0);
        let mac = bitmap(Local, false, false);
        assert_eq!(mac.pixel(26, 17).unwrap().alpha(), 255);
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
            assert_eq!(
                image.pixel(35, 7).unwrap().alpha(),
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
