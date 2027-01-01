//! Per-user registration for the tray process and installed app.
use anyhow::Result;

#[cfg(windows)]
pub fn sync(enabled: bool) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW},
        },
        core::w,
    };

    // In-place updates replace the executable without rerunning Inno Setup.
    // Keep this independent of the user's login preference.
    static REFRESH: std::sync::Once = std::sync::Once::new();
    REFRESH.call_once(refresh_installed_version);

    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = w!("Keywave");
    let status = if enabled {
        let exe = std::env::current_exe()?;
        let quote = u16::from(b'"');
        let command: Vec<u16> = std::iter::once(quote)
            .chain(exe.as_os_str().encode_wide())
            .chain([quote, 0])
            .collect();
        // SAFETY: All strings are NUL-terminated and live through the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                REG_SZ,
                command.as_ptr().cast(),
                std::mem::size_of_val(command.as_slice()) as u32,
            )
        }
    } else {
        // SAFETY: Both names are static, NUL-terminated strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) }
    };
    if status == ERROR_SUCCESS || (!enabled && status == ERROR_FILE_NOT_FOUND) {
        return Ok(());
    }
    Err(std::io::Error::from_raw_os_error(status as i32).into())
}

#[cfg(any(windows, test))]
fn needs_version_refresh(
    exe: &std::path::Path,
    location: Option<&std::ffi::OsStr>,
    displayed: Option<&std::ffi::OsStr>,
) -> bool {
    let (Some(location), Some(displayed)) = (location, displayed) else {
        return false;
    };
    let dir = std::path::Path::new(location);
    // Inno writes InstallLocation with a trailing separator. Require the
    // exact parent and installed binary, never a subfolder or portable name.
    dir.is_absolute()
        && exe.parent() == Some(dir)
        && exe
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("Keywave.exe"))
        && displayed != env!("CARGO_PKG_VERSION")
}

#[cfg(windows)]
fn refresh_installed_version() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr};
    use windows_sys::{
        Win32::{Foundation::ERROR_SUCCESS, System::Registry::*},
        core::w,
    };

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\com.syl20bnr.keywave_is1");
    let mut key = ptr::null_mut();
    let access = KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY;
    // SAFETY: Open an existing per-user key only. Keep the same handle for
    // both reads and the conditional write, then close it exactly once.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, access, &mut key) } != ERROR_SUCCESS {
        return;
    }
    let read = |name| {
        let mut buf = vec![0u16; 32768];
        let mut bytes = std::mem::size_of_val(buf.as_slice()) as u32;
        // SAFETY: Names are static wide strings. The supplied byte count
        // covers exactly the writable UTF-16 buffer.
        let status = unsafe {
            RegGetValueW(
                key,
                ptr::null(),
                name,
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS || !bytes.is_multiple_of(2) {
            return None;
        }
        let value = buf[..bytes as usize / 2].strip_suffix(&[0])?;
        (!value.contains(&0)).then(|| OsString::from_wide(value))
    };
    let version = w!("DisplayVersion");
    if needs_version_refresh(
        &exe,
        read(w!("InstallLocation")).as_deref(),
        read(version).as_deref(),
    ) {
        let value: Vec<u16> = env!("CARGO_PKG_VERSION")
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: The slice includes the terminating NUL. Metadata is best
        // effort and a denied write must not prevent login registration.
        unsafe {
            RegSetValueExW(
                key,
                version,
                0,
                REG_SZ,
                value.as_ptr().cast(),
                std::mem::size_of_val(value.as_slice()) as u32,
            );
        }
    }
    // SAFETY: RegOpenKeyExW succeeded and no further access follows.
    unsafe { RegCloseKey(key) };
}

#[cfg(unix)]
pub fn sync(enabled: bool) -> Result<()> {
    use anyhow::Context;
    let dirs = directories::BaseDirs::new().context("Cannot locate your profile folder")?;
    #[cfg(target_os = "linux")]
    let path = dirs.config_dir().join("autostart/keywave.desktop");
    #[cfg(target_os = "macos")]
    let path = dirs
        .home_dir()
        .join("Library/LaunchAgents/com.syl20bnr.keywave.plist");

    let entry = if enabled {
        let exe = std::env::current_exe()?;
        let exe = exe.to_str().context("Keywave's path must be UTF-8")?;
        #[cfg(target_os = "linux")]
        let content = desktop_entry(exe);
        #[cfg(target_os = "macos")]
        let content = launch_agent(exe);
        Some(content)
    } else {
        None
    };
    update_file(&path, entry.as_deref())
}

#[cfg(any(unix, test))]
fn update_file(path: &std::path::Path, entry: Option<&str>) -> Result<()> {
    use std::{fs, io::Write};
    if let Some(content) = entry {
        if fs::read_to_string(path).as_deref().ok() == Some(content) {
            return Ok(());
        }
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(content.as_bytes())?;
        file.persist(path)?;
    } else if let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exe: &str) -> String {
    // Escape the quoted Exec argument before applying desktop string escapes.
    let mut arg = String::new();
    for c in exe.chars() {
        if matches!(c, '"' | '\\' | '$' | '\x60') {
            arg.push('\\');
        }
        if c == '%' {
            arg.push('%');
        }
        arg.push(c);
    }
    let arg = arg
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!("[Desktop Entry]\nType=Application\nName=Keywave\nExec=\"{arg}\"\n")
}

#[cfg(any(target_os = "macos", test))]
fn launch_agent(exe: &str) -> String {
    // A directly executed LaunchAgent inherits daemon scheduling. Let Launch
    // Services start the exact installed app, including renamed/moved bundles.
    let path = std::path::Path::new(exe);
    let bundle = path.ancestors().nth(3).filter(|root| {
        root.extension().is_some_and(|ext| ext == "app")
            && path.parent() == Some(root.join("Contents/MacOS").as_path())
    });
    let (launcher, target) = match bundle.and_then(|root| root.to_str()) {
        Some(app) => ("<string>/usr/bin/open</string><string>-g</string>", app),
        None => ("", exe),
    };
    let target = target
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
    <key>Label</key><string>com.syl20bnr.keywave</string>
    <key>ProgramArguments</key><array>{launcher}<string>{target}</string></array>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_refreshes_the_existing_installed_copy() {
        let root = std::env::temp_dir().join("Test Équipe").join("Keywave");
        let dir = root.join("");
        let app = root.join("Keywave.exe");
        let location = Some(dir.as_os_str());
        let old = Some(std::ffi::OsStr::new("0.0.1"));
        let current = Some(std::ffi::OsStr::new(env!("CARGO_PKG_VERSION")));
        assert!(needs_version_refresh(&app, location, old));
        assert!(!needs_version_refresh(&app, location, current));
        assert!(!needs_version_refresh(&app, None, old));
        assert!(!needs_version_refresh(&app, location, None));
        for other in [
            root.join("Keywave-windows-x86_64.exe"),
            root.join("portable/Keywave.exe"),
            root.with_file_name("Keywave Dev").join("keywave.exe"),
        ] {
            assert!(!needs_version_refresh(&other, location, old));
        }
    }

    #[test]
    fn login_opens_the_installed_bundle_via_launch_services() {
        let agent = launch_agent("/A & B/My Keywave.app/Contents/MacOS/Keywave");
        assert!(agent.contains("<string>/usr/bin/open</string><string>-g</string><string>/A &amp; B/My Keywave.app</string>"));
        assert!(!agent.contains("Contents/MacOS"));
        assert!(!launch_agent("/tmp/target/release/keywave").contains("/usr/bin/open"));
    }

    #[test]
    fn login_files_handle_special_paths_and_repeated_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("autostart/keywave.desktop");
        let entry = desktop_entry("/My Apps/100%/$keywave");
        assert!(entry.contains(r#"Exec="/My Apps/100%%/\\$keywave""#));
        update_file(&path, Some(&entry)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), entry);
        let moved = desktop_entry("/new/keywave");
        update_file(&path, Some(&moved)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), moved);
        update_file(&path, None).unwrap();
        update_file(&path, None).unwrap();
        assert!(!path.exists());
        assert!(launch_agent("/A & B/<app>").contains("<string>/A &amp; B/&lt;app&gt;</string>"));
    }
}
