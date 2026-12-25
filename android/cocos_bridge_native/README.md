# Cocos2d-x bridge for Android

A native library which the APK patcher adds to a Cocos2d-x game, so that the
trainer can read and change its values. It is for offline games. Nothing here hides
the bridge or gets around a protection or a licence check.

`build.sh` needs `ANDROID_NDK_ROOT` and writes to `target/cocos-native/<abi>/`, for
`arm64-v8a` and `armeabi-v7a`:

- `libuniversalcheats_cocos.so`, the bridge
- `libforwarder.so`, the starter, which loads the game's library and then the bridge

The patcher renames the game's library to `libuniversalcheats_main.so`, gives the
starter its name and writes the session token over its placeholder. This is the
same as for Unity, and so are `forwarder.c`, the token (`trainer.cpp`) and sockets,
which are compiled from `../unity_bridge_native`.

| File | Purpose |
| --- | --- |
| `start.cpp` | Decides which of the two ways below the game gets |
| `memory.cpp` | Any game: passes its memory on |
| `clock.c`, `clock.h` | Any game: its speed. Part of the starter |
| `game.h` | What a game with known values has to provide |
| `chrono_trigger.cpp` | Everything that is known about Chrono Trigger: layout, limits, rules |
| `bridge.cpp` | Commands, locks, snapshots and speed for such games |
| `cocos.cpp` | The few functions of the engine it needs: Director, Scheduler, scene tree |

## Any game

Cocos2d-x games are C++ and keep no names of their values, unlike Unity. So the
trainer searches their memory for numbers, as on desktop. No app can read another
one, which is why a part inside the game has to copy its memory. That part knows
nothing about values. Searching, locks and paths are in the trainer
(`src/bridges/generic_memory.rs`, `remote.rs`), because a better version of the
library would need a new patch, and that deletes the player's saves.

The library connects to `127.0.0.1:18492`. Any app could listen there while the
trainer is not running, or connect to the trainer, so both prove that they know the
token without sending it:

| Who | Line |
| --- | --- |
| Library | `universalcheats-memory 1 RANDOM1`, 32 hexadecimal digits |
| Trainer | `RANDOM2 PROOF`, the SHA-256 of `trainer TOKEN` + `RANDOM1` + `RANDOM2` |
| Library | The same with `game TOKEN`, then JSON: where the game's library and the buffer of this one are, and whether pointers have 8 bytes |

After that the trainer asks and the library answers, all in little endian:

| Question | Answer |
| --- | --- |
| `m` | Size (`u32`) and text of `/proc/self/maps` |
| `r`, count (`u32`, up to 4096), then address (`u64`) and size (`u32`) of each | For each in parts of up to 256 KB: size and bytes. A short part is the last one |
| `w`, address, size (up to 64), bytes | 1 if everything was written |
| `s`, speed (`f32`, 0 only asks) | 1 if the game's speed can be changed |

`process_vm_readv` and `process_vm_writev` copy inside the own process. If the game
frees memory meanwhile, they fail instead of crashing. Android marks heap pointers
in their first byte (`android` in `route.rs`).

### Speed

No code is changed. Android looks for a function first in the library that was asked
for, then in what it depends on. The starter is that library, so the game finds its
`clock_gettime`, `gettimeofday` and `std::chrono` there. They answer like Android,
except on the thread that draws (`Cocos2dxRenderer.nativeRender`), after another
speed was set:

- Clocks that count from the start of the device run at the new speed. They never
  go back, not even when it is 1× again.
- The time of day is only changed for the first question in a frame, and only if no
  other clock was asked before. That is the old engine measuring its frame.
  Everything else gets the right time, because a game could save it.

`Director::calculateDeltaTime` of the real Cocos2d-x 3.14.1 follows it: at 4×, 100 ms
are 400 ms. Cocos Creator 3 has no `nativeRender`, so its speed cannot be changed.

## A game with known values

This is only Chrono Trigger 2.1.5 (215000). There is nothing to inspect at runtime,
so each game needs a schema that fits one build.

No function is hooked. Until a trainer answers at 127.0.0.1:18492, nothing in the
game is touched. Then the bridge posts a function with
`Scheduler::performFunctionInCocosThread`, which the game itself uses. It runs on the
game's thread between two frames, does its work and posts itself again. When the
trainer is gone it restores the speed, drops all locks and stops.

Speed is `Scheduler::_timeScale`. The game counts whole steps per frame and drops
what exceeds ten of them, so useful speeds are about 1× to 5×.

### Safety

- The GNU build ID of the library has to match. Any other version is treated like
  any other game. The trainer checks the same ID (`CHRONO_BUILD` in
  `src/android/apk_inspector.rs`).
- Addresses come from exported symbols, so ASLR does not matter. Offsets only
  start at `ChronoCanvas::mpInstance`.
- Values are only shown after a field or world map scene was seen since the last
  title screen, and only if every level is from 1 to 99.
- Changes go through the game's own functions where it has them (`SetHp`,
  `SetMaxMp`, `ExpPlus`, `ExperiencePlus`, `RenewParam`), so depending values
  follow. More than the game's limit becomes the limit, less is refused.
- Level and EXP can only be raised, as the game has no way back.
- Key items, story bytes, party members and equipment are only shown. A wrong
  combination of them can make a save useless.
- In a battle only gold and the HP and MP of active members who are not knocked
  out can be changed. Items cannot be changed while the menu or a shop is open,
  because both work with copies. Locks wait until it is possible again.
- The bridge never saves. Changes reach a save only when the player saves.

### The layout of version 2.1.5

Read from the game's own ARM64 code. `cSfcWork` holds everything that is saved
and lies at `+0x40` in the `ChronoCanvas` that `ChronoCanvas::mpInstance` points to.

| In `cSfcWork` | What | Seen in |
| --- | --- | --- |
| `0x0` | Pointer to the script memory, one byte per `int32`. 0–511 are story bytes, `0x871` on are 3 active and 6 reserve members | `nsAchievement::checkSenarioProgress`, `SceneBattle::st_copy` |
| `0x10` | 7 characters of `0x120` bytes, see `Character` | `GetCharaParam`, `RenewParam`, the setters |
| `0x7f0` | Item slots of 12 bytes: ID, count, flags | `FieldImpl::iteminc_kok`, `ShopScene::buyItem` |
| `0x18e8` | Names of the characters, `std::string` | |
| `0x1a04`, `0x1a10` | Gold, played seconds | |
| `0x65fc` | One bit per item that was ever owned | `FieldImpl::iteminc_kok` |
| `0xfe58` | Names of all items and how many | `getItemNameMB` |

An item ID holds the category from bit 12 on and the number in the category below.
`cSfcWork::TopIndex` and `ItemMax` give the first index and the size of each
category: weapons, armor, helmets, accessories, consumables, key items. The trainer
shows `TopIndex[category] + number`.

Power, stamina, magic, hit, evade and magic defense are a bonus plus the growth at
the current level (`LvUpPlusRate`), and their setters take the bonus. Speed does not
grow.

A battle has its own copy of the party: `Battle+0x31d` is set while it runs,
`Battle+0x320` is its `SceneBattle`, whose `+0x68` points to `ChronoCanvas+0x15e00`.
Each member has `0x80` bytes there, with HP at 3, maximum HP at 5 and MP at 7. They
are only used if the maximum HP is that of the character.

### Another version

1. `llvm-readelf -n libchrono.so` shows its build ID.
2. Disassemble the functions above with `llvm-objdump -d --no-show-raw-insn -C`, and
   compare every offset. All symbols are exported, so they can be found by name.
3. Change the constants in `chrono_trigger.cpp`, the build ID there and
   `CHRONO_BUILD`.
4. Run both tests below, the second one with the new library.

Another game needs a file like `chrono_trigger.cpp` that implements `game.h`.

## Tests

`tests/cocos_native/run.sh` needs no game. It runs the bridge, built with
AddressSanitizer, with a small stand-in for Chrono Trigger. Then it checks the
handshake, and lets the real trainer search, change, lock, follow and speed up a
stand-in for any other game.

    tests/cocos_native/run.sh device [PATH/libchrono.so]

does the same on a connected phone with what `build.sh` has made, for each type of
library that the phone can run. If the real library of Chrono Trigger is given, it is
used behind the real starter: the engine's Director and Scheduler and the functions
of `cSfcWork` are the real ones, the scenes and the save are made up. It needs `adb`
and works in `/data/local/tmp/universalcheats-test`, which it removes. An installed
game is not touched. Run it as well, as the stand-in can share a mistake with the
bridge.

    tests/cocos_native/run.sh app

builds a small app from `app/`, patches it with the trainer's code, installs it, runs
the same test in it and removes it. The phone may ask whether to install it.

    CHRONO_APKS=FOLDER cargo test --locked --lib chrono_trigger_starts -- --ignored

checks what the patcher would change in the real APKs.

### With the installed game

Chrono Trigger 2.1.5 from Google Play was patched, played and restored with the
trainer on a phone with Android 16 on 2026-12-25. Reading, changing back and forth
(gold, HP, a stat, an item), a lock, refusals, speed, reconnecting, a battle and a
restart worked. The licence check accepted the copy, signing in to Google Play did
not. Only new games were used, so later parts of the story have not been seen.

The saves can be kept without root, but only for the original, as Android compares
the signatures. Back up before patching, and restore after the original is back and
before it is opened:

    adb shell bmgr transport com.android.localtransport/.LocalTransport
    adb shell bmgr backupnow PACKAGE
    adb shell bmgr list sets
    adb shell bmgr restore TOKEN PACKAGE

After each of the two, switch back to the transport that `bmgr transport` named as the
former one. Otherwise the phone no longer backs up to the user's account.
