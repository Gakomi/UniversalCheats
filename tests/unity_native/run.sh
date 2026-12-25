#!/usr/bin/env bash
# Tests the Unity bridge without a game. Needs g++ and Python 3, and also tests
# it as a 32-bit program if g++ can build one.
set -euo pipefail
# In a network of its own, as a trainer that is running already has the port.
isolate=(unshare --user --map-root-user --net bash -ec 'ip link set lo up; exec "$@"' _)
if [[ -z ${ISOLATED:-} ]]; then
    export ISOLATED=1
    ! "${isolate[@]}" true 2> /dev/null || exec "${isolate[@]}" "$0" "$@"
    echo "No network namespace here, so port 18492 has to be free"
fi
cd "$(dirname "$0")/../.."
source=android/unity_bridge_native
tests=tests/unity_native
common=(-std=c++17 -g -O1 -Wall -Wextra -fPIC)
check=(-fsanitize=address,undefined -fno-sanitize=vptr -fno-sanitize-recover=undefined -fno-omit-frame-pointer)

for bits in 64 32; do
    out=target/unity-native/test$bits
    mkdir -p "$out/hidden"
    if ! echo 'int main() {}' | g++ "-m$bits" "${check[@]}" -x c++ -o "$out/probe" - 2> /dev/null || ! "$out/probe"; then
        echo "$bits-bit: skipped, g++ cannot build for it"
        continue
    fi
    g++ "-m$bits" "${common[@]}" "${check[@]}" -shared -fno-exceptions -fno-rtti -fvisibility=hidden -o "$out/bridge.so" $source/*.cpp -ldl -lpthread &
    g++ "-m$bits" "${common[@]}" "${check[@]}" -shared -o "$out/GameAssembly.so" $tests/mock_runtime.cpp &
    g++ "-m$bits" "${common[@]}" "${check[@]}" -shared -DMONO -o "$out/libmonobdwgc-2.0.so" $tests/mock_runtime.cpp &
    g++ "-m$bits" "${common[@]}" -shared -o "$out/hidden/GameAssembly.so" -x c++ /dev/null &
    # Without checks, as the bridge looks through all of its data.
    g++ "-m$bits" "${common[@]}" -shared -o "$out/UnityPlayer.so" $tests/mock_player.cpp &
    g++ "-m$bits" "${common[@]}" "${check[@]}" -DMAIN -o "$out/player" $tests/mock_player.cpp -ldl &
    # The rules of a scan alone.
    g++ "-m$bits" "${common[@]}" "${check[@]}" -o "$out/rules" $tests/test_scan.cpp $source/{scan,runtime,text,platform}.cpp -ldl &
    for job in $(jobs -p); do wait "$job"; done
    "$out/rules" tests/scan_rules.txt
    for mode in il2cpp stripped mono hidden; do
        echo "$bits-bit $mode"
        python3 $tests/test_mock.py "$out" "$mode"
    done
done
echo "All tests passed"
