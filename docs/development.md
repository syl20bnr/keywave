# Developing Keywave

## Build from source

Install [Rust with rustup](https://rustup.rs/) and the native build tools for the host. This repository pins Rust 1.100.1. Cargo fetches [Ueye](https://github.com/tracel-ai/ueye) at the pinned Git tag. See the [access requirements](releases.md). The app uses the `iced-minimal` renderer. Packaged apps run without a Rust toolchain.

```sh
cargo install tracel-xtask-cli
xtask run
```

Run `xtask package` on each target OS for an optimized build. It writes to the local `dist/` directory without installing anything.

| Host | Result |
| --- | --- |
| Windows | `dist/Keywave.exe` with embedded icon |
| macOS | `dist/Keywave.app` with an ad-hoc signature for local use |
| Linux | `dist/keywave-linux/` with a binary, desktop entry and SVG icon |

The [Tracel xtask](https://github.com/tracel-ai/xtask) dispatcher detects the root Cargo workspace. The same tasks are available through `cargo xtask`, including `cargo xtask run --release`.

## Under the hood

- **Discovery** uses mDNS on UDP 5353 with `_keywave._tcp.local.` and a dynamic TCP port. Each session advertises a random alias and an HMAC over the alias and port. Other LAN users can still see Keywave traffic and network addresses. The announcement carries no computer name, device public key or Discovery Key. Keywave supports private and link-local IPv4 addresses. Guest networks, VPNs and client isolation can block discovery.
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

`xtask scenes` exercises first launch, updates, Discovery Key setup, language selection, settings and pairing with the iced headless renderer and compares the reviewed pixel baselines. `xtask test all` covers the workspace and the switch popup. `xtask test popup` runs only the popup tests. The screenshots in the documentation use deterministic example computers. To include a read-only GitHub update check, live mDNS, the settings window lifecycle and the Windows overlay smoke test, run the following from an interactive desktop on a private network.

```sh
cargo test --locked --workspace -- --include-ignored --test-threads=1
```

The three-peer test stops at the OS input boundary. For a hardware check, cycle through all three computers, type in an editor, drag a window across monitors and scroll on both axes. Check that the sending pointer stays put and that reaching an outer edge keeps the same computer active. Press F9 mid-drag, then repeat with a disconnect. Check that the destination releases the button and that local typing and movement resume.

CI builds and tests on Windows, macOS and Linux runners. If Ueye is private, configure the Actions secret `UEYE_READ_TOKEN` with read-only Contents access to `tracel-ai/ueye`. Fork pull requests do not receive that secret.

## The switch popup

On Windows and macOS the switch popup is a web page: `popup/` draws it with Ueye on its Dioxus backend, and WebGL2 adds the light. `crates/desktop/src/popup.rs` shows it in a transparent window on each monitor, with WebView2 on Windows and WebKit on macOS. Linux keeps the popup in `crates/desktop/src/wave.rs`, which the others also use for the Legacy look and while the page isn't ready.

**Settings → Style** chooses the look. `popup/src/keywave.glsl` draws the cards and the light in the style of the app, and `popup/src/glow.glsl` draws the Glow look, from the website. Both take `common.glsl` first. In the Keywave look, `popup/src/letters.rs` moves the letters of the target with one of six effects and `popup/src/name.rs` puts them on the page.

`popup/` is a Cargo workspace of its own. On Windows and macOS the build script of `relay-desktop` compiles it to WebAssembly and embeds the result, so `cargo build` is all you need. `rust-toolchain.toml` installs the `wasm32-unknown-unknown` target. `wasm-bindgen` in `popup/Cargo.toml` and `wasm-bindgen-cli-support` in `crates/desktop/Cargo.toml` must have the same version.

```sh
cd popup
cargo clippy --target wasm32-unknown-unknown
xtask test popup
```

The audio callback publishes the moment at which the first sample of a clip is heard. The page compares its clock with Keywave's on each switch and draws the part of the clip that is heard when the frame appears.

To see it with the sound, run `cargo run --release -p relay-desktop --example popup`. It goes through the looks and sizes and then ends. On Windows, `cargo test --release -p relay-desktop popup_smoke -- --ignored` also checks that the page stays ready.

## Third-party notices

`THIRD-PARTY-NOTICES.txt` has the licenses of the libraries and fonts in Keywave. **Settings → About** shows it, and every installable package has a copy. Run `xtask notices` after changing a dependency. A test fails while the versions in it are out of date.

## Sponsors

**Settings → About** shows the public sponsors of syl20bnr on GitHub. Run `xtask sponsors` before a release to update their names and pictures. Keywave never loads them from the network.

## Translate the interface

Translations are gettext files in `crates/desktop/po`, one per language, with the English text as `msgid`. The tests check that every file translates the same texts. Run `KEYWAVE_LANGUAGE=ja` with the `keywave-scenes` binary to see a screen in another language.

## Publish a release

Push a tag matching the root `Cargo.toml` version, such as `v1.0.0` for version `1.0.0`. The [release workflow](../.github/workflows/release.yml) accepts `vMAJOR.MINOR.PATCH` tags and uses the same `UEYE_READ_TOKEN` as CI. It regenerates the macOS icon from `brand/mark-macos.svg` with `xtask icons` and `iconutil`. Once all three builds succeed, it publishes seven downloads, SHA-256 checksums and the matching [changelog](../CHANGELOG.md) entry or generated notes. See the [publishing guide](releases.md) for signing and notarization.

## README animations

The tests in `crates/desktop/src/showcase.rs` draw `brand/switch.webp` and `brand/clipboard.webp` with the artwork of the app. The comment at the top has the commands.
