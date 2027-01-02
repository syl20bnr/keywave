# Keywave changelog

## Unreleased

## 1.5.5

### New

- Copy a file, video or image, switch computers and paste directly into a compatible app. Enable **Include files and images when switching** in **Settings → Peers** on both computers. Automatic transfers support up to 10 MiB per selection and save a copy in the clipboard folder. Use F7 for larger transfers up to 64 MiB.

### Fixes

- Switching now transfers long clipboard text within the 64 MiB transfer limit. Update both computers to go beyond the previous 8 KiB limit.
- Keywave retries clipboard writes when another app has the clipboard open and avoids saving duplicate files when you switch back.

## 1.5.4

### Improvements

- Click an update notification to open the update page, or use × to dismiss it.
- Received clipboard notifications show the saved filename and open the clipboard folder when clicked. For multiple files, the notification shows the first filename and the number of additional files.

## 1.5.3

### Improvements

- On macOS, the Keywave and Glow switch popups and computer picker now animate at up to 120 FPS on supported displays.

### Fixes

- Keywave now opens as a regular macOS app at login, fixing sluggish switch animations after a restart.

## 1.5.2

### New

- On Fedora x86-64, install Keywave with the RPM package and get updates through the app.

### Improvements

- The monochrome tray icon now matches the Keywave logo.

### Fixes

- Switching back to the computer with your keyboard now brings back text copied on the other computer, even with one-way control. Update both computers and enable **Share clipboard text when switching** on both.

## 1.5.1

### Fixes

- When no computers are online, **Settings → Peers** no longer repeats the “Looking for computers” prompt. You can still find discovery tips on **Computers**.

### Maintenance

- Updated Ueye to 0.25.1.

## 1.5.0

### New

- Pair nearby computers from **Settings → Peers** or **Computers**. Choose **Pair** on both computers and compare the codes before approving.
- On Linux, choose which keyboards and mice to share in **Settings → Input → Input devices**. Keywave remembers your choices when you reconnect a device with the same ID.
- Choose a monochrome or color tray icon in **Settings → Style**.

### Improvements

- If no computer connects, Keywave shows how far discovery got and suggests what to check. On macOS, you can open **Local Network** settings from the hint.
- Keywave automatically refreshes discovery every 30 seconds while it has no connections.
- The settings window uses the GPU for smoother scrolling and animations. You can resize it vertically while the controls stay at a fixed width.

### Fixes

- If a firewall blocks the first connection attempt, Keywave tries connecting from the other computer. Update both computers to use this fallback.
- Restarting Keywave immediately after quitting could leave the profile briefly locked on Linux and macOS. Keywave now releases it as the session ends.
- Clicks on text fields now reach them through animated borders.
- The next switch animation starts where the previous wave ended.

### Maintenance

- Updated Ueye to 0.25.0.

## 1.4.0

### New

- `keywave --demo 5` starts Keywave with five made-up computers, to try it on a single one. Use any number from 1 to 16. Switching and sending the clipboard only show what would happen, and your settings stay as they are.
- Set the **Saturation** of the accent color in **Settings → Style**, from gray to twice as vivid. The window, the tray and the overlays use it.

### Changed

- <kbd>F7</kbd> now opens the clipboard picker even when only one computer can receive the clipboard. Press <kbd>Enter</kbd> to send or <kbd>Esc</kbd> to cancel. If several computers are available, all are selected at first. Press <kbd>F7</kbd> again to choose them one at a time or <kbd>Shift</kbd>+<kbd>F7</kbd> to go backward.
- With **Sound on switch**, the switch sound goes on from beat to beat while you choose who gets the clipboard. It plays to its end once you send or cancel.
- A clipboard for several computers shows one notification instead of one for each.
- With the **Keywave** and **Glow** switch overlays, the computers are around this one, all equally far away. **Keywave** has a clipboard in the middle and **Glow** the name of this computer. Waves go from there to every computer that gets the clipboard. **Legacy**, and computers without a graphics card, keep the list.

### Improvements

- The animated clipboard picker supports up to 16 recipients and targets 120 frames per second on Windows.

## 1.3.1

### Improvements

- The tray menu on Windows and Linux has the same rows as the one on macOS. Its top shows the state of Keywave and what it is about, **Settings…** opens the preferences, and **Sound on switch** and **Show input direction** turn on and off right there. Every row has an icon. On Linux the desktop decides how much of this it shows.

### Fixes

- <kbd>F9</kbd> shows only the computer that you return to, with the wave inside its tile, on every computer with this version.
- **Margin between tiles** only changes the space between the tiles, in the preview and in the switch popup. The tiles keep their size, their names and their logos.

## 1.3.0

### New

- Arrange your computers at the end of **Settings → Peers**: drag one onto another and drop it on one of its eight sides, or in the middle to swap them. The switch popup shows them in these places, and its light goes straight from one to the next, also up, down and diagonally. The next computer shortcut goes from left to right, and down each column. **Margin between tiles** sets the space between them. All your computers with this version share it, so you can change it on any of them. The switch sound plays along if it is on, and the waves draw its samples like the popup.
- **Open clipboard folder** in the tray menu opens the folder with the clipboards from your other computers.
- **Settings → Peers** can delete received clipboards after some minutes, hours or days. It is off unless you turn it on, and never touches files that you changed, moved or put there yourself. Files that an older version saved stay.

### Changed

- The arrangement replaces **Cycle order** in **Settings → Input**. An order that you chose there is the start of it.

### Improvements

- The wave in the switch popup goes from the center of one tile to the center of the next, and there is twice as much space between the tiles.
- The names in the switch popup are always above the wave, with a thin outline that keeps them easy to read.

### Fixes

- The tray menu on Windows and Linux shows the shortcut of this computer as **F9** instead of FF9.
- The switch popup shows the computer with the keyboard and mouse even if that computer doesn't accept input itself.

## 1.2.1

### New

- macOS and Linux have the new switch popup too: your computers side by side, with a light that carries the keyboard and mouse from one to the next in time with the switch sound. **Settings → Style** offers the same **Switch overlay** and **Active computer** choices as on Windows.

### Changed

- The Keywave window opens taller, so the settings pages fit without scrolling, and has a higher minimum height. Both are lower on a small screen.
- Keywave draws the switch popup itself on every system. Windows no longer needs the WebView2 runtime for it. A computer without a graphics card shows the previous popup.

### Fixes

- macOS opens the Keywave window in the middle of the screen where you clicked its icon, also when another screen has a different pixel density.

## 1.2.0

### New

- Windows has a new switch popup. Your computers appear side by side, and a light carries the keyboard and mouse from one to the next. The three strands behind it are the bass, the middle and the treble of the switch sound that plays, in time with it. It needs the WebView2 runtime, which Windows 11 includes. Without it, the previous popup appears.
- **Settings → Style** has a **Switch overlay** choice on Windows. **Keywave** draws the computers as the cut metal cards of the app. **Glow** draws them as round neon cards. **Legacy** is the previous popup, with only the name of the computer you switch to.
- The computer you switch to stands out more in the **Keywave** overlay, and the others darken as the wave leaves them. **Settings → Style → Active computer** offers **Heartbeat**, **Spotlight** and **Beacon**, the default.
- **Settings → Style** has an **Overlay size** choice for the switch overlay and the clipboard list. They are now 1.3× as large as before unless you choose another size.
- In the **Keywave** overlay, the name of the computer you switch to moves letter by letter with the sound, with one of the six effects of the previous popup.
- In the **Keywave** overlay, all names have the same size and long ones take two lines. The logo of the system is a watermark behind the name.
- The name of a computer can have up to 12 characters. A longer name stays until you change it, and the overlay shortens it if needed.
- The light that runs around the cards now also runs around the Keywave window.
- Every screen shows who made Keywave at the bottom.
- **Settings → About** has a button to sponsor Keywave and thanks the current sponsors.
- After a week of use, Keywave thanks you on the next switch to another computer and invites you to sponsor it. It asks only once on each computer.
- **Settings → About → Third-party notices** lists the software and fonts in Keywave with their licenses.

## 1.1.4

### Changed

- **Settings → Peers** says what each **Send clipboard to** choice does. The folder for received clipboards has its own section, hidden when the choice is **None**.

### Fixes

- macOS no longer loses its clicks and keys when it withdraws Keywave's permissions, for example after an update. Keywave lets go of the input within about a second and shows which access is missing.
- A paired computer can send its clipboard without **Allow this computer to control mine**. Update the receiving computer.

## 1.1.3

### Fixes

- macOS keeps the Accessibility and Input Monitoring permissions when Keywave updates. Remove Keywave from both lists and add it again one last time after installing this version.

## 1.1.2

### New

- Use any key or combination as a shortcut, such as **Ctrl+Alt+K**. In **Settings → Input**, click a shortcut and press the new one. Shortcuts that go straight to a computer work the same way under **Settings → Peers**.
- The shortcut that sends the clipboard is now in **Settings → Input** too, and its default is **F7** instead of F10. Another key you chose stays, and so does F10 if F7 already does something else.
- Click the popup on the Computers page to play its animation with the switch sound. Quick clicks stay on beat like quick switches.

### Changed

- The wave on the switch popup casts less color on the background.

## 1.1.1

### New

- **Settings → About** names the author of Keywave with a link to their GitHub profile.

## 1.1.0

### New

- The Computers page shows the active computer in the same popup you see when switching. Its glowing wave and name replay every five seconds without sound.
- Choose **System** under **Settings → Style → Background** to follow the light or dark mode of your desktop. New profiles start with it.
- A light in your accent color runs along the frames in the window.
- Keywave has a new icon in the style of the switch popup: a white K over a glowing sound wave. An arrow takes the place of the K while you send or receive input. Every size of the Windows and Linux tray icon is drawn pixel by pixel to stay sharp, in a dark and a light version that follow the taskbar. macOS has its own menu bar icon in the style of the system symbols.
- Media keys act on the computer you control: volume, mute, play/pause, stop, next and previous. Update both computers to use them.
- Press **F10** to send the clipboard of the computer you are using to another one. Text, images and files up to 64 MB travel over the encrypted connection. Turn it on under **Settings → Peers** for all computers or only the ones you select. With several to choose from, a list in the style of the switch popup asks where to send it. Update both computers to use it.
- Received clipboards are ready to paste and saved in **Downloads/Keywave** or a folder you choose.
- Keywave speaks 27 languages: English, Bahasa Indonesia, Čeština, Dansk, Deutsch, Español, Français, Italiano, Magyar, Nederlands, Norsk, Polski, Português, Română, Suomi, Svenska, Tiếng Việt, Türkçe, Ελληνικά, Русский, Українська, हिन्दी, ไทย, 한국어, 日本語, 简体中文 and 繁體中文. New installations start in the language of the system. Change it under **Settings → General**.

## 1.0.7

### New

- With switch sounds enabled, a glowing wave behind the computer's name shows the sound as it plays. It replaces the bars on both sides of the name.
- The computer's name moves with the sound. Each switch picks one of six effects at random: hop, neon, glitch, ripple, swell or fill.
- The popup that names the computer fades in and out when you switch.
- A volume slider in **Settings → Input** sets how loud the switch sounds are. Its handle looks like a mixer fader.
- Choose Groove, Single Saw, Supersaw, Overdrive or Buzzsaw under **Settings → Input → Vibe**. Single Saw is the default. Each vibe has ten stereo phrases you can preview before saving.
- Rapid switches keep the arpeggios on beat at 132 BPM. Control moves immediately while the sound and glowing wave change together.

## 1.0.6

### New

- Keywave checks for updates at startup and every four hours. You decide when to install them.
- A dot on the tray or menu bar icon, a notification you can dismiss and a card on the Computers page show when an update is available.
- With switch sounds enabled, Keywave plays one of ten stereo synth sounds at random each time you switch computers.

### Fixes

- On a Mac controlled from another computer, pressing an arrow key no longer makes later keystrokes behave as if Fn were held down.

## 1.0.5

### Improvements

- The pointer moves more smoothly on a computer controlled over Wi-Fi.
- Keywave uses less power while a paired computer is connected and nothing moves.

### Fixes

- The right Shift key on a Windows computer now works on the computer it controls, for typing and with the mouse. Install this version on the Windows computer.
- Num Lock and Pause on a Windows computer now reach the computer it controls as separate keys.
- Caps Lock now works on a Mac controlled from another computer.
- Arrow, navigation, function and keypad keys now work in shortcuts such as Ctrl+arrow on a Mac controlled from another computer.
- A short Wi-Fi interruption during fast mouse movement no longer disconnects the computers.

## 1.0.4

### New

- See a brief notification near the tray or menu bar when a paired computer joins or leaves Keywave. On Wayland, the notification appears in the upper-right corner of one display.

### Maintenance

- Updated Ueye to 0.22.26.

## 1.0.3

### Improvements

- See each computer’s operating system logo in the Computers view and in menus opened from the system tray or menu bar.

### Fixes

- The Settings and Computers icons now stay centered as they zoom and fade when you switch views.
- The Windows tray icon now renders at its native size for a sharper image.

### Maintenance

- Updated Ueye to 0.22.25.

## 1.0.2

### Improvements

- Open Settings with the gear in the upper right. It matches the text color in both themes and highlights in gray on hover.
- On Linux, the window controls now sit on the left to keep the gear in the upper right.

## 1.0.1

### Improvements

- Open the macOS Accessibility and Input Monitoring settings directly from Keywave. Return to Keywave to check which permissions are still needed.
- Use the new waveform icon in the macOS menu bar to see when sharing is paused or which way input is moving.
- Check connected computers and toggle switch sounds or input direction indicators from the macOS menu bar.

## 1.0.0

### New

- Walk through desktop permissions, discovery and pairing on first launch.
- Check for updates from the tray, review changes and restart into the new version.
- Choose a connected computer from the tray and see which one has control.
- Pause sharing in both directions without forgetting your computers.
- Set switch shortcuts, choose a cycle order or jump straight to a specific computer.
- Grant control in one direction and choose which input devices to share.
- Transfer clipboard text on switch when both computers opt in.
- Use Keywave in English or French.

### Improvements

- Drag Keywave by the empty space in its header. On Windows, the window corners now match the clipped buttons and cards.
- Look for the black column on the light Keywave icon. A tray arrow shows whether this computer is sending or receiving input.
- Try Signal red on silver or graphite. Pick from five accents for the app, tray and switch overlay.
- Adjust pointer speed by destination and turn on a sound when switching.
- Choose whether Keywave starts when you log in. New installations start automatically after the first launch.
- Check connection history and troubleshoot missing devices in Keywave.

### Fixes

- Prevent hovering over Settings and other controls from leaving dark patches elsewhere in the window.
- Reconnect after sleep, network changes and device interruptions.
- Keep one-way switching in sync after a computer restarts.
- Preserve small mouse movements during sharing.
- Remove the login entry for the installed Windows copy when uninstalling it.

### Maintenance

- Check downloaded packages against the SHA-256 checksums included with each release.

## 0.2.0

### New

- Find nearby computers without first exchanging a key. Pairing still requires confirmation on both computers.
- Set a shared Discovery Key to keep your computer names private within a group.

## 0.1.0

### New

- Pair computers on the local network and switch your keyboard and mouse between them.
- See the destination on each display and use F9 to return home.
