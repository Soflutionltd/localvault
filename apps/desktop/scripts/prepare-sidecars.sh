#!/bin/sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/../../.." && pwd)"
TARGET_TRIPLE="${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | awk '/^host:/ { print $2 }')}"
BIN_DIR="$REPO_ROOT/apps/desktop/src-tauri/binaries"

mkdir -p "$BIN_DIR"

(
  cd "$REPO_ROOT"
  cargo build --release -p vault-mcp -p vault-native-host -p vault-cli
)

for bin in vault-mcp vault-native-host vault-cli; do
  cp "$REPO_ROOT/target/release/$bin" "$BIN_DIR/$bin-$TARGET_TRIPLE"
  chmod 755 "$BIN_DIR/$bin-$TARGET_TRIPLE"
done
