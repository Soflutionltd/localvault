#!/usr/bin/env bash
# LocalVault (Rust interface) — assembles LocalVault.app from the GPUI binary: universal
# (arm64 + x86_64), with the same Info.plist keys, icon, helpers (vault-mcp, vault-native-host,
# vault-cli), macOS AutoFill extension, entitlements, Developer ID signature, notarisation and
# update artifacts (.app.tar.gz + .sig) as the Tauri app built by
# apps/desktop/scripts/build-macos-app.sh. Publishes nothing and installs nothing.
#
# Usage: ./apps/desktop-gpui/scripts/build-macos-app.sh [--local] [--skip-notarize] [--unsigned] [--dmg] [--out DIR]
#
#   --local          sign for this Mac only, without release keys or notarisation.
#   --skip-notarize  sign with Developer ID but do not send the app to Apple (internal test).
#   --unsigned       assemble only: no Developer ID signature, no provisioning profile, no
#                    notarisation, no update artifacts. Needs no credential; used by CI and to
#                    check the structure of the bundle. Such an app is not meant to be installed.
#   --dmg            also make LocalVault.dmg (signed and notarised unless told otherwise above).
#   --out DIR        where the bundle goes (default: <cargo target dir>/universal-apple-darwin/release/bundle).
#
# Signing and notarisation use exactly what the Tauri app uses (see apps/desktop/scripts/release-env.sh
# and apps/desktop/macos-autofill/build-macos-autofill.sh): the Developer ID identity of the login
# Keychain, the provisioning profiles in ~/.local/share/localvault-signing, the updater key in
# ~/.tauri/localvault_updater.key or TAURI_SIGNING_PRIVATE_KEY, and APPLE_API_KEY + APPLE_API_ISSUER
# + APPLE_API_KEY_PATH (or APPLE_ID + APPLE_PASSWORD + APPLE_TEAM_ID), from ~/.tauri/apple_notary.env
# or the environment. No secret lives in the repository.

set -euo pipefail

LOCAL_BUILD=0
SKIP_NOTARIZE=0
UNSIGNED=0
MAKE_DMG=0
OUT_DIR=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-notarize) SKIP_NOTARIZE=1 ;;
    --local) LOCAL_BUILD=1; SKIP_NOTARIZE=1 ;;
    --unsigned) UNSIGNED=1 ;;
    --dmg) MAKE_DMG=1 ;;
    --out)
      [[ $# -ge 2 ]] || { echo "ERROR: --out needs a directory." >&2; exit 1; }
      OUT_DIR="$2"
      shift
      ;;
    *) echo "ERROR: unknown argument: $1" >&2; exit 1 ;;
  esac
  shift
done

GPUI_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$GPUI_DIR/../.." && pwd)"
DESKTOP_DIR="$REPO_ROOT/apps/desktop"
AUTOFILL_DIR="$DESKTOP_DIR/macos-autofill"

SIGNING_ID="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Soflution ltd (TB8CC687M3)}"
ARCH_TRIPLES=(aarch64-apple-darwin x86_64-apple-darwin)
SIDECARS=(vault-mcp vault-native-host vault-cli)
# The binary keeps the name it has in the Tauri bundle, so the app installs over it unchanged.
MAIN_BINARY="localvault"
# LSMinimumSystemVersion of packaging/macos/Info.plist.
export MACOSX_DEPLOYMENT_TARGET="12.0"

# The GPUI crate is outside the cargo workspace: each has its own target directory.
GPUI_TARGET_DIR="${CARGO_TARGET_DIR:-$GPUI_DIR/target}"
SIDECAR_TARGET_DIR="${LOCALVAULT_SIDECAR_TARGET_DIR:-$GPUI_TARGET_DIR}"
BUNDLE_ROOT="${OUT_DIR:-$GPUI_TARGET_DIR/universal-apple-darwin/release/bundle}"
mkdir -p "$BUNDLE_ROOT"
BUNDLE_ROOT="$(cd "$BUNDLE_ROOT" && pwd)"
BUNDLE_DIR="$BUNDLE_ROOT/macos"
APP_BUNDLE="$BUNDLE_DIR/LocalVault.app"
TAR_FILE="$APP_BUNDLE.tar.gz"

VERSION="$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' "$GPUI_DIR/Cargo.toml" | head -n 1)"
[[ -n "$VERSION" ]] || { echo "ERROR: no version in $GPUI_DIR/Cargo.toml." >&2; exit 1; }

DMG_FILE="$BUNDLE_ROOT/dmg/LocalVault-GPUI-$VERSION-darwin-universal.dmg"

# An update is only offered to a version lower than the published one: a Rust app numbered below
# the Tauri app it replaces would be "updated" back to the Tauri app.
TAURI_VERSION="$(plutil -extract version raw "$DESKTOP_DIR/src-tauri/tauri.conf.json")"
if [[ "$(printf '%s\n%s\n' "$VERSION" "$TAURI_VERSION" | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" != "$VERSION" ]]; then
  echo "WARNING: version $VERSION is lower than the Tauri app's ($TAURI_VERSION): raise it in Cargo.toml before any delivery." >&2
fi

if [[ "$UNSIGNED" -eq 0 && "$LOCAL_BUILD" -eq 0 ]]; then
  # Updater key and Apple credentials, and the notarize() function. Expects SKIP_NOTARIZE.
  # shellcheck source=../../desktop/scripts/release-env.sh
  source "$DESKTOP_DIR/scripts/release-env.sh"
fi

# Reserve once for both CPU slices, the app and its AutoFill extension.
LOCALVAULT_BUILD_NUMBER="$(python3 "$REPO_ROOT/scripts/apple_build_number.py" macos)"
export LOCALVAULT_BUILD_NUMBER
echo "▶ LocalVault $VERSION ($LOCALVAULT_BUILD_NUMBER) -> $APP_BUNDLE"

for triple in "${ARCH_TRIPLES[@]}"; do
  (cd "$GPUI_DIR" && CARGO_TARGET_DIR="$GPUI_TARGET_DIR" cargo build --release --locked --target "$triple" --bin localvault-gpui)
  (cd "$REPO_ROOT" && CARGO_TARGET_DIR="$SIDECAR_TARGET_DIR" cargo build --release --locked --target "$triple" \
    -p vault-mcp -p vault-native-host -p vault-cli)
done

rm -rf "$APP_BUNDLE" "$TAR_FILE" "$TAR_FILE.sig"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

lipo -create \
  "$GPUI_TARGET_DIR/${ARCH_TRIPLES[0]}/release/localvault-gpui" \
  "$GPUI_TARGET_DIR/${ARCH_TRIPLES[1]}/release/localvault-gpui" \
  -output "$APP_BUNDLE/Contents/MacOS/$MAIN_BINARY"
for bin in "${SIDECARS[@]}"; do
  lipo -create \
    "$SIDECAR_TARGET_DIR/${ARCH_TRIPLES[0]}/release/$bin" \
    "$SIDECAR_TARGET_DIR/${ARCH_TRIPLES[1]}/release/$bin" \
    -output "$APP_BUNDLE/Contents/MacOS/$bin"
done
chmod 755 "$APP_BUNDLE"/Contents/MacOS/*

cp "$DESKTOP_DIR/src-tauri/icons/icon.icns" "$APP_BUNDLE/Contents/Resources/icon.icns"
cp "$GPUI_DIR/packaging/macos/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$VERSION" "$APP_BUNDLE/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$LOCALVAULT_BUILD_NUMBER" "$APP_BUNDLE/Contents/Info.plist"
plutil -lint "$APP_BUNDLE/Contents/Info.plist" >/dev/null

# The AutoFill extension is the Tauri app's, built from the same sources by the same script.
if [[ "$UNSIGNED" -eq 1 ]]; then
  LOCALVAULT_APP_VERSION="$VERSION" "$AUTOFILL_DIR/build-macos-autofill.sh"
  mkdir -p "$APP_BUNDLE/Contents/PlugIns"
  cp -R "$AUTOFILL_DIR/build/LocalVaultAutofill.appex" "$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex"
else
  # Embeds the extension and both provisioning profiles, then signs inside-out (extension,
  # helpers, app) with the hardened runtime and the entitlements of the Tauri app.
  LOCALVAULT_APP_VERSION="$VERSION" LOCALVAULT_SIGNING_IDENTITY="${LOCALVAULT_SIGNING_IDENTITY:-$SIGNING_ID}" \
    "$AUTOFILL_DIR/build-macos-autofill.sh" "$APP_BUNDLE"
fi

for info in "$APP_BUNDLE/Contents/Info.plist" "$APP_BUNDLE"/Contents/PlugIns/*.appex/Contents/Info.plist; do
  [[ "$(plutil -extract CFBundleVersion raw "$info")" == "$LOCALVAULT_BUILD_NUMBER" ]] || { echo "Build mismatch: $info" >&2; exit 1; }
done

# Both slices, arm64 + x86_64, in every binary of the bundle
for bin_file in "$APP_BUNDLE"/Contents/MacOS/* "$APP_BUNDLE"/Contents/PlugIns/*.appex/Contents/MacOS/*; do
  archs="$(lipo -archs "$bin_file")"
  if [[ "$archs" != *arm64* || "$archs" != *x86_64* ]]; then
    echo "ERROR: $bin_file is not universal ($archs)." >&2
    exit 1
  fi
done

make_dmg() {
  echo "▶ Making LocalVault.dmg…"
  local staging
  staging="$(mktemp -d)"
  mkdir -p "$staging/volume" "$(dirname "$DMG_FILE")"
  ditto "$APP_BUNDLE" "$staging/volume/LocalVault.app"
  ln -s /Applications "$staging/volume/Applications"
  diskutil image create from --volumeName LocalVault --format UDZO "$staging/volume" "$staging/LocalVault.dmg" >/dev/null
  mv "$staging/LocalVault.dmg" "$DMG_FILE"
  rm -rf "$staging"
}

if [[ "$UNSIGNED" -eq 1 ]]; then
  if [[ "$MAKE_DMG" -eq 1 ]]; then
    make_dmg
  fi
  echo "LocalVault.app assembled, NOT signed (structure check only): $APP_BUNDLE"
  exit 0
fi
echo "   LocalVault.app is universal (arm64 + x86_64) and signed."

if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  echo "▶ Notarising LocalVault.app…"
  ZIP_DIR="$(mktemp -d)"
  ditto -c -k --keepParent "$APP_BUNDLE" "$ZIP_DIR/LocalVault.zip"
  notarize "$ZIP_DIR/LocalVault.zip"
  rm -rf "$ZIP_DIR"
  xcrun stapler staple "$APP_BUNDLE"
  SPCTL_OUT="$(spctl -a -vv -t exec "$APP_BUNDLE" 2>&1 || true)"
  if ! grep -q 'source=Notarized Developer ID' <<<"$SPCTL_OUT"; then
    echo "ERROR: $APP_BUNDLE is not notarised (spctl)." >&2
    echo "$SPCTL_OUT" >&2
    exit 1
  fi
  echo "   LocalVault.app is notarised (Gatekeeper OK)."
fi

# Update artifacts in Tauri's format (no ._ files, no extended attributes). The signature is
# bound to the version: the Rust updater refuses an archive signed for another one.
if [[ "$LOCAL_BUILD" -eq 0 ]]; then
  COPYFILE_DISABLE=1 tar --no-xattrs -czf "$TAR_FILE" -C "$BUNDLE_DIR" LocalVault.app
  (cd "$DESKTOP_DIR/src-tauri" && cargo tauri signer sign --app-version "$VERSION" "$TAR_FILE" >/dev/null)
  [[ -f "$TAR_FILE.sig" ]] || { echo "ERROR: no update signature ($TAR_FILE.sig)." >&2; exit 1; }
fi

if [[ "$MAKE_DMG" -eq 1 ]]; then
  make_dmg
  codesign --force --timestamp --sign "$SIGNING_ID" "$DMG_FILE"
  if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
    echo "▶ Notarising LocalVault.dmg…"
    notarize "$DMG_FILE"
    xcrun stapler staple "$DMG_FILE"
    DMG_SPCTL_OUT="$(spctl -a -vv -t open --context context:primary-signature "$DMG_FILE" 2>&1 || true)"
    if ! grep -q 'source=Notarized Developer ID' <<<"$DMG_SPCTL_OUT"; then
      echo "ERROR: $DMG_FILE is not notarised (spctl)." >&2
      echo "$DMG_SPCTL_OUT" >&2
      exit 1
    fi
    echo "   LocalVault.dmg is notarised (Gatekeeper OK)."
  fi
fi

echo "LocalVault.app ready: $APP_BUNDLE"
