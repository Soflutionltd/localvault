#!/bin/bash
# Keep the dynamic framework ABI expected by flutter_rust_bridge.
set -euo pipefail
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export CARGO_TARGET_DIR="$PROJECT_TEMP_DIR/localvault-rust"
manifest="$SRCROOT/../rust/Cargo.toml"
libs=()
profile=release
if [[ "$CONFIGURATION" = Debug ]]; then profile=dev; fi
for arch in $ARCHS; do
  case "$PLATFORM_NAME:$arch" in
    iphoneos:arm64) target=aarch64-apple-ios ;;
    iphonesimulator:arm64) target=aarch64-apple-ios-sim ;;
    iphonesimulator:x86_64) target=x86_64-apple-ios ;;
    *) echo "error: Unsupported iOS target $PLATFORM_NAME:$arch" >&2; exit 1 ;;
  esac
  cargo build --locked --lib --manifest-path "$manifest" --target "$target" --profile "$profile"
  libs+=("$CARGO_TARGET_DIR/$target/${profile/dev/debug}/libvault_mobile_ffi.a")
done
xcrun lipo -create "${libs[@]}" -output "$BUILT_PRODUCTS_DIR/libvault_mobile_ffi.a"
