# Publishing Keywave

The [release workflow](../.github/workflows/release.yml) builds eight packages from a tag matching the Keywave version in the root Cargo manifest. Use a tag like `v1.0.0`. Configure the read-only `UEYE_READ_TOKEN` Actions secret if the build needs private Ueye sources.

Cargo fetches Ueye directly from GitHub. When upgrading Ueye, update the tag and exact version of all three Ueye workspace dependencies in the root [Cargo.toml](../Cargo.toml). Set the four rendering patches to the matching `-vendored` tag. Refresh `Cargo.lock`, run `cargo xtask notices`, and commit the updated files. The [setup action](../.github/actions/setup/action.yml) fetches the locked revisions before building.

## Release notes

Add short, user-facing bullets to [CHANGELOG.md](../CHANGELOG.md) under `## Unreleased`. Group them under `### New`, `### Improvements`, `### Fixes` and `### Maintenance` so Keywave can group the changes in its update window. When tagging, rename the section to the exact version, for example `## 1.0.0`. The workflow uses the contents up to the next version as the GitHub release body. If no matching entry exists, GitHub generates the notes.

## Signing credentials

Configure each platform independently in **Settings → Secrets and variables → Actions**. Restrict who can push release tags or edit the workflow. The signing steps run on disposable hosted runners. Keep credential files out of the repository.

With all secrets for a platform absent, that platform retains its development packaging behavior. Windows builds are unsigned and macOS builds use an ad-hoc signature without notarization. Partial credentials or signing errors fail that platform's packaging step. Once shipping signed updates, keep signing future releases with the same identity.

### Windows

| Actions secret | Value |
| --- | --- |
| `WINDOWS_PFX_BASE64` | Base64 of a password-protected PFX containing a single code signing identity and its private key |
| `WINDOWS_PFX_PASSWORD` | Password for that PFX |

This configuration requires an exportable PFX. Use a provider-specific integration for a hardware or cloud signing key. [Inno Setup](https://jrsoftware.org/ishelp/topic_setup_signtool.htm) invokes [SignTool](https://learn.microsoft.com/windows/win32/seccrypto/signtool) for the executable, installer and uninstaller. The same signed executable goes into the installer and the portable download. Signatures use SHA-256 and a timestamp.

### macOS

| Actions secret | Value |
| --- | --- |
| `MACOS_P12_BASE64` | Base64 of the exported Developer ID Application certificate and private key in PKCS #12 format |
| `MACOS_P12_PASSWORD` | Password for the exported file |
| `MACOS_TEAM_ID` | Apple Developer team identifier matching the certificate |
| `MACOS_APPLE_ID` | Apple Account with access to notarization for the team |
| `MACOS_APP_PASSWORD` | An app-specific password for that account |

The workflow imports the certificate into a temporary keychain and signs the app with the hardened runtime. It [submits the app for notarization](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow) and staples the ticket before building the ZIP and DMG. The DMG also receives its own signature and notarization ticket.

#### Self-signed certificate

Without a Developer ID, sign with a self-signed certificate. Developer ID credentials take precedence when both are configured.

| Actions secret | Value |
| --- | --- |
| `MACOS_SELF_SIGNED_P12_BASE64` | Base64 of a PKCS #12 file containing one self-signed code signing certificate and its private key |
| `MACOS_SELF_SIGNED_P12_PASSWORD` | Password for that file |

macOS ties the Accessibility and Input Monitoring permissions to the signature. An ad-hoc signature changes with every build, so each update loses them. A certificate keeps the same identity across builds. Changing to another certificate, including a Developer ID, requires removing Keywave from both lists and adding it again once.

Back up the file and its password, because GitHub never shows a secret again. These builds aren't notarized, so macOS still warns about new downloads.

## Checksums

The workflow computes `SHA256SUMS` from the final downloads after packaging and signing. Each line contains the lowercase SHA-256 digest, two spaces and the filename. With the manifest and a download in one folder, run `sha256sum -c --ignore-missing SHA256SUMS` on Linux. For a single file, compare the corresponding line against `shasum -a 256 Keywave-macos-arm64.dmg` on macOS or `Get-FileHash .\Keywave-windows-x86_64.exe` in PowerShell. A checksum verifies agreement with the manifest. Both files share the release account as their source of trust.
