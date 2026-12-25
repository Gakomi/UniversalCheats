// Cocos2d-x 3 through the functions that the engine itself exports. No code of
// the game is changed: the engine is asked to run our function in its next
// frame, which it offers to other threads.
#pragma once
#include <functional>
#include <string>

namespace cocos {

struct Node;

/// The build ID that the linker wrote into the library which contains this
/// address, in hexadecimal. It changes with every build of the library.
std::string build_id(const void* inside);

/// Finds the engine's functions in the library. False if one is missing.
bool attach(void* library);

// The game must have created its director before any of these is called.

/// Runs "function" on the thread of the game, in its next frame.
void post(void (*function)());

// Only on the thread of the game:

/// The factor on all time in the game, or 0 if it does not look like one.
float speed();
void set_speed(float);

/// What the first word of all objects of a class points at.
const void* table(void* library, const char* mangled);
/// Visits the running scene, its children and theirs.
void each(const std::function<void(Node*, const void* table)>& visit);

}
