# Using Keywave

When Keywave starts, its banner appears on each display for two seconds. Keywave lives in the tray or menu bar. When a paired computer joins or leaves, a three-second notification shows its name near the Keywave icon. On Wayland, it appears in the upper-right corner of one display.

## First switch

1. [Install Keywave and set up the desktop](setup.md) on each computer. Use the same private IPv4 network.
2. On first launch, check the language Keywave took from your system, give this computer a distinctive name and review **Input access**. Choose **Find computers** to start discovery. Use **Open Keywave** in the tray to return to the window.
3. New installations use open discovery. Leave the Discovery Key empty on both computers or [set up a shared key](#discovery-key) in Settings.
4. Open **Computers** or **Settings → Peers**. The other computer should appear automatically as **Nearby** before you pair. Choose **Pair** on both. For a one-way connection, clear **Allow this computer to control mine** on the sending computer and keep it checked on the receiving computer.
5. Compare the entire code on both screens. If the codes match, choose **Codes match** on each computer.
6. When the sending computer shows **Connected** next to the destination, press <kbd>F8</kbd> on the sender. For a one-way connection, the receiving computer shows **Receive only** next to the sender.

| Shortcut | What happens |
| --- | --- |
| <kbd>F8</kbd> | Move to the next connected computer, in the order of your arrangement and skipping offline peers. |
| <kbd>F9</kbd> | Return the keyboard and mouse to their own computer. The switch popup shows only that computer, with the wave inside its tile. |
| <kbd>F7</kbd> | [Send the clipboard](#send-the-clipboard) to another computer, once turned on. |

You can also switch directly from the tray or menu bar. Choose a connected computer by name or select your computer to bring input home. A check mark shows the current destination. The logo beside each name identifies Windows, macOS or Linux when known. **Other computers** lists nearby, pending, receive-only and offline devices. **Preview overlay** shows the current focus without switching.

The top of the menu shows the connection count and discovery mode, or the name of the computer sending or receiving input. Click the Keywave icon on macOS or right-click it on Windows to open the menu. **Settings…** opens preferences directly. **Sound on switch** and **Show input direction** take effect immediately and stay saved. If sharing needs attention, the menu offers **Finish setup…**, or **Review permissions…** on macOS.

**Multiple monitors** work with each computer’s existing display arrangement. Move across its monitors as usual, including displays to the left of or above the main screen. Each computer keeps its own pointer position. Moving to a screen edge never switches.

Pair the computer with the physical keyboard and mouse to each destination. Pair every combination if you want to switch from any of them. Approved computers reconnect automatically. Each launch starts local.

After its first launch, Keywave starts in the tray or menu bar when you log in by default. To turn this off on a computer, clear **Start Keywave at login** in **Settings → General** and choose **Save changes**.

Drag the window by the empty space in its header. Closing the window leaves the tray running. **Pause sharing** returns input home and stops both incoming and outgoing connections, even after a restart. Choose **Resume sharing** in the tray to reconnect. **Quit Keywave** closes the app.

### Can’t find a computer?

If no other computer connects after about eight seconds, open **Computers** to see how far discovery got. Keywave keeps looking automatically.

- **No announcements** — Check that Keywave is running on both computers and sharing is active. On macOS, use **Local network** to open **System Settings → Privacy & Security → Local Network** and enable Keywave. Input access is a separate permission.
- **Missing address** — Check whether the network allows Bonjour (mDNS). Guest Wi-Fi, client isolation and VPNs can prevent computers from reaching one another.
- **Unverified announcement** — Check that both computers use open discovery or the same private key. If you see a protocol warning, update Keywave on both computers.
- **Matching announcement** — Keywave is trying to connect. Check that the firewall allows Keywave on the private network. Both computers need the new connection fallback for it to work in either direction.

For more detail, open **Connection diagnostics** on **Computers** or in **Settings → About**. **Retry discovery** reconnects all peers immediately and returns control home. Offline trusted computers show the time since they last connected when available.

## Make the switch yours

**Settings → Input** lets you choose which devices to send and change the shortcuts. Click a shortcut, then press any key or a combination such as <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>K</kbd>. <kbd>Esc</kbd> cancels. A key you choose without modifiers no longer types on this computer, except on Linux, where applications see it too. On Linux, a shortcut runs once you release all of its keys.

On Linux, scroll below **Switching** to **Input devices**. Turn devices on or off and choose **Save changes**. Keep at least one keyboard on for shortcuts. If a device appears under both **Keyboard** and **Mouse**, you can control each function separately. Choose **Refresh** after plugging in a new device.

**Allow…** opens the system prompt for one device. Approving it gives all apps running as you read access immediately, including access to keystrokes. Turning off the device in Keywave keeps that permission, so you can turn it back on without another prompt. See [Linux setup](setup.md#linux) to remove a grant.

Arrange your computers at the end of **Settings → Peers**. Drag one onto another: arrows show the free places around it. Drop it on one of them, or in the middle to swap the two. With the keyboard, the arrow keys move the outlined computer, and <kbd>Page Up</kbd> and <kbd>Page Down</kbd> choose another one. The switch popup shows the computers in the same places, without the empty columns and rows. **Margin between tiles** sets the space between them there, from 0 to 80, and all your computers share it too. The next computer shortcut goes from left to right, and down each column, and skips computers that are not connected. With **Play a sound when switching**, phrases follow each other on the beat while the wave runs to a free place, and the last one plays to its end after the drop. A swap plays one phrase, with a wave inside the computer you dropped. The waves draw the samples as they play, like the switch popup. Every change applies right away and reaches all your paired computers, so you can make it on any of them. A computer that is offline gets it once it is back. Versions before this one keep their own order.

Turn on **Play a sound when switching** in **Settings → Input**. Choose a **Vibe** from Groove, Single Saw, Supersaw, Overdrive and Buzzsaw. Each has ten stereo phrases that Keywave picks at random. Set **Volume** and click **Preview** to try your selection before saving. **Save changes** applies it to this computer. Sound is off by default. If you haven't saved a vibe, Keywave uses Single Saw.

The overlay draws the sound as it plays. Two bright traces follow the left and right channels, and the outline around them shows the spectrum from low to high notes. The name lights up and moves with the sound, randomly hopping, glowing, glitching, rippling, swelling or filling with light. Without sound the wave rests on a flat line.

Click the popup on the Computers page to play it with its sound. Without **Play a sound when switching**, it plays silently.

Tap **F8** or click the popup quickly and the sounds play together at 132 BPM. Control moves immediately on every switch. The first sound starts right away, and extra taps during the four-note run bring in one new phrase on the next beat. Stop tapping and the last sound fades out naturally.

In **Settings → Peers**, select a trusted computer and choose a direct shortcut and pointer speed for each destination. Shortcuts must be unique even for offline computers. You can also revoke incoming control for an individual computer. Choose **Save changes**. Changing input or trust settings can reconnect your peers and return control home.

**Share clipboard text when switching** is off by default. Enable it on both computers for each pair you want to use. Switching sends a single snapshot of plain text within the 64 MiB transfer limit (8 KiB with older versions) to the destination. Switching back to the computer with your keyboard brings back the other computer’s clipboard text, even with one-way control. Update both computers for this to work. Keywave skips empty text and text containing a Discovery Key prefix. Other copied secrets, including passwords, can still reach the other computer and its clipboard history. Clipboard access depends on OS and compositor support.

To send copied files and images automatically, check **Include files and images when switching** for the peer on both computers. This also enables text sharing. Existing text-only settings stay text-only. Keywave sends up to 1,000 regular files of any type, including videos, documents and files without extensions. The automatic limit is 10 MiB total for the selected files or the PNG encoding of a copied image. Use F7 for larger selections within the 64 MiB transfer limit. A selection containing a folder cannot be sent. Files and images go to the [clipboard folder](#send-the-clipboard) and are ready to paste. Paste a video or other copied file directly into a folder or an app that accepts file attachments. A copied screenshot pastes as an image. Switched text stays on the clipboard without a saved copy. Wait for large transfers to finish before switching again.

The icon shows a **K** over a sound wave. A right arrow means sending and a left arrow means receiving. Hover where supported to see the destination or source. Turn off **Show input direction in the tray** to keep the normal icon during sharing.

Under **Settings → Style**, turn **Monochrome tray icon** on for a single-color symbol or off for the colored tile. Choose **Save changes** to apply it. Omarchy and macOS default to monochrome. Windows and other Linux desktops default to color. When sharing pauses, the monochrome icon shows a pause badge and the colored wave turns gray.

New profiles start with Signal red and follow the light or dark mode of your system. Existing profiles keep their colors. In **Settings → Style**, choose Signal, Mint, Iris, Sunset or Sky and a light, dark or **System** background. The colored tray icon uses this background. The monochrome icon follows the taskbar or menu bar. **Save changes** applies the colors to Keywave, the tray and the switch overlay. On Linux the desktop controls the menu background. Windows high contrast keeps the system menu colors.

Choose an overlay size from 0.8× to 2×. It applies to the switch overlay and to the list of computers for the clipboard, not to notifications. Choose an overlay duration of 0.75, 1.35 or 2.5 seconds. The overlay fades in, stays for that time and then fades out.
**Preview** shows the result on this computer’s displays without switching computers. Save your changes to keep the new duration.

<p align="center">
  <img src="../brand/dark.png" height="120" alt="Studio over a glowing red sound wave on graphite">
  <img src="../brand/light.png" height="120" alt="Atelier de Montréal over a glowing red sound wave on silver">
</p>

## Send the clipboard

Clipboard sharing is off by default. In **Settings → Peers → Send clipboard to**, choose **All** or **Selected** and check the computers that can get it, then choose **Save changes**. Pick another shortcut in **Settings → Input**. Each computer has its own choice, and both need a version that supports it.

Press <kbd>F7</kbd> to see who can receive the clipboard of the computer you are using. Even if there is only one recipient, press <kbd>Enter</kbd> to send or <kbd>Esc</kbd> to cancel.

When several computers can receive the clipboard, all are selected at first. Press <kbd>F7</kbd> again to go through them one at a time or <kbd>Shift</kbd>+<kbd>F7</kbd> to go backward. The arrow keys and <kbd>Tab</kbd> move too, and a number sends to that computer directly. With the **Keywave** and **Glow** switch overlays, the computers are around the one you are using, and waves go to the selected computers. **Legacy** shows a list with an **All computers** entry when there are several recipients.

Keywave sends copied text, an image or files up to 64 MB in total. It refuses folders and text that contains a Discovery Key. Anything else you copied goes out as it is, including passwords. The clipboard travels over the same encrypted connection as your input, only to paired computers.

A received clipboard is ready to paste. It is also saved under a new name in **Downloads/Keywave**, readable only by your user on macOS and Linux. To choose another place, use **Change folder…** in **Settings → Peers**, shown when **Send clipboard to** is **All** or **Selected**, or automatic file sharing is enabled. A computer set to **None** can still receive clipboards, and saves them in the same folder. A computer accepts clipboards only from paired computers. **Allow this computer to control mine** can stay off.

**Open clipboard folder** in the tray menu opens that folder.

Received clipboards stay there until you delete them. To have Keywave do it, choose **Minutes**, **Hours** or **Days** under **Delete received clipboards after** in **Settings → Peers**, set how many, then choose **Save changes**. Keywave then permanently deletes the files that it saved once they are that old, including ones that are already in the folder. It only deletes files it saved with version 1.3.0 or later, and never one that you changed, moved or put there yourself. A copied file that you want to paste later must still be there.

## Discovery Key

**Open discovery** is the default. Computers with empty keys find each other on the local network. Anyone on that network can discover your computer name. To return to this mode, choose **Settings → General → Discovery Key → Change key**, leave the field empty and select **Use open discovery**.

**Private discovery** shows only computers using the same nonempty key. On one computer choose **Settings → General → Discovery Key → Change key → Regenerate → Generate key**, then **Copy key**. Transfer it privately. On each other computer choose **Change key**, paste it and select **Apply key**. Anyone with the key can see your computer name. Both modes require mutual pairing before sharing input.

**Upgrading from keyboard-only sharing?** Update every computer. The new protocol keeps older clients out of discovery. Existing Discovery Keys and pairings carry over, and approved computers gain mouse control too.

**Upgrading from a version without Discovery Keys?** Update every computer. Profiles without a key start in open discovery. Existing keys, names, preferences and pairings carry over.

- **Change groups** with **Settings → General → Discovery Key → Change key**. Applying a key immediately disconnects this computer and brings its keyboard and mouse home. The other computers keep their keys.
- **Replace a shared key** with **Change key → Regenerate → Generate key** on one computer. Copy the new key to the computers you want to keep together.
- **Remove a computer** with **Settings → Peers → Forget** on each computer that trusted it. This works while it’s offline. Replace the shared key too if it should no longer see your computers.

Keep the key private. **Copy key** uses the system clipboard, so clipboard history or sync may keep a copy. Share only the Discovery Key. Each computer needs its own `profile.json`.

## Check for an update

Keywave quietly checks GitHub for a newer stable release at startup and every four hours while running. If you’re offline, Keywave waits until the next scheduled check. You can also choose **Check for update…** in the tray or **Settings → About**.

When a release is available, a dot appears on the tray or menu bar icon. A notification stays near the icon until you click it. On Wayland, it appears in the upper-right corner of one display. Closing this popup leaves the update card on the **Computers** page.

Choose **Review** on the card or **Update available** in the tray or menu bar to see what changed. Closing the card or choosing **Later** dismisses both notices for that version. The tray dot and the update button in the window header let you return. Save any pending preferences first. Keywave downloads and installs the update only when you choose **Update & restart**.

Keywave checks the release SHA-256 manifest and the GitHub asset digest when supplied. The app replaces the Windows executable, macOS bundle or portable Linux executable in place. The installation folder must be writable. If the replacement fails to launch or exits before the tray starts during the first ten seconds, Keywave attempts to restore the previous copy. System Linux packages use the desktop authorization prompt and the installed package manager. If the release lacks a compatible package or checksum, use the [release page](https://github.com/syl20bnr/keywave/releases). The current profile stays in place.

If Keywave cannot parse a profile it offers a recovery dialog. Cancel to leave the file untouched. Confirming saves the original as a private `profile-backup-*.json` beside the profile and starts fresh. You’ll need to restore your Discovery Key and pair again. Keep backups private.
