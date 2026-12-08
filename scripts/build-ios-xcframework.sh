#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

rustup target add aarch64-apple-ios aarch64-apple-ios-sim

IPHONEOS_DEPLOYMENT_TARGET=18.0 cargo build -p vault-ffi --release --target aarch64-apple-ios
IPHONEOS_DEPLOYMENT_TARGET=18.0 cargo build -p vault-ffi --release --target aarch64-apple-ios-sim
cargo build -p vault-ffi --release

mkdir -p apps/ios/Generated
cargo run -p vault-ffi --release --bin uniffi-bindgen -- generate \
  --library target/release/libvault_ffi.dylib \
  --language swift \
  --out-dir apps/ios/Generated

include=apps/ios/Generated/include
rm -rf "$include"
mkdir -p "$include"
cp apps/ios/Generated/vault_ffiFFI.h "$include/vault_ffiFFI.h"
cp apps/ios/Generated/vault_ffiFFI.modulemap "$include/module.modulemap"

rm -rf apps/ios/LocalVaultCore.xcframework
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libvault_ffi.a -headers "$include" \
  -library target/aarch64-apple-ios-sim/release/libvault_ffi.a -headers "$include" \
  -output apps/ios/LocalVaultCore.xcframework

echo "XCFramework prêt : apps/ios/LocalVaultCore.xcframework"
