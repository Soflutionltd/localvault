#!/usr/bin/env bash
# LocalVault — construit LocalVault.app (universel, remplissage automatique macOS inclus, signé, notarisé)
# et les artefacts de mise à jour (.app.tar.gz + .sig). Ne publie rien.
#
# À utiliser pour une installation locale ; release.sh l'appelle aussi. Un simple `cargo tauri build`
# produit une app sans l'extension de remplissage automatique macOS.
#
# Usage : ./apps/desktop/scripts/build-macos-app.sh [--skip-notarize]

set -euo pipefail

SKIP_NOTARIZE=0
[[ "${1:-}" == "--skip-notarize" ]] && SKIP_NOTARIZE=1

TARGET_TRIPLE="universal-apple-darwin"
DESKTOP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$DESKTOP_DIR/../.." && pwd)"
BUNDLE_DIR="$REPO_ROOT/target/${TARGET_TRIPLE}/release/bundle/macos"
APP_BUNDLE="$BUNDLE_DIR/LocalVault.app"
TAR_FILE="$APP_BUNDLE.tar.gz"

# shellcheck source=release-env.sh
source "$DESKTOP_DIR/scripts/release-env.sh"

node --check "$DESKTOP_DIR/ui/app.js"
rm -rf "$APP_BUNDLE" "$TAR_FILE" "$TAR_FILE.sig"

# L'extension est ajoutée après Tauri : la notarisation et l'archive de mise à jour viennent donc ensuite.
(
  unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
  export TAURI_ENV_TARGET_TRIPLE="$TARGET_TRIPLE"
  cd "$DESKTOP_DIR/src-tauri"
  cargo tauri build --target "$TARGET_TRIPLE" --bundles app \
    --config '{"bundle":{"createUpdaterArtifacts":false}}'
)

"$DESKTOP_DIR/macos-autofill/build-macos-autofill.sh" "$APP_BUNDLE"

# Vérification des deux tranches arm64 + x86_64 sur tous les binaires du bundle
for bin_file in "$APP_BUNDLE"/Contents/MacOS/* "$APP_BUNDLE"/Contents/PlugIns/*.appex/Contents/MacOS/*; do
  archs="$(lipo -archs "$bin_file")"
  if [[ "$archs" != *arm64* || "$archs" != *x86_64* ]]; then
    echo "ERREUR : $bin_file n'est pas universel ($archs)." >&2
    exit 1
  fi
done
echo "   LocalVault.app universel (arm64 + x86_64) et signé."

if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  echo "▶ Notarisation de LocalVault.app…"
  ZIP_DIR="$(mktemp -d)"
  ditto -c -k --keepParent "$APP_BUNDLE" "$ZIP_DIR/LocalVault.zip"
  notarize "$ZIP_DIR/LocalVault.zip"
  rm -rf "$ZIP_DIR"
  xcrun stapler staple "$APP_BUNDLE"
  SPCTL_OUT="$(spctl -a -vv -t exec "$APP_BUNDLE" 2>&1 || true)"
  if ! grep -q 'source=Notarized Developer ID' <<<"$SPCTL_OUT"; then
    echo "ERREUR : $APP_BUNDLE n'est pas notarisé (spctl)." >&2
    echo "$SPCTL_OUT" >&2
    exit 1
  fi
  echo "   LocalVault.app notarisé (Gatekeeper OK)."
fi

# Artefacts de mise à jour Tauri (sans fichiers ._ ni attributs étendus)
COPYFILE_DISABLE=1 tar --no-xattrs -czf "$TAR_FILE" -C "$BUNDLE_DIR" LocalVault.app
(cd "$DESKTOP_DIR/src-tauri" && cargo tauri signer sign "$TAR_FILE" >/dev/null)
[[ -f "$TAR_FILE.sig" ]] || { echo "ERREUR : signature de mise à jour absente ($TAR_FILE.sig)." >&2; exit 1; }

echo "LocalVault.app prêt : $APP_BUNDLE"
