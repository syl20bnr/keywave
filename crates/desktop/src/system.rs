//! The color scheme chosen in the settings of the desktop.

/// Follow the menu bar convention on macOS and Omarchy. Other desktops
/// keep the colored tile unless the user opts into monochrome.
pub fn default_monochrome_tray() -> bool {
    #[cfg(target_os = "linux")]
    {
        static OMARCHY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *OMARCHY.get_or_init(|| {
            std::env::var_os("OMARCHY_PATH").is_some()
                || std::fs::read_to_string("/etc/os-release").is_ok_and(|release| {
                    release
                        .lines()
                        .any(|line| matches!(line, "ID=omarchy" | "ID=\"omarchy\""))
                })
        })
    }
    #[cfg(not(target_os = "linux"))]
    cfg!(target_os = "macos")
}

/// Whether the desktop uses light windows. Reads the setting anew each time,
/// so call it from a thread that may wait.
pub fn system_light() -> bool {
    light().unwrap_or(true)
}

/// Whether the taskbar is light. Windows has a setting of its own for it.
pub fn taskbar_light() -> bool {
    #[cfg(windows)]
    let light = personalize(windows_sys::core::w!("SystemUsesLightTheme"));
    #[cfg(not(windows))]
    let light = light();
    light.unwrap_or(true)
}

#[cfg(target_os = "macos")]
fn light() -> Option<bool> {
    use objc2_foundation::{NSUserDefaults, ns_string};
    // The key exists only while the dark appearance is active, also when
    // macOS switches automatically.
    let style =
        NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleInterfaceStyle"));
    Some(style.is_none_or(|style| style.to_string() != "Dark"))
}

#[cfg(windows)]
fn light() -> Option<bool> {
    personalize(windows_sys::core::w!("AppsUseLightTheme"))
}

/// Read a switch of the color settings.
#[cfg(windows)]
fn personalize(name: windows_sys::core::PCWSTR) -> Option<bool> {
    use windows_sys::{
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        core::w,
    };
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: callers pass a static, NUL-terminated name like the path, and `size` is the
    // size of `value`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &raw mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value != 0)
}

/// Ask the desktop portal, which GNOME, KDE and others provide.
#[cfg(target_os = "linux")]
fn light() -> Option<bool> {
    use std::sync::OnceLock;
    use zbus::{
        blocking::Connection,
        zvariant::{OwnedValue, Value},
    };
    static BUS: OnceLock<Option<Connection>> = OnceLock::new();
    let bus = BUS.get_or_init(|| Connection::session().ok()).as_ref()?;
    let reply = bus
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    // Older portals wrap the answer in a second variant.
    let mut value: &Value<'_> = &value;
    while let Value::Value(inner) = value {
        value = inner;
    }
    // 1 prefers dark, 2 prefers light and 0 has no preference.
    Some(!matches!(value, Value::U32(1)))
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn follows_the_appearance_of_the_desktop() {
        let style = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
            .unwrap();
        assert_eq!(super::system_light(), style.stdout != b"Dark\n");
    }
}
