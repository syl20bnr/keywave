//! One tray mark. AppKit tints its template, other trays get a square
//! with the same strokes painted for the taskbar background.
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::artwork::Direction;

pub(crate) const WIDTH: u32 = 42;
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
    // The K of the logo between two bars of its wave on either side. An
    // arrow or the pause badge takes the place of what it covers. Strokes are
    // 1.5 points wide with as much space between them, like the symbols of
    // macOS. Centers on odd quarters of a point put their edges on pixels.
    const MIDDLE: f32 = 8.75;
    let letter = |x: f32| {
        let (top, bottom) = (MIDDLE - 5., MIDDLE + 5.);
        [
            vec![(x, top), (x, bottom)],
            vec![(x + 5.5, top), (x + 0.75, MIDDLE), (x + 5.5, bottom)],
        ]
    };
    let scale = width as f32 / (WIDTH as f32 / 2.);
    let top = (height as f32 - scale * (HEIGHT as f32 / 2.)) / 2.;
    let upright = Transform::from_row(scale, 0., 0., scale, 0., top);
    let mut transform = upright;
    if paused {
        letter(2.75).iter().for_each(|points| line(points));
    } else if direction == Direction::Local {
        letter(7.75).iter().for_each(|points| line(points));
        for (x, half) in [(1.75, 1.), (4.75, 3.), (16.25, 3.), (19.25, 1.)] {
            line(&[(x, MIDDLE - half), (x, MIDDLE + half)]);
        }
    } else {
        for (x, half) in [(1.75, 1.), (4.75, 2.), (7.75, 3.)] {
            line(&[(x, MIDDLE - half), (x, MIDDLE + half)]);
        }
        line(&[(10.75, MIDDLE), (19.25, MIDDLE)]);
        line(&[(15.25, MIDDLE - 4.), (19.25, MIDDLE), (15.25, MIDDLE + 4.)]);
        if direction == Direction::Receiving {
            transform = Transform::from_row(-scale, 0., 0., scale, width as f32, top);
        }
    }
    let stroke = Stroke {
        width: 1.5,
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
        let badge = PathBuilder::from_circle(15.25, 11.75, 4.75).unwrap();
        image.fill_path(&badge, &ink, FillRule::Winding, transform, None);
        let mut bars = PathBuilder::new();
        for x in [13.75, 16.75] {
            bars.move_to(x, 10.25);
            bars.line_to(x, 13.25);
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
