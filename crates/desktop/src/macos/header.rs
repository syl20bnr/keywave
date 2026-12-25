//! A two-line status view. AppKit can grow the menu for longer translations,
//! device names or larger menu fonts, so let the detail and trailing status move.
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSAutoresizingMaskOptions as Resize, NSBox, NSBoxType, NSColor, NSFont, NSImageView,
    NSLineBreakMode, NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::{Status, artwork::on_accent, connected_count, platform::icon, tr};

fn rgb([r, g, b]: [u8; 3]) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        r as f64 / 255.,
        g as f64 / 255.,
        b as f64 / 255.,
        1.,
    )
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn rounded(view: &NSView, frame: NSRect, radius: f64, color: &NSColor) -> Retained<NSBox> {
    let shape = NSBox::initWithFrame(NSBox::alloc(MainThreadMarker::from(view)), frame);
    shape.setBoxType(NSBoxType::Custom);
    shape.setTitlePosition(NSTitlePosition::NoTitle);
    shape.setBorderWidth(0.);
    shape.setCornerRadius(radius);
    shape.setFillColor(color);
    view.addSubview(&shape);
    shape
}

fn details(s: &Status) -> (&'static str, String) {
    if s.setup {
        ("Setup", tr("Set up this Mac to share input").into())
    } else if s.input_blocked {
        ("Paused", tr("Allow input sharing").into())
    } else if s.paused {
        ("Paused", format!("{} · {}", tr("This Mac"), s.local))
    } else if let Some(name) = &s.receiving {
        ("Active", format!("{} {name}", tr("Receiving from")))
    } else if s.sending.is_some() {
        ("Active", format!("{} {}", tr("Sending to"), s.target))
    } else {
        let mode = if s.open_discovery {
            "Open discovery"
        } else {
            "Private discovery"
        };
        (
            "Ready",
            format!("{} · {}", connected_count(s.connected()), tr(mode)),
        )
    }
}

pub(super) fn view(s: &Status, mtm: MainThreadMarker) -> Retained<NSView> {
    let (state, detail) = details(s);
    let width = 276.;
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0., 0., width, 50.));
    view.setAutoresizingMask(Resize::ViewWidthSizable);
    rounded(&view, rect(16., 8., 34., 34.), 9., &rgb(s.accent));
    let mark = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(22.5, 16., 21., 18.));
    mark.setImage(icon::mark().as_deref());
    mark.setContentTintColor(Some(&rgb(on_accent(s.accent))));
    view.addSubview(&mark);

    let title = NSTextField::labelWithString(&NSString::from_str("Keywave"), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(14.)));
    title.setFrame(rect(58., 25., 100., 18.));
    view.addSubview(&title);

    let caption = NSTextField::labelWithString(&NSString::from_str(&detail), mtm);
    caption.setFont(Some(&NSFont::systemFontOfSize(12.)));
    caption.setTextColor(Some(&NSColor::secondaryLabelColor()));
    caption.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    caption.setFrame(rect(58., 7., width - 72., 16.));
    caption.setAutoresizingMask(Resize::ViewWidthSizable);
    caption.setToolTip(Some(&NSString::from_str(&detail)));
    view.addSubview(&caption);

    let status = NSTextField::labelWithString(&NSString::from_str(tr(state)), mtm);
    status.setFont(Some(&NSFont::systemFontOfSize(12.)));
    status.sizeToFit();
    let x = width - 14. - status.frame().size.width;
    status.setFrameOrigin(NSPoint::new(x, 26.));
    status.setAutoresizingMask(Resize::ViewMinXMargin);
    view.addSubview(&status);
    let color = if s.paused {
        NSColor::systemOrangeColor()
    } else {
        NSColor::systemGreenColor()
    };
    rounded(&view, rect(x - 11., 30., 7., 7.), 3.5, &color)
        .setAutoresizingMask(Resize::ViewMinXMargin);
    view
}
