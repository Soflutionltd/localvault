#!/bin/bash
# Run only inside the disposable hermes-vps Flutter 3.50.3 Android container.
# Provide the build command as arguments so it inherits the private Pub cache.
set -euo pipefail
test -f /.dockerenv && test "$#" -gt 0 || exit 2
for path in /opt/flutter/packages/flutter_tools/gradle/src/main/kotlin /tmp; do
    test "$(findmnt -n -o TARGET -T "$path")" = /
    test "$(realpath "$path")" = "$path"
done
test ! -e /tmp/localvault-pub-cache
cp -R "${PUB_CACHE:?Missing Pub cache}" /tmp/localvault-pub-cache
export PUB_CACHE=/tmp/localvault-pub-cache
patch -d / -p1 --fuzz=0 --forward --batch < "$(dirname "$0")/flutter-3.50.3.patch"
flutter pub get --offline --enforce-lockfile
exec "$@"
