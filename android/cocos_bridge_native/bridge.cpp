// Runs inside a Cocos2d-x game on Android. See README.md.
#include "cocos.h"
#include "game.h"

#include "../unity_bridge_native/platform.h"
#include "../unity_bridge_native/trainer.h"

#include <map>
#include <optional>

namespace {

trainer::Link& shared = trainer::link();

struct Lock {
    Command edit;
    /// What the game made of the value, which can be less than was asked for.
    std::optional<int64_t> held;
    bool failed = false;
};

/// State of a connection, used on the thread of the game only.
struct State {
    uint32_t session = 0;
    std::map<std::string, Lock> locks;
    std::string errors, sent;
    int64_t next = 0, repeat = 0;
    float speed = 0; // 0 if the game's own speed is untouched
};
State& state = *new State;

/// Our function is in the queue of the engine or running.
std::atomic<bool> running{false};

void report(const std::string& error) {
    state.errors += "{\"type\":\"error\",\"message\":";
    quote(state.errors, error);
    state.errors += "}\n";
}

void set_speed(double speed) {
    if (!(speed >= game::SLOWEST && speed <= game::FASTEST)) return report("This speed is not possible.");
    if (!(cocos::speed() > 0)) return report("The speed of this game cannot be changed.");
    state.speed = speed == 1 ? 0 : float(speed);
    cocos::set_speed(float(speed));
}

void run(const Command& command, bool playing) {
    if (command.cmd == "set_speed") return set_speed(command.speed);
    if (!command.op.empty()) {
        const std::string key = command.type + '\n' + command.id + '\n' + command.field + '\n' + command.index;
        if (command.op == "unlock") {
            state.locks.erase(key);
            return;
        }
        Lock& lock = state.locks[key];
        // The trainer sends a lock again if the value is not what was asked for.
        if (lock.edit.value == command.value) return;
        lock = {command, {}, false};
        return;
    }
    if (command.type.empty() || command.type == "hotkey") return;
    const char* reason = playing ? game::busy(command) : "Load a save first.";
    const std::string error = reason ? reason : game::apply(command);
    if (!error.empty()) report(error);
}

void hold() {
    for (auto& [key, lock] : state.locks) {
        int64_t value;
        if (lock.failed || game::busy(lock.edit) || !game::read(lock.edit, value) || lock.held == value) continue;
        const std::string error = game::apply(lock.edit);
        if (!error.empty()) {
            lock.failed = true;
            report(error);
        } else if (game::read(lock.edit, value)) {
            lock.held = value;
        }
    }
}

void frame() {
    std::deque<Command> commands;
    {
        std::lock_guard<std::mutex> guard(shared.lock);
        commands.swap(shared.commands);
    }
    const bool playing = game::playing();
    for (const auto& command : commands) run(command, playing);
    if (playing) hold();
    if (state.speed > 0 && cocos::speed() > 0 && cocos::speed() != state.speed) cocos::set_speed(state.speed);

    const int64_t now = platform::milliseconds();
    if (!commands.empty()) state.next = 0;
    if (now < state.next && state.errors.empty()) return;
    std::lock_guard<std::mutex> guard(shared.lock);
    if (!shared.latest.empty()) return; // The previous one is still waiting.
    if (now >= state.next) {
        state.next = now + 350;
        std::string text = "{\"type\":\"waiting\"}\n";
        if (playing) {
            const float speed = cocos::speed();
            text = "{\"type\":\"snapshot\",\"state\":{\"speed\":" + (speed > 0 ? show(double(speed), true) : "null") + ",";
            game::write_state(text);
            text += "}}\n";
        }
        // Silence would mean that Android has stopped the game.
        if (text != state.sent || now >= state.repeat) {
            state.repeat = now + 700;
            shared.latest = state.sent = std::move(text);
        }
    }
    shared.latest += state.errors;
    state.errors.clear();
}

/// Runs in every frame while connected, and once more to clean up.
void tick() {
    const uint32_t session = shared.session;
    if (state.session != session) {
        if (state.speed > 0) cocos::set_speed(1);
        state = {};
        state.session = session;
    }
    if (!(session & 1)) {
        running = false;
        return;
    }
    frame();
    cocos::post(tick);
}

class Entrance : public trainer::Host {
public:
    void step() override {
        const int64_t now = platform::milliseconds();
        if (now < next) return;
        next = now + 100;
        if (game::started() && !running.exchange(true)) cocos::post(tick);
    }

    // Android stops the thread of the game while another app is open.
    std::string quiet() override { return "{\"type\":\"beat\"}\n"; }

private:
    int64_t next = 0;
};

}

void start_game() { trainer::start(*new Entrance); }
