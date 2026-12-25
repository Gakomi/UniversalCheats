#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tools="$ANDROID_HOME/build-tools/${BUILD_TOOLS:-35.0.0}"
jar="$ANDROID_HOME/platforms/android-35/android.jar"
bin="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$bin/aarch64-linux-android30-clang"
export AR_aarch64_linux_android="$bin/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
# Embedded in the trainer, which adds them to games.
bash android/unity_bridge_native/build.sh
bash android/cocos_bridge_native/build.sh
bash android/unreal_bridge_native/build.sh
cargo build --locked --release --lib --target aarch64-linux-android
out=target/release/apk
mkdir -p "$out"
tmp=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/lib/arm64-v8a" "$tmp/java"
"$bin/llvm-strip" -o "$tmp/lib/arm64-v8a/libuniversal_cheats.so" \
    target/aarch64-linux-android/release/libuniversal_cheats.so
core="$out/core-1.13.1.aar"
if [[ ! -f "$core" ]]; then
    curl -fsSL --retry 3 https://dl.google.com/dl/android/maven2/androidx/core/core/1.13.1/core-1.13.1.aar -o "$tmp/core.aar"
    mv "$tmp/core.aar" "$core"
fi
echo "2c27de199535675005553066597a4b20fa1eea7c228ab4ef6b32b5fe39ca1f59  $core" | sha256sum -c -
unzip -p "$core" classes.jar > "$tmp/core.jar"
javac --release 11 -classpath "$jar:$tmp/core.jar" -d "$tmp/java" android/*.java
java -cp "$tools/lib/d8.jar" com.android.tools.r8.R8 --min-api 30 --lib "$jar" \
    --pg-conf android/r8.pro --output "$tmp" "$tmp/core.jar" "$tmp"/java/io/github/gakomi/universalcheats/*.class
"$tools/aapt2" compile --dir android/res -o "$tmp/res.zip"
version=$(awk -F'"' '/^version = /{print $2;exit}' Cargo.toml)
IFS=. read -r major minor patch <<< "$version"
"$tools/aapt2" link -I "$jar" --manifest android/AndroidManifest.xml \
    --version-name "$version" --version-code "$((16777216 + major*65536 + minor*256 + patch))" \
    -o "$tmp/base.apk" "$tmp/res.zip"
(cd "$tmp" && "$tools/aapt" add base.apk classes.dex lib/arm64-v8a/libuniversal_cheats.so)
"$tools/zipalign" -f 4 "$tmp/base.apk" "$tmp/aligned.apk"
"$tools/apksigner" sign --ks "$CARGO_APK_RELEASE_KEYSTORE" \
    --ks-pass env:CARGO_APK_RELEASE_KEYSTORE_PASSWORD \
    --out "$out/universal_cheats.apk" "$tmp/aligned.apk"
"$tools/apksigner" verify "$out/universal_cheats.apk"
