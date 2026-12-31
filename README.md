> [!WARNING]
> WARNING: For single-player offline games ONLY. Never use UniversalCheats on multiplayer, online, or anti-cheat protected games (VAC, EAC, BattlEye, etc.)—injecting runtime bridges or DLL proxies can trigger permanent account bans.

# UniversalCheats

<img src="assets/logo.png" alt="UniversalCheats" height="96">

Live trainer and overlay for offline games on Linux, Steam Deck and Windows, with experimental Android support. Works with RPG Maker, Ren'Py, Unity, Unreal (also Android games), Godot and WOLF RPG Editor, and searches the memory of other games on desktop and of Cocos2d-x games on Android. Includes live search, value locks, a saved list of favorite values per game, CJK fonts and optional English translation.

**Contents:** [Quick Start](#quick-start) · [Opening the overlay](#opening-the-overlay) · [Install and update](#install-and-update) · [Engine support](#engine-support) · [Steam, Epic Games and Heroic](#steam-epic-games-and-heroic) · [Search by Value](#search-by-value) · [★ Quick tab](#-quick-tab) · [Speed Hack](#speed-hack) · [Android](#android-arm64-android-11)

## Quick Start

### Step 1: Install

Download the file for your platform from [GitHub Releases](https://github.com/Gakomi/UniversalCheats/releases/latest).

| Platform | File | First start |
| --- | --- | --- |
| Linux / Steam Deck | `universal_cheats-linux-x86_64` | In Desktop Mode, make it executable (`chmod +x universal_cheats-linux-x86_64`), open it and choose **Install UniversalCheats to System** |
| Windows | `universal_cheats-windows-x86_64.exe` | Open it and choose **Install UniversalCheats to System**, or **Keep portable** |
| Android (ARM64, 11+) | `universal_cheats-android-arm64.apk` | Open it and allow **Install unknown apps** if asked |

**Updates:** UniversalCheats looks for a new version at every start. Choose **Update Now** in the banner. It downloads the file, checks it and restarts. Android shows its own install dialog. More in [Install and update](#install-and-update).

### Step 2: Select a game

Back up your saves first. Then use one of these:

- **Installed Games:** Games from **Steam**, **Epic Games** (Windows) and **Heroic** (Linux and Steam Deck) appear by themselves. A badge shows the launcher, and each entry shows the engine. Click one to select it. The search field above the list finds games by name or engine, such as `love`, `renpy` or `unity`.
- **Recent Games:** Click a card to launch one of your last 8 games again, with the same settings.
- **Select Game** or **Select Folder:** For any other game, choose its program (`.exe` or Linux executable) or its folder. Both buttons are at the bottom, below the list.
- **Android:** Choose an installed app, or **Select .apk File…**. Windows games for GameNative or Winlator have their own tab.

Choose **Launch & Connect**. If the game needs a mod loader (Unity and Unreal), it is installed for this session and removed afterwards. The trainer hides once the game has connected.

**Starting the game from its launcher instead.** Some games need this, for example for their store login:

| Launcher | What to do |
| --- | --- |
| Steam | Choose **Copy Steam launch option** and paste it into the game's **Properties → Launch Options**. It reads `"/path/to/universal_cheats" --wrap %command%` |
| Heroic | Choose **Copy Heroic wrapper**. In Heroic, open the game's **Settings → Advanced → Wrapper command**. Paste the path into **Wrapper**, and enter `--wrap` under **Arguments**. Heroic adds the game's command itself, so `%command%` is not needed. `--wrap %command%` works too |
| Epic Games (Windows) | Turn on **Launch via Epic Games** and choose **Launch & Connect** |

### Step 3: Find, edit and lock a value

**Look at the engine's own tabs first.** They list values with their names:

| Engine | Tabs |
| --- | --- |
| RPG Maker | Party & Gold, Items, Switches, Variables |
| Ren'Py | Store Variables, Flags, All Variables |
| Unity | PlayerPrefs, Class & Object Inspector |
| Unreal | Globals, Object & Property Inspector |
| Godot | Autoloads & Globals, Node & Property Inspector |
| Chrono Trigger (Android) | Party & Gold, Items, Story |

**If it is not there, open Search by Value.** This example looks for your gold:

1. The game shows 720 gold. Enter `720` and choose **First Scan**. If the game shows no number, as with a health bar, choose **Unknown Initial Value** instead.
2. Return to the game and spend or earn some gold.
3. Choose a **Next Scan**: **Exact Value** with the new number, or **Increased** or **Decreased** if you only know the direction. In Unity and Unreal games, pick it from the list and press **Next Scan**.
4. Repeat steps 2 and 3 until few results are left.
5. Type a new number beside the result and press Enter or **Set**.

If a **Next Scan** drops the value you wanted, press **Back** to undo that scan, even if no results remain. You can then try a different comparison against the same earlier values. Back keeps one step and leaves the game unchanged. Starting a new search or clearing the results discards that step.

In **Unreal** games, choose what to search next to **First Scan**. Start with **Unreal Properties (Named)**. If your value is not found there, use **Process RAM (Deep Scan)**. See [Two ways to search an Unreal game](#two-ways-to-search-an-unreal-game).

**Keep the value:**

- **🔒** holds it, so the game cannot change it. **🔓 Unlock All** in the top bar releases every lock.
- **☆** pins it to the **★ Quick** tab, where you can give it a name. The tab is saved for each game.

**Speed Hack:** Use the slider in the engine's first tab for `0.25×` to `10×`. **1×** is the normal speed. For WOLF and generic games it needs a [special Proton build](#speed-hack).

## Opening the overlay

### Linux and Windows

- Press **`PageUp`** to show or hide the overlay. It hides when you let go of the key. To use **`Home`** or another key, open **Settings → Keyboard toggle**.
- **`Esc`** always closes the overlay as well, whichever key you chose, and the game does not notice. It never opens it; your toggle key does that. While you record a hotkey, drag a value or have a menu open, the first `Esc` only cancels that.
- On Linux the overlay opens above the game without taking the focus from it, also above a full screen game. The game stays visible and active, but gets no keys while the overlay is open. Clicks beside the overlay still reach the game.
- **Keep Pinned Values Visible** shows the values of the [★ Quick tab](#-quick-tab) in a corner while the overlay is closed. The game keeps the keyboard and the mouse.
- The **Opacity** slider in the top bar lets you see the game behind the overlay.
- **Overlay Mode** keeps the window above the game.
- On Windows the overlay takes the keyboard, and hiding it gives it back to the game. Unity games are kept running meanwhile, so values stay live.
- On Windows a **Direct3D 9** game in exclusive full screen gets the overlay drawn inside the game, so it stays in full screen. The game gets no keyboard, mouse or controller input while it is open. This loads a small library into the game once it is connected; restart the game to remove it. Other games in exclusive full screen (Direct3D 10/11/12, OpenGL, Vulkan) may still minimize: run those borderless or windowed. Pinned values and messages are not drawn inside the game.
- If the Windows overlay does not appear, look at `%APPDATA%\UniversalCheats\universalcheats.log`. It records the launch, the shortcut and each time the overlay opens or closes.
- The game still loses the focus on Windows, in games that use Wayland directly, and on Linux if you open the overlay with a controller, because the game would react to the buttons as well. A game that minimizes itself then is brought back on Linux.

### Steam Deck (Gaming Mode)

- Hold **`View (Select) + A`**, or **`L1 + R1 + View`**.
- To use other buttons, such as `L4 + R4`, open **Settings → Press Controller Button(s) to Bind…**, let go of all buttons, then hold the new ones for 2.5 seconds. The rear buttons L4, L5, R4 and R5 only work if your Steam Input layout gives them a function.
- **Tip:** In the controller settings of UniversalCheats, choose the layout **Gamepad with Mouse Trackpad**. The right trackpad then moves the pointer, while the buttons keep working.

To add UniversalCheats to Gaming Mode, see [Adding UniversalCheats as a Non-Steam Game](#adding-universalcheats-as-a-non-steam-game).

### Android

- Tap the **floating bubble** above the game. It needs the permission **Display over other apps**, which the trainer asks for once.
- Without the bubble, pull down the notifications and tap **Open Cheats Overlay**. That notification stays there while a game is connected.

## Install and update

Download your platform's file from [GitHub Releases](https://github.com/Gakomi/UniversalCheats/releases/latest). On Linux, run `chmod +x universal_cheats-linux-x86_64` before opening it. On first desktop launch choose **Install UniversalCheats to System** or **Keep portable**. Installation only affects your account. Open the installed copy from your application menu for future sessions.

- **Linux / Steam Deck:** `./universal_cheats-linux-x86_64 --install` copies the executable to `~/.local/bin/universal_cheats` and installs the launcher and icon under `~/.local/share/`.
- **Windows:** `universal_cheats-windows-x86_64.exe --install` installs to `%LOCALAPPDATA%\Programs\UniversalCheats` and adds a Start Menu shortcut and an entry under **Settings → Apps → Installed apps**. Add `--desktop` or select **Create Desktop shortcut** for a desktop link. Uninstalling there (or with `--uninstall`) removes the program, its shortcuts and the entry, and keeps your settings and saved values. A portable copy has none of these, so Start cannot find it. If typing in Start finds no apps at all, check that the **Windows Search** service is running; the app is still listed under **All apps**.
- **Repair:** **Settings → Reinstall / Repair Desktop Shortcut** copies the running version to the install location if needed and recreates the shortcuts. On Windows check **Create Desktop shortcut** to repair that link.
- **Android:** install `universal_cheats-android-arm64.apk`. See [Android setup](#android-arm64-android-11) for permissions and runtime requirements.

On startup the app follows GitHub's latest release redirect in the background. `--wrap` skips both the startup check and installation prompt. Disconnect any game, then select **Update Now** in the banner. **Later** dismisses the prompt until the next launch or **Settings → Check for Updates**. The app checks the download's size, file header and GitHub SHA-256 digest.

Desktop updates replace the running copy in its current directory and relaunch it. That directory must be writable. Android opens the system installer; allow **Install unknown apps** for UniversalCheats if asked and confirm installation. A matching signing key keeps app data and downloaded runners intact. **Do not uninstall to resolve a signature error** without backing up your data: uninstalling removes private files.

## Engine support

| Engine | Compatibility |
| --- | --- |
| RPG Maker | XP/VX/VX Ace with accessible RGSS scripts; MV/MZ with unpacked JavaScript |
| Ren'Py | Every variable of the running game, also in named stores, objects, lists and persistent data. Ren'Py 6.99.14 to 8.5 tested |
| Unity | Experimental Mono and IL2CPP inspector. On desktop, BepInEx is installed temporarily if missing. Android apps get a native bridge |
| Unreal Engine 4/5 | Experimental Win64 shipping builds; UE4SS is installed temporarily if missing. Android games get a native bridge, on the phone or [from a computer](#unreal-games-on-a-phone-from-a-computer) |
| Godot (3.x / 4.x) | GDScript and C# games on desktop; no loader needed |
| WOLF RPG Editor | Value search, edit and lock in the running game on desktop, packed or unpacked; no files are added |
| Genome Engine | Risen 1 to 3, ELEX and ELEX II (experimental): your character's values by name, with search, edit and lock. Gothic 3: memory search |
| The Sims 4 | Experimental, base game and packs: Simoleons, needs, skills, jobs and satisfaction points by name, with search, edit and lock |
| Generic / Memory Trainer | Unknown or custom offline Windows games and native Linux ELF games on desktop |
| Cocos2d-x | Android only, experimental: value search, edit, lock and speed in games made with Cocos2d-x or Cocos Creator. Chrono Trigger 2.1.5 shows its values by name. See [Native Android Apps](#native-android-apps) |

Select the game folder or executable, or choose a game under **Installed Games**. Back up your game and saves first. After an interrupted RPG Maker session, close the game before using **Restore Clean Backup**.

UniversalCheats checks the game directory for anti-cheat markers including EasyAntiCheat, BattlEye, ACE and Vanguard. A match or unreadable directory blocks bridge installation. The scan cannot certify offline play or detect every protection system. It skips linked subdirectories and cannot see system-wide services. If unsure, do not launch.

## Steam, Epic Games and Heroic

**Installed Games** on the home screen lists what these launchers have installed. UniversalCheats only reads their files. Every game gets the same engine detection and anti-cheat check as one you select yourself; games with a known anti-cheat are marked and cannot be launched.

| Badge | Found on | Read from |
| --- | --- | --- |
| **Steam** | Linux, Windows | `libraryfolders.vdf` and `appmanifest_*.acf` |
| **Epic Games** | Windows | The launcher's manifests in `%PROGRAMDATA%\Epic\EpicGamesLauncher\Data\Manifests`, its installation list and its library folder |
| **Heroic** | Linux, Steam Deck | `~/.config/heroic`, or `~/.var/app/com.heroicgameslauncher.hgl/config/heroic` for the Flatpak: games from Epic, GOG and Amazon, and games you added |

If several launchers know the same folder, the game is listed once.

**Search by name or engine** shows only the games that match. With several words, each has to match: `rpg maker roots` finds an RPG Maker game with "roots" in its name. Capital letters and signs do not matter, so `renpy` finds Ren'Py.

**Epic Games on Windows:** **Launch & Connect** starts the game's program directly. Many games start this way, but one that needs its Epic login may close at once or open the launcher. Then turn on **Launch via Epic Games**, which starts it through the Epic Games Launcher.

**Heroic:** **Launch & Connect** uses the Wine or Proton version, the prefix (`WINEPREFIX`), the environment variables and the game arguments that you set in Heroic for that game, so your saves are the same. You can change the runner and launch options before you launch. If the game needs its store login, start it from Heroic with the wrapper from [Step 2](#step-2-select-a-game).

The Flatpak version of Heroic cannot see UniversalCheats by itself. Choose **Copy Flatpak permission** below the wrapper, run the command in a terminal once and restart Heroic. This has not been tested with the Flatpak yet.

## Recent Games

The home screen shows the last 8 games you launched, each with its engine, title and preferred speed. **Click a card to launch the game and connect**, with the runner and launch options used last time.

- The speed you choose in the speed bar is remembered for that game and set again when it connects. The speed shortcut does not change it.
- **…** on a card changes the title, selects the game without launching it, or removes it from the list.

The list is saved in `~/.config/UniversalCheats/recent_games.json` (`%APPDATA%\UniversalCheats\recent_games.json` on Windows).

## Connection status

The label beside the logo shows how the connection is doing. Point at it to see when the last update arrived.

| Color | Meaning |
| --- | --- |
| Green | Connected, values arrive |
| Amber | Connected, but the game is loading, paused or minimized. It applies changes once it continues |
| Blue | Waiting for the game |
| Violet | Connected, live refresh is turned off |

If a game reconnects, for example after a scene reload or restart of its bridge, locks and the chosen speed are sent again by themselves.

## Speed Hack

Once connected, use the **0.25×–10×** slider or **1×**, **1.5×**, **2×**, **3×**, **5×**, **10×** buttons at the top of the engine’s first tab. Choose **1×** to return control to the game. Speed resets on disconnect.

On desktop, **Settings → Speed Toggle (1× ↔ Fast Speed)** lets you choose a keyboard key, controller combination, or both. The shortcuts start disabled. The fast target defaults to **3×**. Tap the shortcut while playing to switch speeds with the overlay closed. Choose a different binding from the overlay toggle. If global keys are unavailable (for example on native Wayland), use the controller option.

- **RPG Maker → Party & Gold:** MV/MZ advance game logic independently of rendering and WebAudio. XP/VX/VX Ace adjust the original frame rate and balance logic updates against rendered frames. No special Proton build is needed.
- **Ren'Py → Store Variables:** Changes dialogue, skip and auto-forward timing, pauses, transitions and animations. Instant text stays instant. The bridge restores the original preferences.
- **Unity, Unreal and Godot → Speed & TimeScale:** The bridge keeps applying the speed, including after scene changes. This can interfere with games that pause by setting their time scale to zero. Real-time effects and audio can run at their usual speed. **Advanced** retains the older one-time scale and lock controls.
- **Cocos2d-x (Android):** The time that the engine measures between two frames changes. Music and downloads keep their speed.
- **Generic / Memory Trainer and WOLF RPG Editor:** On Linux, select [Proton-SpeedHack](https://github.com/LtSquigs/Proton-SpeedHack) (8.0-5 signal interface) for a direct launch, or wrap its Proton command. UniversalCheats configures the runner automatically. Speed control requires that helper and is unavailable for attach, Windows, native Linux and stock Proton. The helper accepts tenths (0.25× rounds to 0.3×). Avoid using the runner's own shortcut during the session.

Start with a small increase. High speeds can skip visual details, make input harder to time or cause physics issues. Custom engine scripts may change the result.

## Automatic loader setup (Unity and Unreal)

Unity and Unreal games need a mod loader: BepInEx or UE4SS. If the game already has one, UniversalCheats uses it and only adds and removes its own plugin or mod. If not, the game panel shows **Will auto-provision temporary BepInEx** or **UE4SS**, and **Launch & Connect** does the rest:

1. Takes the loader from the app itself and checks its SHA-256. Desktop versions contain unchanged copies of the official releases, so nothing is downloaded. On Android, it is downloaded once from [our own release](https://github.com/Gakomi/UniversalCheats/releases/tag/files-1).

   | Game | Loader | Size |
   | --- | --- | --- |
   | Unity Mono, x64 or x86 | BepInEx 5.4.23.6 | 0.6 MB |
   | Unity IL2CPP, x64 or x86 (native Linux: x64 only) | BepInEx 6.0.0-be.794 | about 40 MB |
   | Unreal Win64 | UE4SS 4.0.0 | 9 MB |

2. Writes `.universalcheats-unity-manifest.json` or `.universalcheats-unreal-manifest.json` in the game root, listing every file it will add, then extracts the loader. It never overwrites a file. If a file such as `winhttp.dll` or `dwmapi.dll` already exists, the launch stops with a message.
3. On Linux, adds `winhttp=n,b` (Unity) or `dwmapi=n,b` (Unreal; `xinput1_3=n,b` for older UE4SS installations) to `WINEDLLOVERRIDES` for Wine and Proton. Your other overrides are kept. Native Linux Unity games start through BepInEx's `run_bepinex.sh`.
4. Removes the loader when the game exits, meaning all of its processes, not just the launcher that started it. After **Disconnect** the loader stays until the game closes, because the running game still uses it. Loader logs, caches and settings created in a temporary installation are removed too. Files you add, and installed files that changed, are kept.

If the trainer or computer stops first, close the game and launch it again, or choose **Restore Clean Backup**. Both use the manifest to clean up.

To start the game from its own Steam entry, choose **Copy Steam launch option** and paste it into the game's **Properties → Launch Options**. It reads `"/absolute/path/to/universal_cheats" --wrap %command%`. The loader and DLL override are then set up as above. For Heroic, use its [wrapper](#step-2-select-a-game). **Launch via Steam for Achievements** is not available for Unity and Unreal because the Steam client cannot pass on the private session token.

The first IL2CPP launch can take several minutes and needs internet access while BepInEx generates its wrappers: BepInEx itself gets a small file for the game's Unity version. They are kept in `~/.config/UniversalCheats/runtimes/interop-cache/` (often over 100 MB per game) and reused until the game is updated. You can delete that folder at any time. UE4SS needs the Microsoft Visual C++ runtime, which most Unreal games already install.

### Steam games started directly

Start Steam first; offline mode is fine. **Launch & Connect** then uses the game's own AppID and, on Linux, its own prefix (`steamapps/compatdata/<appid>`), so your saves and settings are the same as when Steam starts the game. With the **Auto** runner it also uses the Proton version Steam last used for that game. A runner you select, or `STEAM_COMPAT_DATA_PATH` in the launch options, takes priority. Back up your saves before editing values.

Earlier versions started these games in a separate prefix. Progress from such a session is in `~/.local/share/UniversalCheats/compatdata`.

## Unreal Engine 4/5 (desktop)

Select the game root or `Project/Binaries/Win64/Project-Win64-Shipping.exe`. Select the specific shipping executable if several exist. An existing UE4SS is used if `UE4SS.dll` and `Mods/` are beside that executable or under `ue4ss/`. LuaSocket is not needed: the mod and trainer exchange small files in the mod's `ipc` folder. If the trainer stays at **Waiting for game**, check `UE4SS.log`; UE4SS may not support that game.

- **Speed & TimeScale** controls `WorldSettings.TimeDilation`. Advanced one-time edits support 0.05× to 10×.
- **Globals** lists the game instance, game mode, game state, player state, player controller, controlled pawn and the game's own subsystems, then the managers and components these objects refer to. It is read again every few seconds and after a level change. **Object & Property Inspector** scans all player controllers, player states and pawns. Enter a short class name and choose **Find class** to add another class. Network and input settings that every actor has are left out. Scans are limited to 128 objects and 4,096 values.
- **Lists, maps, sets and structs:** Integer, float and boolean values can be edited and locked, also inside arrays, maps, sets and structs. Names show the place, such as `CurrencyArray[0].Amount`, `CurrencyMap["Gold"]` or `UnlockedItems{2}`. In these two tabs, the first 256 entries of an array and 1,024 of a map or set are read, up to 4,096 entries per object. A lock on an array entry stays at its position, even if the game sorts the array. If the entry disappears, the lock waits. Lists and structs that belong to the engine itself are skipped.
- **Search by Value** goes through every object of the game and reads long arrays, maps and sets completely. See below and [Unity and Unreal](#unity-and-unreal).
- **☆** pins a property to the [★ Quick tab](#-quick-tab). Disconnecting leaves property edits in place; games may save those changes.

### Two ways to search an Unreal game

Choose the **Mode** next to **First Scan**:

| | **Unreal Properties (Named)** | **Process RAM (Deep Scan)** |
| --- | --- | --- |
| Searches | All objects of the game: actors, components, subsystems, open menus, HUD and shop widgets, save games, data assets and the game's own plain objects, with their arrays, maps, sets and nested structs | The whole writable memory of the game |
| Finds | Values that the game has registered with Unreal | Also money or items in private C++ data |
| Results | Names, such as `BP_Shop_C.Prices[3].Gold` | Addresses without a name |
| After a restart | Pinned values and locks return by themselves | Pinned values return by themselves if a [lasting path](#lasting-paths) was found. Otherwise scan again and choose **Bind…** |
| Needs | The bridge (UE4SS) | A game started with **Launch & Connect** or `--wrap`. Works even if the bridge does not connect |

- A property scan starts with the player's objects and what they refer to, then goes through the other objects. **All matches are kept.** The list shows the first 2,000. **Next Scan** checks the entire recorded set, including matches outside the visible list. Broad searches, especially **Unknown Initial Value**, can use substantial memory. Enter a property name or type to narrow a large scan.
- If a property scan finds nothing, the game has probably not registered the value with Unreal. No property scan can reach it then. Process RAM can. The address changes with every start and sometimes while you play, but a pinned value is usually found again by its [lasting path](#lasting-paths).
- Process RAM works like the [Generic / Memory Trainer](#generic--memory-trainer-desktop) and starts with the type **All (i32 + i64 + f32 + f64)**. Prefer an exact number: **Unknown Initial Value** can record 1 GB at most, which large games exceed. Then choose a single type such as **i32**.
- Both searches keep their own results, and you can switch between them at any time. Locks of both stay active.
- A wrong address can crash the game, so narrow the results down to a few before you edit.
- Some games store values encrypted or on a server. Neither search can find those.
- **[Widget]** marks menu and HUD objects. Values there can be display copies that reset when you reopen the menu. Choose **Exclude widgets** before **First Scan** or **Next Scan** to leave them out. For a character level, try `Level` in **Property** with the menu closed. If the level is missing, try scanning for EXP before and after a battle, or switch to **Process RAM (Deep Scan)**. Back up your save before editing.

The temporary mod is `Mods/UniversalCheatsUEBridge/`. A temporary UE4SS is installed without its bundled mods, with its console, hot reload and unneeded hooks off. It has been tested with three Unreal Engine 5 games under Proton: one with 5.8, up to its opening screens, one with 5.6, in its main level without graphics, and one with 5.3, in its open world. Other games may differ.

## Unity (desktop)

Select an offline game. An existing **BepInEx 5 (Mono)** or **BepInEx 6 (IL2CPP)** is used as it is. An incomplete `BepInEx/` folder must be completed or removed first. Unknown backends are detection-only.

- **Speed & TimeScale** controls `Time.timeScale`. Advanced one-time edits also allow 0× (pause).
- **PlayerPrefs:** Scan saved keys or look up an exact key. **Set saves edits to disk immediately.** Back up preferences first.
- **Class & Object Inspector:** Search active components by class, object, field or value. Large games show the first 4,096 fields; use **Find in game** with part of a class or object name to list others. Engine and interface classes appear only this way. The list is updated when you press **Rescan** and a few seconds after a scene change. The inspector supports mutable integer, float, boolean and string fields.
- **Search by Value:** Find a value in any active component, also in its arrays, lists and nested objects, or in a static field. See [Unity and Unreal](#unity-and-unreal).
- **☆** pins a field or preference to the [★ Quick tab](#-quick-tab).

The temporary plugin is `BepInEx/plugins/UniversalCheatsUnityBridge.dll`. IL2CPP games also get `BepInEx/patchers/UniversalCheatsUnityPatcher.dll`, which turns off a faulty BepInEx hook that crashes some Unity 6 games. During a session the BepInEx console window is turned off in `BepInEx/config/BepInEx.cfg`; your own file is put back afterwards. The plugin keeps trying to connect while the game loads. It has been tested with a mock Mono runtime, one Unity 6 IL2CPP game under Proton and Wine, and one Unity 2020 Mono game for Linux. Other games may differ.

In exclusive full screen a game minimizes itself when it loses the focus. The trainer therefore starts Unity games with `-popupwindow` (Windows games also with `-window-mode borderless`), and the plugin switches exclusive full screen to a borderless window of the same size. The mode saved by Unity is put back when the game closes normally. To choose yourself, put `-popupwindow` or `-window-mode` with your value in the launch options; the plugin still replaces exclusive full screen.

## Godot 3 and 4 (desktop)

Select the game's executable (`.exe`, `.x86_64`) or its folder. Games are recognized by a Godot resource pack, either `<Game>.pck` beside the executable or inside it. The badge shows the major version and whether the game uses C#.

- **Speed & TimeScale** controls `Engine.time_scale`. Advanced one-time edits support 0.05× to 10×.
- **Autoloads & Globals** lists the variables of the game's autoloads, the singletons where many games keep money and progress. It updates every few seconds.
- **Node & Property Inspector** lists the script variables of all nodes, the current scene first. **Rescan** updates the list.
- **Search by Value** finds a number in any node. See [Search by Value](#search-by-value).
- **☆** pins a value to the [★ Quick tab](#-quick-tab).

Whole numbers, decimals, flags and text can be edited and locked, also inside dictionaries, arrays, resources and other script objects, up to four levels deep. Names look as in the game's scripts: `PlayerData.stats.vit`, `Global.flags["affection"]` or `Party.members[0].hp`. Both lists show up to 4,096 values and 512 per variable. Enter part of a script, node or value name and choose **Find in game** to see the rest.

Some games draw a number again only when they change it themselves, so the screen may show the old number for a while after an edit. Values in lists are found by position: if the game sorts a list, a lock stays at the position. In C# games, public and private fields and properties of nodes work the same way, but only Godot's own collection types are listed; static fields and classes unknown to Godot are out of reach.

**Launch & Connect** adds `universal_cheats_bridge.gd` and an `override.cfg` that loads it, both beside the executable. An existing `override.cfg` is kept as `override.cfg.universalcheats-backup` and put back. If the game saves its own settings to `override.cfg` meanwhile, those are kept without our entry. Everything is removed on **Disconnect** or when the game exits. After a crash, launch again or choose **Restore Clean Backup**. **Launch via Steam for Achievements** works too.

If the trainer stays at **Waiting for game**, the game may have turned off `override.cfg` or use a modified engine. Those games are not supported. On Linux, Windows games need the usual `Z:` drive in their Wine prefix.

## Genome Engine (desktop)

Select the installation folder or the game executable under `system` (`bin` in Risen). For ELEX II the main folder selects DX12; select `ELEX2DX11/system/ELEX2.exe` for DX11.

**Risen 1 to 3, ELEX and ELEX II** get a bridge that runs inside the game. **Launch & Connect** adds a temporary `version.dll` beside the game and removes it when the game closes. If another mod already uses that file, the launch stops and leaves it alone. On Linux, start the game here or put `--wrap %command%` in its Steam launch options.

- **Character** lists skills, perks, experience and points to spend, such as learning points or Glory. **All Player Values** adds movement, combat, party and other parts of the character. Load a save first.
- Values are changed with the engine's own functions, which may limit them. Equipment bonuses are separate, and the game recalculates some values only when you change equipment or load a save.
- **Search by Value** can switch to **Process RAM** for everything the bridge does not list.
- The bridge cannot change the game speed or attach to a game that is already running.

The bridge finds the engine's functions by their code, not by fixed addresses. After a game update that changes them it reports an unknown version and changes nothing.

Tested on Linux through Proton: Risen (2023 update), Risen 2, Risen 3, ELEX and ELEX II (DX12).

- **Risen 2 from Steam** closes at once unless Steam starts it, so **Launch & Connect** does not work on Linux. Use **Copy Steam launch option**, paste it into the game's **Properties → Launch Options** and press Play in Steam.
- **Risen shows only a black screen on Linux** if Microsoft's `d3dx9_39.dll` is missing from its Wine prefix. `protontricks 40300 d3dx9_39` installs it.
- **Gothic 3** and the first version of Risen from 2009 are detected, but only their memory can be searched.

## The Sims 4 (desktop)

Start the game once without UniversalCheats. In **Game Options → Other**, turn on **Enable Custom Content and Mods** and **Script Mods Allowed**, apply, and close the game. An update of the game turns both off again; the trainer then says so instead of starting.

**Launch & Connect** adds `UniversalCheats.ts4script` to the `Mods` folder and removes it when the game closes. Your other mods stay as they are. A Steam copy is always started by Steam, which also starts the EA app. The connection appears when a household has loaded, not in the main menu.

- **Household** lists Simoleons and, for each of its Sims, satisfaction points, needs, skill levels, and the level and performance of their jobs. A skill appears once the Sim has learned a part of it.
- **All Sim Values** adds everything else the game counts, including hidden values. Changing those can have side effects, so save first.
- **Search by Value** searches these by name and can switch to **Process RAM** for the rest.
- Values are changed through the game's own functions, which may limit them. A new skill level starts without progress towards the next one. A promotion can open the game's choice of a career branch. A demotion is refused while the job goes so badly that the Sim would be fired.
- The bridge does not unlock packs or store content, and cannot change the game speed.

## Generic / Memory Trainer (desktop)

The seventh mode is a fallback for **offline single-player games** with no recognized engine. Select a Windows `.exe`, an executable Linux ELF file, or its folder. If several programs are present, choose the actual game binary. Known engines keep their own compatibility checks. Android cannot scan another app's memory.

1. Use **Launch & Connect**, or set the Steam launch option to `"/path/to/universal_cheats" --wrap %command%` (for Heroic, its [wrapper](#step-2-select-a-game)). On Linux and Steam Deck this lets the trainer follow the game through Wine or Proton under normal process permissions. For a running game, select its executable and choose **Attach to Running Process**. Linux may deny unrelated processes under `kernel.yama.ptrace_scope`; close the game and use direct launch or the wrapper. Keep system protections enabled. The trainer checks for anti-cheat again before launch or attach.
2. In **Search by Value**, enter a number and press **First Scan**, or choose **Unknown Initial Value**. Start with **i32** or try **All (i32 + i64 + f32 + f64)**. You can also select **i16** or **u8 / byte**. Change the value in the game and use **Next Scan** to keep exact, increased, decreased, changed or unchanged values.
3. Narrow the results before editing. Type a replacement and press Enter or **Set**, use **🔒** to hold it, or **☆** to pin it to **★ Quick**. Turning off **Live refresh** pauses periodic updates while locks keep running. A pinned value gets a [lasting path](#lasting-paths) if there is one. Without one, scan again in a later session and use **Bind…**. Disconnect leaves the game running.

Back up saves first. An incorrect edit can crash the game or corrupt a save. Only accessible writable regions are searched. Encoded values, unaligned data and games that hand off to a separate launcher may not work. Each type retains up to 5,000,000 exact matches. Unknown scans have a combined 1 GiB snapshot budget; if **All** exceeds it, try a single type or an exact value.

## WOLF RPG Editor (desktop)

Select `Game.exe` or its folder. Games are recognized by `Data.wolf`, `.wolf` files in `Data/`, a WOLF `Data.pak`, or an unpacked `Data/` with `BasicData/` and `MapData/`. They are Windows programs and run through Wine or Proton on Linux and Steam Deck.

These games cannot load scripts, so UniversalCheats reads and edits numbers in the memory of the running game. It adds no files, and it only touches the game's own writable memory, not libraries or other programs.

- **Search by Value** finds a number by type. Start with **i32**, which WOLF uses for its variables, money and HP. **i64**, **f32**, **f64** and **i32 · 2n+1** (RPG Maker's way of storing whole numbers) are there for unusual games. A next scan keeps the type of the first one. An exact first scan keeps up to 5,000,000 matches; numbers such as 0 or 1 exceed that, so scan when the game shows a less common one. **Unknown Initial Value** has no such limit, but needs about as much memory as the game uses, at most 1 GB. Its results are listed once 5,000,000 or fewer remain.
- **☆** pins an address to the [★ Quick tab](#-quick-tab). **Addresses change every time the game starts.** The trainer looks for a [lasting path](#lasting-paths) to the value. If there is none, only the name and type are saved: scan for the value again in the next session and choose **Bind…** beside the result.
- **Database Labels** lists the names in the game's database when `Data/BasicData/` is unpacked, with optional English translation. Choose **Use for…** to name a pinned value. The names do not tell where a value is stored.

A small number can have thousands of matches. Always narrow them down first: changing the wrong address can crash the game. Save before you edit. A menu that is already open may show the old number until you reopen it.

On Linux, start the game with **Launch & Connect** or, from Steam, with **Copy Steam launch option**. Linux does not allow access to games started by the Steam client itself (`kernel.yama.ptrace_scope`), so **Launch via Steam for Achievements** is not offered there. No root access or system setting is needed. The trainer never attaches as a debugger and never pauses the game.

**Launch & Connect** starts Proton inside the Steam Linux Runtime it requires, as Steam does. Outside it, 32-bit games may lose Proton's normal sound output. If the runtime is not installed, Proton starts without it.

Some of these games close their window but never end, because Wine's sound threads get stuck. When the window has been gone for five seconds, the trainer ends the leftover process and shows its own window again. This needs X11 or XWayland, which Wine uses by default. If an old copy that UniversalCheats did not start is still running, the launch stops with an explanation and offers **End Old Game Process**.

On Windows, a game that runs as administrator needs UniversalCheats to run as administrator too.

Tested with the sample game of WOLF RPG Editor 3.739 under Proton, with the Linux and Windows builds. Version 2 games, Pro edition games and encrypted games have not been tested. Android is not supported.

## RPG Maker

**Party & Gold**, **Items**, **Switches** and **Variables** list the values of the loaded save. The search field of the last three understands:

| Input | Finds |
| --- | --- |
| `500` | Values equal to 500, names containing 500, and IDs containing 500 |
| `=500` | Only values equal to 500 |
| `#500` | Only the entry with ID 500 |
| `quest` | Original or translated names, and text variables containing it |
| `=on`, `=off` | Switches that are on or off |

**☆** pins any of these values to the [★ Quick tab](#-quick-tab). **Search by Value** finds a number by how it changes.

In RPG Maker MV/MZ, **Party & Gold** shows each actor’s **SP** (skill points) for HBMSkillTree, Unagiootoro’s SkillTree, NRP_LearnSkillList and compatible actor plugins. NRP’s shared party points appear under **Variables**. To find either kind in **Search by Value**, scan before and after learning a skill.

**Search by Value** also discovers numbers added by other MV/MZ plugins. For example, scan your current stamina, spend some, then scan again. A result like `Plugin: Player._stamina` can be edited, locked or pinned to **★ Quick**. **Back up your save first.** Direct edits bypass plugin rules, and array positions can refer to different items after sorting or loading a save. Prefer a dedicated control when available.

Discovery checks actor, party, player and system fields, plus numbers inside structured game variables. It follows plain objects and arrays up to six levels deep. Calculated values, private plugin storage and custom class instances may be missed. The trainer shows a warning if it reaches its scan budget (up to 4,096 plugin values).

## Search by Value

In all seven modes, when you know a number but not its name:

1. Open **Search by Value**, enter the number shown in the game, such as `100` or `25.5`, and choose **First Scan**. If the game shows no number, as with a health bar, choose **Unknown Initial Value** to record everything instead.
2. Change the value in the game, for example by spending money.
3. Choose a **Next Scan**. Repeat until few results remain.

   | Next Scan | Keeps values that are |
   | --- | --- |
   | **Exact Value** | equal to the number in the field |
   | **↑ Increased** | higher than at the last scan |
   | **↓ Decreased** | lower than at the last scan |
   | **≠ Changed** | different from the last scan |
   | **= Unchanged** | the same as at the last scan |

4. Edit a result, hold it with **🔒**, or pin it with **☆**.

Each result shows its current value and its **Previous** value, the one at the last scan. Every scan moves this comparison point, so the next scan compares with the values of that moment. Flags count as 0 and 1, and only a search that starts with **Unknown Initial Value** includes them.

To change many results together, use the [bulk actions](#bulk-actions-and-quick-amounts) above the list.

Generic searches match the exact bytes for each selected type. Other modes match displayed precision: `100` also finds 99.6, and `25.5` finds 25.52. In Unity, Godot, WOLF RPG and generic games the first 500 results are shown, in Unreal the first 2,000 properties. Godot keeps up to 50,000 exact matches and 200,000 values of an unknown search. Some games show a copy of the real value, so an edit may have no effect.

### Unity and Unreal

Here the search knows the names and types of the values. It works the same on desktop and Android, except for **Process RAM** in Unreal games. Ren'Py games have the same search, with a few differences [below](#values-in-renpy-games).

1. Enter a value, or choose **Unknown Initial Value** from the list, and press **First Scan**.
2. Change the value in the game, choose how it changed and press **Next Scan**. This only reads the results again, never the whole game, and can be repeated as often as you like.
3. **New Scan** forgets the results. **Next Scan** stays off until you have made a first one.

For example, for a health of 100: **First Scan** for `100`, get hit, **Next Scan** with **Decreased**, get hit again, **Next Scan** with **Exact Value** `70`.

| Comparison | Keeps values that are |
| --- | --- |
| **Exact Value**, **Greater Than**, **Less Than** | equal to, above or below what you enter |
| **Increased**, **Decreased**, **Changed**, **Unchanged** | different from the last scan in this way, or the same |
| **Increased By**, **Decreased By** | changed by exactly the number you enter |
| **Any Value (Names Only)** | in the results so far, if they match the names below |

- **Names:** Enter a part of the name of an object, class or field to only search there. This also works in a **Next Scan**, which then drops all other results. Upper and lower case do not matter.
- **Fields or Objects:** With **Fields** (**Properties** in Unreal) every value is a result of its own. With **Objects**, an object stays with all its values as long as one of them matches. So you can look for an object with a health of 100 first, and then for the one among them with 30 gold.
- **Types:** Whole and decimal numbers of every size, Bool (`true` or `false`), enums by name, or by number with the type Enum, and text. Text is only searched if you enter some or choose its type. Vectors are found by their parts, such as `spawnPoint.x` or `RelativeLocation.X`. Enter a name for them, and for values of the engine itself.
- **Options:** With a **tolerance** of 0.5, decimal numbers may differ by up to 0.5. Without one, `100` also finds 99.6, and any difference counts as a change. Unity defaults to recording 200,000 values, adjustable up to 500,000. Unreal property scans have no match-count cap.
- **Gone** means that the game has destroyed the object, for example after a change of the scene or level. The next scan drops it. Results never move to another object.
- A game that was patched on Android with an older version has to be patched again for this search.

Not found: in Unity, objects that no active component or static field leads to, the position of a `Transform`, which Unity keeps outside of C#, and on desktop the entries of dictionaries; in Unreal, everything that the game has not registered with the engine. Enums that Unreal stores as a plain byte show their number on desktop.

### Values in Ren'Py games

The steps, comparisons and options are those of [Unity and Unreal](#unity-and-unreal). These things differ:

- **Where to search** chooses persistent data, open screens and how deep lists and objects are opened. **Names with _** and **Engine & Python** add the names that are hidden at first.
- **Names:** The path (`hero.stats`), the class or kind of what holds the value, and its own name or key.
- **Types:** Python has one type for whole numbers and one for decimal ones. `true` and `false` only find flags, never the numbers 1 and 0.
- Results stay with their path. After loading a save the next scan reads the same paths in the loaded story, and says how many of them are **in new objects**. A path that no longer exists counts as gone.

## ★ Quick tab

The first tab of every game holds the values you use most. Choose **☆** beside any value in another tab to pin it. In the Quick tab you can edit it, lock it, give it a name of your own, [move it](#change-the-order), sort it into a [group](#groups), give it [hotkeys](#hotkeys-and-step), or remove it with **★**.

To pin a value without searching for it, use **Add**:

| Engine | Enter |
| --- | --- |
| RPG Maker | Variable, switch or item ID, such as `42`, or choose Gold |
| Ren'Py | A variable or its path, such as `money`, `hero.stats["str"]`, `store.gui.text_size` or `persistent.best` |
| Unity | `Class.field` or `Object/Class.field`, such as `PlayerStats.hp` or `Player/PlayerStats.hp`, or a PlayerPrefs key |
| Unreal | `Class.Property`, such as `BP_Hero_C.Health`, `BP_Game_C.Items[0].Count`, `BP_Game_C.Currency["Gold"]` or `BP_Game_C.Unlocked{2}` |
| Godot | `Node.variable`, such as `Global.gold` or `Player.stats["vit"]` |
| Generic / Memory Trainer and WOLF RPG Editor | A name and a type. Choose **Bind…** beside a search result to connect it, or pin a result with **☆**. For Process RAM in Unreal games, use **☆** |

The list is saved for each game with its order, groups, names, locks, hotkeys, steps and set values in `~/.config/UniversalCheats/quick_lists/` (`%APPDATA%\UniversalCheats\quick_lists\` on Windows). At the next launch the tab opens by itself, and **locked values are held again as soon as they exist in the game**. This also applies to a new game, so remove locks you no longer want.

- Unity, Unreal and Godot values are found again by their path, also after a scene change. Values whose object does not exist yet show **Not in the game right now**. If several objects have the same path, add ` [2]` for the second one, and so on. Their order can differ between sessions.
- After a game update, a renamed value is no longer found. Remove it and pin the new one.
- Values in process memory (Generic / Memory Trainer, WOLF RPG Editor and Process RAM in Unreal games) are found again by their [lasting path](#lasting-paths). Their locks are not saved.
- A Steam game is recognized by its AppID, any other game by its folder. Moving such a folder starts a new list.

### Change the order

Drag the handle **⋮⋮** on the left of a value up or down with the mouse, a trackpad or a finger. A line shows where the value will go, and the list scrolls when you reach its edge. Let go to drop it there; the new order is saved right away. Press Escape before letting go to leave everything as it was.

Without a mouse, use **Move Up** and **Move Down** in the menu of the value: right-click it, hold a finger on it, or open its **⌨** drawer and choose the button beside **Group**.

### Groups

Groups are headers that you can name, such as "Player Stats" or "Inventory", with values below them. Choose **New Group** and type a name. If you typed a name beside **Add** before, the group gets that one.

| To | Do this |
| --- | --- |
| Put a value into a group | Drag it by **⋮⋮** onto the header or between two of its values, or choose **Move to Group** in its menu |
| Take it out again | Drag it to another place, or choose **Move Out of Group**. Below the last value of a group, move the pointer to the left to leave the group and to the right to stay in it |
| Hide or show what is inside | Choose the arrow in the header |
| Lock or unlock everything in a group | Choose **🔒** in its header, or **🔒 Lock All Inside** and **🔓 Unlock All Inside** in its menu |
| Rename a group | Click its name, or choose **Rename** in its menu |
| Move a group with everything inside | Drag its header, or use its menu |
| Put the groups in alphabetical order | Choose **Sort Groups A–Z** beside **New Group**. It appears as soon as there are two groups |
| Delete a group | Choose **Delete Group** in its menu, then **Keep What Is Inside**, or **Remove What Is Inside, Too** to take its values out of the Quick tab |

The menu of a group is behind **…** in its header, or a right click. Everything works with the keyboard and a controller, too: go to the arrow, to **…** or to the **Group** button in the drawer.

- **Hiding values only hides them.** Locks keep holding, hotkeys keep working, and **Keep Pinned Values Visible** still shows them. The header shows how many values are inside and how many of them are locked (**🔒 2**).
- **The 🔒 of a group** also reaches hidden values and groups inside of the group. It locks each value as it is now and leaves existing locks alone. Once everything is locked, it unlocks the whole group.
- A group can be in another group, up to four levels deep. A header with a red frame cannot take what you are dragging.
- Two groups can have the same name.
- **Sort Groups A–Z** sorts once, also the groups inside of others, and replaces the order you made by hand. Values keep their places, capital letters do not matter, and "Day 2" comes before "Day 10". You can still drag everything afterwards. New and renamed groups stay where they are until you choose it again.
- The [bulk actions](#bulk-actions-and-quick-amounts) leave out hidden values, and tell how many are shown.

### Hotkeys and step

Choose **⌨** beside a value to open its **Hotkeys, Step, Set Value & Group** drawer. The button is lit if the value has a hotkey; point at it to see which.

| Setting | What it does |
| --- | --- |
| **Step Amount** | How much **Increase** and **Decrease** change the value: any whole or decimal number above 0. It starts at 100 for gold and other large numbers, and at 1 or 10 for smaller ones. The buttons beside it change the value by one step right away |
| **Set Value** | The amount or text for **Set Key**, or **On** or **Off** for a switch. **Set Now** beside it sets the value right away |
| **Lock Key** | Locks the value at its current amount, or releases it |
| **Increase (+)** | Adds the step. If the value is locked, it is held at the new amount |
| **Decrease (−)** | Subtracts the step in the same way |
| **Set Key** | Sets the value to **Set Value**, whatever it is before. If the value is locked, it is held at the new amount |

Give each of the four actions a key, a controller shortcut or both:

- **Press Key…** takes the next key you press, also with Ctrl, Alt or Shift, such as `F6`, `G` or `Ctrl+1`. Escape cancels. Enter, Space, Tab, Backspace and Escape cannot be used.
- **Press Controller…** records one to three buttons that you hold together within 2.5 seconds.
- **Clear** removes both.

They work in the game while the trainer is hidden, and in the trainer itself. A short message shows the result, such as `Locked: Gold (99999)`, `Unlocked: Gold`, `Gold: 1100 (+100)` or `Set: Gold (5000)`.

- **While a game is connected, the game does not receive these keys.** Pick keys it does not need. Without a game, they are free for other programs.
- The same hotkey can be used for several values. It then changes all of them.
- The shortcuts for the overlay and the speed come first. A hotkey that is already used for them is refused.
- In the trainer, a single controller button moves around as usual, so only combinations of two or three buttons change values there. Letters and numbers go into the text field you are typing in.
- A value never passes the limit of its type, and gold, items and stats never go below 0. A whole number cannot change by a decimal step. A set value has to fit the type as well, or nothing changes. Text and on/off values only have a **Lock Key** and a **Set Key**.
- **No message above the game:** in Gaming Mode, and with `--wrap` until you open the trainer for the first time. The hotkeys work there, too. Exclusive fullscreen can also hide the message.
- Under native Wayland (without XWayland) keys only work in the trainer. Use a controller there.
- **Android** tells no app which keys are pressed in a game, so there are no hotkeys. **±** opens the step with its two buttons, and **Set Value** with **Set Now**. Hotkeys in an imported list are kept for when you use it on a computer again.

### Lasting paths

A value in process memory has another address every time the game starts. When you pin one with **☆**, the trainer looks for the way the game itself takes to it: from a fixed place in the program through its objects, lists and maps. This takes a few seconds for each value while the game keeps running. The entry shows the progress, then **lasting path**. From then on the value appears by itself after a restart and follows the game when it moves the value, for example after loading a save.

- **Check the value after a restart, then lock it again.** Locks of these values are not saved, because a path can lead to the wrong place in rare cases. Choose **Unbind** if it does, and pin the value again.
- **Only until the game closes** means that no path was found. Choose **↻** to search again, best at another place in the game or with fewer menus open. Otherwise scan again after the restart and choose **Bind…**.
- Numbers on the screen are often copies. The best one to pin is an address that is left after you spent or gained some and used **Next Scan**.
- **After a game update** the entry shows **The game was updated** and changes nothing. Scan and pin the value again.
- Many games keep items or currencies in a table by ID. Such a value is followed by its ID, not by its position. This works for the maps of Unreal and of Windows games made with Microsoft's compiler.
- Such a path can be shared with **Export Quick List**. It works for others with exactly the same version of the game.

### Export and import a list

**Export Quick List** saves the list as a `.json` file in `Downloads/UniversalCheats` (`Download/UniversalCheats` on Android). If you exported this list before, you are asked first: **Overwrite** replaces the last file, **New File** saves another one beside it, such as `My Game (2).json`, and **Cancel** changes nothing. **Import Quick List** shows that folder inside the overlay. Click a folder to open it, use **⬆ Up**, **Downloads** or **Home** to look somewhere else, and click a file to import it. The file includes the order, groups, names, locks, hotkeys, steps and set values. Imported values are added to your list, and a file for another engine is refused. Only import files you trust: they can contain locks, which change the game right away, and hotkeys, which are active at once.

## Pointer Scan

For games whose memory is searched (Generic, WOLF RPG, Unreal Engine 3, and **Process RAM** of Unreal). [Lasting paths](#lasting-paths) are found automatically; **Pointer Scan** lets you choose the limits, see every candidate and filter it yourself.

1. Find the value with **Search by Value** and press **⤳** beside it, or open **Pointer Scan** and enter its address.
2. Press **Scan**. Progress is shown and **Cancel** keeps what was found so far.
3. Restart the game (or load another save), find the value again, enter its new address and press **Rescan**. Only the listed paths which now lead there remain. Repeat until few are left.
4. Press **★** to add a path to **★ Quick**, where the value can be edited, locked and given hotkeys like any other.

A path reads `game.exe+1A0 → +20 → +48`: take the pointer stored at `game.exe+1A0`, add `0x20`, take the pointer stored there, add `0x48`; the value is at that address. Each row shows the address and value it leads to now, or **✖** with the first step that fails. Results are checked once more at the end of a scan, shortest paths from the program itself first.

| Option | Default | Meaning |
|---|---|---|
| Depth | 4 (at most 7) | Pointers on the way |
| Offset up to / Negative offset up to | `0x800` / `0` | Distance from where a pointer leads to the next one |
| Alignment | 4 | Addresses at which pointers are looked for |
| Most results / Most places | 5,000 / 1,000,000 | Limits of the search |
| Memory budget | 512 MiB | For the list of all pointers |
| Only from modules / Pointers between | any | Restrict roots and the searched addresses |
| Also list paths from absolute addresses | off | Marked **unstable**: they rarely survive a restart |

A warning says when a limit was reached and paths are therefore missing. **Save** and **Load** keep one list per program in the settings folder; a list of another program or of a 32-bit versus 64-bit build is refused. **Check after reconnecting** revalidates the list by itself. A path into another version of its module stops working until **Rescan** confirms it.

Limits: only pointers in writable data are followed; a place is followed back once, by its shortest way; thread stacks are not roots; an interrupted scan cannot be resumed; the pointer size is that of the game. A path that resolves is not proof that it leads to the right thing, so check the value before locking it.

## Lua scripts

The **Lua** tab beside it runs Lua 5.4 on the same connection. Nothing runs by itself: press **Run**. **Stop** ends the script, **Reset** also clears the output, and errors name the line. Scripts are saved as versioned `.json` files in the settings folder; two read-only examples are under **Load…**.

```lua
local path = uc.pointerPath{module = "game.exe", base = 0x1a0, offsets = {0x20, 0x48}, type = "i32"}
local address, problem = path:resolve()
if address then uc.log(path:read()) else uc.log(problem) end
```

Addresses are whole numbers. Types are `"i32"` (default), `"i64"`, `"f32"`, `"f64"`, `"i16"`, `"u8"` and `"tagged"`.

| Functions | |
|---|---|
| `uc.getAttachedProcess()`, `uc.getModules()` | `{name, pointerSize}`, list of `{name, base, size}` |
| `uc.resolveModuleAddress(name, offset)` | Address inside a module |
| `uc.readInteger(a, type)`, `uc.writeInteger(a, v, type)` | Also `"i8"`, `"u16"`, `"u32"` |
| `uc.readFloat/writeFloat`, `uc.readDouble/writeDouble`, `uc.readPointer(a)` | |
| `uc.readBytes(a, n)`, `uc.writeBytes(a, bytes)` | At most 64 KiB |
| `uc.readString(a, max, "utf8"/"utf16")`, `uc.writeString(a, text, encoding)` | Writing adds the final zero |
| `uc.pointerPath(table or saved text)` | `:validate()`, `:resolve()`, `:read()`, `:write(v)`, `.module`, `.base`, `.offsets` |
| `uc.resolvePointerPath(path)` | Address, or `nil` and the reason |
| `uc.scanPointers(a, {depth, maxOffset, maxNegative, alignment, maxResults, memoryMB, maxNodes, modules, unstable, type})` | A task: `:done()`, `:progress()`, `:cancel()`, `:wait()` returns paths and warnings |
| `uc.rescanPointers(paths, a)` | A task as above |
| `uc.scanValue(v or nil, type or "all")`, `uc.nextScan(compare, v)`, `uc.getScanResults(limit)` | The scanner of **Search by Value**; `compare` is `"exact"`, `"increased"`, `"decreased"`, `"changed"` or `"unchanged"` |
| `uc.addAddress{address= or path=, type=, label=}`, `uc.getAddresses()`, `uc.removeAddress(id)`, `uc.setFrozen(id, on, value)` | The **★ Quick** list; `id` can also be the label |
| `uc.log(...)` (`print`), `uc.sleep(ms)` | |

A script has no access to files, the shell, the network, `require` or bytecode, is limited to 128 MiB and a time limit (60 s unless changed), and can write nothing once the game is disconnected. This contains mistakes; **it is not a security boundary**, so only run scripts you understand. A single long call inside Lua itself, such as a pathological `string.find`, cannot be interrupted. Offline single-player games only, as everywhere in UniversalCheats.

## Bulk actions and quick amounts

**Search by Value**, **Variables**, **Store Variables** and **★ Quick** can change every value of the list at once. Filter the list first; only what it shows is changed. In **★ Quick**, values in a closed [group](#groups) are left out.

- **🔒 Lock All Shown** holds every value as it is now. **🔓 Unlock All Shown** releases them. **🔓 Unlock All** in the top bar releases every lock of the game.
- Enter an amount and choose **Set All**, or **× Multiply** to multiply every number by it. Switches take `on` or `off`. Text is left alone.
- More than 20 values need a confirmation. More than 1,000 are refused, so filter further.

Numbers also have quick buttons: **+100**, **+1,000**, **+10,000** and **Max** (999,999) for most values, and **+1** and **+10** for levels, affection, items and other small stats. Where a game has a known limit, **Max** uses that instead. On narrow screens they are behind **+…**.

## Ren'Py

Choose a game with a writable `game/` directory; its scripts may be loose or in `.rpa` archives. On Linux a game which ships its native files is started with its `.sh` script, also if it came without the permission to run, which is then added. Start or load a story, then open the overlay.

- **Store Variables:** Search by name, translated label or value. Use **− / +** to step numbers, or type a value and press **Set** or Enter. Strings are limited to 256 characters.
- **Flags (Booleans):** Toggle a flag with its checkbox. Game logic and rollback can change edited values again.
- **All Variables:** Everything else, as described below.
- **Search by Value:** Find a value by how it changes, anywhere in the game. See [Search by Value](#values-in-renpy-games).
- **☆** pins a value to the [★ Quick tab](#-quick-tab), also one inside of an object.
- **Choices in the Game:** Shows inside the game what each choice does, as described below.

### Choices in the Game

When the game offers a choice, a small **Choices detected** button appears at its top left. Click it, or press **`Alt+C`**, to open a list of all choices of this menu, also of those that the game hides from you:

| Column | Shows |
| --- | --- |
| **Visible** | **True** if the game offers this choice, **False** if it is hidden or locked |
| **What it does** | The values it changes, such as `love += 1`. What only happens under a condition has the condition behind it |
| **Code** | **Show** opens the condition of the choice with the present values, and the lines of the script that follow. If the choice jumps to another place, you see its start, too |
| **Next label** | The places in the story it can lead to |

**Select** makes a choice, also a hidden one. With the list open, **`Alt+1`** to **`Alt+9`** do the same. **X** closes the list.

- The list tells what comes next, so it can spoil the story. To get rid of the button, turn off **Choices in the Game** beside the tabs of the trainer. It also disappears when you disconnect.
- A hidden choice may lead to a part of the story that the game is not ready for. Save first.
- Nothing of it gets into your saves. Only the small picture of a save can show the button.
- Choices that a game makes with its own screens or in Python, without a normal Ren'Py menu, are not detected or say **Not found**.
- A game that was patched on Android with an older version has to be patched again for it.

### All Variables

A tree of everything the running game has. Click a name to look inside.

| Place | Holds |
| --- | --- |
| **Default store** | The variables of the story. Scripts use them by their name alone |
| **store.…** | Named stores, such as `store.gui` |
| **Persistent data** | What all saves share, such as endings and unlocked pictures |
| **Open screens** | The variables of the screens that are visible right now |

Each row shows the path, the type and the value. Whole and decimal numbers, flags and texts of up to 256 characters can be edited, locked and pinned, also in lists, dictionaries and objects. All others are shown with the reason why they stay as they are: point at the value to read it. Long lists come in pages of 100. If the same object is in several places, the second one says **Same as …**, and **Leads back to …** marks a circle.

**Search** looks through names, paths, values or types. `hero.` with a dot finds paths, `"100"` in quotes only finds texts. It opens three levels of lists and objects, which you can change under **Where to search**. If it could not look at everything, the line above the results says so: a limit was reached, you pressed **Stop**, or some entries are deeper. Large games need some seconds; the game goes on meanwhile.

**Search again after a change**

1. Search for the value that the game shows, such as `100`. **Values** in the list beside it leaves out names that contain it.
2. Change the value in the game, for example by spending some money.
3. In the line below the search, choose **Exact Value** and enter the new number, or choose **Increased** or **Decreased**. Then press **Search Again**.
4. Repeat steps 2 and 3 until only a few results are left. Then edit, lock or pin the right one.

**Changed**, **Unchanged**, **Increased By**, **Decreased By**, **Greater Than** and **Less Than** work as well. Only the results are read again, each time compared with the search before. **was 100** beside the type is the earlier value. **Search** starts over in the whole game. If you do not know the number at all, such as that of a bar, use **Unknown Initial Value** under [Search by Value](#values-in-renpy-games).

**What is hidden at first**

- Names of a store that start with an underscore. **Names with _** shows them. Inside of objects they are always listed.
- What belongs to Ren'Py and Python. **Engine & Python** shows it. Ren'Py does not note who created a variable, so this is a good guess and not exact.

**Good to know**

- An edit changes the running story. Loading a save, rolling back or the game's own scripts can bring the old value back, and only saving keeps a new one. Values that a game defines once and never saves keep an edit until the game closes.
- **Persistent data** is read-only until you choose **Allow changes to persistent data**. The game writes it to disk by itself, all saves share it, and loading does not undo a change. Back it up first.
- Values that the game works out when asked (Python properties) are only listed by name, as reading one would run the game's code. The number behind it is usually nearby, such as `_hp` for `hp`.
- An edit goes straight to where the value is stored, so code that the game runs on a change does not run.
- An empty value (`None`) cannot be edited, as the type that the game expects is unknown.

**If a variable is missing**

1. Start or load a story. Many variables do not exist in the main menu.
2. Search for it under **All Variables** instead of looking for it in the default store.
3. Turn on **Names with _** and then **Engine & Python**, and raise **How deep** under **Where to search**.
4. On Android, patch the game again if the page asks for it: the bridge inside is an older one.
5. Local variables of a running function, and values that only exist inside of the engine's compiled code, cannot be reached.

On disconnect or game exit the trainer removes `game/00_universal_cheats_bridge.rpy` and its `.rpyc` and restores any originals. If the trainer crashes, close the game and check `.universalcheats-renpy-backup/` in the game root. Save copies of both locations before recovery. Remove only the generated bridge and its compiled copy, move any originals from the backup directory back into `game/`, then remove the empty backup directory.

## Features

- **Game library:** Lists installed games from Steam, Epic Games and Heroic with their engine, and searches them by name or engine. See [Steam, Epic Games and Heroic](#steam-epic-games-and-heroic).
- **Launch via Steam for Achievements:** For eligible offline RPG Maker, Ren'Py and Godot games, uses the Steam client or a `steam://rungameid/<appid>` URL. Keep Steam in offline mode during play.
- **Direct Wine/Proton & native launch:** Standalone / non-Steam games (or Steam games with the checkbox unchecked) can be launched directly with runner selection and custom launch options (including `SPEEDHACK_SPEED=...` presets on SpeedHack-enabled Proton builds).
- **Reversible temporary bridges:** Script-based modes restore original game files when the game exits or you disconnect. Generic and WOLF memory searches add no game files.
- **Toggleable overlay & controller support:**
  - Automatically hides the trainer window when the game connects, and on Linux opens it again without taking the focus from the game.
  - Toggle the overlay with **`PageUp`** on PC, or **`View/Select + A`** / **`L1 + R1 + View/Select`** on Steam Deck and XInput controllers. These are defaults; see [Custom overlay shortcuts](#custom-overlay-shortcuts).
  - On Android, a draggable bubble opens the trainer above the running game. See [Floating Overlay Bubble](#floating-overlay-bubble).
  - Navigate the UI with a controller (D-pad Up/Down to cycle controls, Left/Right to adjust values, A/Start to activate, B to cancel, Y for backspace, X for the built-in on-screen keyboard, triggers for Arrow Up/Down, bumpers to scroll).
- **★ Quick tab:** Pin, name and lock favorite values in all seven modes, and drag them into your own order. Sort them into named groups that fold away. Give each value its own keyboard or controller hotkeys to lock it, to increase or decrease it by a step you choose, and to set it to a fixed amount, without leaving the game. Pinned values are found again after a restart, also in process memory if there is a [lasting path](#lasting-paths). The list is saved for each game and can be exported and imported. See [★ Quick tab](#-quick-tab).
- **Recent Games:** Relaunch one of your last 8 games with one click, at its preferred speed. See [Recent Games](#recent-games).
- **Bulk actions:** Lock, set or multiply every value of a filtered list. See [Bulk actions](#bulk-actions-and-quick-amounts).
- **Value Lock (`🔒`):** Hold editable values in place in all seven modes. See [Value Lock](#value-lock-).
- **Search by Value:** Exact, increased, decreased, changed and unchanged scans in all seven modes, also without a starting number. Unity and Unreal add more comparisons, types and a search by name. See [Search by Value](#search-by-value).
- **Search, CJK fonts & offline translation:**
  - Per-tab case-insensitive search by name, translation or value (including `#42` exact ID match, `=500` exact value match and **Hide Empty / Unnamed**).
  - Automatic system/bundled CJK font rendering (GNU Unifont fallback).
  - Self-contained two-layer offline English translation engine with zero external APIs or rate limits:
    1. **Built-in compressed RPG glossary** (Japanese, Simplified/Traditional Chinese, and Korean) embedded directly inside the binary for instant offline translation of common items, weapons, armor, stats, elements, statuses, and switches.
    2. **Pure-Rust MarianMT (`candle`) neural translation** (`opus-mt-ja-en`, `opus-mt-zh-en`, `opus-mt-ko-en`) that auto-detects the game script, downloads the model once on first use from [our own release](https://github.com/Gakomi/UniversalCheats/releases/tag/files-1) into `~/.config/UniversalCheats/models/` (`%APPDATA%\UniversalCheats\models\` on Windows), and runs 100% locally in-process.
  - **First use:** When you enable **Translate to English** for the first time, allow a few seconds to a few minutes for UniversalCheats to download the MarianMT model and translate the game's database entries locally. You need an internet connection for the initial download of each language model. After that, translation works offline.
  - UniversalCheats saves translated labels in `translation_cache.json` for faster loading next time and displays them as `English Translation (Original)`.

## Custom overlay shortcuts

Open **Settings** in the top bar. Changes apply immediately, including during a connected session. The top bar always shows the active shortcuts.

- **Keyboard toggle:** Choose **Press Key to Bind…** and press almost any key, also with Ctrl, Alt or Shift, such as `F8`, `G`, `7` or `Ctrl+G`. Escape cancels. Enter, Space, Tab, Backspace and Escape cannot be used. You can also pick a common key from the list; `Pause` is only available there.
- **Number pad on Linux:** Its keys count as digits, whether Num Lock is on or off, and the same digit above the letters works as well. `Home` and `PageUp` in the list are the separate keys, not `7/Home` and `9/PgUp` on the number pad. If your keyboard only has those, record them with **Press Key to Bind…**.
- **Letters and digits** go into the text field you are typing in, and toggle the overlay otherwise. The game does not receive them while it is connected.
- **Controller toggle:** Choose `View + A`, `L1 + R1 + View`, both of those (default), `L3 + R3`, `View + Start` or **Disabled**.
- **Record a shortcut:** Select **Press Controller Button(s) to Bind…**, release the button used to select it, then hold one, two or three buttons together on one controller. The recorder displays the combination as you press it. After 2.5 seconds it saves the largest simultaneous combination and the top bar shows the new shortcut. Release all buttons before trying it. Click **Cancel** or press Escape to keep the previous binding. An empty recording or more than three buttons also leaves the previous binding unchanged.
- **Extra buttons:** Settings lists the controllers visible to UniversalCheats. Steam Input may expose a virtual Xbox controller instead of the physical Deck. Guide and rear grips such as L4/R4 can only be recorded if Steam passes them through. Unmapped buttons appear with a numeric code. If Steam consumes a button, assign it a distinct gamepad output in the Steam Input layout or map a grip to the keyboard toggle. Avoid binding **A** alone if you use it to activate overlay controls.
- **Nintendo Switch 2 Pro Controller on Linux:** While Steam runs, it reads this controller directly, and no other program can see it. Settings then names the controller and says so. In Steam, open the game's **Properties → Controller** and choose **Enable Steam Input**, so that Steam passes the buttons on as a virtual Xbox controller. Without Steam, the controller needs Linux 7.4 or newer. If it is missing after you close Steam, connect it again.

While the overlay is active, the trainer reserves the key system-wide where the platform allows it, so the game may not receive it. Pick a key the game does not use. Under native Wayland the system-wide key is unavailable; use a controller, or press the key in an RPG Maker MV/MZ game window.

Hotkeys for single values are set in the [★ Quick tab](#hotkeys-and-step).

Settings are saved in `~/.config/UniversalCheats/settings.json` (`%APPDATA%\UniversalCheats\settings.json` on Windows). Custom shortcuts are not available on Android.

## Value Lock (🔒)

Choose **🔒** beside a value to hold it at its current amount, or at the amount you typed into its field. Locked rows are tinted. Edit a locked value to move the lock to the new amount, or choose **🔒** again to release it. A value in the ★ Quick tab can also have a [hotkey](#hotkeys-and-step) for that. **🔓 Unlock All** appears in the top bar while anything is locked.

| Engine | Lockable values |
| --- | --- |
| RPG Maker | Gold, actor level/HP/MP/EXP and stats, items, switches, and number, text or true/false variables |
| Ren'Py | Every value that can be edited |
| Unity | Time scale, PlayerPrefs, inspected fields, search results and pinned values |
| Unreal | Time dilation, globals, inspected properties, results of both searches and pinned values |
| Godot | Time scale, autoload values, node properties, values inside them, search results and pinned values |
| Generic / Memory Trainer and WOLF RPG Editor | Search results and pinned values |

The bridge restores locked values inside the game's own loop. For generic and WOLF games and for Process RAM the trainer checks four times per second and writes only if a value has changed. The game can still use a different value briefly between checks.

- Locks clear when you disconnect, the game exits or you select another game. The last value stays in the game and may be saved. Locks of values in the [★ Quick tab](#-quick-tab) return at the next launch, except those of values in process memory.
- An actor's level and EXP depend on each other, so locking one releases the other.
- The game's own limits still apply. HP locked above the maximum stays at the maximum.
- Unity, Unreal and Godot locks are found again by their path after a scene change, a few seconds after the new scene has loaded. If you lock more than 64 values at once, those locks only hold until their objects are destroyed.
- Generic, WOLF and Process RAM locks belong to a memory address, unless the value is pinned and has a [lasting path](#lasting-paths). Remove them before loading a save or returning to the title screen, because the game may then use that memory for something else.
- Locking story flags or switches can block progress. Unlock them if an event stops advancing.

## Android (ARM64, Android 11+)

Install `universal_cheats-android-arm64.apk`. The app has two separate tabs:

| Tab | Use it for | Engines |
| --- | --- | --- |
| **Native Android Apps** | Games already installed on the phone, or an `.apk` file | RPG Maker MV/MZ, Ren'Py, Unity, Unreal Engine 4/5, Godot 3/4, Cocos2d-x |
| **Windows Games (Wine / Proton)** | Unpacked Windows games run by GameNative or Winlator | RPG Maker MV/MZ, XP/VX/VX Ace, Ren'Py, Godot 3/4 |

### Floating Overlay Bubble

While a game is connected, a small round bubble with the UniversalCheats icon stays on top of it. You can change values without leaving the game.

- **Tap** the bubble to open the trainer in a window above the running game. Tap it again, or tap **Minimize to Bubble** at the top of the window, to go back to the game.
- **Drag** it anywhere. When you let go, it moves to the nearest left or right edge.
- The **dot** is green while the game answers and amber while the trainer waits for it.
- In the trainer itself, tap **Bubble** at the top to return to the game.
- The bubble disappears when you **Disconnect** or swipe UniversalCheats away in the recent apps. If only the game closes, it stays with an amber dot and connects again when you start the game.

Android asks you to allow **Display over other apps** once, before the first game starts:

1. Tap **Enable Floating Bubble**. If Android shows a list of apps, choose UniversalCheats.
2. Turn on **Allow display over other apps** and go back. The game then starts by itself.

**Is the switch gray?** Android 15 and later block it for apps that do not come from a store. Tap the gray switch once and close the message. Then open the **App info** of UniversalCheats, tap **⋮** at the top and choose **Allow restricted settings**. Now the switch works.

**Not now** starts the game without the bubble. You can turn **Floating Bubble** on or off later in **Settings**.

The game keeps the focus while the window is open, so most games keep running. While you type into a field, the keyboard needs the focus. Some games pause until you close the keyboard.

### Native Android Apps

> [!WARNING]
> **Patching an installed game deletes its save data.** Android only accepts an update with the same signature, so the original has to be uninstalled first. Back up your saves with the game's cloud save, its export function or a copy of its save files. Restoring the original deletes the saves of the patched copy in the same way.

1. Choose a game under **Installed Games / Apps**. The list shows the name, package, version and detected engine of the apps you installed. Search by name or package. Turn off **Show only supported game engines** to see all of them. For a game that is not installed, use **Select .apk File…** (needs **All files access**; single APKs only, no `.xapk` or `.apks` bundles).
2. Confirm that you backed up your saves and tap **Patch & Install**. UniversalCheats adds its bridge to a copy of the game, signs it with a key that stays on your device and checks it. Then confirm Android's uninstall and install dialogs. Allow **Install unknown apps** if asked. You need free storage of about twice the game's size plus 200 MB.
3. Tap **Launch & Connect**. Change values above the game with the [Floating Overlay Bubble](#floating-overlay-bubble). Without it, most games pause while you are in the trainer and apply changes when you return to them. **Open beside the trainer (split screen)** keeps both visible. Many Unity games also pause there until you tap them, and the status shows **Game paused**.

If you cancel or the phone restarts between uninstalling and installing, the game is offered again above the list with **Install** and **Restore Original**.

**Restore the original game** reinstalls the exact original APKs with their original signature. Until then the game gets no store updates. The signing key and the data needed to restore a game are deleted if you uninstall UniversalCheats or clear its data. Patched games keep working, but you then have to install the original yourself.

**Unity games** get a small native library, `libuniversalcheats_unity.so`, which starts with the game and connects to the trainer on `127.0.0.1:18492`. It works with IL2CPP and Mono and needs no BepInEx. You get the same tabs as on desktop: Speed & TimeScale, PlayerPrefs, Class & Object Inspector, Search by Value, ★ Quick and 🔒 locks.

- The library is added for each ARM type that the game contains. Unity games with Mono are always 32-bit, so they need a device that still runs 32-bit apps.
- Search by Value also finds numbers inside lists, dictionaries and saved data objects that active components refer to.
- The connection stays usable while a scene loads. Changes apply when the game continues.
- Unity 6 games patched with v0.4.0 can close right after they start on a slow device. A patched game keeps the library it was patched with, so back up its saves, restore the original and patch it again.
- Games that never use Unity's time scale are often built without it. Their speed cannot be changed, and the trainer says so. Everything else works.
- Games which hide or encrypt their IL2CPP or Mono functions still start, but the trainer reports that their values cannot be read.

**Cocos2d-x games** get the library `libuniversalcheats_cocos.so`, which connects in the same way. These games are compiled and keep no names of their values, so you find a value by its number, as in the **Generic / Memory Trainer** on desktop:

1. Open **Search by Value**, enter the number that the game shows and choose **First Scan**.
2. Change the number in the game, enter the new one and choose **Next Scan**. Repeat this until a few results are left, then edit or 🔒 lock them.
3. Choose ☆ to keep a value in **★ Quick**. The trainer then looks for a path to it, so that it finds the value again after a restart.

- **Speed Hack** works from 0.25× to 10× in games with Cocos2d-x 2 to 4 and Cocos Creator 2. Cocos Creator 3 draws in another way, and the trainer says that the speed cannot be changed.
- Games with JavaScript or Lua (many Cocos Creator games) move their values around and often store whole numbers as decimals. Try **f64** if i32 finds nothing, and expect that some values have to be found again.
- Some games hide their numbers on purpose, for example by storing them encrypted. Search by Value does not find those.
- A game that is online keeps its values on a server. They cannot be changed.
- This is new. Search by Value was tested with a small test game on one phone, not yet with a real one.

**Chrono Trigger** (version 2.1.5, build 215000) shows its values by name instead:

| Values | Notes |
| --- | --- |
| Gold, HP, MP | Also in battles. Knocked out characters stay knocked out |
| Level, EXP | Can only be raised |
| Maximum HP and MP, power, stamina, speed, magic, hit, evade, magic defense | Outside of battles |
| Items, weapons and armor | Outside of battles, with the menu and shops closed. The list also has everything you do not own yet |
| Key items, equipment, party members, story values | Only shown, because a wrong value could ruin a save |
| Speed | 1× to 5× is useful, as the game skips the rest |

- Load a save first. The trainer shows **Waiting for game data…** until you are on a map.
- Numbers above the game's limit become the limit. Locks wait while a value cannot be changed.
- Other versions keep their values in other places. They work like any other Cocos2d-x game, with **Search by Value** only.
- **Plan to start a new game in the patched copy.** Signing in to Google Play fails there because of its other signature, so do not count on the cloud save. Your saves on the phone are deleted with the original, and Android does not restore a backup of them to a copy with another signature.
- The game's licence check is not touched. The patched copy passed it in our test.
- Tested with the real game on one phone with Android 16, including a battle, a restart and restoring the original.

**Unreal Engine 4 and 5 games** (experimental) get the library `libuniversalcheats_unreal.so`, which connects in the same way. No UE4SS and no root is needed. The trainer finds the names, objects and types of the running game by itself, so it does not depend on a list of known games:

- **World** shows the current world with its levels, actors and components. Search by name or class, open an actor and change, lock or pin its values. **→** opens the object that a value refers to.
- **Globals**, **Object & Property Inspector**, **Search by Value**, **★ Quick**, 🔒 locks and **Speed & TimeScale** work as in [Unreal games on desktop](#unreal-engine-45-desktop), with names such as `BP_Hero_C.Health`.
- You can edit whole numbers, decimals, booleans, enums, names that the game already knows, texts of the type `String` up to the length that the game has reserved, and references to a fitting object. Vectors, rotators, transforms and other structs are shown as their single values, also inside arrays, maps and sets.
- Localized texts (`Text`), soft and weak references are only shown. Arrays, maps and sets cannot get more or fewer entries.
- Changes are made between two frames, on the game's own thread, and only if the object still exists.
- **Functions** of an object can be called with parameters. This is experimental and can crash the game or damage a save. Functions for the network, events and functions which take a while are refused.
- Load a save or start a level first. Connecting usually takes 5 to 15 seconds, as the trainer looks through the game's memory.
- Tested with games made with Unreal Engine 4.20, 4.23, 4.24, 4.26, 4.27, 5.4, 5.7 and 5.9. See [what was tested](#what-was-tested-with-unreal-on-android). Other versions can work, and the trainer says so if it does not understand one.

What cannot be patched:

- **Anti-cheat or multiplayer:** apps with a recognized marker are blocked. No marker does not prove that a game is offline or safe to modify.
- **Google Play protection:** apps with `libpairipcore.so` do not start with another signature. Other games can have their own signature check, which is only noticed when the patched copy does not start.
- **Extra data files (OBB):** Android would delete them with the original, so UniversalCheats stops before uninstalling. For Unreal games, use [a computer](#unreal-games-on-a-phone-from-a-computer), which saves them.
- **Locked Ren'Py scripts** and games that were already patched on another device.
- **Unity games without a known starter library** (`libmain.so`, or `libgame.so` in newer games).
- **Unity, Unreal and Cocos2d-x games built only for x86.**

### Unreal games on a phone from a computer

The desktop version can also change Unreal games while they run on a phone that is connected with a cable. The trainer stays on the computer, so nothing covers the game. Phones with Android 7 or newer work.

1. Turn on **USB debugging** in the phone's developer options, connect the cable and allow the computer on the phone. `adb` has to be installed (Android platform tools). UniversalCheats finds it in the usual places, or use **Choose adb…**.
2. Open the tab **Unreal Games on a Phone** and choose a game. The page shows its version of Unreal, its architecture and every way to connect, with the reason if one is not possible.
3. Choose **Launch & Connect** and keep the game visible on the phone.

| Way | Needs | Gives |
| --- | --- | --- |
| **Patched copy** | Nothing. For all other games | Everything |
| **Library loaded by Android** | A game that its developer left debuggable, Android 8+ | Everything. The installed game is not changed |
| **Helper with the game's own rights** | A debuggable game | Values, locks, search, world and speed. No functions |
| **Helper with root** | A phone that is already rooted | Values, locks, search, world and speed. No functions |

Android protects released games from all other apps and from `adb`. Without root, a patched copy is the only way into them. UniversalCheats does not root phones and does not get around this protection.

**Patched copies:** **Make Patched Copy** copies the game to the computer and adds the bridge there. The phone does not change until you choose **Install Patched Copy**. Android refuses it while the original is installed, because the signature differs. UniversalCheats never uninstalls a game by itself: back up your saves, uninstall the original on the phone and install the copy again. **Uninstalling deletes the saves.** Extra data files (OBB) are saved on the computer and put back. **Restore the original game** works in the same way.

Some phones ask on their screen before `adb` may install something. Xiaomi phones also need **Install via USB** in the developer options. Google Play Protect can ask as well, because it does not know the signature of a patched copy.

The connection runs through `adb` and is only open while you are connected. Both sides prove that they know a secret of this session or copy, so no other app can use it.

### What was tested with Unreal on Android

All tests used offline games whose source code is public.

On a 64-bit phone with Android 16 that is not rooted, from a computer:

| Unreal Engine | Connected as | Result |
| --- | --- | --- |
| 5.9 | Library loaded by Android, helper with the game's own rights | Works: world, editing, locks, search, speed, and functions with the first way. It connected again after the game was restarted |
| 4.27 | Library loaded by Android, patched copy | Works: world, search, speed, functions, changing and restarting levels, and more than five minutes of play |

In Android emulators (Android 11 and 14), which translate the ARM code of the games, with the graphics turned off:

| Unreal Engine | Architecture | Connected as | Result |
| --- | --- | --- | --- |
| 4.20 | 32-bit | Patched copy, root | Works |
| 4.23 | 32-bit | Patched copy | Works, with functions |
| 4.24 | 32-bit | Patched copy | Works, with functions |
| 4.26 | 32-bit | Root | Works |
| 4.27 | 64-bit | Patched copy, own rights, root | Works, with functions in the patched copy |
| 5.4 | 64-bit | Patched copy | Works, with functions |
| 5.7 | 64-bit | Patched copy | Works, with functions |
| 5.9 | 64-bit | Patched copy, root | Works, with functions in the patched copy. The Android app made the copy, installed it and connected on the emulator |

Not tested yet: 32-bit games and root on a real phone, and patching an Unreal game with the Android app on a real phone.

What cannot work: online games and games with anti-cheat (blocked), games whose values are kept on a server, and games with encrypted or changed Unreal structures.

### Windows Games (Wine / Proton)

Back up your game and saves. Put an unpacked Windows game in writable shared storage, e.g. `/storage/emulated/0/Download/MyGame`. The container must run **the same copy**.

1. Type or paste a folder or `.exe` path. Detection starts after 400 ms or when the field loses focus. **Select Game** scans immediately. You can also use **Browse**. Grant **All files access** for reversible game-file changes and allow notifications for the shortcut back to the trainer.
2. Select a runtime and optionally enter a direct launch target (below). Tap **Launch & Connect**. If the runtime is missing, UniversalCheats downloads the latest official GitHub APK into `cache/runtimes/`, checks its SHA-256, package and signer, then opens Android's installer. Allow **Install unknown apps** if prompted and confirm. **Download & Install Runtime** also works before selecting a game. A saved target or **Already configured in runtime** skips runner discovery for private containers.
3. If no runner is found, choose [Proton 11.0-3](https://github.com/GameNative/proton-wine/releases/tag/proton-11.0-3-20261222) or [11.0-2](https://github.com/GameNative/proton-wine/releases/tag/proton-11.0-2-20261120). Choose arm64ec for compatible Snapdragon/Adreno containers or x86_64 for an x86_64 setup. The progress bar covers download, SHA-256 verification, extraction to `<app_data>/runners/` and staging the original `.wcp` (GameNative) or `.wcp.xz` (compatible Winlator builds) in `Download/`.
4. UniversalCheats passes a read-only URI for the staged package on launch. Current runtimes may ignore it. If needed, import the file from `Download/` and activate it once in the runtime. To change versions later use **GameNative / Winlator runners → Download Proton**. **Import path** accepts trusted local WCP archives; unlisted builds receive structural checks only and stay compressed.

Godot loads `universal_cheats_bridge.gd` through a temporary `override.cfg` entry. Map `Download` to `D:` or, for games outside `Download`, make the Android path accessible through Wine's `Z:` drive. Disconnect to restore the previous configuration.

#### Direct launch targets

- **GameNative**: enter the game's library app ID (the `appid` value in its `gamenative://run?appid=…` link). UniversalCheats sends this link to `app.gamenative`.
- **Winlator Cmod**: with `Download` mapped to `D:`, enter the numeric container ID. UniversalCheats creates a temporary `.desktop` shortcut to the selected `.exe` and sends it to Cmod's exported display activity. For other mappings use `ID:/absolute/path/to/game.desktop` with a shortcut readable by Cmod.
- **Stock Winlator 11.3** exposes only its launcher. It opens automatically; select the game there. Leaving a target blank also opens the selected runtime. Direct launch depends on runtime version and a valid target; Android cannot confirm that the external game booted. The trainer saves the target per executable after sending the intent.

The reversible bridge listens on `127.0.0.1:18492`. Allow loopback in the container. In both tabs, a foreground service holds a partial wake lock during the session. Tap the [bubble](#floating-overlay-bubble) or **Open Cheats Overlay** in the notification to return to the trainer, or use Android split screen. **Hide / Show** works inside the trainer window. Android can still stop the process.

For Windows games, close the game and tap **Disconnect** to restore files and release the wake lock. Android cannot monitor the external process. After a forced stop, close the container and follow the Ren'Py recovery steps above or use **Restore Clean Backup** for RPG Maker.

### Build an APK

On Linux x86_64 install JDK 17+, Android SDK platform 35, build-tools 35.0.0, NDK r27d and Rust. Set `ANDROID_HOME` and `ANDROID_NDK_ROOT` to the SDK and NDK paths. Set `CARGO_APK_RELEASE_KEYSTORE` and `CARGO_APK_RELEASE_KEYSTORE_PASSWORD` to a signing keystore path and its password. Set `BUILD_TOOLS` if using another installed build-tools version.

```sh
rustup target add aarch64-linux-android
bash android/build.sh
```

The desktop versions contain the Unreal bridge for phones as well. Without it they work, but the page **Unreal Games on a Phone** cannot connect. Build it before the desktop version, with `ANDROID_NDK_ROOT` set:

```sh
bash android/unreal_bridge_native/build.sh
cargo build --release --locked
```

Output: `target/release/apk/universal_cheats.apk`. The build fetches a SHA-256-pinned AndroidX Core archive for FileProvider. Release builds require GitHub Actions secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD`. Keep the same signing key across releases and back it up securely. The v0.3.3 and v0.3.4 APKs used different certificates. Updating either in place requires its original key.

Starting with v0.3.5, `android/verify-release.sh` checks the release certificate, package, version and ABI. If CI has no signing secrets, build the tagged APK locally with the same release key. Before pushing the tag, push a temporary `signed-apk/<tag>` branch with a single commit on top of the tagged commit adding `universal_cheats-android-arm64.apk` at its root. The release workflow checks its parent and verifies the APK. For recovery after a failed Android job, a branch from `main` named `signed-release/<tag>/<release-run-id>` with the signed APK can reuse completed desktop artifacts. Delete temporary branches after verifying the downloads. Never commit signing keys or passwords.

## Adding UniversalCheats as a Non-Steam Game

### Build or download the binary

For Unity support, install .NET SDK 8 and build the C# plugins before the Rust binary. Cargo embeds the staged DLLs. You can omit the first command for a build without Unity launch support.

```bash
dotnet build bridges_src/unity -c Release
cargo build --release --locked
```

- **Linux / Steam Deck:** `target/release/universal_cheats`
- **Windows:** `target/release/universal_cheats.exe`

### PC (Linux or Windows)

1. Open Steam and click **Games → Add a Non-Steam Game to My Library…**.
2. Click **Browse…** and select the `universal_cheats` (Linux) or `universal_cheats.exe` (Windows) binary.
3. Click **Add Selected Programs**.
4. Launch **UniversalCheats** from your Steam Library.
5. Pick a game from **Installed Games** or use **Select Game** / **Select Folder**.
6. Click **Launch & Connect**. RPG Maker and Ren'Py can use **Launch via Steam for Achievements**. Use direct launch or the Steam wrapper for Unity and Unreal, and for generic and WOLF games on Linux.
7. Once the game connects, the trainer hides automatically. Press **`PageUp`** (or **`View/Select + A`**), or the shortcut chosen in **Settings**, to toggle the overlay on top of the game.

### Steam Deck (Gaming Mode)

1. Switch to **Desktop Mode** (`STEAM` button → **Power → Switch to Desktop**).
2. Install the Linux download using the first-run prompt above.
3. Open Steam in Desktop Mode, click **Games → Add a Non-Steam Game to My Library…**, select **UniversalCheats** or browse to `~/.local/bin/universal_cheats`, and add it.
4. Do **not** force a Proton compatibility tool on `UniversalCheats` itself—it is a native Linux binary.
5. Return to **Gaming Mode**, find **UniversalCheats** in your Library under **Non-Steam**, and launch it.
6. Use the D-pad and **A** to select your game from **Installed Games** and click **Launch & Connect**.
   - To use the game's Steam compatibility settings with Unity or Unreal, set the game's launch options to `"/home/deck/.local/bin/universal_cheats" --wrap %command%` and launch the game from its own Steam entry.
7. Toggle the overlay anytime with **`View + A`** or **`L1 + R1 + View`**, or the combination chosen in **Settings**.
8. Use **Resume Game / Hide Overlay** (or press the combo again) to return cleanly to the game.

**Gaming Mode:** The trainer stays on screen until the game has opened its window, then hides so that the game takes over. The overlay shortcut switches between them, both for games started directly and for those started through Steam. The interface fills the Deck's 1280×800 display, with larger text and compact spacing. The trainer covers the game while it is open, because Gamescope shows one of them at a time.

For trackpad navigation, choose a Steam Input layout with gamepad controls, set the right trackpad to **As Mouse** and assign a click to **Left Mouse Click**. A small white dot with a black outline marks the pointer in Gamescope even if the system cursor disappears. If no controller appears in **Settings**, check the layout for the Steam entry you launched and reconnect the controller. A hidden trainer does not appear in the **STEAM** menu, so check in **Settings** that your shortcut works before you launch a game.

## Controller Controls Inside the Overlay

| Input | Action |
|---|---|
| `View/Select + A` or `L1 + R1 + View/Select` | Toggle overlay visibility (default, configurable) |
| D-pad Up / Down | Move focus (Shift+Tab / Tab) |
| D-pad Left / Right | Decrement / increment focused value (Arrow Left/Right) |
| A / Start | Activate / confirm (Enter) |
| B | Cancel / close keyboard (Escape) |
| Y | Backspace |
| X | Open / close on-screen keyboard |
| L2 / R2 | Arrow Down / Arrow Up |
| L1 / R1 | Scroll list |

## Licenses of other projects

UniversalCheats contains loaders, libraries and a font by others, and downloads their translation models. [`files/LICENSES.txt`](files/LICENSES.txt) lists all of them with their licenses. The app shows it under **Licenses** in its settings. The source of the parts under the LGPL is beside our copies in [`files-1`](https://github.com/Gakomi/UniversalCheats/releases/tag/files-1).

## Building and Testing

```bash
cargo check --locked
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

For Windows cross-compilation from Linux:

```bash
cargo build --release --locked --target x86_64-pc-windows-gnu
```
