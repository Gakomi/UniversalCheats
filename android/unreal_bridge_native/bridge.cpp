// What the trainer can ask of an Unreal game besides its memory. Everything that
// is known about Unreal is in the trainer: src/bridges/unreal_android.
#include "hook.h"

#include "../cocos_bridge_native/memory.h"
#include "../unity_bridge_native/platform.h"
#include "../unity_bridge_native/trainer.h"

#include <cstdint>
#include <string>

namespace {

constexpr uint32_t LARGEST = 1024 * 1024;

bool receive_text(int socket, std::string& text) {
    uint32_t size;
    if (!memory::receive_all(socket, &size, 4) || size > LARGEST) return false;
    text.resize(size);
    return memory::receive_all(socket, &text[0], size);
}

bool answer(int socket, char what) {
    std::string text, out;
    switch (what) {
    case 'h': { // Hook an object
        struct __attribute__((packed)) {
            uint64_t object;
            uint32_t slot;
        } asked;
        if (!memory::receive_all(socket, &asked, sizeof asked)) return false;
        const char done = hook::install(asked.object, asked.slot);
        return memory::send_all(socket, &done, 1);
    }
    case 'q': { // How the hook is doing
        const uint32_t now[3] = {hook::state(), hook::slot(), hook::frames()};
        return memory::send_all(socket, now, sizeof now);
    }
    case 'u': { // Remove it
        hook::remove();
        const char done = 1;
        return memory::send_all(socket, &done, 1);
    }
    case 'l': { // Repeat these writes in every frame
        if (!receive_text(socket, text)) return false;
        const char done = hook::keep(text);
        return memory::send_all(socket, &done, 1);
    }
    case 'g': { // Do this in the next frame
        if (!receive_text(socket, text)) return false;
        const char result = hook::run(text, out, 1500);
        const auto size = uint32_t(out.size());
        return memory::send_all(socket, &result, 1) && memory::send_all(socket, &size, 4) && memory::send_all(socket, out.data(), size);
    }
    default: return false;
    }
}

const memory::Engine UNREAL{answer, hook::remove};

/// In a patched copy, the starter library loads this one after the game's own.
__attribute__((constructor)) void start() {
    if (trainer::token().empty()) return;
    platform::log("The trainer can look into this Unreal game.");
    memory::start(&UNREAL);
}

}

/// Android calls this in a debuggable game: am attach-agent PROCESS FILE=TOKEN.
/// It can do so again for another session, while the library stays loaded.
extern "C" __attribute__((visibility("default"))) int32_t Agent_OnAttach(void*, char* options, void*) {
    if (!options || options[0] != '/' || !trainer::token().empty()) return -1;
    memory::start(&UNREAL, options);
    return 0;
}
