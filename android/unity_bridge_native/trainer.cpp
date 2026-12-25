#include "trainer.h"

#include "platform.h"

#include <cstdlib>
#include <pthread.h>

// The APK patcher writes the session token over this text. It is volatile so
// that the compiler reads it from the file instead of remembering it.
extern "C" __attribute__((used)) const volatile char universalcheats_token[50] = "/@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@";

namespace trainer {

Link& link() {
    static Link& link = *new Link;
    return link;
}

std::string token() {
    std::string text;
    for (size_t i = 0; universalcheats_token[i]; i++) text += universalcheats_token[i];
    if (text[1] != '@') return text;
    const char* given = getenv("UNIVERSALCHEATS_SESSION");
    return given ? given : "";
}

namespace {

constexpr size_t MAX_COMMANDS = 2048;
constexpr int64_t SECOND = 1000;

void open_session(bool open) {
    Link& shared = link();
    std::lock_guard<std::mutex> guard(shared.lock);
    if ((shared.session & 1) == open) return;
    shared.commands.clear();
    shared.latest.clear();
    shared.session++;
}

// False if the trainer sent more than the game can handle.
bool receive_lines(std::string& in) {
    Link& shared = link();
    size_t begin = 0;
    for (size_t end; (end = in.find('\n', begin)) != std::string::npos; begin = end + 1) {
        Command command;
        if (!parse(in.substr(begin, end - begin), command)) continue;
        std::lock_guard<std::mutex> guard(shared.lock);
        if (shared.commands.size() >= MAX_COMMANDS) return false;
        shared.commands.push_back(std::move(command));
    }
    in.erase(0, begin);
    return in.size() <= 65536;
}

void talk(int socket, const std::string& token, Host& host) {
    Link& shared = link();
    std::string in, out = token + "\n";
    size_t sent = 0;
    const int64_t start = platform::milliseconds();
    int64_t spoke = start;
    bool open = false;
    char part[16384];
    for (;;) {
        const int ready = platform::wait(socket, sent < out.size(), 30);
        const int64_t now = platform::milliseconds();
        if (ready & platform::READABLE) {
            const long size = platform::receive(socket, part, sizeof part);
            if (size < 0) return;
            in.append(part, size_t(size));
        }
        // Another program on this port, or an older trainer, hangs up at once.
        if (!open && (!in.empty() || now - start > 300)) {
            open = true;
            open_session(true);
        }
        if (open) {
            if (!receive_lines(in)) return;
            host.step();
        }
        if (sent == out.size()) {
            out.clear();
            sent = 0;
            {
                std::lock_guard<std::mutex> guard(shared.lock);
                out.swap(shared.latest);
            }
            if (out.empty() && open && now - spoke >= SECOND) out = host.quiet();
            if (!out.empty()) spoke = now;
        }
        if (sent < out.size()) {
            const long size = platform::send(socket, out.data() + sent, out.size() - sent);
            if (size < 0) return;
            sent += size_t(size);
        }
    }
}

void* serve(void* host) {
    const std::string session = token();
    if (session.empty()) return nullptr;
    // The game has just begun to load its own libraries.
    platform::sleep(1000);
    for (;;) {
        const int socket = platform::dial(PORT);
        if (socket >= 0) {
            talk(socket, session, *static_cast<Host*>(host));
            open_session(false);
            platform::hang_up(socket);
        }
        platform::sleep(2000);
    }
}

}

void start(Host& host) {
    pthread_t thread;
    if (pthread_create(&thread, nullptr, serve, &host) == 0) pthread_detach(thread);
}

}
