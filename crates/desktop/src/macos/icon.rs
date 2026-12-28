//! The menu bar tints this alpha mask: dark on a light bar, light on a dark one
//! and to match the selection. The bar follows the wallpaper of each display, so
//! the mode of the desktop or of Keywave cannot tell which one fits.
use crate::{
    Status,
    artwork::Direction,
    monochrome::{HEIGHT, WIDTH, bitmap},
};
use objc2::{AnyThread, rc::Retained};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSSize};
use tiny_skia::Pixmap;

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
