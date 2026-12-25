#!/usr/bin/env bash
# Builds the Unity bridge for Android into target/unity-native/<abi>/.
#
#   build.sh [abi...]    default: arm64-v8a armeabi-v7a, for emulators: x86_64
set -euo pipefail
cd "$(dirname "$0")/../.."
source=android/unity_bridge_native
bin="${ANDROID_NDK_ROOT:?Set ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt/linux-x86_64/bin"
# The oldest version that current NDKs support, Android 5.
api=21
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Nothing has to be found from outside. The bridge starts by itself.
echo '{ local: *; };' > "$tmp/bridge.map"
echo '{ global: JNI_OnLoad; JNI_OnUnload; local: *; };' > "$tmp/forwarder.map"
common=(-Os -fPIC -shared -Wall -Wextra -Werror -fvisibility=hidden -ffunction-sections -fdata-sections
    -Wl,--gc-sections -Wl,--no-undefined -Wl,-z,max-page-size=16384 -Wl,--build-id=none -s)

[[ $# -gt 0 ]] || set -- ${UNITY_NATIVE_ABIS:-arm64-v8a armeabi-v7a}
for abi in "$@"; do
    case $abi in
        arm64-v8a) target=aarch64-linux-android ;;
        armeabi-v7a) target=armv7a-linux-androideabi ;;
        x86_64) target=x86_64-linux-android ;;
        *) echo "Unknown ABI: $abi" >&2; exit 1 ;;
    esac
    out=target/unity-native/$abi
    mkdir -p "$out" "$tmp/$abi"
    "$bin/clang++" --target="$target$api" "${common[@]}" -std=c++17 -fno-exceptions -fno-rtti -static-libstdc++ \
        -Wl,--version-script="$tmp/bridge.map" -Wl,-soname,libuniversalcheats_unity.so \
        -o "$out/libuniversalcheats_unity.so" "$source"/*.cpp -ldl -llog -lm
    # Stands for the game's own library, which is not known here.
    "$bin/clang" --target="$target$api" -shared -nostdlib -Wl,-soname,libuniversalcheats_main.so \
        -o "$tmp/$abi/libuniversalcheats_main.so" -x c /dev/null
    "$bin/clang" --target="$target$api" "${common[@]}" '-DBRIDGE="libuniversalcheats_unity.so"' \
        -Wl,--version-script="$tmp/forwarder.map" -Wl,-soname,libuniversalcheats_forwarder.so \
        -o "$out/libmain.so" "$source/forwarder.c" -ldl -L"$tmp/$abi" -Wl,--no-as-needed -luniversalcheats_main
    # The patcher looks for this text and writes the session token over it.
    count=$( (grep -aobE '/@{48}' "$out/libuniversalcheats_unity.so" || true) | wc -l)
    [[ $count == 1 ]] || { echo "$abi: expected one token, found $count" >&2; exit 1; }
    ls -l "$out"/*.so
done
