//! The menu bar tints this alpha mask: dark on a light bar, light on a dark one
//! and to match the selection. The bar follows the wallpaper of each display, so
//! the mode of the desktop or of Keywave cannot tell which one fits.
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSSize};
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::{Status, artwork::Direction};

const WIDTH: u32 = 42;
const HEIGHT: u32 = 36;

pub(crate) fn icon(status: Option<&Status>) -> tray_icon::Icon {
    let direction = status.map_or(Direction::Local, |s| s.icon().0);
    let image = bitmap(
        direction,
        status.is_some_and(|s| s.paused),
        status.is_some_and(Status::update_available),
    );
    // Black needs no conversion from premultiplied to straight RGBA.
    tray_icon::Icon::from_rgba_with_scale(image.take(), WIDTH, HEIGHT, 2.0)
        .expect("2× menu bar icon")
}

pub(crate) fn mark() -> Option<Retained<NSImage>> {
    template(&bitmap(Direction::Local, false, false))
}

pub(crate) fn template(bitmap: &Pixmap) -> Option<Retained<NSImage>> {
    let png = bitmap.encode_png().ok()?;
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png))?;
    image.setSize(NSSize::new(
        bitmap.width() as f64 / 2.,
        bitmap.height() as f64 / 2.,
    ));
    image.setTemplate(true);
    Some(image)
}

fn bitmap(direction: Direction, paused: bool, update_available: bool) -> Pixmap {
    let mut image = Pixmap::new(WIDTH, HEIGHT).unwrap();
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
    let mut transform = Transform::from_scale(2., 2.);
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
            transform = Transform::from_row(-2., 0., 0., 2., WIDTH as f32, 0.);
        }
    }
    let stroke = Stroke {
        width: 1.5,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let ink = Paint::default();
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
            image.fill_path(
                &dot,
                paint,
                FillRule::Winding,
                Transform::from_scale(2., 2.),
                None,
            );
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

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
