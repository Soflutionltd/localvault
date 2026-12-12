#!/usr/bin/env bash
# LocalVault — Mac App Store edition (App Sandbox, bundle com.soflution.localvault, same App Store
# Connect app as the iPhone version). Builds LocalVault.app with the AutoFill extension, signs it
# for the store and wraps it in LocalVault.pkg. Uploads only with --upload.
#
# Usage:
#   ./apps/desktop/scripts/build-macos-appstore.sh --build-number 1 [--upload]
#   ./apps/desktop/scripts/build-macos-appstore.sh --sandbox-test
#
# --sandbox-test signs ad hoc with the sandbox entitlements only (no store certificate needed),
# to run the sandboxed app on this Mac. AutoFill needs the real signature and stays off there.
#
# Store signing needs, in the login keychain: "Apple Distribution: Soflution ltd (TB8CC687M3)"
# and "3rd Party Mac Developer Installer: Soflution ltd (TB8CC687M3)"; and in
# ~/.local/share/localvault-signing: LocalVaultMAS.provisionprofile and
# LocalVaultMASAutofill.provisionprofile (Mac App Store profiles).

set -euo pipefail

BUILD_NUMBER=""
UPLOAD=0
SANDBOX_TEST=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --build-number) BUILD_NUMBER="${2:-}"; shift 2 ;;
    --upload) UPLOAD=1; shift ;;
    --sandbox-test) SANDBOX_TEST=1; shift ;;
    *) echo "Option inconnue : $1" >&2; exit 1 ;;
  esac
done
if [[ "$SANDBOX_TEST" -eq 0 && ! "$BUILD_NUMBER" =~ ^[0-9]+$ ]]; then
  echo "ERREUR : --build-number <entier> est obligatoire (il doit augmenter à chaque envoi)." >&2
  exit 1
fi

TARGET_TRIPLE="universal-apple-darwin"
DESKTOP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$DESKTOP_DIR/../.." && pwd)"
STORE_DIR="$DESKTOP_DIR/macos-appstore"
AUTOFILL_DIR="$DESKTOP_DIR/macos-autofill"
TAURI_OUT="$REPO_ROOT/target/${TARGET_TRIPLE}/release/bundle/macos/LocalVault.app"
OUT_DIR="$REPO_ROOT/target/appstore"
APP_BUNDLE="$OUT_DIR/LocalVault.app"
PKG_FILE="$OUT_DIR/LocalVault.pkg"
APP_ID="com.soflution.localvault"
APP_SIGN_ID="${LOCALVAULT_MAS_APP_IDENTITY:-Apple Distribution: Soflution ltd (TB8CC687M3)}"
PKG_SIGN_ID="${LOCALVAULT_MAS_INSTALLER_IDENTITY:-3rd Party Mac Developer Installer: Soflution ltd (TB8CC687M3)}"
SIGNING_DIR="${LOCALVAULT_SIGNING_DIR:-$HOME/.local/share/localvault-signing}"
HOST_PROFILE="$SIGNING_DIR/LocalVaultMAS.provisionprofile"
EXT_PROFILE="$SIGNING_DIR/LocalVaultMASAutofill.provisionprofile"

if [[ "$SANDBOX_TEST" -eq 0 ]]; then
  for profile in "$HOST_PROFILE" "$EXT_PROFILE"; do
    [[ -f "$profile" ]] || { echo "ERREUR : profil absent : $profile" >&2; exit 1; }
  done
  for identity in "$APP_SIGN_ID" "$PKG_SIGN_ID"; do
    security find-identity -v | grep -qF "$identity" \
      || { echo "ERREUR : certificat absent du trousseau : $identity" >&2; exit 1; }
  done
fi

node --check "$DESKTOP_DIR/ui/app.js"
rm -rf "$TAURI_OUT" "$OUT_DIR"
mkdir -p "$OUT_DIR"

echo "▶ Compilation de l'édition App Store (universelle)…"
(
  export TAURI_ENV_TARGET_TRIPLE="$TARGET_TRIPLE"
  cd "$DESKTOP_DIR/src-tauri"
  cargo tauri build --target "$TARGET_TRIPLE" --bundles app --no-sign \
    --features app-store --config tauri.appstore.conf.json -- --no-default-features
)
ditto "$TAURI_OUT" "$APP_BUNDLE"

INFO="$APP_BUNDLE/Contents/Info.plist"
[[ "$(plutil -extract CFBundleIdentifier raw "$INFO")" == "$APP_ID" ]] \
  || { echo "ERREUR : identifiant inattendu dans $INFO" >&2; exit 1; }
for helper in vault-mcp vault-native-host vault-cli; do
  [[ ! -e "$APP_BUNDLE/Contents/MacOS/$helper" ]] \
    || { echo "ERREUR : $helper ne doit pas être dans l'édition App Store." >&2; exit 1; }
done
# No ITSAppUsesNonExemptEncryption key: a YES needs the ITSEncryptionExportComplianceCode of an
# approved declaration, so export compliance is answered per build in App Store Connect instead.
plutil -remove ITSAppUsesNonExemptEncryption "$INFO" 2>/dev/null || true
if [[ -n "$BUILD_NUMBER" ]]; then
  plutil -replace CFBundleVersion -string "$BUILD_NUMBER" "$INFO"
fi
APP_VERSION="$(plutil -extract CFBundleShortVersionString raw "$INFO")"
APP_BUILD="$(plutil -extract CFBundleVersion raw "$INFO")"

echo "▶ Extension de remplissage automatique…"
"$AUTOFILL_DIR/build-macos-autofill.sh"
APPEX="$APP_BUNDLE/Contents/PlugIns/LocalVaultAutofill.appex"
mkdir -p "$APP_BUNDLE/Contents/PlugIns"
ditto "$AUTOFILL_DIR/build/LocalVaultAutofill.appex" "$APPEX"
plutil -replace CFBundleIdentifier -string "$APP_ID.autofill" "$APPEX/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$APP_VERSION" "$APPEX/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$APP_BUILD" "$APPEX/Contents/Info.plist"

if [[ "$SANDBOX_TEST" -eq 1 ]]; then
  echo "▶ Signature ad hoc pour l'essai en bac à sable…"
  rm -rf "$APPEX"
  TEST_ENT="$OUT_DIR/sandbox-test.entitlements"
  cp "$STORE_DIR/LocalVault.entitlements" "$TEST_ENT"
  for key in com.apple.security.application-groups com.apple.application-identifier \
    com.apple.developer.team-identifier keychain-access-groups \
    com.apple.developer.authentication-services.autofill-credential-provider; do
    /usr/libexec/PlistBuddy -c "Delete :$key" "$TEST_ENT"
  done
  codesign --force --sign - --entitlements "$TEST_ENT" "$APP_BUNDLE"
  codesign --verify --strict "$APP_BUNDLE"
  echo "Édition App Store (essai) prête : $APP_BUNDLE"
  exit 0
fi

echo "▶ Signature pour le Mac App Store…"
cp "$EXT_PROFILE" "$APPEX/Contents/embedded.provisionprofile"
cp "$HOST_PROFILE" "$APP_BUNDLE/Contents/embedded.provisionprofile"
codesign --force --options runtime --timestamp --sign "$APP_SIGN_ID" \
  --entitlements "$STORE_DIR/LocalVaultAutofill.entitlements" "$APPEX"
codesign --force --options runtime --timestamp --sign "$APP_SIGN_ID" \
  --entitlements "$STORE_DIR/LocalVault.entitlements" "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

for bin_file in "$APP_BUNDLE"/Contents/MacOS/* "$APPEX"/Contents/MacOS/*; do
  archs="$(lipo -archs "$bin_file")"
  if [[ "$archs" != *arm64* || "$archs" != *x86_64* ]]; then
    echo "ERREUR : $bin_file n'est pas universel ($archs)." >&2
    exit 1
  fi
done

echo "▶ Paquet d'installation…"
productbuild --component "$APP_BUNDLE" /Applications --sign "$PKG_SIGN_ID" "$PKG_FILE"
echo "LocalVault.pkg $APP_VERSION ($APP_BUILD) prêt : $PKG_FILE"

if [[ "$UPLOAD" -eq 1 ]]; then
  echo "▶ Envoi à App Store Connect…"
  xcrun altool --upload-app --type macos --file "$PKG_FILE" \
    --apiKey "${ASC_KEY_ID:-77ZLGAGK7W}" \
    --apiIssuer "${ASC_ISSUER_ID:-ab5aeb0f-f6b3-43e8-bf3f-5ed0dc325471}"
fi
