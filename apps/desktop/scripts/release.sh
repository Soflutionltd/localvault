#!/usr/bin/env bash
# LocalVault — release one-shot macOS (binaire universel signé, notarisé + auto-update Tauri v2)
#
# Usage :
#   ./apps/desktop/scripts/release.sh
#   ./apps/desktop/scripts/release.sh "Notes de version courtes"
#   ./apps/desktop/scripts/release.sh --skip-notarize "Test local"
#
# Prérequis :
#   - Clé de signature updater : ~/.tauri/localvault_updater.key (hors dépôt)
#   - Identité Developer ID Application dans le trousseau macOS
#   - gh CLI authentifié avec accès en écriture à Soflutionltd/localvault
#   - Identifiants App Store Connect dans ~/.tauri/apple_notary.env ou en variables
#     d'environnement (APPLE_API_KEY + APPLE_API_ISSUER + APPLE_API_KEY_PATH, ou
#     APPLE_ID + APPLE_PASSWORD + APPLE_TEAM_ID), sauf si --skip-notarize

set -euo pipefail

REPO="Soflutionltd/localvault"
KEY_PATH="$HOME/.tauri/localvault_updater.key"
NOTARY_ENV="$HOME/.tauri/apple_notary.env"
SIGNING_ID="${APPLE_SIGNING_IDENTITY:-Developer ID Application: Soflution ltd (TB8CC687M3)}"
TARGET_TRIPLE="universal-apple-darwin"

SKIP_NOTARIZE=0
NOTES=""
for arg in "$@"; do
  if [[ "$arg" == "--skip-notarize" ]]; then
    SKIP_NOTARIZE=1
  elif [[ -z "$NOTES" ]]; then
    NOTES="$arg"
  fi
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DESKTOP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$DESKTOP_DIR/../.." && pwd)"
cd "$REPO_ROOT"

# Clé de signature updater (minisign)
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  if [[ -f "$KEY_PATH" ]]; then
    export TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_PATH")"
    export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
  else
    echo "ERREUR : clé de signature absente ($KEY_PATH) et TAURI_SIGNING_PRIVATE_KEY non défini." >&2
    exit 1
  fi
fi

# Identifiants de notarisation Apple (obligatoires par défaut)
if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  if [[ -f "$NOTARY_ENV" ]]; then
    set -a
    # shellcheck source=/dev/null
    source "$NOTARY_ENV"
    set +a
  fi
  if [[ -n "${APPLE_API_KEY:-}" && -z "${APPLE_API_KEY_PATH:-}" ]]; then
    CANDIDATE_KEY="$HOME/.appstoreconnect/private_keys/AuthKey_${APPLE_API_KEY}.p8"
    if [[ -f "$CANDIDATE_KEY" ]]; then
      export APPLE_API_KEY_PATH="$CANDIDATE_KEY"
    fi
  fi
  if [[ ( -z "${APPLE_API_KEY_PATH:-}" || -z "${APPLE_API_KEY:-}" || -z "${APPLE_API_ISSUER:-}" ) && ( -z "${APPLE_ID:-}" || -z "${APPLE_PASSWORD:-}" || -z "${APPLE_TEAM_ID:-}" ) ]]; then
    echo "ERREUR : aucun identifiant de notarisation ($NOTARY_ENV absent et variables APPLE_API_* / APPLE_ID non définies)." >&2
    echo "Utilisez --skip-notarize uniquement pour un test interne." >&2
    exit 1
  fi
else
  unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
fi

VERSION="$(grep -m1 '"version"' "$DESKTOP_DIR/src-tauri/tauri.conf.json" | sed -E 's/.*"([0-9]+\.[0-9]+\.[0-9]+)".*/\1/')"
TAG="v${VERSION}"
echo "▶ Release LocalVault ${TAG} (${TARGET_TRIPLE}) -> ${REPO}"

# Validation frontend rapide avant de compiler
node --check "$DESKTOP_DIR/ui/app.js"

# Build Tauri universel signé + artefacts updater (.app.tar.gz + .sig)
export TAURI_ENV_TARGET_TRIPLE="$TARGET_TRIPLE"
(cd "$DESKTOP_DIR/src-tauri" && cargo tauri build --target "$TARGET_TRIPLE" --bundles app)

BUNDLE_DIR="$REPO_ROOT/target/${TARGET_TRIPLE}/release/bundle"
APP_BUNDLE="${BUNDLE_DIR}/macos/LocalVault.app"
TAR_FILE="${BUNDLE_DIR}/macos/LocalVault.app.tar.gz"
SIG_FILE="${TAR_FILE}.sig"
DMG_FILE="${BUNDLE_DIR}/dmg/LocalVault.dmg"

if [[ ! -d "$APP_BUNDLE" || ! -f "$TAR_FILE" || ! -f "$SIG_FILE" ]]; then
  echo "ERREUR : artefacts updater manquants ($TAR_FILE + .sig)." >&2
  exit 1
fi

# Vérification des deux tranches arm64 + x86_64 sur tous les binaires du bundle
for bin_file in "$APP_BUNDLE"/Contents/MacOS/*; do
  archs="$(lipo -archs "$bin_file")"
  if [[ "$archs" != *arm64* || "$archs" != *x86_64* ]]; then
    echo "ERREUR : $bin_file n'est pas universel ($archs)." >&2
    exit 1
  fi
done
codesign --verify --deep --strict "$APP_BUNDLE"
echo "   LocalVault.app universel (arm64 + x86_64) et signé."

if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  SPCTL_OUT="$(spctl -a -vv -t exec "$APP_BUNDLE" 2>&1 || true)"
  if ! grep -q 'source=Notarized Developer ID' <<<"$SPCTL_OUT"; then
    echo "ERREUR : $APP_BUNDLE n'est pas notarisé (spctl)." >&2
    echo "$SPCTL_OUT" >&2
    exit 1
  fi
  echo "   LocalVault.app notarisé (Gatekeeper OK)."
fi

# Création du DMG pour les nouvelles installations
echo "▶ Création de LocalVault.dmg…"
DMG_STAGING="$(mktemp -d)"
ditto "$APP_BUNDLE" "$DMG_STAGING/LocalVault.app"
ln -s /Applications "$DMG_STAGING/Applications"
mkdir -p "$(dirname "$DMG_FILE")"
hdiutil create -volname "LocalVault" -srcfolder "$DMG_STAGING" -ov -format UDZO "$DMG_FILE" >/dev/null
rm -rf "$DMG_STAGING"
codesign --force --timestamp --sign "$SIGNING_ID" "$DMG_FILE"

if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  echo "▶ Notarisation de LocalVault.dmg…"
  if [[ -n "${APPLE_API_KEY_PATH:-}" ]]; then
    xcrun notarytool submit "$DMG_FILE" \
      --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" \
      --wait
  else
    xcrun notarytool submit "$DMG_FILE" \
      --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" \
      --wait
  fi
  xcrun stapler staple "$DMG_FILE"
  DMG_SPCTL_OUT="$(spctl -a -vv -t open --context context:primary-signature "$DMG_FILE" 2>&1 || true)"
  if ! grep -q 'source=Notarized Developer ID' <<<"$DMG_SPCTL_OUT"; then
    echo "ERREUR : $DMG_FILE n'est pas notarisé (spctl)." >&2
    echo "$DMG_SPCTL_OUT" >&2
    exit 1
  fi
  echo "   LocalVault.dmg notarisé (Gatekeeper OK)."
fi

ICLOUD_MAC_DIR="$HOME/Library/Mobile Documents/com~apple~CloudDocs/Downloads/Mac"
if [[ -d "$ICLOUD_MAC_DIR" ]]; then
  cp "$DMG_FILE" "$ICLOUD_MAC_DIR/LocalVault_${VERSION}_universal.dmg"
fi

# Manifeste latest.json pour tauri-plugin-updater
PUB_DATE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
SIG_CONTENT="$(cat "$SIG_FILE")"
DOWNLOAD_URL="https://github.com/${REPO}/releases/download/${TAG}/LocalVault.app.tar.gz"
DMG_URL="https://github.com/${REPO}/releases/download/${TAG}/LocalVault.dmg"
[[ -z "$NOTES" ]] && NOTES="Améliorations de sécurité, stabilité et synchronisation."

MANIFEST="${BUNDLE_DIR}/latest.json"
EXISTING_MANIFEST=""
if gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1; then
  EXISTING_MANIFEST="$(mktemp)"
  if ! gh release download "$TAG" --repo "$REPO" --pattern "latest.json" -O "$EXISTING_MANIFEST" 2>/dev/null; then
    rm -f "$EXISTING_MANIFEST"
    EXISTING_MANIFEST=""
  fi
fi
python3 - "$MANIFEST" "$VERSION" "$NOTES" "$PUB_DATE" "$SIG_CONTENT" "$DOWNLOAD_URL" "$EXISTING_MANIFEST" <<'PY'
import json, sys
from pathlib import Path
out, version, notes, pub_date, sig, url, existing = sys.argv[1:8]
clean_notes = " · ".join(line.strip() for line in notes.replace("\r", "").splitlines() if line.strip())
platforms = {}
if existing and Path(existing).exists():
    try:
        prev = json.loads(Path(existing).read_text())
        if prev.get("version") == version and isinstance(prev.get("platforms"), dict):
            platforms.update(prev["platforms"])
    except Exception:
        pass
platforms["darwin-aarch64"] = {"signature": sig, "url": url}
platforms["darwin-x86_64"] = {"signature": sig, "url": url}
payload = {
    "version": version,
    "notes": clean_notes,
    "pub_date": pub_date,
    "platforms": platforms,
}
Path(out).write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n")
PY
[[ -n "$EXISTING_MANIFEST" ]] && rm -f "$EXISTING_MANIFEST"

RELEASE_NOTES="## Nouveautés

${NOTES}

## Téléchargements

macOS (Apple Silicon et Intel) : LocalVault.dmg (ou localvault-${VERSION}-macos-universal.dmg via Lobby Suite).
Windows (x64) : LocalVault_${VERSION}_x64_en-US.msi ou LocalVault_${VERSION}_x64-setup.exe.
Linux (x64) : LocalVault_${VERSION}_amd64.deb ou LocalVault_${VERSION}_amd64.AppImage.
Extension navigateur : LocalVault-Browser-Extension.zip."

# Le hub Lobby Suite installe depuis ce nom et vérifie SHA256SUMS.txt
LAUNCHER_DMG="${BUNDLE_DIR}/dmg/localvault-${VERSION}-macos-universal.dmg"
cp "$DMG_FILE" "$LAUNCHER_DMG"
SUMS_FILE="${BUNDLE_DIR}/dmg/SHA256SUMS.txt"
DMG_HASH="$(shasum -a 256 "$LAUNCHER_DMG" | awk '{print $1}')"
printf '%s  localvault-%s-macos-universal.dmg\n' "$DMG_HASH" "$VERSION" >"$SUMS_FILE"

echo "▶ Publication de la release ${TAG} sur ${REPO}…"
if gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1; then
  EXISTING_SUMS="$(mktemp)"
  if gh release download "$TAG" --repo "$REPO" --pattern "SHA256SUMS.txt" -O "$EXISTING_SUMS" 2>/dev/null; then
    python3 - "$EXISTING_SUMS" "$SUMS_FILE" <<'PY'
import sys
from pathlib import Path
existing = Path(sys.argv[1]).read_text().splitlines()
fresh = Path(sys.argv[2]).read_text().splitlines()
by_name = {}
for line in existing + fresh:
    parts = line.strip().split()
    if len(parts) >= 2:
        by_name[parts[-1]] = f"{parts[0]}  {parts[-1]}"
Path(sys.argv[2]).write_text("\n".join(by_name[k] for k in sorted(by_name)) + "\n")
PY
  fi
  rm -f "$EXISTING_SUMS"
  gh release upload "$TAG" "$TAR_FILE" "$SIG_FILE" "$MANIFEST" "$DMG_FILE" "$LAUNCHER_DMG" "$SUMS_FILE" \
    --repo "$REPO" --clobber
  gh release edit "$TAG" --repo "$REPO" --title "LocalVault ${VERSION}" --notes "$RELEASE_NOTES" >/dev/null
else
  TARGET_SHA="$(gh api "repos/${REPO}/commits/main" --jq .sha)"
  gh release create "$TAG" "$TAR_FILE" "$SIG_FILE" "$MANIFEST" "$DMG_FILE" "$LAUNCHER_DMG" "$SUMS_FILE" \
    --repo "$REPO" --title "LocalVault ${VERSION}" --notes "$RELEASE_NOTES" --latest \
    --target "$TARGET_SHA"
fi

echo "▶ Vérification du pointeur /releases/latest -> ${TAG}…"
gh release edit "$TAG" --repo "$REPO" --draft=false --latest >/dev/null
LATEST_OK=0
for attempt in 1 2 3 4 5 6 7 8 9 10; do
  LATEST_LOC="$(curl -fsI "https://github.com/${REPO}/releases/latest/download/latest.json?ts=$(date +%s)" \
    | awk 'tolower($1)=="location:" {print $2; exit}' | tr -d '\r')"
  if [[ "$LATEST_LOC" == *"/download/${TAG}/"* ]]; then
    LATEST_OK=1
    break
  fi
  echo "   encore ${LATEST_LOC:-inconnu} (essai ${attempt})"
  gh release edit "$TAG" --repo "$REPO" --draft=false --latest >/dev/null || true
  sleep 2
done
if [[ "$LATEST_OK" -ne 1 ]]; then
  echo "ERREUR : /releases/latest/download/latest.json ne pointe pas sur ${TAG}." >&2
  exit 1
fi

echo
echo "Release ${TAG} publiée sur ${REPO}."
echo "Les utilisateurs sur une version avec updater recevront la pop-up de mise à jour."
