# Unreal bridge for Android

Native parts which let the trainer look into an Unreal Engine 4 or 5 game on
Android. They are for offline games. Nothing here hides the bridge or gets around a
protection, a licence check or the security of Android.

`build.sh` needs `ANDROID_NDK_ROOT` and writes to `target/unreal-native/<abi>/`, for
`arm64-v8a`, `armeabi-v7a` and `x86_64`:

- `libuniversalcheats_unreal.so`, the bridge inside a game
- `libforwarder.so`, the starter, which loads the game's library and then the bridge
- `agent`, a program that reads a game from outside

| File | Purpose |
| --- | --- |
| `bridge.cpp` | What the trainer can ask besides memory, and the two ways to start |
| `hook.cpp`, `hook.h` | Runs small jobs on the game thread, between two frames |
| `thunks.S` | The entries of the copied table of virtual functions |
| `agent.cpp` | The same connection for another process |
| `../cocos_bridge_native/memory.cpp` | Connection, proof of the token, memory. Shared with Cocos2d-x |

Build and test the Cocos2d-x bridge as well after a change in `memory.cpp`.

## Everything about Unreal is in the trainer

The library knows no class, offset or version. `src/bridges/unreal_android/` finds
all of that in the running game, over the memory protocol in the README of the
Cocos2d-x bridge. Keep it that way: a change in the library needs a new patch, and
that deletes the player's saves.

## Three ways in

| Way | Started by | Runs |
| --- | --- | --- |
| Patched copy | `libforwarder.so` in place of `libUE4.so` or `libUnreal.so` | in the game |
| `am attach-agent` | `Agent_OnAttach`, for debuggable games since Android 8. The token is its argument | in the game |
| `agent PROCESS < token` | `run-as` in debuggable games, or root | beside the game |

The agent only passes memory on. It cannot hook the game, so changes reach the game
at any moment of a frame and functions cannot be called.

## Questions besides memory

Little endian, after the handshake. The JSON of the handshake has `"hook": true` if
the library runs inside the game.

| Question | Answer |
| --- | --- |
| `h`, object (`u64`), slot (`u32`, all ones if unknown) | 1 if the object was hooked |
| `q` | State (0 off, 1 learning, 2 ready, 3 failed), slot and number of frames, each `u32` |
| `u` | 1 after the hook was removed |
| `l`, size (`u32`), list | 1 if these writes are repeated in every frame from now on |
| `g`, size (`u32`), job | Result (1 done, 2 changed, 3 invalid, 4 too late), size and bytes |

A list is a count (`u32`) and that many writes. A write is a list of conditions and a
list of changes. A condition has an address (`u64`), the expected value (`u64`) and
its size (`u32`, up to 8). A change has an address (`u64`), a size (`u32`) and bytes.
A job is `1` and a write, or `2`, conditions, object (`u64`), function (`u64`), the slot
of `ProcessEvent` (`u32`), a size (`u32`) and the parameters. Nothing happens if a
condition fails. The trainer uses them to make sure that the object still lives and
is still the same one, because Unreal deletes objects between two frames.

## The hook

The trainer names one object, `GEngine`. It gets a copy of its table of virtual
functions, in which every entry passes through `thunks.S`. The thunks save all
registers that can hold parameters. The function which gets the length of a frame is
found by its behaviour, unless the game's symbols name it: always the same thread, and
the sum of all lengths is the time that has passed. After that all other entries point
to the game again.

No code of the game is changed. The object gets its own table back when the trainer
leaves or the connection is lost. Both tables are never freed, as a thread could be
about to use them.
