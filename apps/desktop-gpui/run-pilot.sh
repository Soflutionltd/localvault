#!/bin/sh
# Builds the pilot and signs it with a stable identity before running it: an unsigned build is a
# new program to macOS at every compile, and the Keychain then asks for the login password.
set -eu
cd "$(dirname "$0")"
cargo build -q
codesign --force --sign "${LOCALVAULT_SIGNING_ID:-Developer ID Application: Soflution ltd (TB8CC687M3)}" \
  --identifier com.localvault.gpui-pilot target/debug/localvault-gpui
exec target/debug/localvault-gpui
