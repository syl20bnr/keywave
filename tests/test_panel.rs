//! Exercise the real child-process boundary without opening any network
//! sockets, installing input hooks or writing a user profile.
use iced::{Event, Point, mouse};
use keywave::{Preferences, Snapshot};
use std::{
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use ueye::state::WindowControlPosition;

type PanelWindow = ueye_iced::headless::HeadlessWindow<keywave::Panel>;
const REFRESH: Duration = Duration::from_nanos(1_000_000_000 / 120);

fn many_computers() -> Snapshot {
    Snapshot {
        layout: Default::default(),
        local: [1; 32],
        preferences: Preferences::new("Studio".into()),
        target: [1; 32],
        announced_name: String::new(),
        peers: (2..=9)
            .map(|id| keywave::Computer {
                id: [id; 32],
                name: format!("Desk {id}"),
                os: None,
                trusted: true,
                online: true,
                ready: true,
            })
            .collect(),
        runtime: Default::default(),
        notice: None,
    }
}

fn scrolling_panel(settings: bool) -> PanelWindow {
    let theme = ueye::core::ThemeConfig::from_json(include_str!("../theme.json")).unwrap();
    let mut window = ueye_iced::headless::HeadlessWindow::new(
        keywave::Panel::scene(many_computers(), settings),
        (540., 460.),
        theme,
    );
    window.set_frame_interval(REFRESH);
    window.advance(Duration::from_millis(500));
    window.send(&move_to(16., 250.));
    window
}

fn move_to(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(x, y),
    })
}

fn path(window: &PanelWindow, key: &str) -> Vec<String> {
    window
        .rects()
        .into_keys()
        .find(|p| p.last().is_some_and(|k| k == key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

#[test]
fn clicking_the_computer_name_focuses_the_editor_in_settings_and_setup() {
    for setup in [false, true] {
        let mut state = many_computers();
        state.runtime.setup = setup;
        let theme = ueye::core::ThemeConfig::from_json(include_str!("../theme.json")).unwrap();
        let mut window =
            PanelWindow::new(keywave::Panel::scene(state, !setup), (540., 890.), theme);
        window.advance(Duration::from_millis(500));
        let field = path(&window, "computer-name");
        let editor = window
            .focus_order()
            .into_iter()
            .find(|key| key.starts_with(&field))
            .unwrap();
        let center = window.rects()[&editor].center();
        window.send(&move_to(center.x, center.y));
        window.send(&Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        )));
        window.send(&Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        )));
        assert_eq!(window.focused().as_ref(), Some(&editor), "setup = {setup}");
        window.send(&Event::InputMethod(
            iced::advanced::input_method::Event::Commit("X".into()),
        ));
        let nodes = window.accessible_nodes();
        let (_, input) = nodes.iter().find(|(key, _)| key == &editor).unwrap();
        assert_eq!(input.value(), Some("StudioX"));
    }
}

#[test]
fn settings_paint_on_each_refresh_without_repeating_layout() {
    let mut window = scrolling_panel(true);
    let before = window.frame_stats().clone();
    window.advance(REFRESH * 120);
    let frames = window.frame_stats().since(&before);
    assert_eq!(frames.present_count, 120);
    assert_eq!(frames.ui_pass_count, 0);
}

#[test]
fn every_part_of_the_scrollbar_drags_clear_of_the_resize_border() {
    for (settings, key) in [(false, "main-scroll"), (true, "settings-scroll-0")] {
        let mut window = scrolling_panel(settings);
        let path = path(&window, key);
        let bar = window.vertical_bar(&path).unwrap();
        let right = bar.reach.x + bar.reach.width;
        assert!(right < window.size().0 - 5., "{bar:?}");
        assert!(bar.reach.width >= 10.);
        for x in [right - 1., bar.reach.x + 1.] {
            let start = bar.handle_pt.0 + bar.handle_pt.1 / 2.;
            let travel = bar.rail_pt.1 - bar.handle_pt.1;
            assert!(travel > 0.);
            window.send(&move_to(x, start));
            window.send(&Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            )));
            for step in (1..=16).chain((0..16).rev()) {
                let delta = travel * step as f32 / 16.;
                window.send(&move_to(x, start + delta));
                window.advance(REFRESH);
                let top = window.vertical_bar(&path).unwrap().handle_pt.0;
                assert!(
                    (top - bar.handle_pt.0 - delta).abs() < 0.1,
                    "{key} {step} {top}"
                );
            }
            window.send(&Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            )));
        }
    }
}

#[test]
fn continuous_scrolling_moves_the_page_once_per_delta() {
    let mut window = scrolling_panel(false);
    let scroll = path(&window, "main-scroll");
    let preview = path(&window, "play-preview");
    let mut previous = window.rects()[&preview].y;
    let before = window.frame_stats().clone();
    for _ in 0..120 {
        window.send(&Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0., y: -2. },
        }));
        window.advance(REFRESH);
        let offset = window.scroll_displaced(&scroll).unwrap().1;
        let shown = window.rects()[&preview].y + offset;
        assert!(
            (previous - shown - 2.).abs() < 0.01,
            "{previous} -> {shown}"
        );
        previous = shown;
    }
    assert_eq!(window.frame_stats().since(&before).ui_pass_count, 0);
}

#[test]
fn wheel_notches_glide_to_their_target_without_a_jump_or_reversal() {
    let mut window = scrolling_panel(false);
    let preview = path(&window, "play-preview");
    let scroll = path(&window, "main-scroll");
    let mut previous = window.rects()[&preview].y;
    for _ in 0..3 {
        window.send(&Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0., y: -1. },
        }));
        let target = window.rects()[&preview].y;
        let distance = previous - target;
        assert!(distance > 0.);
        for _ in 0..12 {
            window.advance(REFRESH);
            let shown = target + window.scroll_displaced(&scroll).unwrap().1;
            assert!(
                (target..=previous).contains(&shown),
                "{target} {shown} {previous}"
            );
            assert!(previous - shown < distance / 2.);
            previous = shown;
        }
    }
    window.advance(Duration::from_secs(1));
    assert_eq!(window.scroll_displaced(&scroll).unwrap().1, 0.);
}

#[test]
fn scrolling_moves_the_text_cleanly_and_leaves_navigation_in_place() {
    let mut window = scrolling_panel(true);
    let rects = window.rects();
    let field = &rects[&path(&window, "computer-name")];
    let save = &rects[&path(&window, "save")];
    let before = window.screenshot();
    window.send(&Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0., y: -2. },
    }));
    window.advance(REFRESH);
    let after = window.screenshot();
    let stride = window.size().0 as usize * 4;
    let check = |area: &iced::Rectangle, delta: usize| {
        for y in area.y.ceil() as usize..(area.y + area.height).floor() as usize {
            let left = y * stride + area.x.ceil() as usize * 4;
            let right = y * stride + (area.x + area.width).floor() as usize * 4;
            let shift = delta * stride;
            assert!(
                before[left..right] == after[left - shift..right - shift],
                "row {y}"
            );
        }
    };
    check(field, 2);
    check(save, 0);
}

#[test]
fn settings_button_stays_stable_on_hover_and_click() {
    check_settings_button(WindowControlPosition::TopRight);
    check_settings_button(WindowControlPosition::TopLeft);
}

fn check_settings_button(position: WindowControlPosition) {
    use keywave::Panel;
    use ueye::{
        prelude::*,
        state::{ViewThread, WindowTitlebar},
    };
    use ueye_iced::headless::HeadlessWindow;

    // A light moves along the edge of the window. Leave it out.
    fn screenshot(window: &mut HeadlessWindow<Desktop>) -> Vec<u8> {
        let mut image = window.screenshot();
        let (width, height) = (460, image.len() / 4 / 460);
        for (i, pixel) in image.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % width, i / width);
            let (x, y) = (x.min(width - 1 - x), y.min(height - 1 - y));
            if x.min(y) < 4 || x + y < 18 {
                pixel.fill(0);
            }
        }
        image
    }

    // Headless windows have no system controls. Lend the desktop caption space.
    struct Desktop(Panel, WindowTitlebar);
    impl Program for Desktop {
        type Message = <Panel as Program>::Message;
        fn update(&mut self, message: Self::Message) {
            self.0.update(message);
        }
        fn view(&self) -> Element<Self::Message> {
            ViewThread::current().with_window_titlebar(Some(self.1), || self.0.view())
        }
    }
    let strip = 2. * position.button_width_points();
    let (left, right) = if position.is_left() {
        (strip, 24.)
    } else {
        (0., strip + 24.)
    };
    let room = WindowTitlebar {
        left,
        right,
        min_height: 32.,
        height: 32.,
    };
    let state = Snapshot {
        layout: Default::default(),
        local: [1; 32],
        preferences: Preferences::new("Studio".into()),
        target: [1; 32],
        announced_name: String::new(),
        peers: vec![],
        runtime: Default::default(),
        notice: None,
    };
    let theme = ThemeConfig::from_json(include_str!("../theme.json")).unwrap();
    let mut window = HeadlessWindow::new(
        Desktop(Panel::scene(state, false), room),
        (460., 616.),
        theme,
    );
    let settle = Duration::from_millis(500);
    window.advance(settle);
    let rects = window.rects();
    let bounds = |key: &str| {
        *rects
            .iter()
            .find(|(path, _)| path.last().is_some_and(|k| k == key))
            .unwrap()
            .1
    };
    let header = bounds("titlebar");
    let button = bounds("settings");
    assert_eq!((header.x, header.y, header.width), (0., 0., 460.));
    let margin = if position.is_left() {
        12.
    } else if cfg!(target_os = "macos") {
        // AppKit reports its own button metrics and margins.
        right
    } else {
        strip
    };
    assert!((button.x + button.width - (header.width - margin)).abs() < 0.01);
    assert_eq!(button.width, button.height);
    let idle = screenshot(&mut window);
    window.send(&Event::Mouse(mouse::Event::CursorMoved {
        position: button.center(),
    }));
    window.advance(settle);
    let hovered = screenshot(&mut window);
    // Sample the button padding, clear of the gear and the cut corners.
    let pixel = (button.center().y * header.width + button.x + 6.) as usize * 4;
    let background = (20. * header.width + 10.) as usize * 4;
    assert_eq!(&idle[pixel..pixel + 4], &idle[background..background + 4]);
    assert_ne!(&idle[pixel..pixel + 4], &hovered[pixel..pixel + 4]);
    let body = (header.height.ceil() * header.width) as usize * 4;
    // A light moves along the frames further down.
    let frames = body + (200. * header.width) as usize * 4;
    assert!(idle[body..frames] == hovered[body..frames]);
    // tiny-skia draws a quad's shadow outside the damage clip, even on a
    // partial repaint. A full-frame screenshot alone misses this defect.
    let iced::Renderer::Secondary(software) = window.renderer_mut() else {
        panic!("This test exercises the software fallback");
    };
    for layer in software.layers() {
        for (quad, _) in &layer.quads {
            assert_eq!(quad.shadow.color.a, 0.);
        }
    }
    // The clicked icon grows as it leaves. Its replacement only fades in.
    let icon = |path: &[String]| {
        path.iter().any(|key| key == "settings") && path.last().is_some_and(|key| key == "icon")
    };
    let (_, rest) = rects.iter().find(|(path, _)| icon(path)).unwrap();
    for back_on_computers in [false, true] {
        window.send(&Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        )));
        // Let the pressed background settle before comparing the title bar.
        window.advance(Duration::from_millis(200));
        let pressed = screenshot(&mut window);
        assert_ne!(&pressed[pixel..pixel + 4], &hovered[pixel..pixel + 4]);
        window.send(&Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        )));
        assert!(
            pressed[..body] == screenshot(&mut window)[..body],
            "the click animation must start on the icon that was pressed"
        );
        let mut previous = rest.width;
        for _ in 0..3 {
            window.advance(Duration::from_millis(50));
            let mut glyphs: Vec<_> = window
                .layer_shown_rects()
                .into_iter()
                .filter(|(path, _)| icon(path))
                .map(|(_, rect)| rect)
                .collect();
            glyphs.sort_by(|a, b| a.width.total_cmp(&b.width));
            assert_eq!(glyphs.len(), 2);
            assert!((glyphs[0].width - rest.width).abs() < 0.01);
            assert!(glyphs[1].width > previous);
            assert!(glyphs[1].center().distance(button.center()) < 0.01);
            previous = glyphs[1].width;
        }
        window.advance(settle);
        let settled = screenshot(&mut window);
        assert_eq!(settled[..body] == hovered[..body], back_on_computers);
    }
    window.send(&Event::Mouse(mouse::Event::CursorLeft));
    window.advance(settle);
    assert!(idle[..frames] == screenshot(&mut window)[..frames]);
}

#[test]
#[ignore = "opens the native iced settings window on an interactive desktop"]
fn panel_exits_when_the_tray_pipe_closes() {
    let mut panel = Command::new(env!("CARGO_BIN_EXE_keywave"))
        .arg("--panel")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut pipe = panel.stdin.take().unwrap();
    let mut state = Snapshot {
        layout: Default::default(),
        local: [1; 32],
        preferences: Preferences::new("Studio".into()),
        target: [1; 32],
        announced_name: String::new(),
        peers: vec![],
        runtime: Default::default(),
        notice: None,
    };
    writeln!(pipe, "{}", serde_json::to_string(&state).unwrap()).unwrap();
    thread::sleep(Duration::from_secs(3));
    assert!(
        panel.try_wait().unwrap().is_none(),
        "panel exited during launch"
    );
    state.preferences.name = "Studio II".into();
    writeln!(pipe, "{}", serde_json::to_string(&state).unwrap()).unwrap();
    writeln!(pipe, "show").unwrap();
    thread::sleep(Duration::from_millis(400));
    drop(pipe);
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if let Some(status) = panel.try_wait().unwrap() {
            assert!(status.success(), "panel failed with {status}");
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = panel.kill();
    let _ = panel.wait();
    panic!("panel remained open without its tray");
}

/// Build with `cargo build --release --locked --bin keywave`, then run
/// `cargo test --test test_panel native_scroll -- --ignored --nocapture`.
/// Only the test child receives messages. The desktop pointer stays put.
#[cfg(windows)]
#[test]
#[ignore = "needs the release executable and a visible 120 Hz Windows desktop"]
fn native_scroll_meets_the_display_budget() {
    use ueye::core::frame::trace::{FrameBudget, FrameSummary, FrameTrace, SummaryFilter};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };

    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumWindows calls synchronously with the pair below.
        let (child, found) = unsafe { &mut *(data as *mut (u32, HWND)) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut title = [0; 9];
            if pid == *child
                && IsWindowVisible(hwnd) != 0
                && GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) == 7
                && title[..7].iter().copied().eq("Keywave".encode_utf16())
            {
                *found = hwnd;
                return 0;
            }
        }
        1
    }

    let temp = tempfile::tempdir().unwrap();
    let log = temp.path().join("panel.tsv");
    let mut panel = Command::new("target/release/keywave.exe")
        .arg("--panel")
        .env("UEYE_FRAME_LOG", &log)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut pipe = panel.stdin.take().unwrap();
    writeln!(
        pipe,
        "{}",
        serde_json::to_string(&many_computers()).unwrap()
    )
    .unwrap();
    let mut pair: (u32, HWND) = (panel.id(), std::ptr::null_mut());
    let until = Instant::now() + Duration::from_secs(15);
    while pair.1.is_null() {
        assert!(Instant::now() < until && panel.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(50));
        // SAFETY: the search only writes the matching handle to pair.
        unsafe { EnumWindows(Some(find), (&raw mut pair) as LPARAM) };
    }
    thread::sleep(Duration::from_secs(1));
    let hwnd = pair.1;
    let mut origin = POINT::default();
    let mut rect = RECT::default();
    let mut limits = MINMAXINFO::default();
    let point = |x: i32, y: i32| ((y << 16) | (x & 0xffff)) as LPARAM;
    // SAFETY: handle belongs to the test child. Windows marshals the
    // standard synchronous message. Posted messages contain no pointers.
    unsafe {
        let dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        assert_ne!(GetClientRect(hwnd, &mut rect), 0);
        assert_ne!(ClientToScreen(hwnd, &mut origin), 0);
        SendMessageW(hwnd, WM_GETMINMAXINFO, 0, (&raw mut limits) as LPARAM);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.;
        assert_eq!(rect.right, (540. * scale).round() as i32);
        assert_eq!(limits.ptMaxTrackSize.x, limits.ptMinTrackSize.x);
        assert_eq!(limits.ptMaxSize.x, limits.ptMinTrackSize.x);
        let y = rect.bottom / 2;
        let hit = |x| SendMessageW(hwnd, WM_NCHITTEST, 0, point(origin.x + x, origin.y + y));
        assert_eq!(hit(rect.right - 1), HTCLIENT as isize);
        assert_eq!(hit(rect.right - (10. * scale) as i32), HTCLIENT as isize);
        assert_eq!(GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_MAXIMIZEBOX, 0);
        for command in [SC_MAXIMIZE, SC_RESTORE] {
            SendMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
            let mut resized = RECT::default();
            assert_ne!(GetClientRect(hwnd, &mut resized), 0);
            assert_eq!(resized.right, rect.right, "width after {command:#x}");
            assert_eq!(IsZoomed(hwnd), 0);
        }
        // Winit tracks mouse leave using the physical pointer. Move only
        // this window under it so Iced can receive the scripted wheel input.
        let mut pointer = POINT::default();
        assert_ne!(GetCursorPos(&mut pointer), 0);
        let x = rect.right / 2;
        let left = (pointer.x - x).clamp(0, GetSystemMetrics(SM_CXSCREEN) - rect.right);
        let top = (pointer.y - y).clamp(0, GetSystemMetrics(SM_CYSCREEN) - rect.bottom);
        assert_ne!(
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                left,
                top,
                rect.right + 120,
                rect.bottom,
                SWP_NOZORDER
            ),
            0
        );
        assert_ne!(GetClientRect(hwnd, &mut rect), 0);
        assert_eq!(rect.right, (540. * scale).round() as i32);
        origin = POINT::default();
        assert_ne!(ClientToScreen(hwnd, &mut origin), 0);
        assert_eq!(
            WindowFromPoint(pointer),
            hwnd,
            "keep the pointer on the primary display"
        );
        // Read a pixel under the resting thumb, only while the panel owns it.
        let thumb = || {
            let p = POINT {
                x: origin.x + rect.right - (10. * scale) as i32,
                y: origin.y + (125. * scale) as i32,
            };
            assert_eq!(WindowFromPoint(p), hwnd, "keep the panel unobscured");
            let dc = GetDC(std::ptr::null_mut());
            let color = GetPixel(dc, p.x, p.y);
            ReleaseDC(std::ptr::null_mut(), dc);
            assert_ne!(color, u32::MAX);
            color
        };
        thread::sleep(Duration::from_millis(250));
        PostMessageW(hwnd, WM_MOUSEMOVE, 0, point(x, y));
        thread::sleep(Duration::from_millis(250));
        let start = thumb();
        let at = point(origin.x + x, origin.y + y);
        for i in 0..60 {
            let lines = if i % 16 < 8 { -120_i16 } else { 120 };
            assert_ne!(
                PostMessageW(hwnd, WM_MOUSEWHEEL, (lines as u16 as usize) << 16, at),
                0
            );
            thread::sleep(Duration::from_millis(75));
            if i == 7 {
                assert_ne!(start, thumb(), "wheel input did not move the scrollbar");
            }
        }
        SetThreadDpiAwarenessContext(dpi);
    }
    drop(pipe);
    assert!(panel.wait().unwrap().success());

    let text = std::fs::read_to_string(log).unwrap();
    let trace = FrameTrace::parse(&text).unwrap();
    assert_eq!(trace.dropped_record_count(), 0);
    // Exclude startup and shader compilation. The log writer can still have
    // buffered a partial second of scrolling when the panel closes.
    let frames = trace.frames();
    let end = frames.last().unwrap().present_at_us;
    let first = frames.partition_point(|f| f.present_at_us + 3_500_000 < end);
    let summary = FrameSummary::of(&frames[first..], &SummaryFilter::default());
    eprintln!("{:?} {summary:?}", trace.adapter());
    assert!(summary.span_us >= 3_400_000);
    assert_eq!(summary.idle_gap_count, 0);
    assert_eq!(summary.failed_count, 0);
    assert!(summary.misses(&FrameBudget::default()).is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn only_missing_permissions_have_settings_links() {
    use keywave::Panel;
    use relay_keyboard::{ACCESSIBILITY, INPUT_MONITORING};
    use ueye::prelude::ThemeConfig;
    use ueye_iced::headless::HeadlessWindow;

    for permissions in [
        vec![ACCESSIBILITY, INPUT_MONITORING],
        vec![ACCESSIBILITY],
        vec![INPUT_MONITORING],
        vec![],
    ] {
        let state = Snapshot {
            layout: Default::default(),
            local: [1; 32],
            preferences: Preferences::new("Studio".into()),
            target: [1; 32],
            announced_name: String::new(),
            peers: vec![],
            runtime: keywave::Runtime {
                paused: true,
                input_blocked: true,
                permissions: permissions.iter().map(|name| name.to_string()).collect(),
                ..Default::default()
            },
            notice: None,
        };
        let theme = ThemeConfig::from_json(include_str!("../theme.json")).unwrap();
        let mut window = HeadlessWindow::new(Panel::scene(state, false), (460., 616.), theme);
        window.advance(Duration::from_millis(500));
        let rects = window.rects();
        let has = |key: &str| {
            rects
                .iter()
                .any(|(path, _)| path.last().is_some_and(|k| k == key))
        };
        assert_eq!(has("Accessibility"), permissions.contains(&ACCESSIBILITY));
        assert_eq!(has("ListenEvent"), permissions.contains(&INPUT_MONITORING));
    }
}
