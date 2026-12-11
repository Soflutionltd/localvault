#!/bin/sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/../../.." && pwd)"
TARGET_TRIPLE="${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | awk '/^host:/ { print $2 }')}"
BIN_DIR="$REPO_ROOT/apps/desktop/src-tauri/binaries"

mkdir -p "$BIN_DIR"

EXT=""
case "$TARGET_TRIPLE" in
  *windows*) EXT=".exe" ;;
esac

if [ "$TARGET_TRIPLE" = "universal-apple-darwin" ]; then
  (
    cd "$REPO_ROOT"
    cargo build --release --target aarch64-apple-darwin -p vault-mcp -p vault-native-host -p vault-cli
    cargo build --release --target x86_64-apple-darwin -p vault-mcp -p vault-native-host -p vault-cli
  )
  for bin in vault-mcp vault-native-host vault-cli; do
    cp "$REPO_ROOT/target/aarch64-apple-darwin/release/$bin" "$BIN_DIR/$bin-aarch64-apple-darwin"
    cp "$REPO_ROOT/target/x86_64-apple-darwin/release/$bin" "$BIN_DIR/$bin-x86_64-apple-darwin"
    lipo -create \
      "$REPO_ROOT/target/aarch64-apple-darwin/release/$bin" \
      "$REPO_ROOT/target/x86_64-apple-darwin/release/$bin" \
      -output "$BIN_DIR/$bin-$TARGET_TRIPLE"
    chmod 755 "$BIN_DIR/$bin-aarch64-apple-darwin" "$BIN_DIR/$bin-x86_64-apple-darwin" "$BIN_DIR/$bin-$TARGET_TRIPLE"
  done
else
  (
    cd "$REPO_ROOT"
    cargo build --release --target "$TARGET_TRIPLE" -p vault-mcp -p vault-native-host -p vault-cli
  )
  for bin in vault-mcp vault-native-host vault-cli; do
    cp "$REPO_ROOT/target/$TARGET_TRIPLE/release/$bin$EXT" "$BIN_DIR/$bin-$TARGET_TRIPLE$EXT"
    if [ -z "$EXT" ]; then
      chmod 755 "$BIN_DIR/$bin-$TARGET_TRIPLE"
    fi
  done
fi
