#!/bin/bash
# Keep the system Flutter SDK intact when Xcode lists an arm64e.x1 device.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Provide the iOS simulator UDID}"
export FLUTTER_ROOT="$(sed -n 's/^FLUTTER_ROOT=//p' ios/Flutter/Generated.xcconfig)"
tool="$FLUTTER_ROOT/packages/flutter_tools"
private_tool=$(mktemp -d)
trap 'rm -rf "$private_tool"' EXIT
python3 - "$tool" "$private_tool" <<'PY'
import json
from pathlib import Path
import shutil
import sys
from urllib.parse import urljoin

tool, copy = map(Path, sys.argv[1:])
config = tool / '.dart_tool/package_config.json'
packages = json.loads(config.read_text())
shutil.copytree(tool / 'lib', copy / 'lib')
for package in packages['packages']:
    package['rootUri'] = urljoin(config.as_uri(), package['rootUri'])
    if package['name'] == 'flutter_tools':
        package['rootUri'] = copy.as_uri() + '/'
(copy / 'package_config.json').write_text(json.dumps(packages))
source = copy / 'lib/src/build_info.dart'
text = source.read_text()
alias = "'arm64e' ||"
if "'arm64e.x1'" not in text and text.count(alias) == 1:
    source.write_text(text.replace(alias, "'arm64e.x1' ||\n    " + alias))
PY
# Regenerate the normal plugin registry, including integration_test.
flutter pub get --offline --enforce-lockfile
python3 ios/prepare-scanner.py
"$FLUTTER_ROOT/bin/cache/dart-sdk/bin/dart" --packages="$private_tool/package_config.json" \
  "$tool/bin/flutter_tools.dart" test --no-pub -d "$1" integration_test/simple_test.dart --reporter expanded
