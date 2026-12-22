# UniversalCheats — Session 2

UniversalCheats 0.1.0 starts from the tracked files of RpgmCheats `402606c`.
The new repository has independent history, a `universal_cheats` crate and
binary, and Android package `io.github.gakomi.universalcheats`.

## Safety and scope

Use only with offline single-player games. Never use with multiplayer,
online or anti-cheat protected titles. Account bans can be permanent.
The exact user-facing warning lives in `src/ui.rs` and `README.md`.

`src/detector.rs` canonicalizes the selection and checks directory entry
names recursively for common anti-cheat markers. A match sets `has_anticheat`;
an incomplete scan returns an error. Directory links are skipped. This
heuristic can have false positives and cannot establish that a game is safe.
Steam scans omit games that fail detection. Manual selection shows the error.

`src/bridges/mod.rs` checks the stored flag and rescans before dispatching
through `Bridge`. Keep this check ahead of any installation, recovery or
process launch. Both the UI and desktop `--wrap` path use this entry point.

## Detection and editing

- `src/steam.rs` reads library folders and app manifests on desktop. It keeps
  the engine and safety flag for each list entry. Selecting a game reruns
  the same detector used by the file and folder pickers.
- `EngineKind::RpgMaker` carries XP, VX, VX Ace, MV or MZ. `bridges/rpgm.rs`
  selects the RGSS or JavaScript protocol. Packed RGSS archives require
  an unpacked project. The editor supports party, gold, items, switches
  and variables.
- `bridges/session.rs` owns the session lifecycle. Both protocols reserve
  `127.0.0.1:18492` and use a random per-session path. `injector.rs` and
  `rgss.rs` handle reversible file changes. Keep `RpgmCheatsBridge` names
  and `.rpgmcheats.bak` suffixes compatible with the original recovery code.
  Close the game before manual recovery; conflicting edits are preserved
  as `.before-recovery`.
- Unity (Session 3) and Unreal (Session 4) have detection and preview tabs
  only. Unity reports Mono, IL2CPP or unknown. Unreal's badge covers both
  major versions. No bridge is registered for either engine.

## Ren'Py

- Detection requires `renpy/` plus `game/*.rpy` or `game/*.rpyc`. Linux
  prefers a single executable `.sh` launcher when selecting a folder.
- `bridges/renpy.rs` reserves `.universalcheats-renpy-backup/` in the game
  root, moves any existing `00_universal_cheats_bridge.rpy` and `.rpyc`
  there, then writes a temporary script in `game/`. Exit, disconnect and
  failed launch restore originals. A leftover backup directory blocks a
  new installation. See README for manual recovery after a crash.
- `bridges/renpy.rpy` starts a daemon at `init 999 python:` and waits for
  initialization to finish. It uses standard-library sockets and the shared
  token-authenticated newline JSON protocol on loopback. Snapshots arrive
  roughly every 250 ms. Closing the authenticated connection ends the session.
- The bridge reads public scalar entries from `renpy.store`, excluding
  default-store names, private names and the `renpy` prefix. Supported values
  are signed 64-bit integers, finite floats, booleans and strings of up to
  256 characters. `Edit::Store` queues a main-thread callback which checks
  the name and current type again before assignment. No expression evaluation,
  nested objects, persistent data, skip or rollback changes are provided.
- `ui/renpy.rs` implements Store Variables, Flags (Booleans) and Watchlist.
  Only keys enter the translation pipeline. Drafts clear on disconnect;
  selecting a game clears watches, searches and drafts.

## Platform notes

- Desktop starts maximized. Linux prefers working X11, with Wayland fallback.
  `universal_cheats --wrap %command%` starts hidden for Steam launch options.
  Linux defers window creation until the first toggle. PageUp, View+A and
  L1+R1+View toggle the overlay, subject to compositor restrictions.
- Linux supports native, Wine and Proton launches. `UNIVERSALCHEATS_PROTON`
  selects a custom runner. Direct Proton launches use a separate
  `~/.local/share/UniversalCheats/compatdata` directory.
- `fonts.rs` loads system fonts and bundled GNU Unifont. `translator.rs`
  retains the embedded glossary, Marian tokenizer v1.0 to v2.0 conversion,
  normalizer repairs, local model inference and translation cache. Each
  language model needs an initial download.
- Android ARM64 (Android 11+) uses shared storage for writable game files.
  `android_proton.rs` and `android_ui.rs` validate, store and export runner
  packages. GameNative or Winlator manages the container and runs the game.
  Test app switching, background lifetime and file restoration on a device.
- `.github/workflows/release.yml` builds Linux, Windows and Android artifacts
  for release tags. See the README for APK signing and installation.

## Verification

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
# Optional JavaScript mock game (Node.js 22+ on Linux):
cargo test --locked bridges::tests::end_to_end -- --ignored
# Optional live Ren'Py test (Linux display, verified with SDK 8.3.7):
RENPY_SDK=/path/to/renpy-sdk cargo test --locked renpy_sdk_round_trip -- --ignored
```

Run the suites one at a time. They share port 18492 and
require an idle bridge. Tests use temporary game directories, manifests, mock games and RGSS
archives. Cross-compilation checks do not cover runtime behavior on Windows,
Steam Deck or Android. Keep actual game and save backups before live testing.
