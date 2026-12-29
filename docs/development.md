# Developing Keywave

## Build from source

Install [Rust with rustup](https://rustup.rs/) and the native build tools for the host. This repository pins Rust 1.100.1. See the [access requirements](releases.md). The app uses the `iced-minimal` renderer. Packaged apps run without a Rust toolchain.

Cargo fetches [Ueye](https://github.com/tracel-ai/ueye) and its matching rendering patches from the Git tags pinned in the root `Cargo.toml`.

```sh
cargo install tracel-xtask-cli
xtask run --release
```

Run `xtask package` on each target OS for an optimized build. It writes to the local `dist/` directory without installing anything.

| Host | Result |
| --- | --- |
| Windows | `dist/Keywave.exe` with embedded icon |
| macOS | `dist/Keywave.app` with an ad-hoc signature for local use |
| Linux | `dist/keywave-linux/` with a binary, desktop entry and SVG icon |

The [Tracel xtask](https://github.com/tracel-ai/xtask) dispatcher detects the root Cargo workspace. The same tasks are available through `cargo xtask`, including `cargo xtask run --release`.

## Demo mode

`keywave --demo 5` starts Keywave with five made-up computers, already paired, to try the popups, the clipboard picker, the tray and the settings on a single computer. Use any number from 1 to 16. From the source, run `cargo xtask run --release --demo 5`.

Nothing outside of Keywave changes. The keyboard and the mouse stay on this computer when you switch, the clipboard is never read, and there is no network, update or login startup. Settings are real but live in a temporary profile, which is gone once the demo ends. It runs next to an installed Keywave and takes the shortcuts they share for as long as it is open.

## Under the hood

- **Discovery** uses mDNS on UDP 5353 with `_keywave._tcp.local.` and a dynamic TCP port. Each session advertises a random alias and an HMAC over the alias and port. Other LAN users can still see Keywave traffic and network addresses. The announcement carries no computer name, device public key or Discovery Key. Keywave supports private and link-local IPv4 addresses. Guest networks, VPNs and client isolation can block discovery.
- **Connection attempts** start with the lower alias. The other side waits three seconds before trying the reverse direction if there is still no link. Without a link, Keywave refreshes its mDNS browse and announcement every 30 seconds without restarting input. To check which announcements reach each host, run `dns-sd -B _keywave._tcp local.` on macOS or `avahi-browse -rt _keywave._tcp` on Linux. Each computer can see its own announcement. Look for a second distinct instance.
- **Encryption** uses [snow](https://docs.rs/snow/latest/snow/) for [Noise XXpsk0](https://noiseprotocol.org/noise.html#pre-shared-symmetric-keys) with X25519, ChaChaPoly and BLAKE2s. Keywave derives separate keys for discovery and the handshake from the randomly generated 256-bit Discovery Key in private mode. Open mode uses a public all-zero value, so anyone on the network can join discovery. Computers exchange names only after the encrypted handshake succeeds.
- **Pairing** binds the comparison code to both device public keys. Keywave shares your operating system family only with computers you approve and remembers paired computers’ logos while they are offline. Only mutually approved identities can exchange routing and input events.
- **Routing** sends physical key positions, relative movement, mouse buttons and scrolling to one destination. Its keyboard layout determines the characters. Each connected peer receives the focus announcement. Switching away or disconnecting releases held keys and buttons. Losing the destination returns control home.
- **Privacy** keeps local keyboard and mouse activity out of the network queue until you switch away. Keywave stores the private device identity, Discovery Key, preferences and trusted devices in `profile.json` in the current user’s local configuration directory. Input events are never written to the profile.
- **Scope** covers keyboard input, movement, dragging, left, middle, right, back and forward buttons, horizontal and vertical scrolling, and the media keys for volume, mute, play/pause, stop, next and previous in a signed-in desktop session. Media keys act on the computer you control. macOS has no Stop key. Login screens and some system keys are outside the supported set.

## Checks

The scene checks run headlessly using the same Ueye release as the application.

```sh
xtask check format
xtask test all
xtask scenes
```

`xtask scenes` exercises first launch, updates, Discovery Key setup, language selection, settings and pairing with the iced headless renderer and compares the reviewed pixel baselines. `xtask test all` covers the workspace. The screenshots in the documentation use deterministic example computers. To include a read-only GitHub update check, live mDNS, the settings window lifecycle and the Windows overlay smoke test, run the following from an interactive desktop on a private network.

```sh
cargo test --release --locked --workspace -- --include-ignored --test-threads=1 --skip native_scroll
```

The three-peer test stops at the OS input boundary. For a hardware check, cycle through all three computers, type in an editor, drag a window across monitors and scroll on both axes. Check that the sending pointer stays put and that reaching an outer edge keeps the same computer active. Press F9 mid-drag, then repeat with a disconnect. Check that the destination releases the button and that local typing and movement resume.

CI builds and tests on Windows, macOS and Linux runners. If Ueye is private, configure the Actions secret `UEYE_READ_TOKEN` with read-only Contents access to `tracel-ai/ueye`. Fork pull requests do not receive that secret.

## Settings animation and scrolling

The settings window uses Ueye’s GPU renderer with a software fallback. Set `ICED_BACKEND=tiny-skia` to check the fallback. Keep the Ueye release and all four `-vendored` tags in the root manifest in sync when upgrading.

The panel tests check scrolling, redraws, and scrollbar drags at a simulated 120 Hz. For the native Windows test, keep the pointer on the primary 120 Hz display and leave the panel unobscured. The test opens the release panel with sample computers, checks its width and window controls, and positions the panel under the stationary pointer. It sends wheel events directly to that panel and checks a pixel on its scrollbar to confirm movement.

```sh
cargo build --release --locked --bin keywave
cargo test --locked --test test_panel native_scroll -- --ignored --nocapture
```

Ueye’s frame budget requires at least 118 FPS, a 95th-percentile frame interval of at most 10 ms, no interval over 25 ms and no frames drawn at a stale size.

## The switch popup

Ueye draws the switch popup on its Iced backend, the same way on Windows, macOS and Linux. `crates/desktop/src/popup.rs` runs it out of sight on a thread of its own, and the transparent overlay of each system shows the frames on every monitor. Until the first frame is ready, and on a computer without a graphics card, `crates/desktop/src/wave.rs` shows the popup of the Legacy look instead.

**Settings → Style** chooses the look. In `crates/desktop/src/popup`, `stage.rs` works out each frame and `desk.rs` is the view. The light and the moving letters are shaders that Iced runs inside that view: `keywave.wgsl` draws the cards and the light in the style of the app, and `glow.wgsl` draws the Glow look, from the website. Both take `light.wgsl` first. In the Keywave look, `letters.rs` moves the letters of the target with one of six effects and `name.rs` draws them.

The audio callback publishes the moment at which the first sample of a clip is heard. The popup draws the part of the clip that is heard when the frame appears.

To see it with the sound, run `cargo run --release -p relay-desktop --example popup`. It goes through the looks and sizes and then ends. To save some frames of every look as pictures, set `KEYWAVE_PREVIEW_DIR` to a folder and run `cargo test --release -p relay-desktop every_look`.

## Third-party notices

`THIRD-PARTY-NOTICES.txt` has the licenses of the libraries and fonts in Keywave. **Settings → About** shows it, and every installable package has a copy. Run `xtask notices` after changing a dependency. A test fails while the versions in it are out of date.

## Sponsors

**Settings → About** shows the public sponsors of syl20bnr on GitHub. Run `xtask sponsors` before a release to update their names and pictures. Keywave never loads them from the network.

## Translate the interface

Translations are gettext files in `crates/desktop/po`, one per language, with the English text as `msgid`. The tests check that every file translates the same texts. Run `KEYWAVE_LANGUAGE=ja` with the `keywave-scenes` binary to see a screen in another language.

## Publish a release

Push a tag matching the root `Cargo.toml` version, such as `v1.0.0` for version `1.0.0`. The [release workflow](../.github/workflows/release.yml) accepts `vMAJOR.MINOR.PATCH` tags and uses the same `UEYE_READ_TOKEN` as CI. It regenerates the macOS icon from `brand/mark-macos.svg` with `xtask icons` and `iconutil`. Once all three builds succeed, it publishes eight downloads, SHA-256 checksums and the matching [changelog](../CHANGELOG.md) entry or generated notes. See the [publishing guide](releases.md) for signing and notarization.

## README animations

The tests in `crates/desktop/src/showcase.rs` draw `brand/switch.webp` and `brand/clipboard.webp` with the artwork of the app. The comment at the top has the commands.
