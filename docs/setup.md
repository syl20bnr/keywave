# Installing Keywave

Download a package from [GitHub Releases](https://github.com/syl20bnr/keywave/releases) and follow the steps below for your system.

| Platform | Install | Portable download |
| --- | --- | --- |
| Windows x64 | Run the per-user `-setup.exe` installer. | Standalone `.exe` |
| macOS on Apple silicon | Open the `.dmg` and drag Keywave to Applications. | Zipped `Keywave.app` |
| Linux x86-64 | Use `sudo pacman -U ./Keywave-linux-x86_64.pkg.tar.zst` on Omarchy or Arch, or `sudo apt install ./Keywave-linux-x86_64.deb` on Ubuntu 24.04 or compatible systems. | Extract the `.tar.gz` and run `./keywave-linux/bin/keywave`. |

See [release signing and checksums](releases.md) for how packages are built. Releases without signing credentials use unsigned Windows binaries and ad-hoc macOS signatures.

## Windows 11

Launch **Keywave.exe** and look in the notification area, including hidden icons. If Windows Firewall prompts, allow access on your **private** network. Run as your regular user. Windows [restricts simulated input](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput) into elevated apps and protected desktops.

## macOS 27

Move **Keywave.app** into Applications before granting access. In Keywave, click **Open** beside **Accessibility** and [Input Monitoring](https://support.apple.com/guide/mac-help/mchl4cedafb6/27/mac/27). Turn on Keywave in each pane, then return to Keywave to refresh the status. If access doesn’t update, quit and reopen the app. Allow [Local Network](https://support.apple.com/guide/mac-help/mchla4f49138/27/mac/27) when macOS asks. If the top row controls media, hold <kbd>Fn</kbd> with <kbd>F8</kbd>, <kbd>F9</kbd> or <kbd>F10</kbd>.

## Linux (Omarchy 4)

Run in a Hyprland session with the [system tray](https://github.com/omacom/omarchy/blob/quattro/shell/plugins/bar/README.md) enabled. The icon may live in the tray drawer. Keywave uses Wayland layer-shell for feedback, evdev for physical keyboards and mice, and [uinput](https://docs.kernel.org/input/uinput.html) for a virtual keyboard and mouse.

Your desktop user needs read/write access to `/dev/uinput` and read access to each keyboard and mouse you want to share. For a temporary setup, load the module and identify the devices.

```sh
sudo modprobe uinput
ls -l /dev/input/by-id/*-event-kbd /dev/input/by-id/*-event-mouse
```

Replace `YOUR-KEYBOARD` and `YOUR-MOUSE` with the matching device names. Grant access only to devices you intend to share.

```sh
sudo setfacl -m "u:$(id -un):rw" /dev/uinput
sudo setfacl -m "u:$(id -un):r" /dev/input/by-id/YOUR-KEYBOARD-event-kbd
sudo setfacl -m "u:$(id -un):r" /dev/input/by-id/YOUR-MOUSE-event-mouse
```

Run `keywave` after installing a package, `./keywave-linux/bin/keywave` after extracting the tarball, or `./dist/keywave-linux/bin/keywave` after building from source.

Those permissions apply to other processes running as your user, too. Avoid granting everyone access or running Keywave as root. Device permissions may reset on reboot or reconnect. For persistent access, use a device-specific [udev rule](https://wiki.archlinux.org/title/Udev).

On Linux, the next-computer shortcut switches on release while local. Local applications can also see the two shortcuts before Keywave grabs the keyboard. Release other keys and mouse buttons before switching. Keywave shares relative mice. Absolute touchpads and tablets stay local. Keep a keyboard available for shortcuts in mouse-only mode. Single-device modes require separate input nodes. The optional switch sounds use `pw-play`, `paplay` or `aplay`.

### Floating window on Omarchy

If Keywave opens tiled or has two title bars, add this [window rule](https://wiki.hypr.land/configuring/core/rules/window-rules/) at the end of `~/.config/hypr/hyprland.lua`. It centers Keywave as a floating window and keeps only its own frame.

```lua
o.window("^keywave$", {
  float = true,
  center = true,
  decorate = false,
  border_size = 0,
  no_shadow = true,
  ["hyprbars:no_bar"] = hl.plugin and hl.plugin.hyprbars and true or nil,
})
```

Run `hyprctl reload` and check `hyprctl configerrors`. Close the Keywave window and reopen it from the tray to apply the floating rule.
