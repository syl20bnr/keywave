//! Keep AppKit's menu tracking, keyboard navigation and accessibility. Only
//! the non-interactive status header needs its own view.
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSControlStateValueOn, NSFont, NSImage, NSMenu, NSMenuItem, NSTextField};
use objc2_foundation::NSString;
use relay_keyboard::Shortcut;
use tray_icon::menu::{
    ContextMenu, Error, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
    accelerator::{Accelerator, Code, Modifiers},
};

use crate::{Availability, Status, menu::label, tr};

#[path = "header.rs"]
mod header;

fn native(menu: &Menu) -> &NSMenu {
    // SAFETY: Menu owns its NSMenu for the lifetime of this borrow and can
    // only be constructed on the main thread.
    unsafe { &*menu.ns_menu().cast::<NSMenu>() }
}

fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}

fn computer_icon(os: Option<&str>, fallback: &str) -> Option<Retained<NSImage>> {
    crate::artwork::os_logo(os)
        .and_then(super::icon::template)
        .or_else(|| symbol(fallback))
}

fn append(
    menu: &Menu,
    item: &dyn IsMenuItem,
    image: Option<Retained<NSImage>>,
) -> Result<Retained<NSMenuItem>, Error> {
    menu.append(item)?;
    Ok(decorate_last(native(menu), image))
}

// A Submenu gets a separate NSMenu instance for each parent. Apply symbols
// to the actual attached rows, after each append has succeeded.
fn decorate_last(parent: &NSMenu, image: Option<Retained<NSImage>>) -> Retained<NSMenuItem> {
    let row = parent.itemAtIndex(parent.numberOfItems() - 1).unwrap();
    row.setImage(image.as_deref());
    if objc2::available!(macos = 27.0) {
        // SAFETY: macOS 27 introduced this NSInteger property, not yet
        // in objc2-app-kit. NSMenuItemImageVisibilityVisible is 1.
        unsafe {
            let _: () = objc2::msg_send![&*row, setPreferredImageVisibility: 1isize];
        }
    }
    row
}

fn action(menu: &Menu, id: &str, title: &str, icon: &str) -> Result<(), Error> {
    append(
        menu,
        &MenuItem::with_id(id, tr(title), true, None),
        symbol(icon),
    )?;
    Ok(())
}

/// A hint beside the row. AppKit can't draw every key.
fn hint(shortcut: Shortcut) -> Option<Accelerator> {
    shortcut.to_string().replace(' ', "").parse().ok()
}

// Keep a wide name from stretching the whole menu. Preserve a distinctive
// suffix, truncate at grapheme boundaries and offer the full name on hover.
fn fit_name(row: &NSMenuItem) {
    let name = row.title();
    if name.length() < 12 {
        return;
    }
    let field = NSTextField::labelWithString(&name, MainThreadMarker::from(row));
    field.setFont(Some(&NSFont::menuFontOfSize(0.)));
    field.sizeToFit();
    let tail = name
        .rangeOfComposedCharacterSequenceAtIndex(name.length() - 4)
        .location;
    let mut end = tail;
    while field.frame().size.width > 180. && end > 0 {
        end = name
            .rangeOfComposedCharacterSequenceAtIndex(end - 1)
            .location;
        let short = format!(
            "{}…{}",
            name.substringToIndex(end),
            name.substringFromIndex(tail)
        );
        field.setStringValue(&NSString::from_str(&short));
        field.sizeToFit();
    }
    if end != tail {
        row.setTitle(&field.stringValue());
        row.setToolTip(Some(&name));
    }
}

fn describe(row: &NSMenuItem, detail: &str) {
    fit_name(row);
    if objc2::available!(macos = 14.4) {
        row.setSubtitle(Some(&NSString::from_str(tr(detail))));
    } else {
        row.setTitle(&NSString::from_str(&format!(
            "{} · {}",
            row.title(),
            tr(detail)
        )));
    }
}

fn computers(
    menu: &Menu,
    s: &Status,
    destinations: &mut Vec<(MenuId, [u8; 32])>,
) -> Result<(), Error> {
    let home = MenuItem::with_id("home", label(&s.local), true, hint(s.home));
    let row = append(
        menu,
        &home,
        computer_icon(Some(std::env::consts::OS), "laptopcomputer"),
    )?;
    if s.sending.is_none() && s.receiving.is_none() {
        row.setState(NSControlStateValueOn);
        describe(&row, "This Mac");
    } else {
        describe(&row, "Return here");
    }

    let (connected, others): (Vec<_>, Vec<_>) = s
        .devices
        .iter()
        .partition(|d| d.availability == Availability::Connected);
    for d in &connected {
        let item = MenuItem::new(label(&d.name), true, d.shortcut.and_then(hint));
        let row = append(menu, &item, computer_icon(d.os.as_deref(), "display"))?;
        fit_name(&row);
        if s.sending == Some(d.id) {
            // Keep the current destination legible, but never restart its
            // route (or resend the clipboard) by choosing it again.
            row.setState(NSControlStateValueOn);
        } else {
            destinations.push((item.id().clone(), d.id));
        }
    }
    if !connected.is_empty() {
        let next = MenuItem::with_id("next", tr("Next computer"), true, hint(s.next));
        append(menu, &next, symbol("arrow.right.to.line"))?;
    }

    if !others.is_empty() {
        let more = Submenu::new(
            format!("{} ({})", tr("Other computers"), others.len()),
            true,
        );
        let row = append(menu, &more, symbol("desktopcomputer.and.macbook"))?;
        let submenu = row.submenu().unwrap();
        for d in others {
            let (detail, fallback) = match d.availability {
                Availability::Connected => continue,
                Availability::ReceiveOnly => ("Receive only", "arrow.down.left.circle"),
                Availability::Nearby => ("Nearby", "antenna.radiowaves.left.and.right"),
                Availability::Waiting => ("Waiting for approval", "clock"),
                Availability::Offline => ("Offline", "moon"),
            };
            more.append(&MenuItem::with_id("computers", label(&d.name), true, None))?;
            let image = computer_icon(d.os.as_deref(), fallback);
            describe(&decorate_last(&submenu, image), detail);
        }
        more.append(&PredefinedMenuItem::separator())?;
        more.append(&MenuItem::with_id(
            "computers",
            tr("Manage computers…"),
            true,
            None,
        ))?;
        decorate_last(&submenu, symbol("gearshape"));
    }
    menu.append(&PredefinedMenuItem::separator())
}

pub(crate) fn build(
    status: Option<&Status>,
    preview: &MenuItem,
    destinations: &mut Vec<(MenuId, [u8; 32])>,
) -> Result<Menu, Error> {
    let menu = Menu::new();
    if let Some(s) = status {
        menu.append(&MenuItem::new("Keywave", false, None))?;
        let parent = native(&menu);
        let header = header::view(s, MainThreadMarker::from(parent));
        parent.itemAtIndex(0).unwrap().setView(Some(&header));
        menu.append(&PredefinedMenuItem::separator())?;

        if s.setup {
            action(&menu, "computers", "Finish setup…", "wand.and.stars")?;
        } else if s.input_blocked {
            action(&menu, "computers", "Review permissions…", "lock.shield")?;
            action(&menu, "retry", "Check and resume", "play.circle")?;
        } else if s.paused {
            action(&menu, "retry", "Resume sharing", "play.circle")?;
        } else {
            computers(&menu, s, destinations)?;
            action(&menu, "pause", "Pause sharing", "pause.circle")?;
        }
        if !s.setup {
            append(&menu, preview, symbol("rectangle.on.rectangle"))?;
            action(&menu, "clipboard-folder", "Open clipboard folder", "folder")?;
            for (title, icon, enabled, on, off) in [
                (
                    "Sound on switch",
                    "speaker.wave.2",
                    s.sound,
                    "sound-on",
                    "sound-off",
                ),
                (
                    "Show input direction",
                    "arrow.left.arrow.right",
                    s.show_focus,
                    "focus-on",
                    "focus-off",
                ),
            ] {
                let item = MenuItem::with_id(if enabled { off } else { on }, tr(title), true, None);
                let row = append(&menu, &item, symbol(icon))?;
                if enabled {
                    row.setState(NSControlStateValueOn);
                }
            }
        }
        menu.append(&PredefinedMenuItem::separator())?;
    }

    let command = |code| Some(Accelerator::new(Modifiers::META, code));
    if !status.is_some_and(|s| s.setup) {
        action(&menu, "open", "Open Keywave", "macwindow")?;
        let settings = MenuItem::with_id("settings", tr("Settings…"), true, command(Code::Comma));
        append(&menu, &settings, symbol("gearshape"))?;
    }
    if let Some(update) = status.and_then(|s| s.update_status) {
        action(&menu, "update-status", update.label(), "arrow.down.circle")?;
    } else {
        action(
            &menu,
            "update",
            "Check for update…",
            "arrow.triangle.2.circlepath",
        )?;
    }
    menu.append(&PredefinedMenuItem::separator())?;
    let quit = MenuItem::with_id("quit", tr("Quit Keywave"), true, command(Code::KeyQ));
    append(&menu, &quit, symbol("power"))?;
    Ok(menu)
}
