#!/usr/bin/env bash
# Package the Linux and MinGW release trees in a disposable, unprivileged builder.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${CARGO_TARGET_DIR:?Set CARGO_TARGET_DIR to the absolute target directory}"
version=$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' Cargo.toml)
[[ "$version" && "$CARGO_TARGET_DIR" = /* ]]
out="$CARGO_TARGET_DIR/packages"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
base="LocalVault-GPUI-$version"
helpers=(vault-mcp vault-native-host vault-cli)
case "${1:-}" in
linux)
    app="$stage/AppDir"
    bin="$app/usr/bin"
    share="$app/usr/share"
    mkdir -p "$bin" "$share"/{applications,mime/packages,icons/hicolor/256x256/apps}
    for name in localvault-gpui "${helpers[@]}"; do
        install -m755 "$CARGO_TARGET_DIR/release/$name" "$bin/${name%-gpui}"
        strip --strip-unneeded "$bin/${name%-gpui}"
    done
    install -m644 ../desktop/src-tauri/icons/128x128@2x.png "$share/icons/hicolor/256x256/apps/localvault.png"
    install -Dm644 packaging/linux/localvault.appdata.xml "$share/metainfo/com.soflution.localvault.appdata.xml"
    appstreamcli validate --no-net "$share/metainfo/com.soflution.localvault.appdata.xml"
    cat > "$share/applications/com.soflution.localvault.desktop" <<'DESKTOP'
[Desktop Entry]
Name=LocalVault
Comment=Gestionnaire de mots de passe
Type=Application
Categories=Utility;
Exec=localvault %U
Terminal=false
Icon=localvault
MimeType=x-scheme-handler/otpauth;application/x-localvault-invitation;
DESKTOP
    desktop-file-validate "$share/applications/com.soflution.localvault.desktop"
    cat > "$share/mime/packages/localvault.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-localvault-invitation">
    <comment>Invitation LocalVault</comment>
    <glob pattern="*.localvault"/>
  </mime-type>
</mime-info>
XML
    mkdir "$app/DEBIAN"
    # Generate the runtime dependencies from the four linked executables.
    mkdir "$stage/debian"
    touch "$stage/debian/control"
    depends=$(cd "$stage" && dpkg-shlibdeps -O "$bin"/* | sed -n 's/^shlibs:Depends=//p')
    test -n "$depends"
    cat > "$app/DEBIAN/control" <<CONTROL
Package: localvault
Version: $version
Section: utils
Priority: optional
Architecture: amd64
Maintainer: Soflution <contact@soflution.com>
Depends: $depends, xdg-utils, libvulkan1
Description: Gestionnaire de mots de passe LocalVault
CONTROL
    dpkg-deb --root-owner-group -Zxz -z4 --build "$app" "$out/$base-linux-x86_64.deb"
    rm "$app/DEBIAN/control"
    rmdir "$app/DEBIAN"
    ln -s usr/bin/localvault "$app/AppRun"
    cp "$share/applications/com.soflution.localvault.desktop" "$app/com.soflution.localvault.desktop"
    cp "$share/icons/hicolor/256x256/apps/localvault.png" "$app/localvault.png"
    cd "$stage"
    curl -fsSL --retry 3 https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage -o tool
    curl -fsSL --retry 3 https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64 -o runtime
    echo 'e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03  tool' | sha256sum -c
    echo '617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  runtime' | sha256sum -c
    chmod +x tool
    ARCH=x86_64 ./tool --appimage-extract-and-run --runtime-file "$stage/runtime" "$app" "$stage/$base-linux-x86_64.AppImage"
    mv "$stage/$base-linux-x86_64.AppImage" "$out/"
    ;;
windows)
    win="$CARGO_TARGET_DIR/windows/x86_64-pc-windows-gnu/release"
    for name in localvault-gpui "${helpers[@]}"; do
        install -m755 "$win/$name.exe" "$stage/${name%-gpui}.exe"
        x86_64-w64-mingw32-strip "$stage/${name%-gpui}.exe"
    done
    cp ../desktop/src-tauri/icons/icon.ico "$stage"
    cp packaging/windows/installer.nsi "$stage"
    sed "s/@VERSION@/$version/g" packaging/windows/installer.wxs > "$stage/installer.wxs"
    cd "$stage"
    printf 'LocalVault %s\n' "$version" > installed-by-msi
    makensis -V2 "-DVERSION=$version" installer.nsi
    mv LocalVaultInstaller.exe "$out/$base-windows-x86_64.exe"
    wixl -a x64 -o "$out/$base-windows-x86_64.msi" installer.wxs
    ;;
*) echo "Use package-vps.sh linux or package-vps.sh windows" >&2; exit 2 ;;
esac
