#!/bin/bash
# Runs on a fresh macOS Actions runner after xtask package.
set -euo pipefail

app=dist/Keywave.app
dmg=release/Keywave-macos-arm64.dmg
identity=

# Usage: import_p12 BASE64 PASSWORD
# Imports the identity into a temporary keychain, removed on exit.
import_p12() {
  work=$(mktemp -d "$RUNNER_TEMP/keywave-signing.XXXXXX")
  keychain="$work/keywave.keychain-db"
  local pass
  pass=$(openssl rand -hex 32)
  security create-keychain -p "$pass" "$keychain"
  trap 'security delete-keychain "$keychain"; rm -f "$work/cert.p12"' EXIT
  security unlock-keychain -p "$pass" "$keychain"
  # macOS 26 codesign ignores --keychain unless the search list includes it.
  security list-keychains -d user | xargs security list-keychains -d user -s "$keychain"
  printf '%s' "$1" | base64 -D > "$work/cert.p12"
  security import "$work/cert.p12" -k "$keychain" -P "$2" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$keychain" > /dev/null
}

notarize() {
  xcrun notarytool submit "$1" --wait --apple-id "$MACOS_APPLE_ID" \
    --team-id "$MACOS_TEAM_ID" --password "$MACOS_APP_PASSWORD"
  xcrun stapler staple "$2"
  xcrun stapler validate "$2"
}

if [[ -n "${MACOS_P12_BASE64:-}${MACOS_P12_PASSWORD:-}${MACOS_TEAM_ID:-}${MACOS_APPLE_ID:-}${MACOS_APP_PASSWORD:-}" ]]; then
  : "${MACOS_P12_BASE64:?}" "${MACOS_P12_PASSWORD:?}" "${MACOS_TEAM_ID:?}" "${MACOS_APPLE_ID:?}" "${MACOS_APP_PASSWORD:?}"
  import_p12 "$MACOS_P12_BASE64" "$MACOS_P12_PASSWORD"
  unset MACOS_P12_BASE64 MACOS_P12_PASSWORD
  identity=$(security find-identity -v -p codesigning "$keychain" | \
    awk -v team="($MACOS_TEAM_ID)" '/"Developer ID Application: / && index($0, team) { print $2 }')
  if [[ ! "$identity" =~ ^[[:xdigit:]]{40}$ ]]; then
    echo "::error::Expected one Developer ID Application identity for the configured team."
    exit 1
  fi
  codesign --keychain "$keychain" --force --sign "$identity" --timestamp --options runtime "$app"
  codesign --verify --strict "$app"
  # Staple the app before creating either download so the ZIP also works offline.
  ditto -c -k --keepParent "$app" "$work/notary.zip"
  notarize "$work/notary.zip" "$app"
elif [[ -n "${MACOS_SELF_SIGNED_P12_BASE64:-}${MACOS_SELF_SIGNED_P12_PASSWORD:-}" ]]; then
  : "${MACOS_SELF_SIGNED_P12_BASE64:?}" "${MACOS_SELF_SIGNED_P12_PASSWORD:?}"
  import_p12 "$MACOS_SELF_SIGNED_P12_BASE64" "$MACOS_SELF_SIGNED_P12_PASSWORD"
  unset MACOS_SELF_SIGNED_P12_BASE64 MACOS_SELF_SIGNED_P12_PASSWORD
  # No -v: macOS doesn't trust a self-signed certificate, but can sign with it.
  leaf=$(security find-identity -p codesigning "$keychain" | \
    awk '$2 ~ /^[[:xdigit:]]+$/ && length($2) == 40 { print $2 }' | sort -u)
  if [[ ! "$leaf" =~ ^[[:xdigit:]]{40}$ ]]; then
    echo "::error::Expected one self-signed code signing identity."
    exit 1
  fi
  codesign --keychain "$keychain" --force --sign "$leaf" --timestamp=none "$app"
  # macOS keeps the privacy permissions while this requirement stays the same.
  codesign --verify --strict \
    -R="identifier \"com.syl20bnr.keywave\" and certificate leaf = H\"$leaf\"" "$app"
else
  echo "::warning::No macOS signing credentials configured. Keeping the ad-hoc signature."
fi

ditto -c -k --keepParent "$app" release/Keywave-macos-arm64.zip
mkdir dist/dmg
mv "$app" dist/dmg/
ln -s /Applications dist/dmg/Applications
hdiutil create -volname Keywave -srcfolder dist/dmg -format UDZO "$dmg"
if [[ -n "$identity" ]]; then
  codesign --keychain "$keychain" --sign "$identity" --timestamp "$dmg"
  notarize "$dmg" "$dmg"
fi
hdiutil verify "$dmg"
