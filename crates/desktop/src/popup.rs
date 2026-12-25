//! Shows the switch popup, a page that Ueye draws, in one transparent window
//! for each monitor. See `popup/` for the page itself.
//!
//! The windows have their own thread, so a menu or a slow frame elsewhere never
//! holds them up. They stay ready and hidden between switches.
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    io,
    num::NonZeroIsize,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use relay_keyboard::{Clip, Sound};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::{CreateEventW, INFINITE, SetEvent},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};
use wry::{
    Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows as _,
    dpi::{PhysicalPosition, PhysicalSize},
    http::{Request, Response, header::CONTENT_TYPE},
    raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    },
};

use crate::{
    Flash, Look,
    protocol::{self, Computer, Effect, FromPage, HEIGHT, Playing, Switch, ToPage},
};

mod page {
    include!(concat!(env!("OUT_DIR"), "/page.rs"));
}

const PAGE: &str = "http://keywave.localhost/index.html";
/// Time between two looks at the sound while a popup is on screen.
const LISTEN: Duration = Duration::from_millis(15);
/// A page that stays silent for this long after a switch is gone.
const SILENCE: Duration = Duration::from_millis(1500);
/// The defaults of wry, and pages that keep drawing wherever they are.
const BROWSER: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,\
    CalculateNativeWinOcclusion --disable-background-timer-throttling \
    --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";

/// The thread of the windows. Without WebView2 it is never ready.
pub struct Popup {
    orders: Sender<Order>,
    shared: Arc<Shared>,
}

enum Order {
    Show(Flash, protocol::Look, Effect),
    Hide,
}

struct Shared {
    ready: AtomicBool,
    /// Wakes the thread.
    event: HANDLE,
}

// SAFETY: any thread may signal an event, and this one is never closed.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

impl Popup {
    /// Prepare the windows. The browser keeps its files in `cache`.
    pub fn new(cache: PathBuf) -> Self {
        let shared = Arc::new(Shared {
            ready: AtomicBool::new(false),
            // SAFETY: an unnamed event that resets itself.
            event: unsafe { CreateEventW(null(), 0, 0, null()) },
        });
        let (orders, inbox) = channel();
        let worker = shared.clone();
        let _ = thread::Builder::new()
            .name("switch popup".into())
            .spawn(move || run(&cache, &inbox, &worker));
        Self { orders, shared }
    }

    pub fn ready(&self) -> bool {
        self.shared.ready.load(Relaxed)
    }

    /// Show a switch. False if the caller has to show it another way.
    pub fn show(&self, flash: &Flash, effect: Effect) -> bool {
        let look = match flash.look {
            Look::Keywave => protocol::Look::Keywave,
            Look::Glow => protocol::Look::Glow,
            Look::Legacy => return false,
        };
        let known = !flash.row.computers.is_empty();
        known && self.ready() && self.order(Order::Show(flash.clone(), look, effect))
    }

    pub fn hide(&self) {
        self.order(Order::Hide);
    }

    fn order(&self, order: Order) -> bool {
        let sent = self.orders.send(order).is_ok();
        // SAFETY: the event stays open for the life of the process.
        unsafe { SetEvent(self.shared.event) };
        sent
    }
}

fn run(cache: &Path, inbox: &Receiver<Order>, shared: &Shared) {
    // SAFETY: affects only the windows of this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Milliseconds from here are the clock of the pages.
    let clock = Instant::now();
    let mut context = WebContext::new(Some(cache.join("popup")));
    let mut stages: Vec<Stage> = vec![];
    let mut monitors = vec![];
    let mut show: Option<Show> = None;
    let mut id = 0;
    let mut stale = true;
    loop {
        if stale && show.is_none() {
            stale = false;
            shared.ready.store(false, Relaxed);
            stages.clear();
            monitors = screens();
            for screen in &monitors {
                match Stage::new(*screen, &mut context, clock) {
                    Ok(stage) => stages.push(stage),
                    Err(error) => {
                        eprintln!("Keywave keeps its simple popup: {error}");
                        stages.clear();
                        break;
                    }
                }
            }
        }
        let wait = if show.is_some() {
            LISTEN.as_millis() as u32
        } else {
            INFINITE
        };
        // SAFETY: the event outlives the call, and the messages belong to the
        // windows of this thread.
        unsafe {
            MsgWaitForMultipleObjectsEx(1, &shared.event, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        for order in inbox.try_iter() {
            match order {
                Order::Show(flash, look, effect) => {
                    id += 1;
                    let next = Show::new(id, &flash, look, effect, clock);
                    for stage in &stages {
                        stage.show(&next);
                    }
                    show = Some(next);
                }
                Order::Hide => {
                    stages.iter().for_each(Stage::hide);
                    show = None;
                }
            }
        }
        if let Some(current) = &mut show {
            if let Some(playing) = current.listen(clock) {
                stages
                    .iter()
                    .for_each(|stage| stage.tell(&ToPage::Playing(playing)));
            }
            for stage in &stages {
                if stage.state.borrow().hidden == current.id {
                    stage.hide();
                }
            }
            let gone = |stage: &Stage| stage.state.borrow().hidden == current.id;
            let silent = |stage: &Stage| {
                let heard = stage.state.borrow().heard;
                heard < current.shown && current.shown.elapsed() > SILENCE
            };
            if stages.iter().any(silent) || current.shown.elapsed() > current.longest {
                // The browser stopped. Start another one.
                stages.iter().for_each(Stage::hide);
                show = None;
                stale = true;
            } else if stages.iter().all(gone) {
                show = None;
            }
        }
        if CHANGED.replace(false) {
            stale |= screens() != monitors;
        }
        let ready = !stale && !stages.is_empty() && stages.iter().all(Stage::ready);
        shared.ready.store(ready, Relaxed);
    }
}

thread_local! {
    /// Whether the monitors may have changed.
    static CHANGED: Cell<bool> = const { Cell::new(false) };
}

/// The switch on screen.
struct Show {
    id: u32,
    switch: Switch,
    shown: Instant,
    /// It ends by itself well before this.
    longest: Duration,
    sound: Option<Sound>,
    told: Option<Playing>,
}

impl Show {
    fn new(id: u32, flash: &Flash, look: protocol::Look, effect: Effect, clock: Instant) -> Self {
        let shown = Instant::now();
        let computers = flash.row.computers.iter().map(|(name, os)| Computer {
            name: name.clone(),
            os: os.clone(),
        });
        let mut show = Self {
            id,
            switch: Switch {
                id,
                computers: computers.collect(),
                from: flash.row.from,
                to: flash.row.to,
                accent: flash.accent,
                light: flash.light,
                look,
                size: flash.size,
                effect,
                highlight: flash.highlight,
                hold_ms: flash.duration_ms,
            },
            shown,
            longest: Duration::from_millis(flash.duration_ms.into()) + Duration::from_secs(3),
            sound: flash.sound.clone(),
            told: None,
        };
        if show.sound.is_none() {
            // The wave still moves without the sound.
            let clips = flash.vibe.clips();
            show.told = Some(Playing {
                clip: clips[fastrand::usize(..clips.len())].index(),
                start: millis(shown, clock),
            });
        }
        show
    }

    /// What the pages do not know yet about the sound.
    fn listen(&mut self, clock: Instant) -> Option<Playing> {
        let (clip, start) = self.sound.as_ref()?.playing()?;
        let playing = Playing {
            clip: clip.index(),
            start: millis(start, clock),
        };
        (self.told.replace(playing) != Some(playing)).then_some(playing)
    }
}

fn millis(at: Instant, clock: Instant) -> f64 {
    let after = at.saturating_duration_since(clock).as_secs_f64();
    let before = clock.saturating_duration_since(at).as_secs_f64();
    (after - before) * 1000.
}

/// What a page said.
struct State {
    ready: bool,
    /// The last switch that it finished.
    hidden: u32,
    heard: Instant,
}

/// The popup on one monitor.
struct Stage {
    // Dropped before the window that holds it.
    view: Rc<RefCell<Option<WebView>>>,
    state: Rc<RefCell<State>>,
    window: Window,
}

impl Stage {
    fn new(screen: Screen, context: &mut WebContext, clock: Instant) -> Result<Self, String> {
        let window = Window::new(screen).map_err(|e| e.to_string())?;
        let view = Rc::new(RefCell::new(None));
        let state = Rc::new(RefCell::new(State {
            ready: false,
            hidden: 0,
            heard: clock,
        }));
        let hear = {
            let (view, state) = (view.clone(), state.clone());
            move |request: Request<String>| {
                let heard = Instant::now();
                let mut state = state.borrow_mut();
                state.heard = heard;
                match serde_json::from_str(request.body()) {
                    Ok(FromPage::Ready) => {
                        let clips = (0..).take_while(|&clip| Clip::at(clip).is_some());
                        tell(&view, &ToPage::Load(clips.collect()));
                    }
                    Ok(FromPage::Loaded) => state.ready = true,
                    Ok(FromPage::Clock(page)) => {
                        let host = millis(heard, clock);
                        tell(&view, &ToPage::Clock { page, host });
                    }
                    Ok(FromPage::Hidden(id)) => state.hidden = id,
                    Err(error) => eprintln!("The switch popup said {error}"),
                }
            }
        };
        let web = WebViewBuilder::new_with_web_context(context)
            .with_additional_browser_args(BROWSER)
            .with_transparent(true)
            .with_focused(false)
            .with_hotkeys_zoom(false)
            .with_default_context_menus(false)
            .with_navigation_handler(|url| url.starts_with("http://keywave.localhost/"))
            .with_bounds(bounds(window.size.get()))
            .with_custom_protocol("keywave".into(), |_, request| serve(&request))
            .with_ipc_handler(hear)
            .with_url(PAGE)
            .build_as_child(&window)
            .map_err(|e| e.to_string())?;
        *view.borrow_mut() = Some(web);
        Ok(Self {
            view,
            state,
            window,
        })
    }

    fn ready(&self) -> bool {
        self.state.borrow().ready
    }

    fn tell(&self, message: &ToPage) {
        tell(&self.view, message);
    }

    fn show(&self, show: &Show) {
        self.fit(show.switch.size);
        self.tell(&ToPage::Switch(show.switch.clone()));
        if let Some(playing) = show.told {
            self.tell(&ToPage::Playing(playing));
        }
        self.visible(true);
    }

    fn hide(&self) {
        self.visible(false);
    }

    /// Make room for a popup of this size in percent.
    fn fit(&self, percent: u32) {
        let window = &self.window;
        let size = window.screen.strip(percent);
        if window.size.replace(size) == size {
            return;
        }
        let top = window.screen.top + (window.screen.size.1 - size.1) / 2;
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: the window lives as long as `self`.
        unsafe {
            let (left, above) = (window.screen.left, null_mut());
            SetWindowPos(window.hwnd, above, left, top, size.0, size.1, flags);
        }
        if let Some(view) = &*self.view.borrow() {
            let _ = view.set_bounds(bounds(size));
        }
    }

    fn visible(&self, visible: bool) {
        let window = self.window.hwnd;
        // SAFETY: the window lives as long as `self`.
        unsafe {
            if (IsWindowVisible(window) != 0) == visible {
                return;
            }
            if let Some(view) = &*self.view.borrow() {
                let _ = view.set_visible(visible);
            }
            if visible {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, flags);
            } else {
                ShowWindow(window, SW_HIDE);
            }
        }
    }
}

fn tell(view: &RefCell<Option<WebView>>, message: &ToPage) {
    let text = serde_json::to_string(message).expect("plain data");
    // A JSON string is also a string in JavaScript.
    let text = serde_json::to_string(&text).expect("plain text");
    if let Some(view) = &*view.borrow() {
        let _ = view.evaluate_script(&format!("window.keywave?.({text})"));
    }
}

/// Answer the page with one of its files, or with a clip.
fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path();
    let clip = path
        .strip_prefix("/clip/")
        .and_then(|clip| clip.parse().ok());
    let body = match clip {
        Some(clip) => Clip::at(clip).map(Clip::wav),
        None => (page::FILES.iter())
            .find(|(name, _)| *name == path)
            .map(|(_, body)| *body),
    };
    let kind = match path.rsplit_once('.').map(|(_, kind)| kind) {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        _ => "audio/wav",
    };
    Response::builder()
        .status(if body.is_some() { 200 } else { 404 })
        .header(CONTENT_TYPE, kind)
        .body(Cow::Borrowed(body.unwrap_or_default()))
        .expect("a valid header")
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Screen {
    left: i32,
    top: i32,
    size: (i32, i32),
    /// Pixels per point.
    scale: f32,
}

impl Screen {
    /// Size of the strip for a popup of this size in percent.
    fn strip(&self, percent: u32) -> (i32, i32) {
        let (width, tall) = self.size;
        let height = HEIGHT * self.scale * percent as f32 / 100.;
        (width, (height.round() as i32).min(tall))
    }
}

fn bounds((width, height): (i32, i32)) -> Rect {
    Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new(width, height).into(),
    }
}

fn screens() -> Vec<Screen> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        rect: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        let mut dpi = [96; 2];
        // SAFETY: a synchronous callback with our vector and a rect of the OS.
        unsafe {
            let [x, y] = &mut dpi;
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, x, y);
            let rect = *rect;
            (*(data as *mut Vec<Screen>)).push(Screen {
                left: rect.left,
                top: rect.top,
                size: (rect.right - rect.left, rect.bottom - rect.top),
                scale: dpi[0].max(96) as f32 / 96.,
            });
        }
        1
    }
    let mut screens: Vec<Screen> = vec![];
    // SAFETY: the vector outlives every callback and is exclusively borrowed.
    unsafe {
        let data = (&raw mut screens) as LPARAM;
        EnumDisplayMonitors(null_mut(), null(), Some(collect), data);
    }
    screens
}

/// A clear strip across the middle of a monitor that lets every click through.
struct Window {
    hwnd: HWND,
    screen: Screen,
    size: Cell<(i32, i32)>,
}

impl Window {
    fn new(screen: Screen) -> io::Result<Self> {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("KeywavePopup"),
            ..Default::default()
        };
        let (width, height) = screen.strip(100);
        // SAFETY: the class and its name are static, and registering it again
        // only fails. The new handle is checked before use.
        unsafe {
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                // Layered and transparent windows never take the mouse.
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOREDIRECTIONBITMAP,
                class.lpszClassName,
                null(),
                WS_POPUP | WS_CLIPCHILDREN,
                screen.left,
                screen.top + (screen.size.1 - height) / 2,
                width,
                height,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = Self {
                hwnd,
                screen,
                size: Cell::new((width, height)),
            };
            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(window)
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this struct owns the window, on the thread that made it.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.hwnd as isize).ok_or(HandleError::Unavailable)?;
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the window lives as long as `self`.
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            CHANGED.set(true);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        // SAFETY: forwards the message as it came.
        _ => unsafe { DefWindowProcW(hwnd, message, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Highlight, Row};
    use relay_keyboard::{Vibe, play_sound};

    fn flash(look: Look, from: usize, to: usize, volume: u8) -> Flash {
        let computers = [
            ("Windows 11", "windows"),
            ("M4 Pro", "macos"),
            ("Orion", "linux"),
        ];
        Flash {
            name: computers[to].0.into(),
            accent: [226, 37, 56],
            light: false,
            look,
            highlight: Highlight::default(),
            size: 130,
            duration_ms: 1350,
            sound: play_sound(Vibe::default(), volume),
            vibe: Vibe::default(),
            row: Row {
                computers: computers
                    .map(|(name, os)| (name.into(), Some(os.into())))
                    .into(),
                from,
                to,
            },
        }
    }

    #[test]
    fn the_page_and_its_clips_are_in_the_app() {
        let get = |path: &str| {
            let request = Request::builder().uri(format!("http://keywave.localhost{path}"));
            serve(&request.body(vec![]).unwrap())
        };
        for path in [
            "/index.html",
            "/keywave-popup.js",
            "/keywave-popup_bg.wasm",
            "/clip/49",
        ] {
            let response = get(path);
            assert_eq!(response.status(), 200, "{path}");
            assert!(!response.body().is_empty());
        }
        for path in ["/", "/clip/50", "/clip/-1", "/../Cargo.toml"] {
            assert_eq!(get(path).status(), 404, "{path}");
        }
    }

    #[test]
    #[ignore = "shows the switch popup on each monitor and plays its sound"]
    fn popup_smoke() {
        let popup = Popup::new(std::env::temp_dir().join("keywave-smoke"));
        let start = Instant::now();
        while !popup.ready() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "WebView2 did not start"
            );
            thread::sleep(Duration::from_millis(10));
        }
        eprintln!("ready after {:?}", start.elapsed());
        // Keywave draws this look without the page.
        assert!(!popup.show(&flash(Look::Legacy, 0, 1, 0), Effect::Hop));
        // Every effect of the name, some of them cut short by the next switch.
        // The last switch is silent.
        for (look, effect, from, to, volume, wait) in [
            (Look::Keywave, Effect::Hop, 0, 1, 15, 2000),
            (Look::Keywave, Effect::Neon, 1, 2, 15, 2000),
            (Look::Keywave, Effect::Glitch, 2, 0, 15, 450),
            (Look::Keywave, Effect::Ripple, 0, 1, 15, 450),
            (Look::Keywave, Effect::Swell, 1, 2, 15, 2000),
            (Look::Glow, Effect::Fill, 2, 1, 15, 2000),
            (Look::Keywave, Effect::Fill, 1, 0, 0, 2000),
        ] {
            let mut flash = flash(look, from, to, volume);
            flash.highlight = match effect {
                Effect::Hop | Effect::Ripple => Highlight::Heartbeat,
                Effect::Neon | Effect::Swell => Highlight::Spotlight,
                Effect::Glitch | Effect::Fill => Highlight::Beacon,
            };
            assert!(popup.show(&flash, effect));
            thread::sleep(Duration::from_millis(wait));
            assert!(popup.ready());
        }
    }
}
