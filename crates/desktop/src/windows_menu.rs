//! Keep Win32 menu tracking, accessibility and command dispatch. Only the
//! measurement and paint of Keywave's own popup items belong to us.
use crate::artwork::{INK, SIGNAL, SILVER, WHITE, on_accent};
use std::mem::size_of;
use tray_icon::menu::{ContextMenu, Menu};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Controls::*,
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

fn rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_le_bytes([r, g, b, 0])
}

fn background(light: bool) -> u32 {
    rgb(if light { SILVER } else { INK })
}

const ROW: i32 = 40;
const INSET: i32 = 16;
const ICON: i32 = 16;
const GAP: i32 = 12;

// The menu borrows this brush until the tray replaces or destroys the menu.
pub struct MenuBrush(HBRUSH);

impl Drop for MenuBrush {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

pub fn style(icon: &tray_icon::TrayIcon, menu: &Menu, status: &crate::Status) -> Option<MenuBrush> {
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let hwnd = icon.window_handle();
    let value = rgb(status.accent) as usize | ((status.light as usize) << 24);
    // SAFETY: both handles belong to this UI thread. The subclass stores
    // only packed colors and expires with the tray window.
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
            return None;
        }
        if SetWindowSubclass(hwnd, Some(paint), 1, value) == 0 {
            return None;
        }
        let brush = MenuBrush(CreateSolidBrush(background(status.light)));
        let popup = menu.hpopupmenu() as HMENU;
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS | MIM_STYLE,
            dwStyle: MNS_NOCHECK,
            hbrBack: brush.0,
            ..Default::default()
        };
        SetMenuInfo(popup, &info);
        prepare(popup);
        Some(brush)
    }
}

unsafe fn prepare(menu: HMENU) {
    // SAFETY: menu and all of its submenus are live and not tracking yet.
    unsafe {
        for i in 0..GetMenuItemCount(menu).max(0) as u32 {
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_SUBMENU | MIIM_BITMAP,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, i, 1, &mut item) == 0 {
                continue;
            }
            if !item.hSubMenu.is_null() {
                prepare(item.hSubMenu);
            }
            // Zero denotes a divider. Read labels by position at paint time
            // so a change to the overlay status is immediately visible.
            item.dwItemData = if item.fType & MFT_SEPARATOR != 0 {
                0
            } else {
                i as usize + 1
            };
            item.fMask = MIIM_FTYPE | MIIM_DATA;
            // Win32 otherwise measures icon rows at the bitmap height. The
            // unused checkmark slot keeps the menu-owned image for painting.
            if !item.hbmpItem.is_null() {
                item.hbmpChecked = item.hbmpItem;
                item.hbmpItem = std::ptr::null_mut();
                item.fMask |= MIIM_BITMAP | MIIM_CHECKMARKS;
            }
            item.fType |= MFT_OWNERDRAW;
            SetMenuItemInfoW(menu, i, 1, &item);
        }
    }
}

unsafe extern "system" fn paint(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    colors: usize,
) -> isize {
    // SAFETY: the Windows menu manager supplies the corresponding structure
    // and drawing DC for the duration of these two synchronous messages.
    unsafe {
        if w == 0 && l != 0 && matches!(msg, WM_MEASUREITEM | WM_DRAWITEM) {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let px = |v: i32| (v * dpi + 48) / 96;
            if msg == WM_MEASUREITEM {
                let m = &mut *(l as *mut MEASUREITEMSTRUCT);
                if m.CtlType == ODT_MENU {
                    m.itemWidth = px(336) as u32;
                    m.itemHeight = px(if m.itemData == 0 { GAP } else { ROW }) as u32;
                    return 1;
                }
            } else {
                let d = &*(l as *const DRAWITEMSTRUCT);
                if d.CtlType == ODT_MENU {
                    draw(d, colors as u32, px);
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
    let outline = [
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

unsafe fn draw(d: &DRAWITEMSTRUCT, colors: u32, px: impl Fn(i32) -> i32) {
    let light = colors >> 24 != 0;
    let accent = colors & 0xffffff;
    let [r, g, b, _] = accent.to_le_bytes();
    let selected = d.itemState & ODS_SELECTED != 0;
    let disabled = d.itemState & (ODS_DISABLED | ODS_GRAYED) != 0;
    let dc = d.hDC;
    let mut rect = d.rcItem;
    // SAFETY: the menu owns the bitmap. Restore both DCs before returning.
    unsafe {
        let saved = SaveDC(dc);
        let brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, background(light));
        FillRect(dc, &rect, brush);
        if d.itemData == 0 {
            rect.left += px(INSET);
            rect.right -= px(INSET);
            rect.top = (rect.top + rect.bottom) / 2;
            rect.bottom = rect.top + 1;
            SetDCBrushColor(
                dc,
                if light {
                    rgb([198, 205, 214])
                } else {
                    rgb([69, 76, 86])
                },
            );
            FillRect(dc, &rect, brush);
        } else {
            let mut buf = [0u16; 256];
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_STRING | MIIM_CHECKMARKS | MIIM_SUBMENU,
                dwTypeData: buf.as_mut_ptr(),
                cch: buf.len() as u32,
                ..Default::default()
            };
            if GetMenuItemInfoW(d.hwndItem, d.itemData as u32 - 1, 1, &mut item) == 0 {
                RestoreDC(dc, saved);
                return;
            }
            if selected {
                let mut hover = rect;
                InflateRect(&mut hover, -px(4), -px(2));
                bevel(dc, hover, px(6), accent);
            }
            // Windows overlays a system-colored submenu arrow after WM_DRAWITEM.
            if !item.hSubMenu.is_null() && !light && !selected {
                let mut badge = rect;
                badge.left = rect.right - px(21);
                badge.right -= px(1);
                badge.top += px(10);
                badge.bottom -= px(10);
                bevel(dc, badge, px(3), rgb(SILVER));
            }
            if !item.hbmpChecked.is_null() {
                let src = CreateCompatibleDC(dc);
                let old = SelectObject(src, item.hbmpChecked);
                AlphaBlend(
                    dc,
                    rect.left + px(INSET),
                    (rect.top + rect.bottom - px(ICON)) / 2,
                    px(ICON),
                    px(ICON),
                    src,
                    0,
                    0,
                    16,
                    16,
                    BLENDFUNCTION {
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                        ..Default::default()
                    },
                );
                SelectObject(src, old);
                DeleteDC(src);
            }
            let color = if selected {
                rgb(on_accent([r, g, b]))
            } else if buf[0] == '✓' as u16 {
                if accent == rgb(SIGNAL) {
                    rgb(if light {
                        [185, 20, 38]
                    } else {
                        [255, 104, 117]
                    })
                } else if light {
                    (accent & 0xfefefe) >> 1
                } else {
                    accent
                }
            } else if disabled {
                if light {
                    rgb([83, 92, 105])
                } else {
                    rgb([173, 182, 196])
                }
            } else if light {
                rgb(INK)
            } else {
                rgb(WHITE)
            };
            SetTextColor(dc, color);
            SetBkMode(dc, TRANSPARENT as i32);
            rect.left += px(INSET + ICON + GAP);
            rect.right -= px(INSET);
            let mut text = &buf[..item.cch.min(255) as usize];
            let flags = DT_SINGLELINE | DT_VCENTER | DT_HIDEPREFIX;
            if let Some(split) = text.iter().position(|c| *c == b'\t' as u16) {
                let (label, shortcut) = text.split_at(split);
                let key = &shortcut[1..];
                let mut cap = rect;
                let mut size = RECT::default();
                let measure = DT_SINGLELINE | DT_CALCRECT;
                DrawTextW(dc, key.as_ptr(), key.len() as i32, &mut size, measure);
                // Leave room for the name beside a long combination.
                let width = (size.right + px(16)).clamp(px(40), px(180));
                cap.left = rect.right - width;
                cap.top += px(8);
                cap.bottom -= px(8);
                let fill = if selected {
                    rgb(INK)
                } else if light {
                    rgb(WHITE)
                } else {
                    rgb([55, 63, 76])
                };
                bevel(dc, cap, px(4), fill);
                if selected {
                    SetTextColor(dc, rgb(WHITE));
                }
                DrawTextW(
                    dc,
                    key.as_ptr(),
                    key.len() as i32,
                    &mut cap,
                    flags | DT_CENTER | DT_END_ELLIPSIS,
                );
                SetTextColor(dc, color);
                rect.right = cap.left - px(GAP);
                text = label;
            }
            DrawTextW(
                dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                flags | DT_END_ELLIPSIS,
            );
        }
        RestoreDC(dc, saved);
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
}
