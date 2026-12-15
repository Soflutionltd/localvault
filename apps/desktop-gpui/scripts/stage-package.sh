#!/usr/bin/env bash
# LocalVault (Rust interface) — builds what a Windows or Linux installer holds and lays it out
# for cargo-packager (see [package.metadata.packager] in Cargo.toml): the window under the name
# the Tauri app gives it (localvault), and the helpers named after the target triple.
# Builds for the computer it runs on. Publishes nothing.
#
# Usage: ./apps/desktop-gpui/scripts/stage-package.sh
#        then, from apps/desktop-gpui: cargo packager --formats deb,appimage   (Linux)
#                                      cargo packager --formats nsis,wix       (Windows)

set -euo pipefail

GPUI_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$GPUI_DIR/../.." && pwd)"
TARGET_TRIPLE="$(rustc -vV | awk '/^host:/ { print $2 }')"
SIDECARS=(vault-mcp vault-native-host vault-cli)

EXT=""
case "$TARGET_TRIPLE" in
  *windows*) EXT=".exe" ;;
esac

# The GPUI crate is outside the cargo workspace: each has its own target directory.
GPUI_RELEASE_DIR="${CARGO_TARGET_DIR:-$GPUI_DIR/target}/release"
SIDECAR_RELEASE_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}/release"
STAGE_DIR="$GPUI_DIR/target/package-stage"

(cd "$GPUI_DIR" && cargo build --release --locked --bin localvault-gpui)
(cd "$REPO_ROOT" && cargo build --release --locked -p vault-mcp -p vault-native-host -p vault-cli)

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"
cp "$GPUI_RELEASE_DIR/localvault-gpui$EXT" "$STAGE_DIR/localvault$EXT"
for bin in "${SIDECARS[@]}"; do
  cp "$SIDECAR_RELEASE_DIR/$bin$EXT" "$STAGE_DIR/$bin-$TARGET_TRIPLE$EXT"
done
if [[ -z "$EXT" ]]; then
  chmod 755 "$STAGE_DIR"/*
fi

echo "Staged for cargo-packager ($TARGET_TRIPLE): $STAGE_DIR"
ls -l "$STAGE_DIR"
