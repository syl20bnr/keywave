//! Keep Win32 menu tracking, accessibility and command dispatch. Only the
//! measurement and paint of Keywave's own popup items belong to us.
use crate::{
    artwork::{INK, Picture, SIGNAL, SILVER, WHITE, bright, icon_bitmap, mix, on_accent},
    menu::{self, DETAIL, Item, Row},
    tr,
};
use std::{
    mem::size_of,
    ptr::{copy_nonoverlapping, null_mut},
};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
use tray_icon::menu::{ContextMenu, Menu};
use ueye::core::semantic::Icon;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Controls::*,
        HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

fn rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_le_bytes([r, g, b, 0])
}

fn background(light: bool) -> [u8; 3] {
    if light { SILVER } else { INK }
}

const ROW: i32 = 34;
/// A row with a second line.
const TALL: i32 = 48;
const HEADER: i32 = 56;
const DIVIDER: i32 = 9;
const INSET: i32 = 14;
const CHECK: i32 = 13;
const ICON: i32 = 18;
const LOGO: i32 = 36;
const GAP: i32 = 12;
/// Where the text of every row starts.
const TEXT: i32 = INSET + CHECK + 8 + ICON + GAP;
/// A long name must not stretch the whole menu.
const WIDTHS: [i32; 2] = [300, 420];

/// Windows paints the menu with this until the tray replaces or destroys it.
pub struct MenuLook {
    brush: HBRUSH,
    _painter: Box<Painter>,
}

impl Drop for MenuLook {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.brush);
        }
    }
}

struct Painter {
    accent: [u8; 3],
    light: bool,
    paused: bool,
    logo: crate::artwork::Direction,
    /// The state, and what it is about.
    headline: [Vec<u16>; 2],
    /// Every row of the menu and its submenus. Windows knows them by index.
    rows: Vec<Place>,
}

struct Place {
    menu: HMENU,
    position: u32,
    look: Look,
}

enum Look {
    Divider,
    Header,
    Item { item: Item, more: bool },
}

pub fn style(icon: &tray_icon::TrayIcon, menu: &Menu, status: &crate::Status) -> Option<MenuLook> {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let hwnd = icon.window_handle();
    // SAFETY: both handles belong to this UI thread. The caller keeps the
    // painter until another one takes its place or the tray window is gone.
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0
        {
            RemoveWindowSubclass(hwnd, Some(paint), 1);
            return None;
        }
        let (state, detail) = status.headline();
        let mut painter = Box::new(Painter {
            accent: status.accent,
            light: status.light,
            paused: status.paused,
            logo: status.icon().0,
            headline: [tr(state), &detail].map(|text| text.encode_utf16().collect()),
            rows: vec![],
        });
        let popup = menu.hpopupmenu() as HMENU;
        let rows = menu::rows(Some(status), &mut vec![]);
        painter.add(popup, rows);
        if SetWindowSubclass(hwnd, Some(paint), 1, &raw const *painter as usize) == 0 {
            RemoveWindowSubclass(hwnd, Some(paint), 1);
            return None;
        }
        painter.take_over();
        let look = MenuLook {
            brush: CreateSolidBrush(rgb(background(status.light))),
            _painter: painter,
        };
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS | MIM_STYLE,
            dwStyle: MNS_NOCHECK,
            hbrBack: look.brush,
            ..Default::default()
        };
        SetMenuInfo(popup, &info);
        Some(look)
    }
}

impl Painter {
    /// `rows` are those that built `menu`.
    unsafe fn add(&mut self, menu: HMENU, rows: Vec<Row>) {
        for (position, row) in (0..).zip(rows) {
            let look = match row {
                Row::Separator => Look::Divider,
                Row::Status => Look::Header,
                Row::Item(item) => Look::Item { item, more: false },
                Row::More(item, rows) => {
                    // SAFETY: the menu is live and not tracking yet.
                    unsafe { self.add(GetSubMenu(menu, position as i32), rows) };
                    Look::Item { item, more: true }
                }
            };
            self.rows.push(Place {
                menu,
                position,
                look,
            });
        }
    }

    unsafe fn take_over(&self) {
        for (index, place) in self.rows.iter().enumerate() {
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE,
                ..Default::default()
            };
            // SAFETY: the menus are live and not tracking yet.
            unsafe {
                if GetMenuItemInfoW(place.menu, place.position, 1, &mut item) == 0 {
                    continue;
                }
                item.fType |= MFT_OWNERDRAW;
                item.dwItemData = index;
                // The icon is for a menu that Windows draws. It would also
                // set the height of the row.
                item.hbmpItem = null_mut();
                item.fMask = MIIM_FTYPE | MIIM_DATA | MIIM_BITMAP;
                SetMenuItemInfoW(place.menu, place.position, 1, &item);
            }
        }
    }

    fn color(&self, light: [u8; 3], dark: [u8; 3]) -> [u8; 3] {
        if self.light { light } else { dark }
    }

    /// The accent, but readable on the menu.
    fn strong(&self) -> [u8; 3] {
        if self.accent == SIGNAL {
            self.color([185, 20, 38], [255, 104, 117])
        } else if !bright(self.accent) {
            self.color(mix(self.accent, [0; 3], 0.18), mix(self.accent, WHITE, 0.4))
        } else {
            self.color(self.accent.map(|c| c / 2), self.accent)
        }
    }

    fn height(&self, look: &Look) -> i32 {
        match look {
            Look::Divider => DIVIDER,
            Look::Header => HEADER,
            Look::Item { item, .. } if item.detail.is_some() => TALL,
            Look::Item { .. } => ROW,
        }
    }

    unsafe fn width(&self, dc: HDC, place: &Place, fonts: &Fonts, px: &impl Fn(i32) -> i32) -> i32 {
        // SAFETY: the caller owns the DC.
        unsafe {
            let width = match &place.look {
                Look::Divider => 0,
                Look::Header => {
                    let detail = measure(dc, fonts.small, &self.headline[1]);
                    px(INSET + LOGO + GAP + INSET) + detail
                }
                Look::Item { item, more } => {
                    let [text, key] = place.text(item);
                    let detail = item
                        .detail
                        .map_or(0, |detail| measure(dc, fonts.small, &utf16(tr(detail))));
                    let mut end = if *more { ICON + GAP } else { 0 };
                    if !key.is_empty() {
                        end = GAP + 40;
                    }
                    let key = (measure(dc, fonts.small, &key) + px(16 - 40)).max(0);
                    px(TEXT + end + INSET) + key + measure(dc, fonts.text, &text).max(detail)
                }
            };
            width.clamp(px(WIDTHS[0]), px(WIDTHS[1]))
        }
    }

    unsafe fn draw(&self, d: &DRAWITEMSTRUCT, fonts: &Fonts, px: &impl Fn(i32) -> i32) {
        let Some(place) = self.rows.get(d.itemData) else {
            return;
        };
        let dc = d.hDC;
        let rect = d.rcItem;
        // SAFETY: Windows lends the DC for this call. Its state is restored.
        unsafe {
            let saved = SaveDC(dc);
            fill(dc, rect, background(self.light));
            SetBkMode(dc, TRANSPARENT as i32);
            match &place.look {
                Look::Divider => {
                    let top = (rect.top + rect.bottom) / 2;
                    let line = RECT {
                        left: rect.left + px(INSET),
                        right: rect.right - px(INSET),
                        top,
                        bottom: top + px(1),
                    };
                    fill(dc, line, self.color([198, 205, 214], [69, 76, 86]));
                }
                Look::Header => self.header(dc, rect, fonts, px),
                Look::Item { item, more } => {
                    let selected = d.itemState & ODS_SELECTED != 0;
                    self.item(dc, rect, place, item, *more, selected, fonts, px);
                }
            }
            RestoreDC(dc, saved);
            if matches!(place.look, Look::Item { more: true, .. }) {
                // Windows would draw its own arrow over ours after this.
                ExcludeClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
            }
        }
    }

    unsafe fn header(&self, dc: HDC, rect: RECT, fonts: &Fonts, px: &impl Fn(i32) -> i32) {
        let [state, detail] = &self.headline;
        let muted = self.color([83, 92, 105], [173, 182, 196]);
        let ink = self.color(INK, WHITE);
        let accent = if self.paused {
            [140, 149, 162]
        } else {
            self.accent
        };
        let logo = icon_bitmap(self.logo, px(LOGO) as u32, accent, self.light);
        // SAFETY: the caller owns the DC and restores it.
        unsafe {
            let top = (rect.top + rect.bottom - px(LOGO)) / 2;
            blend(dc, &logo, rect.left + px(INSET), top);
            let mut line = RECT {
                left: rect.left + px(INSET + LOGO + GAP),
                right: rect.right - px(INSET),
                top: rect.top + px(9),
                bottom: rect.top + px(29),
            };
            write(dc, fonts.bold, ink, &utf16("Keywave"), line, DT_LEFT);
            write(dc, fonts.small, ink, state, line, DT_RIGHT);
            let side = px(8);
            let mut dot = Pixmap::new(side as u32, side as u32).unwrap();
            let [r, g, b] = if self.paused {
                [240, 140, 30]
            } else {
                [52, 190, 95]
            };
            let mut paint = Paint::default();
            paint.set_color_rgba8(r, g, b, 255);
            let half = side as f32 / 2.;
            let circle = PathBuilder::from_circle(half, half, half).unwrap();
            let place = Transform::identity();
            dot.fill_path(&circle, &paint, FillRule::Winding, place, None);
            let left = line.right - measure(dc, fonts.small, state) - px(6) - side;
            blend(dc, &dot, left, (line.top + line.bottom - side) / 2 + px(1));
            (line.top, line.bottom) = (line.bottom - px(1), line.bottom + px(17));
            write(dc, fonts.small, muted, detail, line, DT_LEFT);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn item(
        &self,
        dc: HDC,
        rect: RECT,
        place: &Place,
        item: &Item,
        more: bool,
        selected: bool,
        fonts: &Fonts,
        px: &impl Fn(i32) -> i32,
    ) {
        let on = on_accent(self.accent);
        let pick = |color| if selected { on } else { color };
        let ink = pick(self.color(INK, WHITE));
        let muted = pick(self.color([83, 92, 105], [173, 182, 196]));
        // SAFETY: the caller owns the DC and restores it.
        unsafe {
            if selected {
                let mut hover = rect;
                InflateRect(&mut hover, -px(4), -px(1));
                bevel(dc, hover, px(6), rgb(self.accent));
            }
            let picture = |picture: Picture, side: i32, left: i32, color| {
                let image = picture.draw(px(side) as u32, color);
                blend(dc, &image, left, (rect.top + rect.bottom - px(side)) / 2);
            };
            let mut left = rect.left + px(INSET);
            if item.checked {
                let color = pick(self.strong());
                picture(Picture::Symbol(Icon::Check), CHECK, left, color);
            }
            left += px(CHECK + 8);
            picture(item.picture, ICON, left, ink);
            let mut line = rect;
            line.left += px(TEXT);
            line.right -= px(INSET);
            if more {
                let left = line.right - px(CHECK);
                picture(Picture::Symbol(Icon::ChevronRight), CHECK, left, muted);
                line.right = left - px(GAP);
            }
            let [text, key] = place.text(item);
            if !key.is_empty() {
                let mut cap = line;
                // Leave room for the name beside a long combination.
                let width = measure(dc, fonts.small, &key) + px(16);
                cap.left = cap.right - width.clamp(px(40), px(180));
                cap.top = (rect.top + rect.bottom - px(22)) / 2;
                cap.bottom = cap.top + px(22);
                let plate = if selected {
                    INK
                } else {
                    self.color(WHITE, [55, 63, 76])
                };
                bevel(dc, cap, px(4), rgb(plate));
                let color = if selected { WHITE } else { ink };
                write(dc, fonts.small, color, &key, cap, DT_CENTER);
                line.right = cap.left - px(GAP);
            }
            if let Some(detail) = item.detail {
                let middle = (rect.top + rect.bottom) / 2;
                let mut below = line;
                (below.top, below.bottom) = (middle + px(1), middle + px(18));
                write(dc, fonts.small, muted, &utf16(tr(detail)), below, DT_LEFT);
                (line.top, line.bottom) = (middle - px(18), middle + px(1));
            }
            write(dc, fonts.text, ink, &text, line, DT_LEFT);
        }
    }
}

impl Place {
    /// The text without the detail, and the shortcut. Windows has the latest,
    /// since the text of the preview can change.
    unsafe fn text(&self, item: &Item) -> [Vec<u16>; 2] {
        let mut buffer = [0u16; 512];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STRING,
            dwTypeData: buffer.as_mut_ptr(),
            cch: buffer.len() as u32,
            ..Default::default()
        };
        // SAFETY: the menu outlives its painter's use of it.
        if unsafe { GetMenuItemInfoW(self.menu, self.position, 1, &mut info) } == 0 {
            return [vec![], vec![]];
        }
        let text = String::from_utf16_lossy(&buffer[..info.cch as usize]);
        let (mut name, key) = text.split_once('\t').unwrap_or((&text, ""));
        if item.detail.is_some() {
            name = name.rsplit_once(DETAIL).map_or(name, |(name, _)| name);
        }
        [name.replace("&&", "&"), key.into()].map(|text| utf16(&text))
    }
}

/// The menu font of the system in the sizes of the menu.
struct Fonts {
    text: HFONT,
    bold: HFONT,
    small: HFONT,
}

impl Fonts {
    unsafe fn new(dpi: u32) -> Self {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        // SAFETY: Windows fills in our structure.
        unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                dpi,
            );
        }
        // The usual height is 12 pixels, more with larger text.
        let font = |height: i32, weight: u32| {
            let mut font = metrics.lfMenuFont;
            font.lfHeight = font.lfHeight * height / 12;
            font.lfWeight = weight as i32;
            // SAFETY: the description is complete.
            unsafe { CreateFontIndirectW(&font) }
        };
        Self {
            text: font(13, FW_NORMAL),
            bold: font(14, FW_SEMIBOLD),
            small: font(12, FW_NORMAL),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.text, self.bold, self.small] {
            // SAFETY: no DC uses the fonts anymore.
            unsafe { DeleteObject(font) };
        }
    }
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

unsafe fn measure(dc: HDC, font: HFONT, text: &[u16]) -> i32 {
    // An empty slice has no valid address for Windows to read.
    if text.is_empty() {
        return 0;
    }
    let mut size = RECT::default();
    let flags = DT_SINGLELINE | DT_CALCRECT | DT_NOPREFIX;
    // SAFETY: the caller owns the DC.
    unsafe {
        let old = SelectObject(dc, font);
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut size, flags);
        SelectObject(dc, old);
    }
    size.right
}

unsafe fn write(dc: HDC, font: HFONT, color: [u8; 3], text: &[u16], mut rect: RECT, align: u32) {
    if text.is_empty() {
        return;
    }
    let flags = align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    // SAFETY: the caller owns the DC.
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, rgb(color));
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, flags);
        SelectObject(dc, old);
    }
}

unsafe fn fill(dc: HDC, rect: RECT, color: [u8; 3]) {
    // SAFETY: the caller owns the DC.
    unsafe {
        SetDCBrushColor(dc, rgb(color));
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
    }
}

unsafe fn blend(dc: HDC, image: &Pixmap, x: i32, y: i32) {
    let (width, height) = (image.width() as i32, image.height() as i32);
    let mut data = image.data().to_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the bitmap has the size of the data. It is ours until the end.
    unsafe {
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            return;
        }
        copy_nonoverlapping(data.as_ptr(), bits.cast(), data.len());
        let source = CreateCompatibleDC(dc);
        let old = SelectObject(source, bitmap);
        let over = BLENDFUNCTION {
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        AlphaBlend(dc, x, y, width, height, source, 0, 0, width, height, over);
        SelectObject(source, old);
        DeleteDC(source);
        DeleteObject(bitmap);
    }
}

unsafe extern "system" fn paint(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    painter: usize,
) -> isize {
    // SAFETY: the Windows menu manager supplies the corresponding structure
    // and drawing DC for the duration of these two synchronous messages. The
    // tray keeps the painter as long as this subclass has it.
    unsafe {
        if w == 0 && l != 0 && matches!(msg, WM_MEASUREITEM | WM_DRAWITEM) {
            let painter = &*(painter as *const Painter);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let px = |v: i32| (v * dpi as i32 + 48) / 96;
            if msg == WM_MEASUREITEM {
                let m = &mut *(l as *mut MEASUREITEMSTRUCT);
                if m.CtlType == ODT_MENU
                    && let Some(place) = painter.rows.get(m.itemData)
                {
                    let fonts = Fonts::new(dpi);
                    let dc = GetDC(hwnd);
                    m.itemWidth = painter.width(dc, place, &fonts, &px) as u32;
                    m.itemHeight = px(painter.height(&place.look)) as u32;
                    ReleaseDC(hwnd, dc);
                    return 1;
                }
            } else {
                let d = &*(l as *const DRAWITEMSTRUCT);
                if d.CtlType == ODT_MENU {
                    painter.draw(d, &Fonts::new(dpi), &px);
                    return 1;
                }
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

unsafe fn bevel(dc: HDC, rect: RECT, cut: i32, color: u32) {
    let RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    } = rect;
    let mut outline = [
        (l + cut, t),
        (r - cut, t),
        (r, t + cut),
        (r, b - cut),
        (r - cut, b),
        (l + cut, b),
        (l, b - cut),
        (l, t + cut),
    ]
    .map(|(x, y)| POINT { x, y });
    let [red, green, blue, _] = color.to_le_bytes();
    let vertex = |x, y, delta| {
        let channel = |c: u8| u16::from(c.saturating_add_signed(delta)) << 8;
        TRIVERTEX {
            x,
            y,
            Red: channel(red),
            Green: channel(green),
            Blue: channel(blue),
            Alpha: 0,
        }
    };
    let stops = [vertex(l, t, 0), vertex(r, b, -16)];
    let fill = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    // SAFETY: The vertices and mesh outlive both synchronous calls. Restore
    // the caller's clipping region before painting text and icons.
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 {
            // Windows can paint into a buffer with another origin, and a
            // region knows nothing of that.
            LPtoDP(dc, outline.as_mut_ptr(), outline.len() as i32);
            let clip = CreatePolygonRgn(outline.as_ptr(), outline.len() as i32, WINDING);
            if !clip.is_null() {
                ExtSelectClipRgn(dc, clip, RGN_AND);
                DeleteObject(clip);
            }
            if GradientFill(
                dc,
                stops.as_ptr(),
                2,
                (&raw const fill).cast(),
                1,
                GRADIENT_FILL_RECT_V,
            ) == 0
            {
                // Some remote desktop DCs provide only basic GDI operations.
                SetDCBrushColor(dc, color);
                FillRect(dc, &rect, GetStockObject(DC_BRUSH));
            }
            RestoreDC(dc, saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bevel_clips_corners_and_restores_the_drawing_region() {
        // SAFETY: A private offscreen bitmap belongs to this test, with no
        // real menu or visible window. Deselect it before deleting it.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let bitmap = CreateBitmap(40, 24, 1, 32, std::ptr::null());
            assert!(!dc.is_null() && !bitmap.is_null());
            let original = SelectObject(dc, bitmap);
            PatBlt(dc, 0, 0, 40, 24, BLACKNESS);
            let rect = RECT {
                left: 0,
                top: 0,
                right: 40,
                bottom: 24,
            };
            bevel(dc, rect, 5, rgb(SIGNAL));
            let corner = GetPixel(dc, 0, 0);
            let top = GetPixel(dc, 20, 1);
            let bottom = GetPixel(dc, 20, 22);
            let restored = PtVisible(dc, 0, 0);
            SelectObject(dc, original);
            DeleteObject(bitmap);
            DeleteDC(dc);
            assert_eq!(corner, 0);
            assert!(top & 255 > bottom & 255);
            assert!(bottom & 255 > 200);
            assert_ne!(restored, 0);
        }
    }

    /// Opens the real menu for a moment and saves what the screen shows.
    /// Without a tray icon click it takes neither the focus nor any key.
    #[test]
    #[ignore = "shows a real tray icon and its menu"]
    fn windows_menu_smoke() {
        use crate::menu::tests::sample;
        use windows_sys::Win32::UI::HiDpi::*;

        const NONE: usize = usize::MAX;
        std::thread_local! {
            static SHOT: std::cell::RefCell<(u32, usize, String)> = Default::default();
        }
        unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> i32 {
            let mut name = [0u16; 16];
            // SAFETY: the vector outlives this synchronous callback.
            unsafe {
                let length = GetClassNameW(hwnd, name.as_mut_ptr(), 16);
                if String::from_utf16_lossy(&name[..length as usize]) == "#32768"
                    && IsWindowVisible(hwnd) != 0
                {
                    (*(list as *mut Vec<HWND>)).push(hwnd);
                }
            }
            1
        }
        unsafe fn save(file: &str) {
            // SAFETY: private bitmaps, and a DC of the whole screen to read.
            unsafe {
                let mut menus: Vec<HWND> = vec![];
                let thread = windows_sys::Win32::System::Threading::GetCurrentThreadId();
                EnumThreadWindows(thread, Some(collect), &raw mut menus as LPARAM);
                assert!(!menus.is_empty(), "no menu for {file}");
                for (index, hwnd) in menus.into_iter().enumerate() {
                    let mut r = RECT::default();
                    GetWindowRect(hwnd, &mut r);
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    let screen = GetDC(null_mut());
                    let dc = CreateCompatibleDC(screen);
                    let bitmap = CreateCompatibleBitmap(screen, w, h);
                    let old = SelectObject(dc, bitmap);
                    BitBlt(dc, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
                    SelectObject(dc, old);
                    let mut info = BITMAPINFO::default();
                    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    info.bmiHeader.biWidth = w;
                    info.bmiHeader.biHeight = -h;
                    info.bmiHeader.biPlanes = 1;
                    info.bmiHeader.biBitCount = 32;
                    let mut image = Pixmap::new(w as u32, h as u32).unwrap();
                    let bits = image.data_mut().as_mut_ptr().cast();
                    GetDIBits(dc, bitmap, 0, h as u32, bits, &mut info, DIB_RGB_COLORS);
                    for p in image.data_mut().as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                        p[3] = 255;
                    }
                    image.save_png(format!("{file}-{index}.png")).unwrap();
                    DeleteDC(dc);
                    DeleteObject(bitmap);
                    ReleaseDC(null_mut(), screen);
                }
            }
        }
        unsafe extern "system" fn step(hwnd: HWND, _: u32, _: usize, _: u32) {
            let (tick, down, file) = SHOT.with_borrow_mut(|shot| {
                shot.0 += 1;
                shot.clone()
            });
            // SAFETY: the menu loop of this thread reads these keys. They
            // never go through the keyboard.
            unsafe {
                let press = |key: u16| PostMessageW(hwnd, WM_KEYDOWN, key.into(), 0);
                match tick {
                    2 if down != NONE => {
                        (0..down).for_each(|_| {
                            press(0x28);
                        });
                    }
                    4 if down != NONE => {
                        press(0x27);
                    }
                    8 => {
                        save(&file);
                        EndMenu();
                    }
                    _ => {}
                }
            }
        }

        let folder = std::env::var("KEYWAVE_PREVIEW_DIR").expect("a folder for the pictures");
        // SAFETY: every window and menu belongs to this thread.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let icon = tray_icon::TrayIconBuilder::new()
            .with_icon(crate::artwork::icon(None))
            .build()
            .unwrap();
        let mut idle = sample();
        idle.local = "Zenith".into();
        idle.target = "MacBook Pro".into();
        idle.light = false;
        idle.accent = SIGNAL;
        idle.sound = true;
        for (device, name) in
            (idle.devices.iter_mut()).zip(["Living room", "MacBook Pro", "Office", "Workshop"])
        {
            device.name = name.into();
        }
        let sending = crate::Status {
            light: true,
            sending: Some([1; 32]),
            update_status: Some(crate::UpdateStatus::Available),
            ..idle.clone()
        };
        let paused = crate::Status {
            paused: true,
            ..idle.clone()
        };
        // The submenu is the fifth row, after the status.
        for (name, status, down) in [
            ("dark", &idle, NONE),
            ("light", &sending, NONE),
            ("paused", &paused, NONE),
            ("more", &idle, 5),
        ] {
            let preview = menu::preview_item();
            let menu = menu::build(Some(status), &preview, &mut vec![]).unwrap();
            let _look = style(&icon, &menu, status).expect("no high contrast");
            SHOT.set((0, down, format!("{folder}/{name}")));
            let hwnd = icon.window_handle();
            // SAFETY: the menu and its look stay until tracking ends.
            unsafe {
                let timer = SetTimer(hwnd, 77, 120, Some(step));
                let mut area = RECT::default();
                SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
                let flags = TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD;
                let popup = menu.hpopupmenu() as HMENU;
                TrackPopupMenuEx(
                    popup,
                    flags,
                    area.right,
                    area.bottom,
                    hwnd,
                    std::ptr::null(),
                );
                KillTimer(hwnd, timer);
            }
        }
    }
}
