# Unity bridge for Android

Native libraries which the APK patcher adds to Unity games, so that the trainer
can read and change their values. They work with IL2CPP and Mono, need no BepInEx
and are meant for offline single-player games. Nothing here hides the bridge or
gets around a protection. A game that protects itself is not supported.

`build.sh [abi...]` needs `ANDROID_NDK_ROOT` and writes to
`target/unity-native/<abi>/`:

- `libuniversalcheats_unity.so`, the bridge
- `libmain.so`, the forwarder which loads it

## Installing it in an APK

1. Find the library that the game loads first: `libmain.so`, or `libgame.so` in
   newer games with GameActivity, which may not have a `libmain.so`.
2. Rename it to `libuniversalcheats_main.so` and put the forwarder in its place,
   under its old name. The forwarder does not care what it is called.
3. Add the bridge, and write the token over its placeholder: a `/` with 48 `@`,
   which exists exactly once, becomes a `/` with 48 hex digits.

If the bridge cannot be loaded, the game starts as usual.

## How it works

| File | Purpose |
| --- | --- |
| `bridge.cpp` | Network thread, commands, locks, pinned values, snapshots, the hook |
| `scan.cpp` | The rules of a scan: what a value or a name has to match |
| `walk.cpp` | Visits everything that can be reached from components and static fields |
| `engine.cpp` | The few functions of Unity it needs, with ways around removed ones |
| `runtime.cpp` | IL2CPP and Mono: classes, objects, values, paths |
| `text.cpp` | JSON, UTF-16 and numbers |
| `platform.cpp` | Libraries, sockets, clock. Tests have one for Windows |

A thread tries to reach the trainer at 127.0.0.1:18492 every two seconds. Until
one answers, nothing in the game is touched. Then the bridge replaces the address
of `UnitySynchronizationContext.ExecuteTasks`, which Unity calls once per frame,
and does its work there in slices of about 3 ms, or 6 ms during a scan. If frames
take long anyway it uses a fifth of their time, up to 30 ms. When the trainer is
gone it restores the speed and drops locks, pins and results.

Unity 7 no longer calls `ExecuteTasks` that way. If no frame arrives within two
seconds, the bridge also replaces `il2cpp_runtime_invoke` and works on the first
`Update` or `LateUpdate` of each frame.

Unity pauses a game which loses the focus, also in split screen. The bridge asks
it to go on with `Application.runInBackground`, but many games lack that function.
Meanwhile the network thread sends a `beat` every second.

Values are found again by the path of fields that leads to them, starting at a
component or a static field. Objects are remembered by weak handles only, so the
game can free them as usual.

A first scan visits everything and records the values that match, at most as many
as the trainer allows. Each next scan reads only those again, through the same
weak handles and paths, and counts the ones whose object is gone. It replaces the
results when it is done, so it can be stopped at any time. New Scan and the end of
the connection forget them. The rules are those of `src/scan.rs`, and
`tests/scan_rules.txt` checks that every bridge follows them.

## Traps

- An exception of the game can pass through `ExecuteTasks`. Code without unwind
  information on the stack would end the game, so the bridge does its work first
  and then jumps to the original instead of calling it.
- IL2CPP removes methods that a game never uses. Often `PlayerPrefs`, `Time` or
  `Object.name` only exist as native functions, since Unity 6 with other names
  (`_Injected`) and parameters.
- Asking IL2CPP for a static field of a class that the game has not used yet
  crashes. Its `static_fields` pointer is null then, so look at that first.
  Never run a static constructor.
- Before `il2cpp_init` is done, almost every function of IL2CPP crashes, on a slow
  device for seconds. Since Unity 6 even `il2cpp_is_vm_thread` does. Call nothing
  until `runtime_started` says so.
- Offsets of fields in a struct include the header of an object. Generic
  structs only have offsets after `class_value_size` was called.
- Thread-static fields have a negative offset.
- A list or dictionary replaces its array when it grows. Arrays are therefore
  never remembered themselves, but looked up through their owner.
- Destroyed components stay in memory with `m_CachedPtr` set to null.
- `FindObjectsByType` cannot be split. In a very large scene it takes 20 to 50 ms
  on a PC, once for each scan.
- IL2CPP waits for attached threads on exit, so the network thread detaches
  itself right after it has placed the hook.
- `ExecuteTasks` exists since about Unity 2017. Older versions are not supported.
- Before Unity 2019.3 there is no function for `static_fields`. Its place in the
  class is known and checked with `String.Empty`, but was never tested in a real
  game.

## Tests

`tests/unity_native/run.sh` needs no game. It builds the bridge with
AddressSanitizer, for 64 and 32 bits, and runs it with a small mock of IL2CPP, of
IL2CPP without managed engine methods, and of Mono. `test_scan.cpp` checks the rules of
the scans. It takes about five minutes,
and uses a network namespace so that a running trainer is not in its way.

`tests/unity_native/game.sh` runs a **copy** of a real PC game with `probe.py`,
without network, sound, visible window or access to the real home folder:

    # Linux game with Mono
    g++ -std=c++17 -fno-exceptions -fno-rtti -Os -fPIC -shared -o bridge.so \
        android/unity_bridge_native/*.cpp -ldl -lpthread
    tests/unity_native/game.sh SCRATCH 5 env LD_PRELOAD=$PWD/bridge.so \
        ./Game.x86_64 -batchmode -nographics

    # Windows game with IL2CPP, under Wine or Proton's wine
    x86_64-w64-mingw32-g++ -std=c++17 -fno-exceptions -fno-rtti -Os -shared -static \
        -o bridge.dll android/unity_bridge_native/{bridge,scan,text,trainer,runtime,engine,walk}.cpp \
        tests/unity_native/platform_windows.cpp -lws2_32
    x86_64-w64-mingw32-g++ -std=c++17 -static -o inject.exe tests/unity_native/inject.cpp
    VIRTUAL=1 WINEPREFIX=SCRATCH/wine tests/unity_native/game.sh SCRATCH 5 \
        wine inject.exe 'Z:\path\bridge.dll' 'Z:\path\Game.exe'

`-DUNIVERSALCHEATS_TIMING` logs every frame in which the bridge took more than
8 ms. `PROBE=idle.py` runs a game without a trainer, to compare, and
`PROBE=prefs.py` changes a preference and restores it.

`inject.exe` waits eight seconds before it adds the bridge. One game crashed under
Wine if any library, even an empty one, was added before it had started.
