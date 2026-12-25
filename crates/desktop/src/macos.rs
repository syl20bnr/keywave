use std::{
    cell::{Cell, RefCell},
    ptr::{NonNull, copy_nonoverlapping, null_mut},
    rc::Rc,
};

use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBitmapImageRep,
    NSCalibratedRGBColorSpace, NSColor, NSColorSpace, NSEvent, NSEventModifierFlags, NSEventType,
    NSImage, NSImageView, NSPanel, NSPopUpMenuWindowLevel, NSScreen, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSTimer};
use tiny_skia::Pixmap;

use crate::TICK;

#[path = "macos/icon.rs"]
pub(crate) mod icon;
#[path = "macos/menu.rs"]
pub(crate) mod menu;

pub fn appearance(light: bool) {
    use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua};
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: the appearance names are immutable AppKit constants.
    let name = unsafe {
        if light {
            NSAppearanceNameAqua
        } else {
            NSAppearanceNameDarkAqua
        }
    };
    let appearance = NSAppearance::appearanceNamed(name);
    NSApplication::sharedApplication(mtm).setAppearance(appearance.as_deref());
}

pub fn run(step: impl FnMut() -> Result<bool, String> + 'static) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("Keywave must start on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let result = Rc::new(RefCell::new(Ok(())));
    let callback = {
        let app = app.clone();
        let result = result.clone();
        let step = RefCell::new(step);
        RcBlock::new(move |_: NonNull<NSTimer>| {
            // AppKit can run a nested loop while tracking a menu.
            let Ok(mut step) = step.try_borrow_mut() else {
                return;
            };
            match step() {
                Ok(true) => return,
                Ok(false) => (),
                Err(e) => *result.borrow_mut() = Err(e),
            }
            app.stop(None);
            // stop: takes effect when the next event has been processed.
            if let Some(event) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::ApplicationDefined, NSPoint::default(), NSEventModifierFlags::empty(),
                0.0, 0, None, 0, 0, 0,
            ) {
                app.postEvent_atStart(&event, true);
            }
        })
    };
    autoreleasepool(|_| {
        // SAFETY: both the timer and block are confined to the main run loop.
        let timer = unsafe {
            let timer =
                NSTimer::timerWithTimeInterval_repeats_block(TICK.as_secs_f64(), true, &callback);
            NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
            timer
        };
        app.run();
        timer.invalidate();
    });
    result.replace(Ok(()))
}

define_class!(
    // SAFETY: this view stays on AppKit's main thread. The method signatures
    // match NSView and NSResponder, and the click flag belongs to the view.
    #[unsafe(super(NSImageView))]
    #[name = "KeywaveUpdateNoticeView"]
    #[ivars = Cell<bool>]
    struct UpdateNoticeView;

    impl UpdateNoticeView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(needsPanelToBecomeKey))]
        fn needs_panel_to_become_key(&self) -> bool {
            false
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.ivars().set(true);
        }
    }
);

/// Wrap 2× pixels in an image of a size in percent, without encoding them, for
/// use on every frame.
fn image(pixels: &Pixmap, percent: u32) -> Result<Retained<NSImage>, String> {
    let (width, height) = (pixels.width() as isize, pixels.height() as isize);
    // SAFETY: with no planes, AppKit allocates the buffer. The layout matches
    // Pixmap, which holds tightly packed and premultiplied 8-bit RGBA.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), null_mut(), width, height,
            8, 4, true, false, NSCalibratedRGBColorSpace, width * 4, 32,
        )
    }
    .ok_or("Unable to create Keywave bitmap")?;
    let data = bitmap.bitmapData();
    if data.is_null() {
        return Err("Unable to fill Keywave bitmap".into());
    }
    // SAFETY: the buffer holds `height` rows of `width * 4` bytes.
    unsafe { copy_nonoverlapping(pixels.data().as_ptr(), data, pixels.data().len()) };
    let bitmap = bitmap
        .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
        .ok_or("Unable to tag Keywave bitmap")?;
    // The images have two pixels per point.
    let scale = f64::from(percent) / 200.0;
    let size = NSSize::new(width as f64 * scale, height as f64 * scale);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    image.addRepresentation(&bitmap);
    Ok(image)
}

pub struct Overlay {
    panels: Vec<Retained<NSPanel>>,
    views: Vec<Retained<NSImageView>>,
    notice: Option<Retained<UpdateNoticeView>>,
    percent: u32,
    alpha: u8,
}

impl Overlay {
    /// Show an image in the middle of every screen, at a size in percent.
    pub fn show(pixels: Pixmap, percent: u32) -> Result<Self, String> {
        Self::place(pixels, percent, None, false)
    }

    pub fn notification(pixels: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(pixels, 100, Some(icon), false)
    }

    pub fn update_notice(pixels: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(pixels, 100, Some(icon), true)
    }

    pub fn dismissed(&self) -> bool {
        self.notice.as_ref().is_some_and(|view| view.ivars().get())
    }

    fn place(
        pixels: Pixmap,
        percent: u32,
        icon: Option<&tray_icon::TrayIcon>,
        dismissible: bool,
    ) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("Keywave needs the main thread")?;
        let image = image(&pixels, percent)?;
        let size = image.size();

        let origins = if let Some(icon) = icon {
            // Use AppKit points throughout, including on mixed-scale displays.
            let window = icon
                .ns_status_item()
                .and_then(|item| item.button(mtm))
                .and_then(|button| button.window());
            let screen = window
                .as_ref()
                .and_then(|w| w.screen())
                .or_else(|| NSScreen::mainScreen(mtm))
                .ok_or("No screen for Keywave notification")?;
            let frame = screen.visibleFrame();
            let right = frame.origin.x + frame.size.width - size.width;
            let x = window.map_or(right, |w| {
                let button = w.frame();
                button.origin.x + (button.size.width - size.width) / 2.0
            });
            vec![NSPoint::new(
                x.min(right).max(frame.origin.x),
                frame.origin.y + frame.size.height - size.height,
            )]
        } else {
            NSScreen::screens(mtm)
                .iter()
                .map(|screen| {
                    let frame = screen.frame();
                    NSPoint::new(
                        frame.origin.x + (frame.size.width - size.width) / 2.0,
                        frame.origin.y + (frame.size.height - size.height) / 2.0,
                    )
                })
                .collect()
        };
        let mut panels = Vec::new();
        let mut views = Vec::new();
        let mut notice = None;
        for origin in origins {
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                NSRect::new(origin, size),
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setHasShadow(false);
            panel.setOpaque(false);
            panel.setHidesOnDeactivate(false);
            panel.setIgnoresMouseEvents(!dismissible);
            panel.setLevel(NSPopUpMenuWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            let frame = NSRect::new(NSPoint::default(), size);
            let view = if dismissible {
                panel.setBecomesKeyOnlyIfNeeded(true);
                let allocated = UpdateNoticeView::alloc(mtm).set_ivars(Cell::new(false));
                // SAFETY: call NSImageView's designated initializer on the
                // allocated subclass after setting its click flag.
                let view: Retained<UpdateNoticeView> =
                    unsafe { msg_send![super(allocated), initWithFrame: frame] };
                notice = Some(view.clone());
                view.into_super()
            } else {
                NSImageView::initWithFrame(NSImageView::alloc(mtm), frame)
            };
            view.setImage(Some(&image));
            panel.setContentView(Some(&view));
            panel.setAlphaValue(0.0);
            panel.orderFrontRegardless();
            panels.push(panel);
            views.push(view);
        }
        Ok(Self {
            panels,
            views,
            notice,
            percent,
            alpha: 0,
        })
    }

    /// Replace the artwork with a frame of the same size.
    pub fn draw(&mut self, pixels: &Pixmap) -> Result<(), String> {
        autoreleasepool(|_| {
            let image = image(pixels, self.percent)?;
            for view in &self.views {
                view.setImage(Some(&image));
            }
            Ok(())
        })
    }

    pub fn update(&mut self, alpha: u8) -> Result<(), String> {
        if alpha != self.alpha {
            for panel in &self.panels {
                panel.setAlphaValue(alpha as f64 / 255.0);
            }
            self.alpha = alpha;
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        for panel in &self.panels {
            panel.orderOut(None);
        }
    }
}
