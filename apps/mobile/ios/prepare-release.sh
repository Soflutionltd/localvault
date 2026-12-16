#!/bin/bash
# Prepare the native dependency graph before opening Runner.xcworkspace for archive.
set -euo pipefail
cd "$(dirname "$0")/.."
flutter pub get --enforce-lockfile
flutter build ios --release --config-only --no-pub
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
