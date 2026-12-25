// The connection to the trainer, which listens on 127.0.0.1:18492. Both sides
// send lines with one JSON object each.
#pragma once
#include "text.h"

#include <atomic>
#include <cstdint>
#include <deque>
#include <mutex>
#include <string>

namespace trainer {

/// Shared by the network thread and the thread of the game.
struct Link {
    std::mutex lock;
    std::deque<Command> commands;
    /// What to send next, with line breaks. Empty once it is on its way.
    std::string latest;
    /// Counts connections. Odd while connected.
    std::atomic<uint32_t> session{0};
};
/// Never destroyed, as both threads may still run while the game exits.
Link& link();

/// What a bridge does on the network thread.
struct Host {
    virtual ~Host() = default;
    /// Called many times per second while the trainer is connected.
    virtual void step() = 0;
    /// The line to send when the game was silent for a second.
    virtual std::string quiet() = 0;
};

constexpr uint16_t PORT = 18492;
/// What the patcher wrote into this library, or an empty text.
std::string token();

/// Starts the network thread, which connects again whenever it has to.
void start(Host& host);

}
