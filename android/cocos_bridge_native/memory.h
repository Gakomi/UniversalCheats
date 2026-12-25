// Lets the trainer read and change the memory of a game of which nothing is
// known. Searching, locks and everything else happen in the trainer, so that
// they can improve without patching the game again.
#pragma once
#include <cstddef>
#include <cstdint>
#include <string>
#include <sys/types.h>

namespace memory {

/// What the bridge of an engine can do besides copying memory.
struct Engine {
    /// Answers a question that is only known here. False ends the connection.
    bool (*answer)(int socket, char what);
    /// The trainer is gone.
    void (*left)();
};

/// Starts the network thread, which looks for the trainer again and again. With a
/// token of its own instead of the patched one it only does so for one session.
void start(const Engine* engine = nullptr, const std::string& token = {});
/// Serves the memory of another process until the trainer or that process is
/// gone. False if no trainer listens.
bool serve(pid_t process, const std::string& token);

bool send_all(int socket, const void* data, size_t size);
bool receive_all(int socket, void* data, size_t size);
/// The kernel copies, so memory that is gone is an error instead of a crash.
size_t copy(bool write, uint64_t address, void* data, size_t size);

}
