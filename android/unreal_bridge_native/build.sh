#!/usr/bin/env bash
# Builds the Unreal bridge for Android into target/unreal-native/<abi>/.
#
#   build.sh [abi...]    default: arm64-v8a armeabi-v7a x86_64
set -euo pipefail
cd "$(dirname "$0")/../.."
source=android/unreal_bridge_native cocos=android/cocos_bridge_native shared=android/unity_bridge_native
bin="${ANDROID_NDK_ROOT:?Set ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt/linux-x86_64/bin"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Android looks for the function when it attaches the library to a running game.
echo '{ global: Agent_OnAttach; local: *; };' > "$tmp/bridge.map"
echo '{ global: JNI_OnLoad; JNI_OnUnload; local: *; };' > "$tmp/forwarder.map"
common=(-Os -fPIC -Wall -Wextra -Werror -fvisibility=hidden -ffunction-sections -fdata-sections
    -Wl,--gc-sections -Wl,--no-undefined -Wl,-z,max-page-size=16384 -Wl,--build-id=none -s)
plain=(-std=c++17 -fno-exceptions -fno-rtti -static-libstdc++)
[[ $# -gt 0 ]] || set -- arm64-v8a armeabi-v7a x86_64
for abi in "$@"; do
    case $abi in
        # process_vm_readv exists since Android 6.
        arm64-v8a) target=aarch64-linux-android23 ;;
        armeabi-v7a) target=armv7a-linux-androideabi23 ;;
        x86_64) target=x86_64-linux-android23 ;;
        *) echo "Unknown ABI: $abi" >&2; exit 1 ;;
    esac
    out=target/unreal-native/$abi
    mkdir -p "$out"
    "$bin/clang" --target=$target -c -o "$tmp/thunks.o" "$source/thunks.S"
    "$bin/clang++" --target=$target "${common[@]}" "${plain[@]}" -shared \
        -Wl,--version-script="$tmp/bridge.map" -Wl,-soname,libuniversalcheats_unreal.so \
        -o "$out/libuniversalcheats_unreal.so" "$source"/{bridge,hook}.cpp "$tmp/thunks.o" \
        "$cocos/memory.cpp" "$shared"/{platform,text,trainer}.cpp -ldl -llog -lm
    "$bin/clang++" --target=$target "${common[@]}" "${plain[@]}" -pie \
        -o "$out/agent" "$source/agent.cpp" "$cocos/memory.cpp" "$shared"/{platform,text,trainer}.cpp -ldl -llog -lm
    # Stands for the game's own library, which is not known here.
    "$bin/clang" --target=$target -shared -nostdlib -Wl,-soname,libuniversalcheats_main.so \
        -o "$tmp/libuniversalcheats_main.so" -x c /dev/null
    "$bin/clang" --target=$target "${common[@]}" -shared '-DBRIDGE="libuniversalcheats_unreal.so"' \
        -Wl,--version-script="$tmp/forwarder.map" -Wl,-soname,libuniversalcheats_forwarder.so \
        -o "$out/libforwarder.so" "$shared/forwarder.c" -ldl -L"$tmp" -Wl,--no-as-needed -luniversalcheats_main
    # The patcher looks for this text and writes the session token over it.
    count=$( (grep -aobE '/@{48}' "$out/libuniversalcheats_unreal.so" || true) | wc -l)
    [[ $count == 1 ]] || { echo "$abi: expected one token, found $count" >&2; exit 1; }
    ls -l "$out"/*
done
