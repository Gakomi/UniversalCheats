#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tools="$ANDROID_HOME/build-tools/${BUILD_TOOLS:-35.0.0}"
jar="$ANDROID_HOME/platforms/android-35/android.jar"
bin="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$bin/aarch64-linux-android30-clang"
export AR_aarch64_linux_android="$bin/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
cargo build --locked --release --lib --target aarch64-linux-android
out=target/release/apk
mkdir -p "$out"
tmp=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/lib/arm64-v8a" "$tmp/java"
"$bin/llvm-strip" -o "$tmp/lib/arm64-v8a/libuniversal_cheats.so" \
    target/aarch64-linux-android/release/libuniversal_cheats.so
javac --release 11 -classpath "$jar" -d "$tmp/java" android/*.java
"$tools/d8" --min-api 30 --lib "$jar" --output "$tmp" "$tmp"/java/io/github/gakomi/universalcheats/*.class
version=$(awk -F'"' '/^version = /{print $2;exit}' Cargo.toml)
IFS=. read -r major minor patch <<< "$version"
"$tools/aapt2" link -I "$jar" --manifest android/AndroidManifest.xml \
    --version-name "$version" --version-code "$((16777216 + major*65536 + minor*256 + patch))" \
    -o "$tmp/base.apk"
(cd "$tmp" && "$tools/aapt" add base.apk classes.dex lib/arm64-v8a/libuniversal_cheats.so)
"$tools/zipalign" -f 4 "$tmp/base.apk" "$tmp/aligned.apk"
"$tools/apksigner" sign --ks "$CARGO_APK_RELEASE_KEYSTORE" \
    --ks-pass env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD \
    --out "$out/universal_cheats.apk" "$tmp/aligned.apk"
"$tools/apksigner" verify "$out/universal_cheats.apk"
