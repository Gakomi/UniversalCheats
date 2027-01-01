# UniversalCheats · v0.4.32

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

## Files of other projects

The app and its builds must not depend on the servers of others. We keep copies
and update them ourselves:

- **Run `python3 files/check.py` before every instruction, update what is newer,
  then do the work** (see `AGENTS.md`). The script itself changes nothing. What
  cannot be reached stays as it is. Test every new version: build and run the
  tests, and say so if no game of that engine was tried.
- A new Proton often keeps the file names of the last one. Put the old digests
  into `EARLIER` in `src/android_proton.rs`, so that installed copies still work.
- The release `files-1` has the loaders and translation models, `files/SHA256SUMS`
  their checksums, and `src/files.rs` the address. It is a pre-release, or the
  updater would take it for a new version. Old apps still use it: never change
  or delete its files. New versions go into `files-2`, with all other files, and
  `RELEASE`, the checksums and the table of `provision.rs` change together.
- `files/licenses.py` writes `files/LICENSES.txt`, which the app shows and the file
  release contains. Run it after any change of a loader, model or Rust library,
  and correct its table first. The parts under the LGPL (BepInEx 6, Doorstop,
  Il2CppInterop) need the source of that very version in the same release.
  Never publish the packages of the Unity engine: its terms do not allow it.
- `files/fetch.sh` puts the loaders into `target/files` and `build.rs` into the
  desktop app. Run it before a local release build. An app without them, such as
  the one for Android, downloads them from `files-1`.
- The models have about 300 MB per language, so they are always downloaded.
- The updater refuses a program of more than 256 MB.
- In the repository: Cpp2IL (`bridges_src/unity/cpp2il`) and `androidx.core`
  (`android/libs`). GitHub caches the NuGet packages of the Unity plugins, but
  drops the cache after a week without a build.
- Still from others: `unity-libs`, which BepInEx itself downloads for the Unity
  version of a game, and GameNative, Winlator and Proton on Android, on request.

## Interface

- `src/ui.rs` holds `Trainer`, the header, speed bar, tab bar and render loop.
  `src/ui/` has one module per page or task: `launcher.rs` (home screen, recent
  games), `quick.rs`, `scan.rs`, `rpgmaker.rs`, `renpy.rs`, `unity.rs` (also
  Unreal and Godot), `search.rs` (Search by Value for Unity, Unreal and Ren'Py),
  `world.rs` (world inspector of Unreal on Android),
  `wolfrpg.rs` (also generic), `native.rs` (Android apps), `phone.rs` (Unreal games
  on a phone at this computer),
  `bulk.rs` (whole lists), `ram.rs` (Process RAM for Unreal), `share.rs`
  (list files) and `browse.rs` (choosing a file inside our window).
- Take every color from `theme.rs` and every shared control from `widgets.rs`.
  `theme::engine` gives each engine its own color. `text_stays_readable` checks
  the contrast of all of them. `theme::row` draws stripes, hover and lock tint.
- `src/ui/tests.rs` lays out every page at Deck size (`deck_*`) and at the size
  of the Android panel (`everything_fits_above_a_game`). `draw_screens`
  renders them to PNG for a look at desktop, Deck and phone sizes.
- `Held` in `state.rs` is everything to send to a game again: locks, followed
  paths, speed and an `outbox` of edits. The session drains it, not the UI,
  because nothing is drawn while the overlay is hidden. `Freeze` sends all of
  it on every new connection. Edits still waiting and locks by row ID are
  dropped then, as old IDs could name other objects.
- Bulk locks of up to 64 rows follow the path; larger ones use row IDs.
- `RecentGames` in `config.rs` saves 8 games with runner, options and speed.
  Only a speed picked in the speed bar is saved, not the shortcut's.
- `Session::health` turns the time since the last message into the status pill.
  A bridge whose game thread is busy or paused sends `beat` messages, which the
  pill shows as "Game paused".
- `fit_library` in `launcher.rs` gives the list of installed games the height
  that is left. **Select Game** and **Select Folder** below it end level with the
  details of the selected game, or with the window if there is none. Both columns
  must be drawn to know that, so a new height lays the frame out a second time.
- `widgets::list` holds the values of every page. Without room for it, as in
  split screen on a phone, the page itself scrolls. On Android
  `above_keyboard` moves the page up while the keyboard covers the open field.

## Overlay inside full screen games (Windows)

A game in exclusive full screen minimizes when another window takes the focus.
`bridges_src/ingame` (its own workspace, a 32 and a 64 bit cdylib, embedded by
`build.rs`; CI builds them before the app) is loaded by `inject.rs` into a
connected game which has `d3d9.dll`. `ingame.rs` and the library share memory
(`protocol.rs`, included by both). While the game is in front in exclusive full
screen, the trainer window stays cloaked, takes the size of the game's picture,
and sends screenshots of itself, which the library draws in `Present`. The
library returns input, frees the pointer (DirectInput mouse, `SetCursorPos`,
`ClipCursor`), draws it, and blanks DirectInput and XInput for the game. In
every other mode the window overlay is used as before. It logs to
`%APPDATA%\UniversalCheats\ingame.log`. A local build needs both libraries
built into `target/ingame` first, or the app has none.

Tested by hand with Alice: Madness Returns (32 bit, with MadnessPatch). Not
tested: a 64 bit game, another game, controllers, changing resolution.

Alice is an Unreal Engine 3 game (`EngineKind::Unreal3`): it has no adapter, only
the memory search.

## Live speed control

- `Session::set_speed` validates 0.25–10 and queues `{"cmd":"set_speed","speed":1.5}`
  on the same connection as edits. Speed is session-local. `GameState.speed`
  comes from RPG Maker and Ren'Py snapshots or the inspector's `scale` field.
  The shared bar in `ui.rs` releases any existing advanced scale lock.
  Desktop Settings persist the optional key, controller chord and fast target
  (`fast_percent`, default 300). Process shortcut events even while the
  Gamescope wrapper is waiting to show its first window.
- MV accumulates fractional logic ticks with elapsed time and renders once;
  MZ repeats its original `updateMain` inside PIXI's existing ticker.
  Neither changes WebAudio. RGSS uses the pre-edit frame rate, clamped to
  15–240 FPS after scaling. Skipping or repeating native renders accounts
  for the limits without recursively entering `scene.update`. Restore the
  original update method or rate on disconnect. Run `node tests/speed.js`
  and `ruby tests/mock-rgss.rb VERSION` for versions 1, 2 and 3.
- Ren'Py changes preferences on the main thread. The display clock uses
  `time_mult` with `perf_base` or a continuous wrapper on older engines.
  A 1× reset preserves elapsed virtual time and restores skip, text and
  auto-forward settings. The socket thread uses real time.
- Unity `Update`, Unreal's game-thread loop and Godot `_process` reapply a
  non-normal multiplier until reset, then release it at 1×. Unreal resolves
  WorldSettings again after map loads. Advanced `scale` edits keep their
  original conditional restore behavior.
- WOLF and generic Linux launches detect `speedhack_setup_env` in the Proton script.
  `wolfrpg/linux.rs` configures the runner and checks the per-launch token,
  helper name and signal handlers before sending Proton-SpeedHack 8.0-5
  `SIGUSR1` commands. Its implementation packs tenths starting at bit 5
  (zero based). The helper latches changes on activation and sends no
  acknowledgment. Dropping the active runner requests a reset. Test with
  `cargo test --locked proton_speed_round_trip -- --ignored`. Other runners
  and Windows keep memory editing with speed disabled.

## Detection and editing

- `src/launchers.rs` lists the games of all launchers as `App` with a `Source`.
  Each entry keeps its engine and safety flag. Selecting a game reruns the
  same detector used by the file and folder pickers. `src/steam.rs` reads
  library folders and app manifests, and finds the processes of a game. On
  Linux it reads their command lines again every time, as Wine changes its own.
- Epic Games (Windows): `.item` manifests, then `LauncherInstalled.dat`, then
  the `.egstore` folders in the default library. `LaunchOptions::epic` holds
  the address for **Launch via Epic Games**. The launcher is started with it
  and nothing else: no arguments and no session token, which it would pass on
  to other games. The bridges read the token from their file. Direct launches
  lack the login ticket (`-AUTH_PASSWORD`).
- Heroic (Linux): one folder of its own and one for the Flatpak. Titles and
  places are in different files. `heroic::Entry::launch` turns
  `GamesConfig/<app>.json`, over `defaultSettings` in `config.json`, into a
  `Runner::Custom` and a launch option text, so the user sees and can change
  them. Its wrapper setting has two fields and no placeholder; `main.rs` drops
  a `%command%` after `--wrap`. Checked against the files of Heroic 2.22.4
  with an Epic game. GOG, Amazon and the Flatpak are only covered by fixtures.
- `EngineKind::RpgMaker` carries XP, VX, VX Ace, MV or MZ. `bridges/rpgm.rs`
  selects the RGSS or JavaScript protocol. For a packed RGSS game,
  `rgss/packed.rs` replaces only the scripts inside its archive, without moving
  any other file. The editor supports party, gold, items, switches
  and variables. `matches` in `ui.rs` filters by ID, name, translation and value.
- `bridges/session.rs` owns the session lifecycle. Both protocols reserve
  `127.0.0.1:18492` and use a random per-session path. `injector.rs` and
  `rgss.rs` handle reversible file changes. Keep `RpgmCheatsBridge` names
  and `.rpgmcheats.bak` suffixes compatible with the original recovery code.
  Close the game before manual recovery; conflicting edits are preserved
  as `.before-recovery`.
- Unity Mono and IL2CPP have desktop BepInEx plugins. Unknown Unity
  backends remain detection-only. Unreal supports UE4SS on desktop.
  Godot 3 and 4 need no loader. WOLF and generic games are edited from outside.

## Settings and value locks

- `src/config.rs` owns `AppSettings` (toggle key and controller shortcut),
  shared as `Arc<Mutex<_>>`. The overlay compares it every frame, re-registers
  the global key and saves `settings.json` atomically. Invalid files fall back
  to defaults. The JavaScript bridge gets key changes as `hotkey` messages.
- `ToggleKey` has the keys of the list and `Custom(KeyCombo)` for all others.
  Always build one with `ToggleKey::from(KeyCombo)`, which picks the named key if
  there is one. A digit is two keys, so `hotkeys()`, `keysyms()` and the message
  hold lists. `rest_hotkey` gives a letter back while our own window has the
  focus, for its text fields. `hotkey` stays `Some` then, as `can_hide` needs it.
- Escape closes an open overlay besides the toggle key, and is never part of the
  settings or reserved. `Overlay::escape` reads it from the window before `poll`
  adds the Escape of the B button, which must not close it. It acts on the
  release, or a game would get the repeated press and open its menu.
- The toggle key also hides the overlay only on its release (`close`). SDL reports a held
  key as pressed once the grab ends, and `PageUp` rolls a Ren'Py story back.
- `global-hotkey` 0.7 does not flush after it unregisters keys on X11, so they stay
  reserved until its next request. Use `give_back`. Test it on a desktop with
  `cargo test --locked --lib a_key_is_given_back -- --ignored`.
- On X11 the release of the toggle key is lost when a window takes the focus
  meanwhile, which showing or hiding the overlay does. `global-hotkey` then
  ignores the next press. `recover_hotkey` asks the X server for the real key
  state and registers the key again, on the same connection.
- `GameState::held.locks` maps a `LockKey` to the `Edit` that restores the value.
  Apply game snapshots with `GameState::replace`; assigning over the state
  would erase the locks. Disconnect and game selection reset the state.
- `Freeze` in `bridges/session.rs` ticks every 120 ms. It sends `op: lock` and
  `op: unlock` frames in batches of 32 and repeats a lock whose value drifted
  in the last snapshot. A new connection receives every lock again.
- Each bridge also holds locks in its own loop: `requestAnimationFrame`,
  `Graphics.update`, Ren'Py periodic callbacks (about 20 Hz), Unity `Update`
  and the 40 ms UE4SS loop. JavaScript, RGSS and Lua remember the value stored
  after writing, so an engine-clamped value is not rewritten every frame.
- RPG Maker snapshots hold every value, so `Freeze` sends a lock only once its
  value exists. A saved lock can name an actor who joins later. Ren'Py snapshots
  hold the plain variables of the default store in `store`. `Freeze` sends `follow`
  with the paths of all other pinned or locked ones, whose values come in `deep`.
- RPG Maker locks accept scalar variables only. Arrays and engine objects are
  copies in the snapshot and must not overwrite the originals.

## Loader provisioning

- `src/bridges/provision.rs` pins official archives by URL, size and SHA-256
  and caches them in `<config>/UniversalCheats/runtimes/`. When changing a
  version, update all three. IL2CPP must match the plugin's BepInEx API.
- The manifest in the game root is written before any file. Cleanup removes
  only listed files with unchanged hashes, known loader output and empty
  directories we created. Existing files are never overwritten.
- A temporary loader is removed after the game exits. Launch and **Restore
  Clean Backup** recover interrupted sessions. The anti-cheat check comes
  before download, recovery and installation.
- `launcher/linux.rs` merges `WINEDLLOVERRIDES` with user and inherited
  rules, and puts `run_bepinex.sh` before native games, also for `--wrap`.
- `steam::installed` maps a folder to its AppID through `appmanifest_*.acf`.
  Direct launches set `SteamAppId` and `SteamGameId`, use the game's own
  `compatdata` prefix and, for the Auto runner, the Proton recorded in the
  prefix's `config_info`. A wrong AppID makes `SteamAPI_Init` fail and the
  game exit; a blank prefix hides saves. User options take priority.
- `steam::monitor` follows game processes, not the child we spawned. Cleanup
  needs both no matching process and no connection. A Steam relaunch drops
  our environment, so the token is also in a session file.
- `BepInEx/interop` and `unity-libs` are copied to `interop-cache/<hash>` on
  cleanup and restored on install. `assembly-hash.txt` is copied last;
  BepInEx compares it and regenerates wrappers for an updated game.

## Unreal Engine 4/5

- Detect a unique `*-Win64-Shipping.exe` in the root or a project's
  `Binaries/Win64` folder. An explicit shipping selection takes priority.
  Keep the full game root for anti-cheat scanning.
- `src/bridges/unreal.rs` uses the game's UE4SS or provisions one, without
  its bundled mods. Our mod is `Mods/UniversalCheatsUEBridge/`.
- UE4SS embeds Lua 5.4 and exports no `lua_*` symbols, so neither LuaSocket
  nor LuaJIT FFI can work. `src/bridges/mailbox.rs` and the mod exchange
  files in the mod's `ipc/` folder. Each message starts with the session
  token and is renamed into place; the reader deletes it. The mod sends a
  heartbeat every second. Removing `ipc/session` ends it.
- `bridges_src/unreal/Scripts/main.lua` runs on the game thread through
  `LoopInGameThreadWithDelay`; older UE4SS falls back to `LoopAsync`. Object
  references are dropped before a level loads. The UI reuses Unity's scalar
  row and edit schema with Unreal snapshot aliases. Time dilation is
  reset on disconnect (conditional for advanced edits). Property edits can persist in saves.
- Property classes are compared by name because `PropertyTypes` lacks
  `DoubleProperty`, the type of every UE5 Blueprint float.
- `layoutOf` lists what to read of a class once: values, and boxes (lists,
  maps and sets). `walk` visits all values of an object with it. A match becomes a slot
  with a node, the chain of steps from the object to the value. Pointers into
  lists and maps are never kept between frames; `fetch` follows the chain
  again every time.
- UE4SS traps, copied by the mock: reading or writing `array[#array + 1]`
  makes the game's array longer, so check the length first. A `TMap:ForEach`
  callback must return `true` or nothing, never `false`. `TArray:ForEach` can
  crash on large arrays. Lua cannot see the types of a map, so whole numbers
  are written as `Long` and taken back if they were cut off. Reading an enum
  key lists all names of the enum in a global `Enum_<Map>_Key`.
- `GetPropertyValue` and `SetPropertyValue` are for objects only: on a struct,
  UE4SS 4.0 returns a `TrivialObject` instead of the value. Structs are indexed.
- A `TMap:ForEach` always starts at the first entry. Going on with a table of
  36,000 entries that way skipped so many of them that a frame was over after one
  more, and the scan never ended. `keysOf` collects the keys of a large map once
  (84 ms for that one) and reads the entries with `Find`, 3 µs each.
- The entries of a `TSet` are found by their value. `write` removes the old value
  and adds the new one, which takes the same place, so `Name{2}` stays valid.
- `ForEachUObject` cannot be stopped in UE4SS 4.0, whatever the callback returns,
  and it includes templates (`HasAnyFlags(0x30)`). It takes 2 µs per object, so
  the callback only collects them (0.5 s for 289,000) and later frames sort them
  by `rankOf`. Lua's garbage collector is off meanwhile, as the objects of the
  previous scan made that frame three times as long. Without templates it finds
  the same objects as `FindAllOf`.
- `ENGINE` and `FAMILIES` name the modules of the engine and its plugins, whose
  lists, maps and structs are skipped, and whose plain objects are not searched.
  `CONTENT` names types and assets.
- **DragonSword Awakening** (5.3.2), checked in a copy. An internal server
  keeps the real amounts: its player object has a `std::map` by item ID of
  shared items (32-bit amount at +0x10). Editing one counts for purchases and
  the screen follows after the next one. `DsClientLocalPlayer` +0xAC0 is only a
  copy for the screen, a `TMap` by item type of `TMap`s by item ID of shared
  `FDItemInfo` (amount at +0x10), which the server replaces after a purchase. So
  a scan before and after spending leaves just the real one. None of this is
  registered with Unreal, so Lua cannot see it.
- Search by Value (see [Value search](#value-search)) does not share the limits
  of the snapshot (128 objects, 4,096 values): it starts with `globals()` and
  follows references of the game's classes for three steps, then visits every
  other object once (`seen`), those of `LATE` last. It goes on with a long list
  or map in a later frame. It sends 2,000 results.
- A candidate is an object and an item of its layout. `alive` compares name, class and
  address before every read, as another object may have got the place in memory.
  An enum is read by its property alone, since that makes UE4SS list its names.
- A scan works 16 ms in every frame through a second loop until it is done.
  On a level with 773 actors and 3,237 components it took 0.6 s instead of
  7.8 s, when it had 4 ms every 40 ms. In the open world of DragonSword, with
  289,000 objects and 170,000 table entries, it takes about 40 s.
- **Process RAM** (`src/ui/ram.rs`): `bridges::process_memory` opens a second
  `Session` with a second `SharedState` on the memory of the game, using the
  engine of the generic mode with `Role::Beside`. It waits for the process,
  forgets addresses, pins and locks when the process ends, and never ends the
  game itself. Linux needs `adopt_descendants` before the launch for it. The
  page is the one of the generic mode. In the Quick tab, entries with
  `in_memory()` belong to this state and all others to the bridge. `Ram::sync`
  opens it by itself if one of them has a path.
- `SETTINGS` in `unreal.rs` rewrites a temporary `UE4SS-settings.ini`. Only
  the engine tick and load map hooks stay on.
- The mailbox round trip uses stock Lua with mock UE4SS objects. A Wine test
  loads the official UE4SS in a stand-in executable, but UE4SS starts Lua
  mods only after finding a real engine. Use `real_game_smoke` for that.

## Unity

- `bridges_src/unity/UniversalCheatsUnityBridge.csproj` builds a BepInEx 5
  Mono plugin (`net472`) and a BepInEx 6 IL2CPP plugin (`net6.0`). Use
  .NET SDK 8 before Cargo. MSBuild stages one DLL per backend under
  `target/unity/`. `build.rs` embeds available plugins. Desktop release CI
  runs both builds. A Rust-only checkout builds with Unity launch disabled.
  Rebuild the C# project after changing its source.
- `src/bridges/unity.rs` uses the game's BepInEx or provisions one. With an
  existing loader only our plugin and, for IL2CPP, our patcher come and go.
- For standard IL2CPP metadata v109–112 only, temporary be.794 installs
  use the SHA-256-checked Cpp2IL pair staged by the Unity project (build
  1790). The stock reader stops at v108. Existing loaders and cached archives
  stay unchanged.
- The pair is in `bridges_src/unity/cpp2il`, since `nuget.samboy.dev` is not
  always up. No build asks for a newer one. To update it by hand, download the
  packages `Samboy063.LibCpp2IL` and `Samboy063.Cpp2IL.Core` in the same
  version from there, take `lib/net6.0/LibCpp2IL.dll` and
  `lib/netstandard2.0/Cpp2IL.Core.dll`, and change the two hashes in the
  `.csproj` and the build and commit in `Cpp2IL-LICENSE.txt`. Then test an
  IL2CPP game with metadata v109 or later.
  After 15 seconds without a connection the status bar reports startup
  errors from the current `BepInEx/LogOutput.log`.
- `BepInEx/config/BepInEx.cfg` turns off the console, a second window which
  got the focus when the overlay closed. It is in `REPLACED` (an existing file
  comes back) and `REWRITTEN` (BepInEx writes it too) in `provision.rs`.
- The Mono plugin runs on a hidden object of its own (`Driver`), which returns if
  it is destroyed. Fall into the Abyss (Unity 2022 Mono) destroys the object of
  BepInEx at startup, so the plugin loaded but never connected.
- A game can be tested without a screen: a copy of it in a Wine prefix with
  `HKCU\Software\Wine\Drivers` `Graphics=null`, `real_game_smoke` with the
  options `%command% -batchmode -nographics`, and `unshare -rn` for the port.
- Games in exclusive full screen minimize themselves when they lose the focus.
  `-popupwindow` alone does not prevent that, as games apply their own saved
  mode, so the plugin checks `Screen.fullScreenMode` every second. On quit it
  writes the original mode to Unity's own preference.
- `bridges_src/unity/patcher` works around BepInEx/Il2CppInterop issue 284.
  Il2CppInterop looks for `Class::GetDefaultFieldValue` with short byte
  patterns. In After Inc: Revival the first match is `SortedList.Insert`, and
  the two-argument hook corrupts the list, so the game crashes in its own code
  later. This happens without our plugin. The patcher skips the hook unless
  its target is reachable by direct calls from `il2cpp_field_static_get_value`.
  Only injected enums need that hook. Remove the patcher once the pinned
  BepInEx has a fix.
- The child inherits `UNIVERSALCHEATS_SESSION`, the random path used by
  the shared loopback WebSocket. The plugin retries the connection every
  second. Use direct launch or Steam `--wrap`;
  a running Steam client or external Android container cannot reliably
  inherit this variable. Native Linux folder selection prefers an executable
  `run_bepinex.sh`.
- `Update` applies typed edits and samples values on the Unity thread using
  unscaled time. A separate task handles WebSocket I/O. Snapshots update
  about every 350 ms. Objects are listed on request and once after a scene
  change, never on a timer. Listing and searching wait 2.5 s after a change.
  Both backends read mutable instance fields of scalar types only. IL2CPP uses
  the native field offset, so no wrapper property or game getter runs. Check
  `Slot.Alive` before every access. Classes from `UnityEngine`, `Unity`,
  `TMPro`, `System` and `Il2CppSystem` are listed only by a class filter.
- PlayerPrefs discovery uses the game's Windows registry names or Linux
  `prefs` XML, plus exact-key lookup. Unity getters verify types. A committed
  edit calls `PlayerPrefs.Save()` and persists after disconnect. Field edits
  remain subject to game logic. For advanced edits the plugin restores the initial time scale
  if the game still uses the last trainer setting.
- `src/ui/unity.rs` contains time controls, PlayerPrefs, class/object search,
  and the results of a value search. Only names enter translation. Windows DLL
  locking remains unverified.
- `Memory.cs` knows what a class holds (`Layout`, `Member`) and finds a value again
  (`Slot`): a component or static class, then fields and list positions. Objects are
  held by weak handles. `Scan.cs` has the rules of a scan. Nothing here runs code of
  the game: static fields are only read once the game has set them up itself.
- Verified with Fallen (Unity 6 IL2CPP, Wine) and Graveyard Keeper (Unity 2020 Mono,
  Linux), with its menu, a new game and 164,000 recorded values.
- IL2CPP strips engine methods a game never calls, such as
  `PlayerPrefs.HasKey`, and the restored version can fail. Guard such calls.

## Godot

- `detector.rs` reads the major version from the `GDPC` header of a `.pck`
  beside the executable or embedded in it. Follow the trailer or the PE `pck`
  section; the magic also occurs in every engine binary, and Wwise uses the
  `.pck` extension. `GodotSharp/` or a `data_*` folder with .NET files marks C#.
- `src/bridges/godot.rs` adds an autoload through `override.cfg` beside the
  executable. Official 4.6+ templates refuse `--script`, and it would replace
  the game's main loop. A game can disable overrides in its project settings.
- `provision.rs` handles the files with its manifest. `backups` lists game
  files that were moved aside. An `override.cfg` that the game rewrote is kept
  after removing our entry.
- `bridges_src/godot/universal_cheats_bridge.gd` serves both versions. Lines
  ending in `#3` or `#4` are kept for that version only, so the source is not
  valid GDScript by itself. The token is written into the script; a Steam
  relaunch therefore works. Godot 3 reserves built-in names such as `decimals`.
- The script uses the newline JSON protocol of RGSS and Ren'Py with the Unity
  row and edit schema. Slots hold a node's instance ID and a path of
  properties, keys and indexes, followed again on every use. Row IDs carry the
  path as JSON strings with a type letter, as JSON loses integers and
  StringName. Packed arrays are copies and go back into their parent.
- Walks and snapshots share 2.5 ms per frame. Listings go breadth first with
  limits per variable, searches depth first without. Objects are visited once;
  collections are compared with their ancestors, but not arrays in Godot 3,
  where comparing one that contains itself crashes. Locks run in `_process`
  with the last priority. Reading a property can run its getter.
- GDScript 4 infers `null` from a function whose last `return` is `null` and
  then rejects subscripts on the result.
- `tests/godot/export.sh` exports a test game with an official editor and
  template. Tested with 3.6.3, 4.0.4 and 4.8, Linux and Windows (Wine), and by
  hand with a 4.5.2 C# export.

## The Sims 4

`bridges_src/sims4/universalcheats_bridge.py` is a script mod for the game's
Python 3.7. It speaks the protocol of the other bridges through the file
mailbox and works on the simulation thread, in a wrapper around
`ServerClock.tick_server_clock`, which does not run in the main menu. `Bridge`
knows nothing about the game; `household_fields` lists its values. Test both
without the game: `python3 bridges_src/sims4/test_bridge.py`.

`src/bridges/sims4.rs` puts it in `Mods/UniversalCheats.ts4script`. The game
only looks for `.pyc` files there, so the archive has an empty one, which Python
rejects before it takes the `.py` beside it. No Python 3.7 is needed to build.
The files go to the player's folder (`Documents/Electronic Arts/<The Sims 4>`,
in the Proton prefix on Linux), so `located` gives `provision` a copy of the
`Game` whose root is that folder. `Options.ini` says whether script mods are on.
Steam starts the game through `steam2ea://`, never the executable itself.

The live test (ignored, `UC_SIMS4`) passed on Linux with Proton Experimental and
WickedWhims installed: money, satisfaction points, needs, skill levels, lock,
search and cleanup. Not tested: changing jobs, Process RAM and Windows.

## Genome Engine

`EngineKind::Genome { bridge }`: the bridge serves every 64-bit game of the
engine, and 32-bit ones whose program contains `bCRuntimeProperty` (Risen 2).
Gothic 3 and the 2009 build of Risen have `bridge: false` and use the generic
memory scanner. There is no Attach or Proton-SpeedHack with the bridge;
**Process RAM** in Search by Value works beside it, as for Unreal
(`EngineKind::memory_beside`).

`bridges_src/genome` is its own workspace: a cdylib that takes the place of
`version.dll` and forwards its functions. The app embeds the 64-bit and the
32-bit one from `target/genome/<arch>-pc-windows-*/release`, on Linux too, and
`windows_bits` of the game's program selects one. Build them first:

```sh
for arch in x86_64 i686; do
  cargo build --release --manifest-path bridges_src/genome/Cargo.toml \
    --target $arch-pc-windows-gnu --target-dir target/genome
done
```

`src/bridges/genome.rs` installs it with a manifest, and Wine gets a
`version=n,b` override. An existing `version.dll` is never replaced. Messages use
the file mailbox of the UE4SS mod, in `UniversalCheatsGenome/ipc` beside the
program.

- `host.rs`: one thread exchanges files. Everything that touches the game runs
  on the thread of its window, from a `WH_GETMESSAGE` hook and a posted message.
- `engine.rs` picks the generation from the code, once there is a window: the
  program of Risen 3 is encrypted on disk.
- `runtime.rs`: Risen 2, Risen 3, ELEX and ELEX II describe their classes with
  `bCRuntimeClass` and `bCRuntimeProperty`. `Layout` finds out what differs
  between the 64-bit games, and `abi` has the places for 64 and 32 bits. Values
  go through the virtual getters and setters of the properties.
- The player comes from the function that returns it if `find.rs` finds one
  (ELEX II). Otherwise `Hunt` searches the memory for `gCSkillsPlayer_PS`
  objects on the bridge's own thread. Only owners of class `eCDynamicEntity`
  count, since templates of the hero exist without a game too.
- `LearnPoints` and `AttributePoints` have no property, only an entry in the
  `gESkill` list. They use the virtual functions that the XP property calls.
  The similar functions of the base class are wrong here: they read 0.
- `classic.rs`: Risen since 2023. Its libraries export every function by name;
  properties convert their values from and to text.

The live test `live_values_change_and_return` (ignored) runs a copy of a game
through `launch_and_connect`: values by name, edit, lock, restore and search.
It passed on Linux with DX12 ELEX II, ELEX and Risen 3 (Proton Experimental)
and Risen (GE-Proton). Loading a second save was checked in ELEX II. Not tested:
DX11 ELEX II (only its file) and Windows.

Risen 2 passed as well (Proton Experimental, a new game, 32 bits). It ends at
once with code 173 unless the Steam client starts it, with or without the
bridge, so it needs `--wrap %command%`; `Genome::connect` says so. It also ends
like that with a copied game folder or prefix. A test must use the real ones,
and can bind a copy over `drive_c/users` to protect settings and saves.

Risen starts only in its own folder, and stays black under Proton without the
real `d3dx9_39.dll`, since Wine has no effect compiler.

## Generic / Memory Trainer and WOLF RPG Editor

- The seventh mode, `EngineKind::GenericMemory`, is selected only after
  dedicated detectors fail, for Windows executables or native Linux ELF
  games. Both desktop memory engines use `Scripts::Memory`. Android shows
  a desktop-only message. Launch and attach repeat the anti-cheat scan.
- `generic_memory.rs` shares the scanner, lock loop and OS backends. Generic
  attach requires the selected executable and normal OS permissions. Linux
  launches tag the process tree and check images under the game's directory;
  Wine can hand off to a child. Generic sessions never kill windowless games.
- Each `Search` retains a single numeric type. All runs i32/i64/f32/f64
  and interleaves results. Short and byte scans use two- and one-byte
  strides. Unknown snapshots share a 1 GiB budget. Pausing periodic
  snapshots leaves the lock loop active. A chunk whose start was released since
  it was listed is still read behind the gap (`read_parts`).
- **Paths in memory** (`generic_memory/route.rs`): after `pin`, `find` goes
  backwards from the value to the data of the program file in up to ten levels
  (a `std::map` takes two). Every level reads all writable memory once, which
  takes about 3 to 9 s for 6 GB in total.
  Up to five routes of similar cost are kept. A route checks the class pointer
  of each object it passes. `UObject`s end after `PropertiesSize`, objects of
  shared pointers begin at their counters, and entries of a `TMap` or of the
  `std::map` of Microsoft's compiler are found by key. `TMap` and `UObject` are
  known for 64-bit games only. Maps with text as key are not followed.
  A route with a key near its end beats all others, which may come from an open
  menu and lead to another item later. Otherwise most independent routes win.
- The snapshot reports the state of each pinned address in `routes`.
  `Quick::adopt` then replaces the entry with the action `path` and the text
  `memory:<kind>:<stamp>|<route>|…`. `stamp` is a hash of the first 4 KB of the
  program file, so another version of the game resolves nothing. Locks of such
  paths are never saved: for 40 random objects of DragonSword in two later starts,
  55 of 80 lookups were right, 2 wrong and the rest found nothing.

- `detector.rs::wolf` needs an `.exe` plus `Data.wolf`, `Data/*.wolf`, a
  `Data.pak` starting with `DX`, or unpacked `BasicData/` and `MapData/`.
  `Config.exe` and `Editor.exe` are replaced by the game's executable.
- `src/bridges/wolfrpg.rs` checks for stale copies. `find` picks the process of the
  selected executable with the most writable memory. The engine speaks the
  newline JSON protocol over an in-process stream, so `exchange`, `Freeze`
  and the Unity edit schema are shared. Row IDs are `<hex address> <type>`.
- Scans run in 15 ms slices on the session thread. Locks are read every
  250 ms and written only if they differ. Every write checks that the address
  is in a currently writable region; the map is not read otherwise.
- `wolfrpg/linux.rs` uses `process_vm_readv` and `process_vm_writev`, never
  `PTRACE_ATTACH`. A pidfd tells whether the process has ended, so a reused
  PID is never touched. Only anonymous memory and the game's own image are
  scanned, below 4 GB for 32-bit games.
- With sound playing, some games destroy their window on exit but hang in
  Wine's sound threads, also without the trainer. `Windows` looks for windows
  with the game's `_NET_WM_PID`; after five seconds without one, `run` kills
  the process. `strays` finds copies out of reach before a launch.
- `launcher/linux.rs::in_steam_runtime` puts the runtime named by Proton's
  `toolmanifest.vdf` in front of it. Without it a system that lacks 32-bit
  PulseAudio libraries falls back to ALSA. Both memory modes use this.
  `release_pipes` keeps lingering Wine programs from holding Steam's pipes.
- Yama's default `ptrace_scope=1` allows access to descendants only, and Wine
  detaches the game. `adopt_descendants` sets `PR_SET_CHILD_SUBREAPER` before
  the launch and collects adopted zombies. Games started by the Steam client
  are out of reach; use `--wrap`. `steam::processes` skips zombies.
- `wolfrpg/windows.rs` uses `OpenProcess`, `VirtualQueryEx` and
  `Read`/`WriteProcessMemory` with the same region rules.
- `wolf_labels.rs` reads names from `CDataBase`, `SysDatabase` and
  `DataBase.project` (UTF-8 in version 3, Shift JIS before). Only names on
  screen are translated, through `GameState::names`.
- In 3.739 a database record is a row of plain `i32`: level, level limit, HP,
  maximum HP, SP and so on, in field order without the text fields.

## Pointer scanner and Lua

- `generic_memory/pointer.rs`: the `Target` trait, `PointerPath` (semantics and
  the `ptr1;width;module;stamp;base;offsets` text in the module doc), scan,
  rescan and the versioned `SavedScan` file. It is independent of the engine
  inspectors. `route.rs` stays the automatic search for pinned values.
- A Quick entry `memory:<Kind>:ptr1;…` is followed by the same `Tracked` loop as
  a route (`Way::Pointer`), and is re-resolved before each write.
- `generic_memory/handle.rs`: `run`/`serve` publishes a `Handle` in
  `GameState::memory` and closes it when the session ends. Value scans of
  scripts are `Job`s handled by the session's own `Engine`.
- `Process` caches its image. `Target::width` and `strip` ask for it for every
  pointer; without the cache a scan is hundreds of times slower.
- `script.rs`: `mlua` 0.11 with vendored Lua 5.4 (not LuaJIT). Only
  `set_global_hook`: `set_hook` would replace it and new coroutines would drop
  their hook. The prelude makes `pcall`, `xpcall` and `resume` pass on a stop.
  The saved list is changed by the window (`Quick::script`).
- `ui/tools.rs`: both pages. `Tools::pump` runs every frame.
- Tests: `pointer_tests.rs` has a fake target and a real child process (this
  test binary). `UC_SYNTHETIC_EXE=<Windows test exe>` on Linux runs that child in
  Wine. 32-bit: `cargo test --target i686-pc-windows-gnullvm`.

## Value search

- **RPG Maker MV/MZ:** `RpgmCheatsBridge.js` reads optional `Actor.sp` from
  HBMSkillTree, Unagiootoro SkillTree, NRP_LearnSkillList or actor plugins with
  `skillPoints`/`_skillPoints` and `gainSkillPoints`. Edits use plugin methods.
  NRP party points remain a variable. XP's SP label still refers to `ActorField::Mp`.
- **MV/MZ plugin discovery:** `pluginValues` populates `GameState.store` with
  `Plugin: ` paths for Search by Value and Quick. The bridge keeps its own
  registry and rechecks object identity and writable numeric properties before
  edits. Only Ren'Py needs `Ask::Follow` for missing store paths. Test using
  `node --test tests/rpgm-plugin-values.js` and `bridges::tests::end_to_end`.
- **Unity, Unreal and Ren'Py** (`src/ui/search.rs`, `src/scan.rs`): the bridge keeps the
  candidates, so a next scan only reads those again and never lists objects anew.
  `Session::scan` sends `{"cmd":"scan","step":…,"scope":…,"mode":…,"value":…,
  "tolerance":…,"kind":…,"object":…,"class":…,"field":…,"limit":…}`. `step` is
   `first`, `next`, `back`, `new` or `stop`. The state answers with `scan` (`Report`: engine,
  `run`, generation, time, scope, mode, progress, lost), `matches`, `searching` and
  the rows of group `match` with `previous` and `gone`. Without `scan` in the state
  the bridge is an older one in a patched game, and the UI says so.
- **Back** restores one previous candidate set and its comparison values, even
  after zero matches. Each bridge advertises `can_back` in its snapshot (absent
  means false). Godot and RAM use the `back` action, RPG Maker keeps the previous
  map locally. A fresh search or clear drops history. Back never writes to the game.
- The five bridges (C#, C++, Lua, Python, Rust for Unreal on Android) follow the rules of
  `Goal` and `Names` in `src/scan.rs`. Change them everywhere, and add a line to
  `tests/scan_rules.txt`, which all five run.
  - The baseline is always the last scan, whatever its mode was.
  - `unknown` in a next scan keeps any value, so that only the names decide.
  - Texts are searched if one is entered or their type is chosen. A number finds
    enums only with the type Enum, their names always do.
  - Without a tolerance a number matches as displayed (half a digit), and any
    difference counts as a change. NaN only equals NaN and is never more or less.
  - Scope `object`: an object stays with all recorded values while one matches.
    Only the ones that match are shown.
- A scan replaces the candidates when it is done. `stop` keeps the old ones in a next
  scan and forgets all in a first one. After a change of the scene a first scan
  starts again, and a next one goes on and counts destroyed objects as `lost`.
  Everything ends with the connection, and `run` differs in every session.
- Unreal property scans on desktop and Android retain every match and send
  the first 2,000. Desktop UE4SS marks Widget subclasses and supports
  `skip_widgets` during first and next scans. Unity defaults to 200,000
  records, adjustable up to 500,000.
  Properties of the engine itself and vectors need a name filter.
- **All others** (`src/ui/scan.rs`): `Compare` in `state.rs` lists the kinds of a next
  scan. Every scan moves the baseline here as well.
- Ren'Py adds `reach` to a first scan (`Reach` in `variables.rs`) and `replaced` to
  the report. Its scans have no scope `object`.
- RPG Maker is searched in the trainer, and so are Ren'Py apps with a bridge from
  before `values.py`. `GameState::scan` holds the
  previous value per `LockKey` and survives `replace`.
- Godot, Cocos2d-x and both memory modes search inside the game, as millions of
  candidates do not fit in a snapshot. They send the first 500 results.
  `find` with an empty value starts without a number; `filter` carries the kind
  of comparison in `kind` and a number in `value`; `clear` drops the results.
  Work is sliced to 3 to 4 ms per step.
- Both memory modes copy writable memory for an unknown value (`Block`: bytes and
  one bit per address) and turns to a list once at most 5,000,000 remain.
- The UI sends `view` with the open tab, or `none`. Bridges only sample rows for
  that tab, plus pinned and locked rows.

## Quick tab

- `src/ui/quick.rs` holds the list, its tab, the ★ button and the one value
  editor of all panels. `QuickList` in `config.rs` saves it as
  `quick_lists/<hash>.json`, where the hash covers the engine label and the
  Steam AppID or root folder. Writes are atomic and follow a change after half
  a second. An unreadable file is renamed to `.json.damaged`. `share.rs` exports
  and imports lists with their engine as files in the user's download folder;
  imports only add entries. `share.rs` asks before it replaces a file, and only
  offers the newest one with this title that is a list for the same engine.
  Never open a file dialog of the system above a game: it lands below the
  overlay, and the keyboard grab keeps its keys. Use `browse.rs`. Tests never use
  the real folder: `folder()` returns `None` in them.
- An entry is a `LockKey`, a label, the locked `Edit`, four `Binding`s
  (`lock_binding`, `increase_binding`, `decrease_binding`, `set_binding`),
  `step_amount`, `set_value` (as typed; `with` checks it against the type when it
  is used) and `group`.
  Empty ones are left out of the file, and `lenient` drops only what it cannot
  read. `restore` puts
  the locks into `Held::locks` right after a launch, and `sync` copies
  changes back every frame. Changing the serialized form of `LockKey` or `Edit`
  breaks saved lists.
- Row IDs of Unity, Unreal and Godot change with every start. Pinned values use
  the action `path` with a readable path: `[Object/]Class.field` or
  `PlayerPrefs/key`, `Class.Property` (also `Class.List[0].Field` and
  `Class.Map["Key"]`), and `Node.expression`. ` [n]` selects
  the n-th match. `track` follows a path; its `kind` and `value` can name the
  row it was picked from, so that the exact object is used. `untrack` ends it.
  A bridge looks for missing objects a few seconds after a scene change and
  then at growing intervals. A lock with action `path` follows it by itself.
- While a value is pinned, every tab edits and locks it under its path
  (`Quick::address`), or it could be locked twice.
- `Quick::rows` places the rows itself, as the open drawer (one at a time) has
  another height. A drag starts at the handle, which only senses drags, so it is
  no stop for controller navigation. The payload `Lifted` has the row, the
  number of rows and the last position, since egui forgets the pointer
  outside of the window. A press while a row is lifted means that the system
  took the first touch away. `place` saves at once. There are no buttons to
  move entries in the rows, by request; **Move Up** and **Move Down** are in the menu.
- `src/groups.rs` has the model of the groups. `QuickList::entries` stays one flat
  list in the order on the screen, because hotkeys, scripts and the drawer use
  its indexes. An entry names its `group`, a `Group` its `parent`, and `at` is
  the number of entries before the header. All of it is optional in the file,
  so there is no version to raise: old lists load at the top level, and 0.4.15
  reads every entry and ignores the groups. `mend` runs after loading and
  importing. It moves what has no valid parent to the top, breaks cycles, gives
  repeated IDs a new one, keeps to `DEPTH` and never drops an entry.
- Change the list only through `put`, `sort_groups`, `remove`, `dissolve` and `mend`,
  which keep `at` right. `put` and `sort_groups` return where the entries were before,
  for `drawer` (`Quick::moved`).
- `collapsed` only hides rows. Nothing that locks, follows, sends or saves may ask
  for it. Only `visible` does, for drawing and for the bulk actions, which
  promise to change just what is shown. The lock of a group (`Order::Hold`)
  reaches everything inside.
- `ui/quick/groups.rs` holds the header, the menu (`Order`) and the place where a
  dragged row goes (`Goal`). `menu_button` has an ID of its own, or the menu
  would close when its row moves. `Ui::skip_ahead_auto_ids` stands in for rows
  out of sight, so that the others keep their IDs.
- `ui/quick/hotkeys.rs` holds the drawer and `Quick::act`, which locks,
  counts and sets for hotkeys and for the buttons of the drawer. A step starts at the
  lock if there is one. `Recent` remembers what was sent for 1.5 s, or quick
  presses would all start from the same old snapshot. The first step comes from
  `default_step` and is saved, so that it does not change with the value.
- `Overlay::bind` gets all bindings in every frame. `ValueKeys` reserves the
  keys with a `GlobalHotKeyManager` of its own, but only while a game is
  connected and our window has no focus: in the window, `own_keys` reads them
  from egui, so text fields keep working. Digits and signs reserve the key of
  the number pad as well, because egui does not tell them apart. Pressed keys
  and controller shortcuts reach `Quick::press` through `Overlay::pressed`, also
  in the loop of `wait_for_wrapper`. Overlay and speed shortcuts win.
- `ui/toast.rs` shows the result inside the window, or above the game without taking
  the focus or clicks, together with the pinned values if `watch` is on
  (**Keep Pinned Values Visible**).
  On X11 that is the window of the trainer itself, made small (`above.rs`), elsewhere
  a viewport. Gamescope would show that
  viewport instead of the game, and `wait_for_wrapper` has no window yet. The
  text then goes to stderr, and to the trainer if it is opened within 10 s.
- Try hotkeys and the toast with a window manager: `kwin_wayland --virtual
  --xwayland` in a namespace of its own runs `--wrap` with a copy of
  `tests/mock-game.js`. XTest needs `XwaylandEisNoPrompt=true` in `kwinrc`.
- Both memory modes keep `pin`. An entry without a path in memory loses its address and
  lock at the end of the session (`QuickEntry::unbind`) and gets a new address
  through **Bind…**.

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
- `bridges/renpy/values.py` holds everything about variables. `script()` puts it
  into `renpy.rpy` as one line of text, which `compile` and `FunctionType` turn into
  a namespace of its own: Ren'Py replaces `eval`, `list` and `dict` in its stores. It
  runs in Python 2.7 and 3, so no annotations, f-strings or coding line.
- `bridges/renpy/choices.py` is loaded the same way and draws the choices of an open menu
  in the game (`Panel`, setting `choices`, sent with `view`). `config.overlay_functions`
  calls `draw` at the start of each interaction. Ren'Py clears that layer before it
  saves. It builds the displayables itself: `screen` statements would not work through
  `native::compile`. All of them have explicit positions and sizes, as a game may change
  the default style. A problem turns the panel off and goes to the trainer.
- What the game offers is read from the `items` of the open screen (`ChoiceReturn`), the
  rest from the `Menu` node at `context().current`. No condition is run again: `now` only
  reads its variables. **Select** returns the number of the choice, which is what `Menu`
  waits for, so hidden ones work as well. `Sheet` keeps clicks and the wheel from the game.
- **Commands** (`Ask` in `variables.rs`): `view` (tab `tree`, `scan` or `none`, the open
  paths with their first child, `engine`, `hidden`, `choices`), `find`, `again`, `follow`, `trust`
  and `scan`. `again` is a `scan::Request` and narrows down the results of `find` with the
  code of a next scan (`Values.next`). `Found::searches` is 0 from bridges without it.
  The state answers with `tree`, only if it has changed since the last one, and
  `GameState::replace` keeps it.
- **Paths** are the identity: `money`, `hero.stats["str"]`, `store.gui.size`,
  `persistent.x`, `@screens["shop"]["page"]`, and `[#3]` for a place in a set. Keys are
  written as JSON. `LockKey::Store` holds a path, so old Quick lists stay valid. The
  bridge resolves it again for every read. An edit from a list also needs the holder
  to be the same object as in the last snapshot (`Values.seen`), and a list to have
  the same length. No address or `id()` leaves the game.
- **Never run code of the game.** Containers are read with the methods of `dict`,
  `list` and so on (`dict.items(value)`), attributes from `__dict__` and slots, types
  with `type()`. No `getattr`, `repr`, `len`, `==` or iteration on a value of the game.
  Properties are only listed by name. `Trap` in the tests has a trap in each.
- **Writing** happens on the main thread and goes to where the value is stored, with
  Ren'Py's `mutator` around it, so that rollback knows. Setters of a class do not run.
  The type must stay, and the value is read back. Values of a class are read-only,
  as are tuples, sets, enums, `None` and whole numbers beyond 64 bits. Persistent data
  needs `trust`, also when it is reached by another path. That ends with the connection.
- **Engine or game** (`Values.engine`) is a guess from `renpy.dump.definitions`, the
  names in `defaultstore`, and the module or script file of a class or function.
- **Limits:** 100 children per page, 200 results per page, 1,500 rows and 64 open
  entries per snapshot, 500 scan rows, 500,000 results, 3,000,000 visited values, 60 s
  of work and a depth of 30. Searches work in steps of 4 ms and then sleep, as they
  share the GIL with the game. An object is visited once, under its shortest path.
- `ui/renpy.rs`: Store Variables and Flags read `store`, All Variables draws `tree`,
  and Search by Value uses `search::Panel`. Only names enter the translation pipeline.
  Drafts clear on disconnect; selecting a game clears searches and what is open.
- Tests: `values_test.py` (also for `choices.py`) with a stand-in for Ren'Py, which `cargo test` runs with
  `python3` and which also answers the commands of the trainer. The Python 2 inside
  of Ren'Py SDKs skips every `assert`, so the file refuses to run there. Set
  `Py_OptimizeFlag` to 0 through `ctypes` before it is compiled.

## Platform notes

- Desktop starts maximized. Linux prefers working X11, with Wayland fallback.
  `universal_cheats --wrap %command%` starts hidden for Steam launch options.
  Linux defers window creation until the first toggle. The configured key
  and controller preset toggle the overlay, subject to compositor restrictions.
- **Hiding on Windows** (`cloak.rs`): never make the root window invisible.
  Windows sends no paint for it, so eframe stops calling `update` and polls
  for the frame at full CPU: the overlay shortcut and the end of the game go
  unnoticed (up to v0.4.9). The window is cloaked through DWM instead, and the
  game gets the keyboard back. The overlay takes the keyboard when it opens, so
  the Unity bridge sets `runInBackground` while connected.
- Desktop launches run on a `game-launch` thread; the launch lines and overlay
  changes go to `universalcheats.log` in the config folder.
- **Above a game on X11 and XWayland** (`above.rs`): a game may minimize itself as soon
  as any window takes the focus. Unity does so in borderless mode as well, if the
  developer turned "Visible In Background" off (Fallen, Unity 6). So the window opens
  inside of a frame with `override_redirect` above the active window, is never
  activated, and gets the keys through `XGrabKeyboard` on the connection of winit. A
  click only reaches the game outside of the window. It closes when another window
  becomes active.
  - The window itself must never have `override_redirect`, not even for a message. KWin
    (6.8) then selects `StructureNotify` on it and keeps that for the life of the window,
    so it later hears twice of every unmap. It expects one notice when it minimizes a
    window and takes the second for a withdrawal: up to v0.4.8, a trainer that was
    minimized after a game with the overlay vanished from the taskbar and Alt+Tab.
  - Only a game hides the window. When it ends, the window becomes a normal one again and
    nothing but the user hides or closes it. **Overlay Mode** without a game is a normal
    window on top, so it stays in Alt+Tab.
  - `_NET_ACTIVE_WINDOW` names one placeholder of KWin while any Wayland window is active.
    Keep it: the overlay opens above games of Wine's Wayland driver that way, and gets
    clicks. It cannot tell two such windows apart, so it stays open if the user
    goes from the game to another Wayland window.
  - The trainer takes focus for RPG Maker MV/MZ: an X11 keyboard grab cannot
    redirect keys sent directly to a Wayland game under Proton. Opening with a
    controller also takes focus so the game does not act on the buttons. If the
    game minimizes itself, it comes back and the trainer reopens without focus.
  - A game that is not active or runs in Gamescope gets the normal window. So does
    Windows, where it takes the focus.
  - Check changes with a real game in a hidden `kwin_wayland --virtual --xwayland`:
    In the non-activating mode, `_NET_ACTIVE_WINDOW`, `WM_STATE` and input focus
    must stay the same. For MV/MZ, check that only the trainer receives keys. Then
    minimize and restore the trainer after the game. In that session, also run
    `cargo test --locked --lib above:: -- --ignored`.
- Steam Deck Gaming Mode (`GAMESCOPE` in `lib.rs`): Steam's UI names the app to
  show, and covers the screen when that app has no window. Gamescope shows the
  most recently mapped window with that app's `STEAM_GAME` ID. It ignores
  maximizing, raising and (up to 3.17.0) minimizing, so the trainer unmaps its
  window and opens fullscreen. A game started by the trainer belongs to the
  trainer's shortcut, but Steam's overlay library tags its window with the
  `SteamGameId` we set. `gamescope.rs` corrects that tag, or tags the trainer
  if Steam started the game. The trainer hides once the game has a window.
  Check changes in a real Gamescope (`--backend headless -e`), not only in
  tests. Steam also sets `SteamDeck=1` in Desktop Mode, where KWin runs.
- `gamepad.rs` tracks held buttons per controller and records custom shortcuts
  (`PadCombo::Custom`). `switch2` corrects the names of the Switch 2 Pro Controller:
  the driver in Linux 7.4 has another order of buttons than the mapping in gilrs
  0.11, and SDL fixed its own mapping later. Drop it once gilrs has the new one.
  Steam reads that controller through `usbfs`, which leaves no input device for
  gilrs; `taken` finds that for the message in Settings.
  Below 1400 pixels the UI is compact. `DECK_ZOOM` in
  `ui.rs` must keep every panel inside 1280 pixels (`deck_*` tests).
- Linux supports native, Wine and Proton launches. `UNIVERSALCHEATS_PROTON`
  selects a custom runner. Direct Proton launches use a separate
  `~/.local/share/UniversalCheats/compatdata` directory.
- `fonts.rs` loads system fonts and bundled GNU Unifont. `translator.rs`
  retains the embedded glossary, Marian tokenizer v1.0 to v2.0 conversion,
  normalizer repairs, local model inference and translation cache. Each
  language model needs an initial download from our release.
- Android ARM64 (Android 11+) uses shared storage for writable game files.
- The Android picker has two tabs. `src/ui/native.rs` is **Native Android
  Apps** (default) and `android_ui.rs` is **Windows Games (Wine / Proton)**.
  Keep every runtime, WCP and Windows path control in the second one.
- Native games: `NativeApps.java` lists launchable packages without
  `FLAG_SYSTEM`, holds the signing key in AndroidKeyStore (`patched-apps`) and
  runs PackageInstaller. Rust calls `nativeApps(action, argument)`, which
  answers `ok:` or `error:`. The trainer polls `status` and opens Android's
  dialogs itself because only a visible app may.
- `src/android/apk_inspector.rs` detects engines from ZIP names of the base
  and split APKs. Any anti-cheat or multiplayer marker blocks the whole app;
  `libpairipcore.so` is refused. Unity needs a starter from `STARTERS` (`libmain.so`,
  else `libgame.so`) and a clear IL2CPP or Mono backend. `axml.rs` edits the binary manifest (loopback permissions, cleartext).
- `src/android/apk_patch.rs` appends new entries, a central directory and a v2
  signature. Libraries are stored uncompressed on 16 KB boundaries. Original bytes stay in place, so a saved tail and SHA-256 restore
  the exact original. `jobs.rs` keeps APKs in `<cache>/patched_apks/<package>/`
  and tokens and tails in `<app data>/native/`. It resumes interrupted installs.
  Everything needed to continue or go back must be on disk before uninstalling.
- `bridges/native.rs` adds the bridge per engine: a plugin entry and CSP
  exception for MV/MZ, a generated `.rpyc` for Ren'Py, `override.cfg` for
  Godot and native libraries for Unity and Cocos2d-x. An installed copy cannot change, so its token is fixed and its bridge
  keeps reconnecting. `session::listen` accepts it without touching game files.
- `android/unity_bridge_native/` is the C++ bridge for Unity on Android. Read its
  README before changing it: it lists the traps of IL2CPP and Mono.
  `android/build.sh` builds it for `arm64-v8a` and `armeabi-v7a` and `build.rs`
  embeds it. The patcher moves the starter to `libuniversalcheats_main.so`, puts
  a forwarder in its place that loads the bridge first, and writes the token
  over its placeholder.
- That bridge works inside `UnitySynchronizationContext.ExecuteTasks`, or
  `il2cpp_runtime_invoke` if no frame arrives there (Unity 7 beta). It speaks
  the protocol of the C# plugin with the same row IDs and paths. Keep both in
  step. `speed_available` is false if the game was built without `timeScale`.
- `android/cocos_bridge_native/` is the bridge for Cocos2d-x, whose games are
  compiled. Its README has the protocol, the layout of Chrono Trigger and how to
  check another version of it. It shares the forwarder, connection (`trainer.cpp`)
  and JSON with the Unity one, so build and test both after a change there.
- Any Cocos2d-x game (`EngineKind::Cocos`, `Mode::App`): `memory.cpp` only copies
  memory, after both sides have proved that they know the token. The desktop
  engine in `generic_memory.rs` does everything else, with `remote.rs` as its
  `Access`. Keep it that way: a change in the library needs a new patch, which
  deletes the saves. `clock.c` in the starter changes the time that the game sees.
  `apk_inspector.rs` finds the engine by the functions in a library (`COCOS`), as
  it can have any name.
- Chrono Trigger 2.1.5 is recognized by its build ID, in the patcher and in the
  bridge. `chrono_trigger.cpp` holds all that is known about the game,
  `bridge.cpp` and `cocos.cpp` nothing of it. It sends RPG Maker snapshots (`EngineKind::ChronoTrigger`, tabs of
  `rpgmaker.rs`) with nine stats. Entries with `read_only` get no editor or lock.
  Verified with the real game on a phone. Any other real Cocos2d-x game, and 32-bit
  ones, have not been tried yet.
- Unreal on Android (`EngineKind::Unreal`, `Mode::UnrealApp`): the library or the
  agent in `android/unreal_bridge_native/` only copies memory and runs small jobs
  between two frames. `src/bridges/unreal_android/` finds everything else in the
  running game. There are no offsets per version, so keep looking for a pattern:
  - `memory.rs`: reads in batches, the game's library and its symbols, the hook.
    `Source` is what `mock.rs` replaces.
  - `names.rs`: `FNamePool`, or `TNameEntryArray` before 4.23.
  - `objects.rs`: `GUObjectArray` in its forms (fixed, chunked, 5.9), classes and
    serial numbers. An `Object` is only valid with its serial number.
  - `types.rs`: the layout of `UStruct`, `FProperty` or `UProperty` (before 4.25),
    learned from classes that every game has. `Layout` holds all of it.
  - `values.rs`: walks properties, lists, sets, maps and structs, reads, shows and
    checks edits. `world.rs`: worlds, levels, actors, ranks for the search.
  - `calls.rs`: `ProcessEvent` by symbol, or by its code on ARM64, and which
    functions are safe. `run.rs`: the session with its commands, locks and rows.
  - `mock.rs` is a simulated engine with the layouts of 4.22, 4.27, 5.7 and 5.9.
    Add a layout there if a new version differs. The ignored tests in `tests.rs`
    drive a real game: `explore` shows what was found, `drive` runs commands.
- Unreal games on a phone at a computer: `adb.rs` (transport), `strategy.rs` (which
  way is open and why others are not), `link.rs` (injects, supervises and
  reconnects), `copies.rs` and `signer.rs` (patched copies). The port of the trainer
  reaches the phone through `adb reverse` only during a session.
  - Never uninstall a game from the computer. The user does it on the phone.
  - Never add a second bridge to a patched game.
  - The agent gets the token through standard input, as arguments are public.
  - `am attach-agent` shows the token to nobody but the game and the shell.
  - Verified on a phone with Android 16 without root (4.27 and 5.9, all ways but
    root) and in emulators (4.20 to 5.9, see the README). Games of Unreal ask for
    storage access at the start or quit without it, and Android shows notices above
    old ones. The engine only starts after that, so its list of objects is empty.
  - Emulators need `-nullrhi` in the command line of the game, as rendering crashes.
- Floating Overlay Bubble ("Display over other apps", `SYSTEM_ALERT_WINDOW`):
  `OverlayBubbleService.java` owns two `TYPE_APPLICATION_OVERLAY` windows, the
  56dp bubble and the panel. `src/android/bubble.rs` draws the panel on its own
  thread with its own `egui::Context` and EGL surface, because winit draws
  nothing while the Activity is paused. Both share one `Trainer` in a mutex.
  - The panel stays `FLAG_NOT_FOCUSABLE` and takes the focus only while a text
    field is edited. Many games pause without the focus.
  - It covers 90% x 75% of the screen, or 75% x 90% sideways, at least 340dp wide.
  - The Activity starts the service in `onPause` and hides the bubble in
    `onResume`. The service asks `status()` every second and stops itself
    without a session, permission or `AppSettings.bubble`.
  - `bubble::ready` asks for the permission before a launch. Android 15+ blocks
    it for sideloaded apps until "Allow restricted settings" is chosen, which
    appears only after the gray switch was tapped once.
  - Rows above the scrolling page belong into `Trainer::top`. Otherwise they
    change the IDs below and text fields lose the focus.
  - `TrainerActivity.onDestroy` ends the process after `finish()` has saved and
    disconnected. winit never ends its thread, and `NativeActivity` would wait
    for it forever.
- Windows games on Android:
  `android_proton.rs` and `android_ui.rs` verify, unpack and stage pinned WCPs.
  `android_runtime.rs` discovers official APKs and verifies GitHub digests.
  TrainerActivity checks runtime signing certificates before installation.
  `android/build.sh` packages the Rust library with `TrainerActivity` (runtime
  intents and permissions) and `BridgeService` (notification and wake lock).
  GameNative or Winlator manages the container and runs the game.
  Test app switching, background lifetime and file restoration on a device.
- `assets/logo.svg` is the source of the header logo `logo.png`.
- `assets/icon.svg` is the source for desktop PNG/ICO and Android adaptive
  foreground assets. `lib.rs` sets the eframe icon and `build.rs` embeds the
  Windows resources. See `assets/README.md` for rendering commands.
- `installer.rs` handles per-user desktop installation, the portable preference,
  launcher repair and `--install` (`--desktop` on Windows). `--wrap` skips the
  first-run prompt and startup network check.
- `updater.rs` queries the latest GitHub release on a worker thread. Keep the
  `v` + Cargo semver tag and `universal_cheats-linux-x86_64`,
  `universal_cheats-windows-x86_64.exe`, `universal_cheats-android-arm64.apk`
  names in sync with `.github/workflows/release.yml`. The updater requires
  GitHub asset digests. Run `cargo test --locked --lib updater::tests::github_download -- --ignored`
  to verify a live download without executing it.
- Updates require user confirmation and an idle trainer. Desktop replacements
  roll back on spawn failure. Android checks the package and signer and shares
  APKs from `cache/updates/` and `cache/runtimes/` and selected WCPs from
  `Download/` via AndroidX FileProvider. Keep JNI entry points in
  `android/r8.pro`. Release CI requires a persistent `ANDROID_KEYSTORE_BASE64`
  and `ANDROID_KEYSTORE_PASSWORD`; changing keys breaks in-place updates.

## Verification

```sh
dotnet build bridges_src/unity -c Release
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
# Optional Unreal round trips (Linux, Lua 5.4):
cargo test --locked unreal_mock -- --ignored --test-threads=1
cargo test --locked unreal_scans -- --ignored
# Optional official archive and UE4SS loading tests (network, Wine, MinGW):
cargo test --locked official_ -- --ignored --test-threads=1
# Optional JavaScript mock game (Node.js 22+ on Linux):
cargo test --locked bridges::tests::end_to_end -- --ignored
# Optional live Ren'Py tests (Linux display, verified with SDK 6.99.14.3, 7.3.5, 7.8.7
# and 8.3.7):
RENPY_SDK=/path/to/renpy-sdk cargo test --locked --lib renpy_ -- --ignored --test-threads=1
# Optional check of patched APKs with Google's apksigner:
APKSIGNER=/path/to/apksigner UNIVERSALCHEATS_APK=/path/to/game.apk cargo test --locked --lib official_tool -- --ignored
# Native Unity bridge with mock IL2CPP and Mono, 64 and 32 bits (about 5 minutes):
tests/unity_native/run.sh
# Native Cocos2d-x bridge with stand-ins for Chrono Trigger and any other game
# (a minute), the same on a connected phone, with the real library of Chrono
# Trigger if given, and as an app that is patched, installed and removed again.
# An installed game is not touched:
tests/cocos_native/run.sh
tests/cocos_native/run.sh device [/path/to/libchrono.so]
tests/cocos_native/run.sh app
# Real Unreal game on a connected phone or emulator. `list` only looks, `drive`
# starts the game and runs the commands in DO (see `tests.rs`):
UNREAL_DEVICE=SERIAL cargo test --locked --lib unreal_android::tests::list -- --ignored --nocapture
UNREAL_DEVICE=SERIAL UNREAL_PACKAGE=com.example.game DO="wait 3;view world;world;status" \
  cargo test --locked --lib unreal_android::tests::drive -- --ignored --nocapture
CHRONO_APKS=/path/to/folder cargo test --locked --lib chrono_trigger_starts -- --ignored
# Optional real Unity APK on a connected device or emulator. Patches, installs and
# drives a copy, then removes it. The game must not be installed:
UNIVERSALCHEATS_APK=/path/to/unity.apk cargo test --locked --lib patched_unity_app -- --ignored --nocapture
# Android code (needs the NDK environment of android/build.sh):
cargo clippy --locked --target aarch64-linux-android --lib -- -D warnings
# Optional Unity protocol and lifecycle test (Linux, .NET SDK 8, mock engine):
dotnet build tests/unity
cargo test --locked unity_mock_round_trip -- --ignored
cargo test --locked unity_scans -- --ignored
# Optional Godot round trip (Linux display, exported by tests/godot/export.sh):
UNIVERSALCHEATS_GODOT=/path/to/Test.x86_64 cargo test --locked godot_round_trip -- --ignored
# Optional WOLF RPG Editor game (Linux display, Wine or Proton; use a copy):
UNIVERSALCHEATS_WOLF=/path/to/Game.exe cargo test --locked real_wolf_game -- --ignored
# Synthetic Windows games: one with an editable score, one Unreal game with a
# Heroic runner and prefix, searched beside its bridge (Linux, Wine and MinGW):
cargo test --locked wine_memory -- --ignored --test-threads=1
# Lists the installed games of Heroic, without changing or starting anything:
cargo test --locked real_library -- --ignored --nocapture
# Optional real Unity or Unreal game (use a copy; it is closed by force):
UNIVERSALCHEATS_GAME=/path/to/game.exe cargo test --locked real_game_smoke -- --ignored --nocapture
# Scans in such a copy. Without UNIVERSALCHEATS_PROTON a Windows game runs in Wine
# with the default prefix. With it, set STEAM_COMPAT_DATA_PATH to a copied one:
UNIVERSALCHEATS_GAME=/path/to/game.exe UNIVERSALCHEATS_PROTON=/path/to/proton \
  UNIVERSALCHEATS_SCANS="first exact 100; set gold 85; next decreased_by 15; new" \
  cargo test --locked scans_in_a_real_game -- --ignored --nocapture
# Optional RGSS bridge test (any Ruby from 1.8, once per version 1, 2 and 3):
ruby tests/mock-rgss.rb 3
```

Run the suites one at a time. They share port 18492 and
require an idle bridge. Tests use temporary game directories, manifests, mock games and RGSS
archives. Cross-compilation checks do not cover runtime behavior on Windows,
Steam Deck or Android. Keep actual game and save backups before live testing.
