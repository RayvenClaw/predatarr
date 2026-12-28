#!/bin/sh
# Everything that must be fine before a release: Android's lint and all tests. Runs in the toolchain image.
#   sh android/scripts/run.sh sh scripts/check.sh
set -eu
cd "$(dirname "$0")/.."
./gradlew --no-daemon --console=plain :app:lintRelease :app:testDebugUnitTest "$@"
echo "android: OK" >&2
