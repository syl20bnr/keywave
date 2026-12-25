# Launching Keywave

Always launch or restart Keywave in release mode unless the user explicitly
requests a debug build. Use `cargo xtask run --release` or build with
`cargo build --release --locked --bin keywave` and launch the resulting
`target/release/keywave.exe` on Windows. If the release build fails, report
the failure instead of starting a debug executable.
