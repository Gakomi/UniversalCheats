// What a game has to describe. Cocos2d-x games are compiled and keep no names
// of their values, so every supported game has a source file of its own.
#pragma once
#include "../unity_bridge_native/text.h"

#include <cstdint>
#include <string>

namespace game {

/// Names of the library with the engine and the game.
extern const char* const LIBRARIES[];

/// Prepares everything that is known about the library. False if it is not
/// exactly the version that this file is about.
bool attach(void* library);
/// Whether the engine runs, so that functions can be posted to it. Any thread.
bool started();

// Only on the thread of the game:

/// Looks at what the player does. Called first in every frame while connected.
/// Returns whether a game is loaded.
bool playing();
/// All values except the speed, as members of a JSON object.
void write_state(std::string& out);

// Edits are those of RPG Maker games: gold, actor, stat and item.

/// Why this value cannot be changed for now, or null. Locks wait for it.
const char* busy(const Command&);
/// What the value is now. False if there is no such value.
bool read(const Command&, int64_t& value);
/// Returns an empty text, or why the value was not changed.
std::string apply(const Command&);

/// The game counts whole steps per frame and drops what exceeds ten of them.
constexpr double SLOWEST = 0.25, FASTEST = 10;

}
