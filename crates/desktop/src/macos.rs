use crate::artwork::NoticeHit;
use std::{
    cell::{Cell, RefCell},
    ptr::{NonNull, null_mut},
    rc::Rc,
    slice,
};

use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEvent,
    NSEventModifierFlags, NSEventType, NSPanel, NSPopUpMenuWindowLevel, NSScreen, NSView, NSWindow,
    NSWindowButton, NSWindowCollectionBehavior, NSWindowDidMoveNotification, NSWindowStyleMask,
};
use objc2_foundation::{
    NSDictionary, NSNotification, NSNotificationCenter, NSNumber, NSOperationQueue, NSPoint,
    NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSTimer, ns_string,
};
use objc2_io_surface::{
    IOSurface, IOSurfaceLockOptions, IOSurfacePropertyKeyBytesPerElement,
    IOSurfacePropertyKeyHeight, IOSurfacePropertyKeyPixelFormat, IOSurfacePropertyKeyWidth,
};
use objc2_quartz_core::{CALayer, CATransaction};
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

thread_local! {
    static TRAY_TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
}

/// A completed popup frame should not wait for the next 16 ms housekeeping tick.
pub fn wake_tray() -> impl Fn() + Send + 'static {
    || {
        autoreleasepool(|_| {
            let wake = RcBlock::new(|| {
                if let Some(timer) = TRAY_TIMER.with_borrow(Clone::clone) {
                    timer.fire();
                }
            });
            // SAFETY: the queue copies the capture-free block and runs it on main.
            unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&wake) };
        })
    }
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
        TRAY_TIMER.set(Some(timer.clone()));
        app.run();
        TRAY_TIMER.take();
        timer.invalidate();
    });
    result.replace(Ok(()))
}

define_class!(
    // SAFETY: this view stays on AppKit's main thread. The method signatures
    // match NSView and NSResponder, and the click flag belongs to the view.
    #[unsafe(super(NSView))]
    #[name = "KeywaveClickableNoticeView"]
    #[ivars = Cell<Option<NoticeHit>>]
    struct ClickableNoticeView;

    impl ClickableNoticeView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(needsPanelToBecomeKey))]
        fn needs_panel_to_become_key(&self) -> bool {
            false
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = event.locationInWindow();
            let size = self.bounds().size;
            self.ivars().set(Some(NoticeHit::at(size.width as f32, point.x as f32,
                (size.height - point.y) as f32)));
        }
    }
);

/// The popup supplies padded BGRA rows straight from Metal. Other overlays
/// supply tightly packed RGBA rows from tiny-skia.
pub(crate) trait Pixels {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn data(&self) -> &[u8];
    fn stride(&self) -> usize;
    const BGRA: bool;
}

impl Pixels for Pixmap {
    fn width(&self) -> u32 {
        self.width()
    }
    fn height(&self) -> u32 {
        self.height()
    }
    fn data(&self) -> &[u8] {
        self.data()
    }
    fn stride(&self) -> usize {
        self.width() as usize * 4
    }
    const BGRA: bool = false;
}

/// Frames that the window server and the graphics card read from memory that
/// they share with Keywave. An image instead would cost a copy and a color
/// conversion on the processor for each frame. One frame can be on screen and
/// another on its way, which leaves one to draw on.
struct Frames([Retained<IOSurface>; 3]);

impl Frames {
    fn new(pixels: &impl Pixels) -> Result<Self, String> {
        let [width, height] = [pixels.width(), pixels.height()].map(|side| side as i32);
        let number = |value: i32| -> Retained<AnyObject> { NSNumber::new_i32(value).into() };
        // SAFETY: the keys are immutable constants of IOSurface.
        let keys = unsafe {
            [
                IOSurfacePropertyKeyWidth,
                IOSurfacePropertyKeyHeight,
                IOSurfacePropertyKeyBytesPerElement,
                IOSurfacePropertyKeyPixelFormat,
            ]
        };
        let format = i32::from_be_bytes(*b"BGRA");
        let values = [number(width), number(height), number(4), number(format)];
        let properties = NSDictionary::from_retained_objects(&keys, &values);
        let surface = || {
            let surface = IOSurface::initWithProperties(IOSurface::alloc(), &properties)
                .ok_or("Unable to create Keywave frames")?;
            // SAFETY: a color space can be given by its name.
            unsafe {
                surface.setAttachment_forKey(
                    ns_string!("kCGColorSpaceSRGB"),
                    ns_string!("IOSurfaceColorSpace"),
                );
            }
            Ok::<_, String>(surface)
        };
        Ok(Self([surface()?, surface()?, surface()?]))
    }

    /// None while the system still reads all of them.
    fn write<P: Pixels>(&self, pixels: &P) -> Option<&IOSurface> {
        let surface = self.0.iter().find(|surface| !surface.isInUse())?;
        let row = pixels.width() as usize * 4;
        let stride = surface.bytesPerRow() as usize;
        if row > stride || pixels.height() as usize > surface.height() as usize {
            return None;
        }
        // SAFETY: the surface is as large as the pixels, and nothing else uses
        // its memory between the lock and the unlock.
        unsafe {
            if surface.lockWithOptions_seed(IOSurfaceLockOptions::empty(), null_mut()) != 0 {
                return None;
            }
            let base = surface.baseAddress().cast::<u8>().as_ptr();
            for (y, from) in pixels
                .data()
                .chunks_exact(pixels.stride())
                .take(pixels.height() as usize)
                .enumerate()
            {
                let to = slice::from_raw_parts_mut(base.add(y * stride), row);
                if P::BGRA {
                    to.copy_from_slice(&from[..row]);
                    continue;
                }
                let pixels = to.as_chunks_mut::<4>().0.iter_mut();
                for (to, &[r, g, b, a]) in pixels.zip(from.as_chunks::<4>().0) {
                    *to = [b, g, r, a];
                }
            }
            surface.unlockWithOptions_seed(IOSurfaceLockOptions::empty(), null_mut());
        }
        Some(surface)
    }

    fn show(&self, pixels: &impl Pixels, layers: &[Retained<CALayer>]) {
        let Some(surface) = self.write(pixels) else {
            return;
        };
        CATransaction::begin();
        // Frames replace each other at once.
        CATransaction::setDisableActions(true);
        for layer in layers {
            // SAFETY: a layer can show a surface.
            unsafe { layer.setContents(Some(surface)) };
        }
        CATransaction::commit();
    }
}

/// The least width and the least height of all screens in points, and pixels per
/// point of the sharpest one.
pub fn screens() -> ([f32; 2], f32) {
    let screens = MainThreadMarker::new().map(NSScreen::screens);
    let screens = || screens.iter().flat_map(|screens| screens.iter());
    let sizes = screens().map(|screen| screen.frame().size);
    let sizes = sizes.map(|size| [size.width as f32, size.height as f32]);
    let scales = screens().map(|screen| screen.backingScaleFactor() as f32);
    (
        sizes
            .reduce(|[w, h], [width, height]| [w.min(width), h.min(height)])
            .unwrap_or([1280., 720.]),
        scales.fold(1., f32::max),
    )
}

/// The screen with the Keywave icon that was just clicked. Each screen can have
/// its own menu bar, and the pointer is still on the one that was used.
fn icon_screen(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    let screens = NSScreen::screens(mtm);
    let pointer = NSEvent::mouseLocation();
    let used = screens.iter().find(|s| holds(s.frame(), pointer));
    used.or_else(|| screens.firstObject())
}

/// The top row of a screen, where the menu bar is, has its highest coordinate.
fn holds(screen: NSRect, point: NSPoint) -> bool {
    let (x, y) = (point.x - screen.origin.x, point.y - screen.origin.y);
    (0. ..screen.size.width).contains(&x) && y > 0. && y <= screen.size.height
}

/// Windows that open without a position are first moved to the middle of the
/// screen with the keyboard focus. They are still hidden then, so moving them
/// again at that moment is never seen.
pub fn center_next_window(fixed_width: bool) {
    let waiting = Cell::new(true);
    let moved = RcBlock::new(move |notice: NonNull<NSNotification>| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        // SAFETY: AppKit passes a valid notification for the call.
        let object = unsafe { notice.as_ref() }.object();
        let window = object.and_then(|object| object.downcast::<NSWindow>().ok());
        // Moving the window calls this again.
        if let (Some(window), Some(screen)) = (window, icon_screen(mtm))
            && !window.isVisible()
            && waiting.replace(false)
        {
            // Ueye soon draws into the title bar. The window then loses that
            // height at its bottom.
            let size = window.contentRectForFrameRect(window.frame()).size;
            if fixed_width {
                window.setContentMaxSize(NSSize::new(size.width, window.contentMaxSize().height));
                let mut behavior = window.collectionBehavior();
                behavior.remove(
                    NSWindowCollectionBehavior::FullScreenPrimary
                        | NSWindowCollectionBehavior::FullScreenAuxiliary,
                );
                window.setCollectionBehavior(behavior | NSWindowCollectionBehavior::FullScreenNone);
                if let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) {
                    zoom.setEnabled(false);
                    zoom.setHidden(true);
                }
            }
            let NSPoint { x, y } = middle(screen.frame(), screen.visibleFrame(), size);
            window.setFrameTopLeftPoint(NSPoint::new(x, y + size.height));
        }
    });
    // SAFETY: AppKit posts this on the main thread, where the block runs. The
    // observer stays for the life of the process.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidMoveNotification),
            None,
            None,
            &moved,
        );
    }
}

/// Where a window of a size is in the middle of a screen, or as close to it as
/// the menu bar and the Dock allow.
fn middle(screen: NSRect, free: NSRect, size: NSSize) -> NSPoint {
    let place = |start: f64, length: f64, free: f64, room: f64, size: f64| {
        let middle = start + (length - size) / 2.;
        middle.min(free + room - size).max(free).round()
    };
    let (at, all) = (screen.origin, screen.size);
    let (from, room) = (free.origin, free.size);
    NSPoint::new(
        place(at.x, all.width, from.x, room.width, size.width),
        place(at.y, all.height, from.y, room.height, size.height),
    )
}

pub fn room() -> Option<f32> {
    let screen = icon_screen(MainThreadMarker::new()?)?;
    Some(screen.visibleFrame().size.height as f32)
}

pub struct Overlay {
    panels: Vec<Retained<NSPanel>>,
    layers: Vec<Retained<CALayer>>,
    frames: Frames,
    notice: Option<Retained<ClickableNoticeView>>,
    alpha: u8,
}

impl Overlay {
    /// Show an image in the middle of every screen, with `scale` pixels per
    /// point.
    pub fn show(pixels: impl Pixels, scale: f32) -> Result<Self, String> {
        Self::place(pixels, scale, None, false)
    }

    pub fn notification(pixels: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(pixels, 2., Some(icon), false)
    }

    pub fn clickable_notice(pixels: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::place(pixels, 2., Some(icon), true)
    }

    pub fn notice_hit(&self) -> Option<NoticeHit> {
        self.notice.as_ref()?.ivars().get()
    }

    fn place(
        pixels: impl Pixels,
        scale: f32,
        icon: Option<&tray_icon::TrayIcon>,
        clickable: bool,
    ) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("Keywave needs the main thread")?;
        let frames = Frames::new(&pixels)?;
        let points = |pixels: u32| f64::from(pixels) / f64::from(scale);
        let size = NSSize::new(points(pixels.width()), points(pixels.height()));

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
        let mut layers = Vec::new();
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
            panel.setIgnoresMouseEvents(!clickable);
            panel.setLevel(NSPopUpMenuWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            let frame = NSRect::new(NSPoint::default(), size);
            let view = if clickable {
                panel.setBecomesKeyOnlyIfNeeded(true);
                let allocated = ClickableNoticeView::alloc(mtm).set_ivars(Cell::new(None));
                // SAFETY: call NSView's designated initializer on the
                // allocated subclass after setting its click flag.
                let view: Retained<ClickableNoticeView> =
                    unsafe { msg_send![super(allocated), initWithFrame: frame] };
                notice = Some(view.clone());
                view.into_super()
            } else {
                NSView::initWithFrame(NSView::alloc(mtm), frame)
            };
            // A view with a layer of ours never draws over it.
            let layer = CALayer::layer();
            view.setLayer(Some(&layer));
            view.setWantsLayer(true);
            panel.setContentView(Some(&view));
            panel.setAlphaValue(0.0);
            panel.orderFrontRegardless();
            panels.push(panel);
            layers.push(layer);
        }
        frames.show(&pixels, &layers);
        Ok(Self {
            panels,
            layers,
            frames,
            notice,
            alpha: 0,
        })
    }

    /// Replace the artwork with a frame of the same size, or skip the frame if
    /// the system still reads the previous ones.
    pub fn draw(&mut self, pixels: &impl Pixels) -> Result<(), String> {
        autoreleasepool(|_| self.frames.show(pixels, &self.layers));
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_in_the_menu_bar_belongs_to_its_screen() {
        let laptop = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1512., 982.));
        let beside = NSRect::new(NSPoint::new(1512., -458.), NSSize::new(2560., 1440.));
        for (x, y, on_laptop, on_beside) in [
            (1200., 982., true, false),
            (1511.5, 970., true, false),
            (1512., 982., false, true),
            (3900., 981., false, true),
            (100., -20., false, false),
        ] {
            let point = NSPoint::new(x, y);
            assert_eq!(holds(laptop, point), on_laptop, "{x} {y}");
            assert_eq!(holds(beside, point), on_beside, "{x} {y}");
        }
    }

    #[test]
    fn a_window_opens_in_the_middle_of_its_screen() {
        let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let size = NSSize::new(540., 860.);
        let laptop = rect(0., 0., 1512., 982.);
        let place = middle(laptop, rect(0., 0., 1512., 948.), size);
        assert_eq!((place.x, place.y), (486., 61.));
        // A display beside it, with another origin.
        let beside = rect(1512., -458., 2560., 1440.);
        let place = middle(beside, beside, size);
        assert_eq!((place.x, place.y), (2522., -168.));
        // The Dock keeps its room.
        let place = middle(laptop, rect(0., 70., 1512., 878.), size);
        assert_eq!((place.x, place.y), (486., 70.));
    }
}
