// Runs small jobs on Unreal's game thread, between two frames.
//
// The trainer names one object of the game, its engine object. That object gets a
// copy of its table of virtual functions, in which every entry passes through
// thunks.S. No code of the game is changed, and the object gets its own table back
// when the trainer leaves.
#pragma once
#include <cstdint>
#include <string>

namespace hook {

enum State : uint8_t { OFF, LEARNING, READY, FAILED };

constexpr uint32_t SLOTS = 1024, UNKNOWN = UINT32_MAX;

/// Takes over the virtual functions of an object. `slot` is the function which the
/// game calls once per frame with the length of that frame, if it is known.
bool install(uint64_t object, uint32_t slot);
/// Gives the object its own table back and forgets all jobs.
void remove();
/// Also decides whether the function was found in the meantime.
State state();
uint32_t slot();
uint32_t frames();

/// What came out of a job. The last one is an answer of the network thread.
enum Result : uint8_t { DONE = 1, CHANGED = 2, INVALID = 3, LATE = 4 };

/// Runs a job in the next frame. A job starts with the memory it relies on, and
/// nothing happens if any of it has changed.
Result run(const std::string& job, std::string& out, int milliseconds);
/// Writes which are repeated in every frame, until the next call.
bool keep(const std::string& list);

}
