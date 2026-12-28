#!/bin/sh
# Signs an APK, and looks at what came out, because that is what counts: it is signed, and asks for no permission that is
# not listed here. Runs in the toolchain image, without a network.
#
#   KEYSTORE=predatarr.p12 KEYSTORE_PASSWORD=... sh sign-apk.sh UNSIGNED.apk SIGNED.apk
set -eu
unsigned=${1:?usage: sign-apk.sh UNSIGNED.apk SIGNED.apk}
signed=${2:?usage: sign-apk.sh UNSIGNED.apk SIGNED.apk}
: "${KEYSTORE:?}" "${KEYSTORE_PASSWORD:?}"

# the only key in the file is taken, whatever it is called
apksigner sign --ks "$KEYSTORE" --ks-pass env:KEYSTORE_PASSWORD --min-sdk-version 29 --v4-signing-enabled false \
	--out "$signed" "$unsigned"
apksigner verify --min-sdk-version 29 --print-certs "$signed"

aapt2 dump badging "$signed" | sed -n '/^package:/p'
allowed='android.permission.INTERNET
android.permission.ACCESS_NETWORK_STATE
android.permission.POST_NOTIFICATIONS
android.permission.RECEIVE_BOOT_COMPLETED
at.linuxio.predatarr.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION'
extra=$(aapt2 dump permissions "$signed" | sed -n "s/^uses-permission: name='\([^']*\)'.*/\1/p" | grep -vxF "$allowed" || true)
[ -z "$extra" ] || { echo "this APK asks for more than it should: $extra" >&2; exit 1; }
