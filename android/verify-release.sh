#!/usr/bin/env bash
set -euo pipefail
apk=$1
tag=$2
tools="$ANDROID_HOME/build-tools/${BUILD_TOOLS:-35.0.0}"
certificate=a7c892920dba1f9e94eba5a4c710f448c2c7079cc3d96fc4e6eb839c27bf97be
details=$("$tools/apksigner" verify --print-certs "$apk")
actual=$(awk '/certificate SHA-256 digest:/ {print $NF}' <<< "$details")
if [[ "$actual" != "$certificate" ]]; then
    echo "Unexpected Android signing certificate. Use the v0.3.5 release keystore." >&2
    exit 1
fi
metadata=$("$tools/aapt" dump badging "$apk")
grep -F "package: name='io.github.gakomi.universalcheats' " <<< "$metadata" |
    grep -F "versionName='${tag#v}'"
grep -Fx "native-code: 'arm64-v8a'" <<< "$metadata"
