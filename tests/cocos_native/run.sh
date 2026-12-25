#!/usr/bin/env bash
# Tests the Cocos2d-x bridge with stand-ins for Chrono Trigger and for a game of
# which nothing is known. Needs g++, Python 3 and Cargo. On a phone, with the real
# library of Chrono Trigger if there is one, and the installed copy left alone:
#
#   run.sh device [PATH/libchrono.so]    needs adb and ANDROID_NDK_ROOT
#
# As an app of its own, which the trainer's code finds and patches as it does with
# a game. It covers the screen for half a minute and is removed again. If the phone
# refuses to install it over USB, open the file that it puts into Download:
#
#   run.sh app    needs adb, a JDK, openssl, ANDROID_NDK_ROOT and ANDROID_HOME
set -euo pipefail
cd "$(dirname "$0")/../.."
source=android/cocos_bridge_native shared=android/unity_bridge_native tests=tests/cocos_native
bridge=("$source"/*.cpp "$shared"/{platform,text,trainer}.cpp)
token=/$(printf '7%.0s' {1..48})
export PYTHONDONTWRITEBYTECODE=1

# Plays another game for the trainer itself.
any_game() {
    COCOS_GAME=$1 cargo test --locked --offline --lib a_real_bridge -- --ignored --nocapture
}

if [[ ${1:-} == device ]]; then
    bin="${ANDROID_NDK_ROOT:?Set ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt/linux-x86_64"
    out=target/cocos-native/device folder=/data/local/tmp/universalcheats-test
    rm -rf "$out"
    mkdir -p "$out"
    bash $source/build.sh > /dev/null
    trap 'adb shell rm -rf $folder; adb reverse --remove tcp:18492 2> /dev/null || true' EXIT
    adb shell "rm -rf $folder && mkdir $folder"
    adb reverse tcp:18492 tcp:18492 > /dev/null
    echo "On $(adb shell getprop ro.product.model)"
    # As in a patched copy: the starter has the name of the game's library.
    for abi in arm64-v8a:aarch64-linux-android30:aarch64-linux-android armeabi-v7a:armv7a-linux-androideabi30:arm-linux-androideabi; do
        IFS=: read -r abi target libraries <<< "$abi"
        # New phones have no 32-bit apps.
        [[ ,$(adb shell getprop ro.product.cpu.abilist), == *,$abi,* ]] || { echo "No $abi here"; continue; }
        flags=(--target="$target" -std=c++17 -O1 -g -Wall -Wextra)
        for library in shared static; do
            echo "Any game, $abi, $library C++ library"
            files=$out/$abi-$library
            mkdir -p "$files"
            "$bin/bin/clang++" "${flags[@]}" -fPIC -shared -stdlib=libc++ $([[ $library == shared ]] || echo -static-libstdc++) \
                -Wl,-soname,libany.so -o "$files/libuniversalcheats_main.so" $tests/any_game.cpp
            "$bin/bin/clang++" "${flags[@]}" -static-libstdc++ -o "$files/player" $tests/any_player.cpp -ldl
            cp target/cocos-native/"$abi"/libforwarder.so "$files/libany.so"
            cp target/cocos-native/"$abi"/libuniversalcheats_cocos.so "$bin/sysroot/usr/lib/$libraries/libc++_shared.so" "$files"
            adb push -q "$files" $folder > /dev/null
            any_game "adb shell -T 'cd $folder/$abi-$library && LD_LIBRARY_PATH=. UNIVERSALCHEATS_SESSION=$token exec ./player ./libany.so'"
        done
    done
    if [[ -n ${2:-} ]]; then
        echo "The real library of Chrono Trigger"
        files=$out/chrono
        mkdir "$files"
        "$bin/bin/clang++" --target=aarch64-linux-android30 -std=c++17 -O1 -g -Wall -Wextra -static-libstdc++ \
            -rdynamic -o "$files/player" "$tests/player.cpp" -ldl
        cp target/cocos-native/arm64-v8a/libforwarder.so "$files/libchrono.so"
        cp "$2" "$files/libuniversalcheats_main.so"
        cp target/cocos-native/arm64-v8a/libuniversalcheats_cocos.so "$bin/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so" "$files"
        adb push -q "$files" $folder > /dev/null
        python3 $tests/test_bridge.py adb shell -T \
            "cd $folder/chrono && LD_LIBRARY_PATH=. UNIVERSALCHEATS_SESSION=$token exec ./player ./libchrono.so ./libuniversalcheats_cocos.so"
    fi
    echo "All tests passed"
    exit
fi

if [[ ${1:-} == app ]]; then
    bin="${ANDROID_NDK_ROOT:?Set ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt/linux-x86_64"
    tools="${ANDROID_HOME:?Set ANDROID_HOME}/build-tools/${BUILD_TOOLS:-35.0.0}"
    jar=$ANDROID_HOME/platforms/android-35/android.jar
    out=$PWD/target/cocos-native/app package=io.github.gakomi.cocostest
    rm -rf "$out"
    mkdir -p "$out"/{classes,split/lib/arm64-v8a,patched/{parts,single},parts,single}
    bash $source/build.sh > /dev/null
    "$bin/bin/clang++" --target=aarch64-linux-android30 -std=c++17 -O1 -g -Wall -Wextra -fPIC -shared -static-libstdc++ \
        -DENGINE_SIZE=2000000 -Wl,-z,max-page-size=16384 -Wl,-soname,libany.so \
        -o "$out/split/lib/arm64-v8a/libany.so" $tests/any_game.cpp
    javac --release 11 -classpath "$jar" -d "$out/classes" $tests/app/*.java
    java -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --min-api 30 --lib "$jar" --output "$out" "$out"/classes/org/cocos2dx/lib/*.class
    "$tools/aapt2" link -I "$jar" --manifest $tests/app/AndroidManifest.xml -o "$out/parts/base.apk"
    "$tools/aapt2" link -I "$jar" --manifest $tests/app/split.xml -o "$out/parts/split.apk"
    (cd "$out" && "$tools/aapt" add parts/base.apk classes.dex > /dev/null)
    cp "$out/parts/base.apk" "$out/single/cocos-test.apk"
    for apk in parts/split.apk single/cocos-test.apk; do
        (cd "$out/split" && "$tools/aapt" add -0 so "../$apk" lib/arm64-v8a/libany.so > /dev/null)
    done
    APP_APKS=$out cargo test --locked --offline --lib an_app_is_patched -- --ignored
    for apk in "$out"/patched/*/*.apk; do "$tools/apksigner" verify --min-sdk-version 30 "$apk"; done
    trap 'for port in 18492 18493; do adb reverse --remove tcp:$port 2> /dev/null || true; done
        adb shell rm -f /sdcard/Download/cocos-test.apk
        adb uninstall $package > /dev/null || true' EXIT
    echo "The phone may ask whether to install the test app"
    if ! adb install-multiple "$out"/patched/parts/*.apk; then
        adb push -q "$out/patched/single/cocos-test.apk" /sdcard/Download/ > /dev/null
        echo "Waiting until cocos-test.apk in Download is installed by hand"
        for ((i = 0; i < 900; i++)); do
            [[ -z $(adb shell pm path $package) ]] || break
            sleep 2
        done
        adb shell pm path $package
    fi
    for port in 18492 18493; do adb reverse tcp:$port tcp:$port > /dev/null; done
    any_game "exec python3 $tests/app/player.py"
    echo "All tests passed"
    exit
fi

# In a network of its own, as a trainer that is running already has the port.
isolate=(unshare --user --map-root-user --net bash -ec 'ip link set lo up; exec "$@"' _)
if [[ -z ${ISOLATED:-} ]]; then
    export ISOLATED=1
    ! "${isolate[@]}" true 2> /dev/null || exec "${isolate[@]}" "$0" "$@"
    echo "No network namespace here, so port 18492 has to be free"
fi
out=target/cocos-native/test
rm -rf "$out"
mkdir -p "$out/any" "$out/include"
build=227bf5c808d16ee3aa584ec0e6fad1a69bb44bcf
checks=(-fsanitize=undefined -fno-sanitize=vptr -fno-sanitize-recover=undefined)
strict=(-g -O1 -Wall -Wextra -fPIC)
flags=(-std=c++17 "${strict[@]}" -fsanitize=address "${checks[@]}" -fno-omit-frame-pointer)
g++ "${flags[@]}" -shared -fno-exceptions -fno-rtti -fvisibility=hidden -o "$out/bridge.so" "${bridge[@]}" -ldl -lpthread
g++ "${flags[@]}" -shared -fvisibility=hidden -Wl,--build-id=0x$build -Wl,-soname,libchrono.so -o "$out/libchrono.so" $tests/mock_game.cpp
g++ "${flags[@]}" -rdynamic -o "$out/player" $tests/player.cpp -ldl
# All that is needed of Android's jni.h.
cat > "$out/include/jni.h" <<'JNI'
#pragma once
#define JNIEXPORT __attribute__((visibility("default")))
#define JNICALL
#define JNI_VERSION_1_4 0x00010004
#define JNI_VERSION_1_6 0x00010006
typedef int jint;
typedef void *jclass, *JNIEnv, *JavaVM;
JNI
# The memory search has no use for the address sanitizer, which fills terabytes.
game() {
    local folder=$1
    g++ -std=c++17 "${strict[@]}" "${checks[@]}" -shared -fno-exceptions -fno-rtti -fvisibility=hidden \
        -o "$folder/libuniversalcheats_cocos.so" "${bridge[@]}" -ldl -lpthread
    g++ -std=c++17 "${strict[@]}" -I"$out/include" -shared -fvisibility=hidden -Wl,-soname,libuniversalcheats_main.so \
        -o "$folder/libuniversalcheats_main.so" $tests/any_game.cpp
    # Only glibc says that gettimeofday never gets a null pointer.
    gcc "${strict[@]}" -Werror -Wno-nonnull-compare -I"$out/include" -shared -fvisibility=hidden -DCOCOS '-DBRIDGE="libuniversalcheats_cocos.so"' \
        -o "$folder/libany.so" $shared/forwarder.c $source/clock.c -ldl -L"$folder" -Wl,--no-as-needed -luniversalcheats_main
    g++ -std=c++17 "${strict[@]}" -I"$out/include" -o "$folder/player" $tests/any_player.cpp -ldl -lpthread
}
game "$out/any"
export UNIVERSALCHEATS_SESSION=$token ASAN_OPTIONS=detect_leaks=0
echo "Stand-in"
python3 $tests/test_bridge.py "$out/player" "$out/libchrono.so" "$out/bridge.so"
# Unlike Android, Linux needs a hint to look into the starter first.
command=(env LD_LIBRARY_PATH="$out/any" LD_PRELOAD="$PWD/$out/any/libany.so" "$out/any/player" "$PWD/$out/any/libany.so")
echo "Any game: the handshake"
python3 $tests/test_memory.py "${command[@]}"
echo "Any game: the trainer"
any_game "exec ${command[*]}"
echo "All tests passed"
