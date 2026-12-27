use std::{
    io,
    mem::MaybeUninit,
    ptr::{null, null_mut},
};

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::Threading::GetCurrentThreadId,
        UI::{
            HiDpi::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

use crate::TICK;

/// Wake the tray's message loop when the renderer has a frame. The normal
/// Windows timeout can round a 16 ms wait up to two system ticks.
pub fn wake_tray() -> impl Fn() + Send + 'static {
    // SAFETY: Called on the tray thread after it created its message queue.
    let tray = unsafe { GetCurrentThreadId() };
    move || {
        // SAFETY: WM_NULL has no payload. The regular timeout still runs if
        // the queue is full or the tray is closing.
        unsafe { PostThreadMessageW(tray, WM_NULL, 0, 0) };
    }
}

pub fn tray_icon_size() -> u32 {
    // SAFETY: These queries take no borrowed data and run on the DPI-aware tray thread.
    unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).max(16) as u32 }
}

pub fn run(mut step: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    // SAFETY: the tray, its message queue and all HWNDs live on this thread.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut message = MSG::default();
        while step()? {
            MsgWaitForMultipleObjectsEx(
                0,
                null(),
                TICK.as_millis() as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}

fn monitors() -> Vec<(HMONITOR, RECT)> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        rect: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        // SAFETY: synchronous callback with our vector and an OS-owned rect.
        unsafe { (*(data as *mut Vec<(HMONITOR, RECT)>)).push((monitor, *rect)) };
        1
    }

    let mut monitors: Vec<(HMONITOR, RECT)> = Vec::new();
    // SAFETY: the vector outlives every callback and is exclusively borrowed.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&raw mut monitors) as LPARAM,
        );
    }
    monitors
}

/// The least width and the least height of all monitors in points, and pixels
/// per point of the sharpest one.
pub fn screens() -> ([f32; 2], f32) {
    let monitors = monitors().into_iter().map(|(monitor, rect)| {
        let (mut x, mut y) = (0, 0);
        // SAFETY: the OS fills both numbers synchronously, or leaves them.
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        let scale = x.max(96) as f32 / 96.;
        let size = [rect.right - rect.left, rect.bottom - rect.top];
        (size.map(|side| side as f32 / scale), scale)
    });
    let all = |([width, height], scale): ([f32; 2], f32), ([w, h], s): ([f32; 2], f32)| {
        ([width.min(w), height.min(h)], scale.max(s))
    };
    monitors.reduce(all).unwrap_or(([1280., 720.], 1.))
}

pub fn room() -> Option<f32> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut x, mut y) = (0, 0);
    // SAFETY: the OS fills the structure and both numbers synchronously, or
    // leaves them.
    unsafe {
        let main = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        if GetMonitorInfoW(main, &mut info) == 0 {
            return None;
        }
        GetDpiForMonitor(main, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    let pixels = info.rcWork.bottom - info.rcWork.top;
    Some(pixels as f32 * 96. / y.max(96) as f32)
}

/// Ueye exposes the minimum size only. Keep that width on resize and
/// maximize, and let the top and bottom edges keep adjusting the height.
pub fn fix_panel_width(width_points: u32) {
    unsafe extern "system" fn attach(hwnd: HWND, width: LPARAM) -> i32 {
        let mut title = [0; 9];
        // SAFETY: the window belongs to the calling thread and title has room for the NUL.
        let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if title[..len as usize]
            .iter()
            .copied()
            .eq("Keywave".encode_utf16())
        {
            // SAFETY: no borrowed data, and Windows removes the subclass on destroy.
            unsafe { SetWindowSubclass(hwnd, Some(panel_frame), 1, width as usize) };
            return 0;
        }
        1
    }
    // SAFETY: the panel opens on this thread, separately from the tray.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(attach), width_points as LPARAM) };
}

unsafe extern "system" fn panel_frame(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    width_points: usize,
) -> LRESULT {
    // Winit replaces the entire client rectangle of a maximized frameless
    // window with the monitor work area. Keep its vertical adjustment only.
    if message == WM_NCCALCSIZE && w != 0 && unsafe { IsZoomed(hwnd) } != 0 {
        // SAFETY: with nonzero w, Windows supplies writable NCCALCSIZE_PARAMS
        // for the duration of this call. Don't borrow it across Winit's call.
        unsafe {
            let params = l as *mut NCCALCSIZE_PARAMS;
            let proposed = (*params).rgrc[0];
            let result = DefSubclassProc(hwnd, message, w, l);
            (*params).rgrc[0].left = proposed.left;
            (*params).rgrc[0].right = proposed.right;
            return result;
        }
    }
    // SAFETY: called synchronously for this live window. Winit first computes
    // its minimum tracking width with the current DPI and non-client frame.
    let result = unsafe { DefSubclassProc(hwnd, message, w, l) };
    match message {
        WM_GETMINMAXINFO => {
            // SAFETY: Windows supplies a writable MINMAXINFO for this message.
            let limits = unsafe { &mut *(l as *mut MINMAXINFO) };
            limits.ptMaxTrackSize.x = limits.ptMinTrackSize.x;
            limits.ptMaxSize.x = limits.ptMinTrackSize.x;
            // Vertically maximize over the current column, within the work area.
            let mut old = RECT::default();
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: these queries synchronously fill the two stack buffers.
            unsafe {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if GetMonitorInfoW(monitor, &mut info) != 0 && GetWindowRect(hwnd, &mut old) != 0 {
                    let left = info.rcWork.left;
                    let right = (info.rcWork.right - limits.ptMaxSize.x).max(left);
                    limits.ptMaxPosition.x = old.left.clamp(left, right) - info.rcMonitor.left;
                }
            }
        }
        WM_WINDOWPOSCHANGING => {
            // A frameless window can be maximized or snapped without
            // respecting the tracking limits. Constrain it before layout.
            // SAFETY: Windows supplies a writable WINDOWPOS for this message.
            let pos = unsafe { &mut *(l as *mut WINDOWPOS) };
            if pos.flags & SWP_NOSIZE == 0 && pos.cx > 0 && unsafe { IsIconic(hwnd) } == 0 {
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let width = ((width_points as u32 * dpi + 48) / 96) as i32;
                if width > 0 {
                    pos.cx = width;
                }
            }
        }
        WM_NCHITTEST => {
            // Ueye handles a five-point resize strip inside the client area.
            // Return a fixed border there before it can offer a horizontal drag.
            let mut point = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            let mut bounds = RECT::default();
            // SAFETY: both output buffers live through their synchronous calls.
            unsafe {
                if GetClientRect(hwnd, &mut bounds) != 0 && ScreenToClient(hwnd, &mut point) != 0 {
                    let edge = (5 * GetDpiForWindow(hwnd)).div_ceil(96) as i32;
                    let side = point.x.min(bounds.right - 1 - point.x);
                    if side < 2 * edge && IsZoomed(hwnd) == 0 {
                        if point.y < 2 * edge {
                            return HTTOP as LRESULT;
                        }
                        if bounds.bottom - point.y <= 2 * edge {
                            return HTBOTTOM as LRESULT;
                        }
                    }
                    if side < edge {
                        return HTBORDER as LRESULT;
                    }
                }
            }
        }
        _ => {}
    }
    result
}

pub struct Overlay {
    panels: Vec<Panel>,
    /// Opacity last presented, or None when a new image awaits its opacity.
    alpha: Option<u8>,
}

impl Overlay {
    /// Show an image in the middle of every monitor, with `scale` pixels per
    /// point.
    pub fn show(image: Pixmap, scale: f32) -> Result<Self, String> {
        let panels = monitors()
            .iter()
            .map(|(_, rect)| Panel::new(rect, &image, scale, None, false))
            .collect::<io::Result<_>>()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            panels,
            alpha: Some(0),
        })
    }

    pub fn notification(image: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::near_tray(image, icon, false)
    }

    pub fn update_notice(image: Pixmap, icon: &tray_icon::TrayIcon) -> Result<Self, String> {
        Self::near_tray(image, icon, true)
    }

    fn near_tray(
        image: Pixmap,
        icon: &tray_icon::TrayIcon,
        dismissible: bool,
    ) -> Result<Self, String> {
        let anchor = icon
            .rect()
            .filter(|r| r.size.width > 0 && r.size.height > 0)
            .map(|r| POINT {
                x: r.position.x as i32 + r.size.width as i32 / 2,
                y: r.position.y as i32 + r.size.height as i32 / 2,
            });
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the OS fills our stack-allocated monitor information synchronously.
        unsafe {
            let monitor = MonitorFromPoint(anchor.unwrap_or_default(), MONITOR_DEFAULTTOPRIMARY);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(io::Error::last_os_error().to_string());
            }
        }
        // Explorer may hide the icon in the overflow drawer.
        let work = info.rcWork;
        let anchor = anchor.unwrap_or(POINT {
            x: if work.left > info.rcMonitor.left {
                work.left
            } else {
                work.right
            },
            y: if work.top > info.rcMonitor.top {
                work.top
            } else {
                work.bottom
            },
        });
        let panel =
            Panel::new(&work, &image, 2., Some(anchor), dismissible).map_err(|e| e.to_string())?;
        Ok(Self {
            panels: vec![panel],
            alpha: Some(0),
        })
    }

    pub fn dismissed(&self) -> bool {
        // SAFETY: the tray thread owns each live window. Its user data is a
        // flag set only by the update notice's subclass, never a Rust pointer.
        self.panels
            .iter()
            .any(|panel| unsafe { GetWindowLongPtrW(panel.hwnd, GWLP_USERDATA) != 0 })
    }

    /// Replace the artwork. Present it once, with the new opacity in `update`.
    pub fn draw(&mut self, image: &Pixmap) -> Result<(), String> {
        for panel in &mut self.panels {
            panel.paint(image);
        }
        self.alpha = None;
        Ok(())
    }

    pub fn update(&mut self, alpha: u8) -> Result<(), String> {
        if self.alpha != Some(alpha) {
            for panel in &self.panels {
                panel.present(alpha).map_err(|e| e.to_string())?;
            }
            self.alpha = Some(alpha);
        }
        Ok(())
    }
}

unsafe extern "system" fn notice_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        // STATIC controls otherwise decline mouse hits. Accept the click
        // without taking focus from the app the user is typing in.
        WM_NCHITTEST => HTCLIENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_LBUTTONDOWN => {
            // SAFETY: the subclass is installed only on our own live window.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1) };
            0
        }
        // SAFETY: forward untouched messages to the next subclass.
        _ => unsafe { DefSubclassProc(hwnd, message, w, l) },
    }
}

struct Panel {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    /// The bitmap's memory, `size` pixels of four bytes.
    pixels: *mut u8,
    scale: f32,
    origin: POINT,
    size: SIZE,
}

impl Panel {
    fn new(
        rect: &RECT,
        image: &Pixmap,
        density: f32,
        anchor: Option<POINT>,
        dismissible: bool,
    ) -> io::Result<Self> {
        let mut panel = Self {
            hwnd: null_mut(),
            dc: null_mut(),
            bitmap: null_mut(),
            pixels: null_mut(),
            scale: 1.,
            origin: POINT::default(),
            size: SIZE::default(),
        };
        let mut style = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        if !dismissible {
            style |= WS_EX_TRANSPARENT;
        }
        // SAFETY: all handles are owned by panel and checked before use.
        // Start inside this monitor to obtain its per-window DPI.
        unsafe {
            panel.hwnd = CreateWindowExW(
                style,
                w!("STATIC"),
                null(),
                WS_POPUP,
                rect.left,
                rect.top,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if panel.hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            if dismissible && SetWindowSubclass(panel.hwnd, Some(notice_proc), 1, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let scale = GetDpiForWindow(panel.hwnd).max(96) as f32 / 96. / density;
            // A large size never leaves the monitor.
            let fit = ((rect.right - rect.left) as f32 / image.width() as f32)
                .min((rect.bottom - rect.top) as f32 / image.height() as f32);
            let scale = scale.min(fit);
            panel.scale = scale;
            let width = (image.width() as f32 * scale).round() as i32;
            let height = (image.height() as f32 * scale).round() as i32;
            panel.origin = if let Some(anchor) = anchor {
                notification_origin(rect, anchor, width, height)
            } else {
                POINT {
                    x: rect.left + (rect.right - rect.left - width) / 2,
                    y: rect.top + (rect.bottom - rect.top - height) / 2,
                }
            };
            panel.size = SIZE {
                cx: width,
                cy: height,
            };
            panel.dc = CreateCompatibleDC(null_mut());
            if panel.dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // A negative height stores rows top-to-bottom.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = null_mut();
            panel.bitmap =
                CreateDIBSection(panel.dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if panel.bitmap.is_null()
                || pixels.is_null()
                || SelectObject(panel.dc, panel.bitmap).is_null()
            {
                return Err(io::Error::last_os_error());
            }

            panel.pixels = pixels.cast();
        }
        panel.paint(image);
        Ok(panel)
    }

    fn paint(&mut self, image: &Pixmap) {
        let size = [self.size.cx as u32, self.size.cy as u32];
        let mut scaled;
        let image = if size == [image.width(), image.height()] {
            image
        } else {
            scaled = Pixmap::new(size[0], size[1]).unwrap();
            let filter = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..Default::default()
            };
            let place = Transform::from_scale(self.scale, self.scale);
            scaled.draw_pixmap(0, 0, image.as_ref(), &filter, place, None);
            &scaled
        };
        let (pixels, _) = image.data().as_chunks::<4>();
        // SAFETY: The image now matches the panel's top-down 32bpp bitmap.
        // Flushing finishes GDI's reads before we write the next frame.
        let bitmap = unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels.cast::<MaybeUninit<[u8; 4]>>(), pixels.len())
        };
        // Convert premultiplied RGBA to BGRA while copying it into the bitmap.
        for (out, &[r, g, b, a]) in bitmap.iter_mut().zip(pixels) {
            out.write([b, g, r, a]);
        }
    }

    fn present(&self, alpha: u8) -> io::Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the DC and its selected bitmap outlive this synchronous call.
        unsafe {
            if UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &self.origin,
                &self.size,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
}

fn notification_origin(work: &RECT, anchor: POINT, width: i32, height: i32) -> POINT {
    POINT {
        x: (anchor.x - width / 2)
            .min(work.right - width)
            .max(work.left),
        y: (anchor.y - height / 2)
            .min(work.bottom - height)
            .max(work.top),
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        // SAFETY: this struct uniquely owns each non-null handle, including on
        // construction failure. Drop the DC first to deselect the bitmap.
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Flash, Shell, State, TimedOverlay};

    #[test]
    fn painting_a_frame_writes_premultiplied_bgra_without_changing_the_source() {
        let screen = RECT {
            right: 800,
            bottom: 600,
            ..Default::default()
        };
        let mut image = Pixmap::new(2, 1).unwrap();
        let mut panel = Panel::new(&screen, &image, 1., None, false).unwrap();
        // Match the bitmap even on a high-DPI test screen.
        image = Pixmap::new(panel.size.cx as u32, panel.size.cy as u32).unwrap();
        let source = [11, 20, 35, 60, 255, 0, 0, 255];
        image.data_mut()[..8].copy_from_slice(&source);
        panel.paint(&image);
        // SAFETY: The panel's bitmap has at least two pixels, just written above.
        let first = unsafe { std::slice::from_raw_parts(panel.pixels, 8) };
        assert_eq!(first, [35, 20, 11, 60, 0, 0, 255, 255]);
        assert_eq!(&image.data()[..8], &source);
    }

    #[test]
    fn only_the_update_notice_accepts_a_click_without_activation() {
        let image = Pixmap::new(80, 40).unwrap();
        let screen = RECT {
            right: 800,
            bottom: 600,
            ..Default::default()
        };
        for dismissible in [false, true] {
            let panel =
                Panel::new(&screen, &image, 2., Some(POINT::default()), dismissible).unwrap();
            let hwnd = panel.hwnd;
            let overlay = Overlay {
                panels: vec![panel],
                alpha: Some(0),
            };
            assert!(!overlay.dismissed());
            // SAFETY: send messages synchronously to our own hidden window.
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(style & WS_EX_NOACTIVATE, 0);
                assert_eq!(style & WS_EX_TRANSPARENT == 0, dismissible);
                if dismissible {
                    assert_eq!(SendMessageW(hwnd, WM_NCHITTEST, 0, 0), HTCLIENT as LRESULT);
                    assert_eq!(
                        SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0),
                        MA_NOACTIVATE as LRESULT
                    );
                }
                SendMessageW(hwnd, WM_LBUTTONDOWN, 0, 0);
            }
            assert_eq!(overlay.dismissed(), dismissible);
        }
    }

    #[test]
    fn notification_stays_in_the_tray_monitors_work_area() {
        let work = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 920,
        };
        for (x, y, expected) in [
            (-20, 940, (-320, 800)),
            (-500, -120, (-660, -100)),
            (-1940, 600, (-1920, 540)),
            (20, 100, (-320, 40)),
        ] {
            let origin = notification_origin(&work, POINT { x, y }, 320, 120);
            assert_eq!((origin.x, origin.y), expected);
        }
    }

    #[test]
    #[ignore = "shows a real Windows tray and a temporary overlay on each monitor"]
    fn windows_feedback_smoke() {
        let mut shell = None;
        let mut switched = false;
        run(|| {
            if shell.is_none() {
                let tray = Shell::new()?;
                let splash = tray.flash.as_ref().expect("startup splash");
                assert_eq!(splash.duration, std::time::Duration::from_secs(2));
                shell = Some(tray);
            }
            let shell = shell.as_mut().unwrap();
            // Let the splash expire on idle ticks, then exercise a normal switch.
            let switch = !switched && shell.flash.is_none();
            shell.update(switch.then(|| State {
                picker: None,
                notices: vec![],
                exit: false,
                status: crate::Status {
                    language: Default::default(),
                    update_status: None,
                    update_notice: None,
                    accent: [98, 245, 202],
                    light: false,
                    tray_light: false,
                    local: "Desk".into(),
                    target: "Studio".into(),
                    sending: Some([1; 32]),
                    paused: false,
                    setup: false,
                    input_blocked: false,
                    sound: false,
                    receiving: None,
                    show_focus: true,
                    next: relay_keyboard::Shortcut::function(8).unwrap(),
                    home: relay_keyboard::Shortcut::function(9).unwrap(),
                    open_discovery: true,
                    devices: vec![crate::Device {
                        id: [1; 32],
                        name: "Studio".into(),
                        os: Some("macos".into()),
                        shortcut: None,
                        availability: crate::Availability::Connected,
                    }],
                },
                flash: Some(Flash {
                    name: "Studio".into(),
                    accent: [98, 245, 202],
                    light: false,
                    duration_ms: 800,
                    sound: None,
                    vibe: Default::default(),
                    look: crate::Look::Legacy,
                    highlight: Default::default(),
                    size: 130,
                    row: crate::Row {
                        computers: vec![("Studio".into(), None), ("Zenith".into(), None)],
                        cells: vec![],
                        margin: 28,
                        from: 0,
                        to: 1,
                    },
                }),
            }))?;
            if switch {
                let (_, notice) = shell
                    .notifications
                    .visible
                    .as_ref()
                    .expect("join notification");
                assert_eq!(notice.overlay.panels.len(), 1);
                let panel = &notice.overlay.panels[0];
                // SAFETY: shell owns the visible notification for this tick.
                unsafe {
                    assert_ne!(GetForegroundWindow(), panel.hwnd);
                    assert_ne!(IsWindowVisible(panel.hwnd), 0);
                }
            }
            let Some(flash @ TimedOverlay { overlay, .. }) = &shell.flash else {
                assert!(!switch, "missing switch overlay");
                return Ok(!switched || shell.notifications.visible.is_some());
            };
            switched |= switch;
            let ending = flash.start.elapsed() > flash.duration / 2;
            assert!(!overlay.panels.is_empty());
            for panel in &overlay.panels {
                // SAFETY: shell keeps all panel handles alive until this tick ends.
                unsafe {
                    assert_ne!(GetForegroundWindow(), panel.hwnd);
                    // The fade starts from a hidden window. It ends with a
                    // clear one.
                    let visible = IsWindowVisible(panel.hwnd) != 0;
                    assert!(ending || visible == (overlay.alpha.unwrap() > 0));
                }
            }
            Ok(true)
        })
        .unwrap();
        assert!(switched);
    }
}
