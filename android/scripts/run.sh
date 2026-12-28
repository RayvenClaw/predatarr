#!/bin/sh
# Runs a command in the toolchain image, in android/:  sh android/scripts/run.sh ./gradlew :app:assembleDebug
# What Gradle fetches stays in the volume predatarr-gradle.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
docker build -q -t predatarr-android-dev -f "$root/docker/android.Dockerfile" "$root/docker" >&2
exec docker run --rm --init --cap-drop ALL --cap-add DAC_OVERRIDE --security-opt no-new-privileges \
	-v predatarr-gradle:/gradle -v predatarr-m2:/root/.m2 -v "$root:/src" -w /src/android predatarr-android-dev "$@"
