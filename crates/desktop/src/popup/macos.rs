//! The popup in WebKit. AppKit wants the windows on the main thread, so the
//! shell drives them with [`Popup::tick`].
use std::{cell::Cell, ptr::NonNull, rc::Rc, time::Instant};

use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSColor, NSPanel,
    NSPopUpMenuWindowLevel, NSScreen, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    NSData, NSDictionary, NSHTTPURLResponse, NSNotification, NSNotificationCenter, NSNumber,
    NSObject, NSObjectNSKeyValueCoding, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest,
    ns_string,
};
use objc2_web_kit::{
    WKInactiveSchedulingPolicy, WKNavigationDelegate, WKScriptMessage, WKScriptMessageHandler,
    WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

use super::{End, Show, State, file, page_look, script};
use crate::{
    Flash,
    protocol::{Effect, HEIGHT, ToPage},
};

/// The page talks to `window.ipc`, as in the other web views.
const IPC: &str = "window.ipc = window.webkit.messageHandlers.ipc;";

/// The windows. Until their pages are ready, the shell shows switches itself.
pub struct Popup {
    mtm: MainThreadMarker,
    stages: Vec<Stage>,
    /// The monitors of `stages`.
    screens: Vec<NSRect>,
    /// Whether the monitors may have changed.
    changed: Rc<Cell<bool>>,
    /// Whether to replace the pages once nothing is on screen.
    stale: bool,
    show: Option<Show>,
    id: u32,
    /// Milliseconds from here are the clock of the pages.
    clock: Instant,
}

impl Popup {
    pub fn new() -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("Keywave needs the main thread")?;
        let changed = Rc::new(Cell::new(false));
        let notice = {
            let changed = changed.clone();
            RcBlock::new(move |_: NonNull<NSNotification>| changed.set(true))
        };
        // SAFETY: AppKit posts this on the main thread, where the block stays.
        // The popup lives as long as the app, and so does the observer.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
                None,
                &notice,
            );
        }
        Ok(Self {
            mtm,
            stages: vec![],
            screens: vec![],
            changed,
            stale: true,
            show: None,
            id: 0,
            clock: Instant::now(),
        })
    }

    fn ready(&self) -> bool {
        let ready = |stage: &Stage| stage.state().ready;
        !self.stale
            && !self.changed.get()
            && !self.stages.is_empty()
            && self.stages.iter().all(ready)
    }

    /// Show a switch. False if the caller has to show it another way.
    pub fn show(&mut self, flash: &Flash, effect: Effect) -> bool {
        let Some(look) = page_look(flash).filter(|_| self.ready()) else {
            return false;
        };
        self.id += 1;
        let show = Show::new(self.id, flash, look, effect, self.clock);
        for stage in &self.stages {
            stage.show(&show);
        }
        self.show = Some(show);
        true
    }

    pub fn hide(&mut self) {
        self.stages.iter().for_each(Stage::hide);
        self.show = None;
    }

    /// Call often from the main loop.
    pub fn tick(&mut self) {
        autoreleasepool(|_| self.follow());
    }

    fn follow(&mut self) {
        if self.changed.replace(false) {
            self.stale |= screens(self.mtm) != self.screens;
        }
        // The page of a hidden window is gone when macOS ends its process.
        self.stale |= self
            .stages
            .iter()
            .any(|stage| stage.link.ivars().gone.get());
        if let Some(show) = &mut self.show {
            if let Some(playing) = show.listen(self.clock) {
                for stage in &self.stages {
                    stage.tell(&ToPage::Playing(playing));
                }
            }
            for stage in &self.stages {
                if stage.state().hidden == show.id {
                    stage.hide();
                }
            }
            let pages: Vec<State> = self.stages.iter().map(Stage::state).collect();
            match show.end(pages.iter()) {
                Some(End::Stuck) => {
                    self.hide();
                    self.stale = true;
                }
                Some(End::Done) => self.show = None,
                None => {}
            }
        }
        if self.stale && self.show.is_none() {
            self.stale = false;
            self.stages.clear();
            self.screens = screens(self.mtm);
            let stage = |screen: &NSRect| Stage::new(*screen, self.clock, self.mtm);
            self.stages = self.screens.iter().map(stage).collect();
        }
    }
}

fn screens(mtm: MainThreadMarker) -> Vec<NSRect> {
    (NSScreen::screens(mtm).iter())
        .map(|screen| screen.frame())
        .collect()
}

/// The strip across the middle of a monitor for a popup of a size in percent.
fn strip(screen: NSRect, percent: u32) -> NSRect {
    let height = (f64::from(HEIGHT) * f64::from(percent) / 100.)
        .round()
        .min(screen.size.height);
    let below = ((screen.size.height - height) / 2.).round();
    NSRect::new(
        NSPoint::new(screen.origin.x, screen.origin.y + below),
        NSSize::new(screen.size.width, height),
    )
}

struct Shared {
    state: Cell<State>,
    /// Whether the process of the page ended.
    gone: Cell<bool>,
    clock: Instant,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the methods have
    // the signatures of the protocols of WebKit.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KeywavePopupLink"]
    #[ivars = Shared]
    /// Serves the files of a page and hears what it says.
    struct Link;

    unsafe impl NSObjectProtocol for Link {}

    unsafe impl WKScriptMessageHandler for Link {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn hear(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: plain getters on the main thread.
            let (body, view) = unsafe { (message.body(), message.webView()) };
            let Ok(text) = body.downcast::<NSString>() else {
                return;
            };
            let shared = self.ivars();
            let mut state = shared.state.get();
            let answer = state.hear(&text.to_string(), shared.clock);
            shared.state.set(state);
            if let (Some(answer), Some(view)) = (answer, view) {
                tell(&view, &answer);
            }
        }
    }

    unsafe impl WKURLSchemeHandler for Link {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn serve(&self, _: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            // SAFETY: the whole answer goes out here, before the task can stop.
            unsafe {
                let Some(url) = task.request().URL() else {
                    return;
                };
                let path = url.path().map(|path| path.to_string());
                let (kind, body) = file(&path.unwrap_or_default());
                let headers = NSDictionary::from_retained_objects(
                    &[ns_string!("Content-Type")],
                    &[NSString::from_str(kind)],
                );
                let status = if body.is_some() { 200 } else { 404 };
                let Some(response) =
                    NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                        NSHTTPURLResponse::alloc(),
                        &url,
                        status,
                        Some(ns_string!("HTTP/1.1")),
                        Some(&headers),
                    )
                else {
                    return;
                };
                task.didReceiveResponse(&response);
                task.didReceiveData(&NSData::with_bytes(body.unwrap_or_default()));
                task.didFinish();
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _: &WKWebView, _: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }

    unsafe impl WKNavigationDelegate for Link {
        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn ended(&self, _: &WKWebView) {
            self.ivars().gone.set(true);
        }
    }
);

/// The popup on one monitor.
struct Stage {
    panel: Retained<NSPanel>,
    view: Retained<WKWebView>,
    manager: Retained<WKUserContentController>,
    // The view holds its navigation delegate weakly.
    link: Retained<Link>,
    screen: NSRect,
}

impl Stage {
    fn new(screen: NSRect, clock: Instant, mtm: MainThreadMarker) -> Self {
        let frame = strip(screen, 100);
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setOpaque(false);
        panel.setHidesOnDeactivate(false);
        panel.setIgnoresMouseEvents(true);
        panel.setLevel(NSPopUpMenuWindowLevel);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let link = Link::alloc(mtm).set_ivars(Shared {
            state: Cell::new(State::new(clock)),
            gone: Cell::new(false),
            clock,
        });
        // SAFETY: NSObject's initializer, after setting the variables.
        let link: Retained<Link> = unsafe { msg_send![super(link), init] };
        // SAFETY: everything stays on the main thread. `drawsBackground` takes
        // a boolean, and is the only way to a clear page on macOS.
        let (view, manager) = unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            config.setURLSchemeHandler_forURLScheme(
                Some(ProtocolObject::from_ref(&*link)),
                ns_string!("keywave"),
            );
            config.setValue_forKey(
                Some(&NSNumber::new_bool(false)),
                ns_string!("drawsBackground"),
            );
            // The page gets ready while its window is hidden.
            config
                .preferences()
                .setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
            let manager = config.userContentController();
            manager
                .addScriptMessageHandler_name(ProtocolObject::from_ref(&*link), ns_string!("ipc"));
            manager.addUserScript(
                &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(IPC),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    true,
                ),
            );
            let view = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                NSRect::new(NSPoint::default(), frame.size),
                &config,
            );
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*link)));
            (view, manager)
        };
        panel.setContentView(Some(&view));
        let url = NSURL::URLWithString(ns_string!("keywave://localhost/index.html"));
        let url = url.expect("a valid address");
        // SAFETY: a plain request on the main thread.
        unsafe { view.loadRequest(&NSURLRequest::requestWithURL(&url)) };
        Self {
            panel,
            view,
            manager,
            link,
            screen,
        }
    }

    fn state(&self) -> State {
        self.link.ivars().state.get()
    }

    fn tell(&self, message: &ToPage) {
        tell(&self.view, message);
    }

    fn show(&self, show: &Show) {
        let frame = strip(self.screen, show.switch.size);
        if self.panel.frame() != frame {
            self.panel.setFrame_display(frame, false);
        }
        self.panel.orderFrontRegardless();
        self.tell(&ToPage::Switch(show.switch.clone()));
        if let Some(playing) = show.told {
            self.tell(&ToPage::Playing(playing));
        }
    }

    fn hide(&self) {
        if self.panel.isVisible() {
            self.panel.orderOut(None);
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.panel.orderOut(None);
        // SAFETY: on the main thread. The manager holds the handler strongly.
        unsafe {
            self.view.stopLoading();
            self.manager
                .removeScriptMessageHandlerForName(ns_string!("ipc"));
        }
    }
}

fn tell(view: &WKWebView, message: &ToPage) {
    let script = NSString::from_str(&script(message));
    // SAFETY: on the main thread, without a handler for the result.
    unsafe { view.evaluateJavaScript_completionHandler(&script, None) };
}
