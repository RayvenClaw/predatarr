#!/bin/sh
# Makes the key every release of the app is signed with, once. Android installs an update only if it is signed with the
# same key as the app that is there, so keep a copy of the directory somewhere safe: a lost key cannot be replaced.
#
#   sh android/scripts/new-signing-key.sh DIRECTORY      (needs docker, or a JDK)
#
# DIRECTORY then holds the key (predatarr.p12) and the two texts that GitHub gets as repository secrets.
set -eu
dir=${1:?usage: new-signing-key.sh DIRECTORY}
umask 077
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)
[ ! -e "$dir/predatarr.p12" ] || { echo "$dir/predatarr.p12 exists already" >&2; exit 1; }
if command -v keytool >/dev/null; then
	at=$dir
	tool() { keytool "$@"; }
else
	at=/key
	tool() { docker run --rm --user "$(id -u):$(id -g)" -v "$dir:/key" eclipse-temurin:21-jdk keytool "$@"; }
fi
head -c 30 /dev/urandom | base64 | tr -d '\n/+=' >"$dir/ANDROID_KEYSTORE_PASSWORD"
tool -genkeypair -keystore "$at/predatarr.p12" -storetype PKCS12 -storepass:file "$at/ANDROID_KEYSTORE_PASSWORD" \
	-alias predatarr -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=predatarr"
base64 <"$dir/predatarr.p12" | tr -d '\n' >"$dir/ANDROID_KEYSTORE_BASE64"
cat >&2 <<END
The key is in $dir. Keep a copy of it.
Its files ANDROID_KEYSTORE_BASE64 and ANDROID_KEYSTORE_PASSWORD hold what the repository secrets of these names get.
END
