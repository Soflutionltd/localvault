#!/usr/bin/env bash
# Run from a read-only checkout inside packaging/Builder.Dockerfile.
# The writable home, cargo registry and target tree are shared between invocations.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
linux)
    cargo build --locked --release --bin localvault-gpui --message-format short
    (cd ../.. && cargo build --locked --release -p vault-native-host -p vault-mcp -p vault-cli --message-format short)
    "$CARGO_TARGET_DIR/release/localvault-gpui" --version
    cargo clippy --release --locked --all-targets --message-format short -- -D warnings
    # GPUI records the selectors used for UI tests only with debug assertions.
    dbus-run-session -- xvfb-run -a cargo test --locked --no-fail-fast --message-format short --quiet
    ;;
windows)
    export GPUI_SHADERS_DIR="$CARGO_TARGET_DIR/fxc"
    cargo fetch --locked --target x86_64-pc-windows-gnu
    mkdir -p "$GPUI_SHADERS_DIR"
    (
        cd "$GPUI_SHADERS_DIR"
        pkg=microsoft.windows.sdk.cpp
        version=10.0.28000.3231
        if [[ ! -f "$pkg.zip" ]]; then
            curl -fsSL --retry 3 "https://api.nuget.org/v3-flatcontainer/$pkg/$version/$pkg.$version.nupkg" -o "$pkg.zip"
        fi
        echo 'bd4d044d4ebde9841fcb89572f803ecf617f13740c433a87a5c1bab6e275fece  microsoft.windows.sdk.cpp.zip' | sha256sum -c
        unzip -jo "$pkg.zip" 'c/bin/10.0.28000.0/x64/fxc.exe' 'c/bin/10.0.28000.0/x64/d3dcompiler_47.dll'
        xvfb-run -a bash -se <<'COMPILE'
cd "$GPUI_SHADERS_DIR"
# Out-of-gamut channels can be negative. Clamp before the fractional gamma powers.
sed 's/return pow(color, float3(/return pow(max(color, 0.0), float3(/' "$CARGO_HOME"/registry/src/*/gpui_renderer_d3d11-0.3.0/src/shaders.hlsl > shaders.hlsl
export WINEPREFIX="$CARGO_TARGET_DIR/fxc-wine" WINEDEBUG=-all WINEDLLOVERRIDES='d3dcompiler_47=n;mscoree,mshtml='
mkdir -p "$WINEPREFIX"
/usr/lib/wine/wineserver -p90
for module in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
    for stage in vs ps; do
        entry=vertex
        if [[ "$stage" = ps ]]; then entry=fragment; fi
        out="${module}_$stage.cso"
        /usr/lib/wine/wine64 fxc.exe /nologo /WX /T "${stage}_4_1" /E "${module}_$entry" /Fo "$out" /O3 shaders.hlsl
        test "$(head -c4 "$out")" = DXBC
    done
done
ls -l *.cso |wc -l
COMPILE
    )
    export CARGO_TARGET_DIR=/work/target/windows CARGO_BUILD_JOBS=4 CARGO_BUILD_TARGET=x86_64-pc-windows-gnu
    cargo build --locked --release --bin localvault-gpui --message-format short
    (cd ../.. && cargo build --locked --release -p vault-native-host -p vault-mcp -p vault-cli --message-format short)
    file "$CARGO_TARGET_DIR/$CARGO_BUILD_TARGET/release/localvault-gpui.exe"
    cargo clippy --release --locked --all-targets --message-format short -- -D warnings
    ;;
*) echo "Use build-vps.sh linux or build-vps.sh windows" >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR=/work/target
scripts/package-vps.sh "$1"
