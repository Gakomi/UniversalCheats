#!/usr/bin/env bash
# Builds the Cocos2d-x bridge for Android into target/cocos-native/<abi>/.
set -euo pipefail
cd "$(dirname "$0")/../.."
source=android/cocos_bridge_native shared=android/unity_bridge_native
bin="${ANDROID_NDK_ROOT:?Set ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt/linux-x86_64/bin"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# The starter gives the bridge its clock. The bridge does the rest by itself.
echo '{ global: universalcheats_clock; local: *; };' > "$tmp/bridge.map"
cat > "$tmp/forwarder.map" <<'MAP'
{ global: JNI_OnLoad; JNI_OnUnload; clock_gettime; gettimeofday; _ZNSt6__ndk16chrono1*_clock3nowEv;
  Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender; Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeOnResume;
  local: *; };
MAP
common=(-Os -fPIC -shared -Wall -Wextra -Werror -fvisibility=hidden -ffunction-sections -fdata-sections
    -Wl,--gc-sections -Wl,--no-undefined -Wl,-z,max-page-size=16384 -Wl,--build-id=none -s)
for abi in arm64-v8a armeabi-v7a; do
    case $abi in
        arm64-v8a) target=aarch64-linux-android21 games=("$source"/{bridge,cocos,chrono_trigger}.cpp) ;;
        # No game with known values has a 32-bit version.
        armeabi-v7a) target=armv7a-linux-androideabi21 games=() ;;
    esac
    out=target/cocos-native/$abi
    mkdir -p "$out"
    "$bin/clang++" --target=$target "${common[@]}" -std=c++17 -fno-exceptions -fno-rtti -static-libstdc++ \
        -Wl,--version-script="$tmp/bridge.map" -Wl,-soname,libuniversalcheats_cocos.so \
        -o "$out/libuniversalcheats_cocos.so" "$source"/{start,memory}.cpp ${games[@]+"${games[@]}"} \
        "$shared"/{platform,text,trainer}.cpp -ldl -llog -lm
    # Stands for the game's own library, which is not known here.
    "$bin/clang" --target=$target -shared -nostdlib -Wl,-soname,libuniversalcheats_main.so \
        -o "$tmp/libuniversalcheats_main.so" -x c /dev/null
    "$bin/clang" --target=$target "${common[@]}" -DCOCOS '-DBRIDGE="libuniversalcheats_cocos.so"' \
        -Wl,--version-script="$tmp/forwarder.map" -Wl,-soname,libuniversalcheats_forwarder.so \
        -o "$out/libforwarder.so" "$shared/forwarder.c" "$source/clock.c" -ldl \
        -L"$tmp" -Wl,--no-as-needed -luniversalcheats_main
    # The patcher looks for this text and writes the session token over it.
    count=$( (grep -aobE '/@{48}' "$out/libuniversalcheats_cocos.so" || true) | wc -l)
    [[ $count == 1 ]] || { echo "Expected one token, found $count" >&2; exit 1; }
    ls -l "$out"/*.so
done
