// Runs when the starter library loads this one, after the game's own library.
#include "game.h"
#include "memory.h"

#include "../unity_bridge_native/platform.h"

/// In bridge.cpp.
void start_game();

namespace {

/// Whether this is a game whose values are known by name.
bool known() {
#ifdef __LP64__
    void* library = platform::library(game::LIBRARIES);
    return library && game::attach(library);
#else
    return false;
#endif
}

__attribute__((constructor)) void start() {
    if (known()) {
        platform::log("The values of this game are known.");
        start_game();
    } else {
        platform::log("Any other game. Its memory can be searched.");
        memory::start();
    }
}

}
