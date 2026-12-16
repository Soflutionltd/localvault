#!/bin/bash
# Prepare the native dependency graph before opening Runner.xcworkspace for archive.
set -euo pipefail
# Use --archive DIR once per private or public package. Preparation alone is for Xcode.
archive_dir=""
if [[ $# -ne 0 ]]; then
  [[ $# -eq 2 && "$1" == "--archive" && -d "$2" ]] || { echo "Expected --archive DIR" >&2; exit 1; }
  archive_dir="$(cd "$2" && pwd)"
  [[ ! -e "$archive_dir/LocalVault.xcarchive" && ! -e "$archive_dir/LocalVault.xcresult" ]] || {
    echo "Choose a fresh archive directory" >&2
    exit 1
  }
fi
cd "$(dirname "$0")/.."
flutter pub get --enforce-lockfile
build_number="$(python3 ../../scripts/apple_build_number.py ios)"
echo "LocalVault iOS build $build_number"
flutter build ios --release --config-only --no-pub --build-number="$build_number"
grep -Fxq "FLUTTER_BUILD_NUMBER=$build_number" ios/Flutter/Generated.xcconfig || {
  echo "Generated iOS build number does not match the reserved number" >&2
  exit 1
}
cd ios
python3 prepare-scanner.py
# Flutter still registers dev-only iOS plugins in release (flutter/flutter#163874).
# Change only the regenerated production files. Flutter restores them for tests.
python3 - <<'PY'
from pathlib import Path

manifest = Path('Flutter/ephemeral/Packages/FlutterGeneratedPluginSwiftPackage/Package.swift')
registrant = Path('Runner/GeneratedPluginRegistrant.m')
edits = {
    manifest: [
        '        .package(name: "integration_test", path: "../.packages/integration_test"),\n',
        '                .product(name: "integration-test", package: "integration_test"),\n',
    ],
    registrant: [
        """#if __has_include(<integration_test/IntegrationTestPlugin.h>)
#import <integration_test/IntegrationTestPlugin.h>
#else
@import integration_test;
#endif
""",
        '  [IntegrationTestPlugin registerWithRegistrar:[registry registrarForPlugin:@"IntegrationTestPlugin"]];\n',
    ],
}
for path, entries in edits.items():
    source = path.read_text()
    for entry in entries:
        source = source.replace(entry, '')
    if any(token in source for token in ('integration_test', 'IntegrationTestPlugin')):
        raise RuntimeError(f"Unexpected test plugin registration in {path}")
    path.write_text(source)
PY

if [[ -n "$archive_dir" ]]; then
  xcodebuild -workspace Runner.xcworkspace -scheme Runner -configuration Release \
    -destination generic/platform=iOS -archivePath "$archive_dir/LocalVault.xcarchive" \
    -resultBundlePath "$archive_dir/LocalVault.xcresult" -allowProvisioningUpdates archive
  app="$archive_dir/LocalVault.xcarchive/Products/Applications/Runner.app"
  python3 - "$build_number" "$app" <<'METADATA'
import base64
import plistlib
import sys
from pathlib import Path

number, path = sys.argv[1:]
app = Path(path)
config = dict(line.split("=", 1) for line in Path("Flutter/Generated.xcconfig").read_text().splitlines() if "=" in line)
defines = [base64.b64decode(value).decode() for value in config["DART_DEFINES"].split(",")]
for key, value in [("FLUTTER_BUILD_NAME", config["FLUTTER_BUILD_NAME"]), ("FLUTTER_BUILD_NUMBER", number)]:
    if f"{key}={value}" not in defines:
        raise SystemExit(f"Flutter metadata mismatch for {key}")
for bundle in (app, app / "PlugIns/LocalVaultAutofill.appex", app / "PlugIns/LocalVaultSafari.appex"):
    info = plistlib.loads((bundle / "Info.plist").read_bytes())
    if info["CFBundleVersion"] != number or info["CFBundleShortVersionString"] != config["FLUTTER_BUILD_NAME"]:
        raise SystemExit(f"Build mismatch: {bundle.name}")
METADATA
fi
