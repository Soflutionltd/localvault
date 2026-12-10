#!/usr/bin/env bash
set -euo pipefail

# Builds LocalVaultAutofill.appex and localvault-autofill-sync helper, then embeds and signs
# them into an already-built LocalVault.app bundle using Developer ID + provisioning profiles.
#
# Usage:
#   ./apps/desktop/macos-autofill/build-macos-autofill.sh [path/to/LocalVault.app]

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_BUNDLE="${1:-}"
SIGNING_IDENTITY="${LOCALVAULT_SIGNING_IDENTITY:-Developer ID Application: Soflution ltd (TB8CC687M3)}"
SIGNING_DIR="${LOCALVAULT_SIGNING_DIR:-$HOME/.local/share/localvault-signing}"
HOST_PROFILE="${LOCALVAULT_DESKTOP_PROFILE:-$SIGNING_DIR/LocalVaultDesktop.provisionprofile}"
EXT_PROFILE="${LOCALVAULT_AUTOFILL_PROFILE:-$SIGNING_DIR/LocalVaultDesktopAutofill.provisionprofile}"

OUT_DIR="$SCRIPT_DIR/build"
APPEX_DIR="$OUT_DIR/LocalVaultAutofill.appex"
HELPER_BIN="$OUT_DIR/localvault-autofill-sync"

rm -rf "$OUT_DIR"
mkdir -p "$APPEX_DIR/Contents/MacOS"

SDK_PATH="$(xcrun --sdk macosx --show-sdk-path)"
ARCH="$(uname -m)"
TARGET="${ARCH}-apple-macos14.0"

echo "==> Compiling LocalVaultAutofill.appex ($TARGET)..."
swiftc \
  -O \
  -sdk "$SDK_PATH" \
  -target "$TARGET" \
  -application-extension \
  -framework AppKit \
  -framework AuthenticationServices \
  -framework CryptoKit \
  -framework LocalAuthentication \
  -framework Security \
  -Xlinker -e -Xlinker _NSExtensionMain \
  "$SCRIPT_DIR/Shared/MacAutofillStore.swift" \
  "$SCRIPT_DIR/Extension/CredentialProviderViewController.swift" \
  -o "$APPEX_DIR/Contents/MacOS/LocalVaultAutofill"

cp "$SCRIPT_DIR/Extension/Info.plist" "$APPEX_DIR/Contents/Info.plist"

echo "==> Compiling localvault-autofill-sync helper ($TARGET)..."
swiftc \
  -O \
  -sdk "$SDK_PATH" \
  -target "$TARGET" \
  -framework AuthenticationServices \
  -framework CryptoKit \
  -framework Security \
  "$SCRIPT_DIR/Shared/MacAutofillStore.swift" \
  "$SCRIPT_DIR/Helper/main.swift" \
  -o "$HELPER_BIN"

if [[ -z "$APP_BUNDLE" ]]; then
  echo "Built artifacts in $OUT_DIR (pass a LocalVault.app path to embed and sign)."
  exit 0
fi

if [[ ! -d "$APP_BUNDLE" ]]; then
  echo "Error: app bundle not found: $APP_BUNDLE" >&2
  exit 1
fi

if [[ ! -f "$HOST_PROFILE" || ! -f "$EXT_PROFILE" ]]; then
  echo "Error: Developer ID provisioning profiles missing in $SIGNING_DIR" >&2
  exit 1
fi

echo "==> Embedding into $APP_BUNDLE..."
mkdir -p "$APP_BUNDLE/Contents/PlugIns"
rm -rf "$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex"
cp -R "$APPEX_DIR" "$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex"
cp "$EXT_PROFILE" "$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex/Contents/embedded.provisionprofile"

cp "$HELPER_BIN" "$APP_BUNDLE/Contents/MacOS/localvault-autofill-sync"
cp "$HOST_PROFILE" "$APP_BUNDLE/Contents/embedded.provisionprofile"

echo "==> Signing inside-out with $SIGNING_IDENTITY..."
codesign --force --options runtime --timestamp \
  --sign "$SIGNING_IDENTITY" \
  --entitlements "$SCRIPT_DIR/Extension/LocalVaultAutofill.entitlements" \
  "$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex"

codesign --force --options runtime --timestamp \
  --sign "$SIGNING_IDENTITY" \
  --identifier "com.localvault.desktop" \
  --entitlements "$SCRIPT_DIR/Host/LocalVaultDesktop.entitlements" \
  "$APP_BUNDLE/Contents/MacOS/localvault-autofill-sync"

for bin in vault-mcp vault-native-host vault-cli; do
  if [[ -f "$APP_BUNDLE/Contents/MacOS/$bin" ]]; then
    codesign --force --options runtime --timestamp \
      --sign "$SIGNING_IDENTITY" \
      "$APP_BUNDLE/Contents/MacOS/$bin"
  fi
done

codesign --force --options runtime --timestamp \
  --sign "$SIGNING_IDENTITY" \
  --entitlements "$SCRIPT_DIR/Host/LocalVaultDesktop.entitlements" \
  "$APP_BUNDLE"

echo "==> Verifying bundle signature..."
codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"
echo "Done: $APP_BUNDLE is ready with macOS Passkey & AutoFill Credential Provider."
