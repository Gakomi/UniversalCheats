#include "memory.h"

#include "clock.h"

#include "../unity_bridge_native/platform.h"
#include "../unity_bridge_native/trainer.h"

#include <algorithm>
#include <cerrno>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <link.h>
#include <pthread.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <unistd.h>

namespace {

std::atomic<Clock*> game_clock{nullptr};

}

/// Called by the starter library, which has the game's clock.
extern "C" __attribute__((visibility("default"))) void universalcheats_clock(Clock* value) { game_clock = value; }

namespace memory {
namespace {

const char* const GAME = "libuniversalcheats_main.so";
constexpr size_t PART = 256 * 1024, MOST_READS = 4096, MOST_WRITTEN = 64;

/// What an engine adds, and whose memory this is: another process for the agent.
const Engine* engine = nullptr;
pid_t process = 0;

/// What is copied out of the game, and what is written into it. Neither is on
/// the heap, where the trainer would find every value a second time.
struct {
    char part[PART];
    struct __attribute__((packed)) Read {
        uint64_t address;
        uint32_t size;
    } reads[MOST_READS];
    struct __attribute__((packed)) {
        uint64_t address;
        uint32_t size;
        char bytes[MOST_WRITTEN];
    } write;
} own;

// --- SHA-256, to prove on both sides that the token is known ------------------

struct Hash {
    uint32_t state[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};

    void block(const unsigned char* data) {
        static const uint32_t K[64] = {
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
            0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
            0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
            0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
            0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
            0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
        auto turn = [](uint32_t x, int by) { return x >> by | x << (32 - by); };
        uint32_t w[64];
        for (int i = 0; i < 16; i++) w[i] = uint32_t(data[4 * i]) << 24 | uint32_t(data[4 * i + 1]) << 16 | uint32_t(data[4 * i + 2]) << 8 | data[4 * i + 3];
        for (int i = 16; i < 64; i++)
            w[i] = w[i - 16] + (turn(w[i - 15], 7) ^ turn(w[i - 15], 18) ^ w[i - 15] >> 3) + w[i - 7]
                + (turn(w[i - 2], 17) ^ turn(w[i - 2], 19) ^ w[i - 2] >> 10);
        uint32_t s[8];
        memcpy(s, state, sizeof s);
        for (int i = 0; i < 64; i++) {
            const uint32_t a = s[7] + (turn(s[4], 6) ^ turn(s[4], 11) ^ turn(s[4], 25)) + ((s[4] & s[5]) ^ (~s[4] & s[6])) + K[i] + w[i];
            const uint32_t b = (turn(s[0], 2) ^ turn(s[0], 13) ^ turn(s[0], 22)) + ((s[0] & s[1]) ^ (s[0] & s[2]) ^ (s[1] & s[2]));
            memmove(s + 1, s, 7 * sizeof *s);
            s[4] += a;
            s[0] = a + b;
        }
        for (int i = 0; i < 8; i++) state[i] += s[i];
    }
};

std::string sha256(std::string text) {
    const uint64_t bits = text.size() * 8;
    text += char(0x80);
    while (text.size() % 64 != 56) text += '\0';
    for (int shift = 56; shift >= 0; shift -= 8) text += char(bits >> shift);
    Hash hash;
    for (size_t at = 0; at < text.size(); at += 64) hash.block(reinterpret_cast<const unsigned char*>(text.data()) + at);
    char out[65];
    for (int i = 0; i < 8; i++) snprintf(out + 8 * i, 9, "%08x", hash.state[i]);
    return out;
}

// --- The connection -----------------------------------------------------------

}

bool send_all(int socket, const void* data, size_t size) {
    auto* next = static_cast<const char*>(data);
    while (size > 0) {
        const ssize_t count = ::send(socket, next, size, MSG_NOSIGNAL);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return false;
        next += count;
        size -= size_t(count);
    }
    return true;
}

bool receive_all(int socket, void* data, size_t size) {
    auto* next = static_cast<char*>(data);
    while (size > 0) {
        const ssize_t count = recv(socket, next, size, 0);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return false;
        next += count;
        size -= size_t(count);
    }
    return true;
}

namespace {

bool receive_line(int socket, std::string& line) {
    line.clear();
    for (char next; line.size() < 256 && receive_all(socket, &next, 1); line += next)
        if (next == '\n') return true;
    return false;
}

/// Where the game's library is, with its variables.
struct Image {
    uintptr_t begin = 0, end = 0;
};

int visit(dl_phdr_info* info, size_t, void* data) {
    const char* slash = info->dlpi_name ? strrchr(info->dlpi_name, '/') : nullptr;
    if (!info->dlpi_name || strcmp(slash ? slash + 1 : info->dlpi_name, GAME) != 0) return 0;
    auto& image = *static_cast<Image*>(data);
    image.begin = UINTPTR_MAX;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        if (part.p_type != PT_LOAD) continue;
        image.begin = std::min(image.begin, uintptr_t(info->dlpi_addr + part.p_vaddr));
        image.end = std::max(image.end, uintptr_t(info->dlpi_addr + part.p_vaddr + part.p_memsz));
    }
    const auto page = uintptr_t(sysconf(_SC_PAGESIZE));
    image.begin &= ~(page - 1);
    image.end = (image.end + page - 1) & ~(page - 1);
    return 1;
}

/// Both sides show that they know the token without sending it. Any app could
/// listen on this port, and none of them may reach into the game.
bool greet(int socket, const std::string& token) {
    const timeval wait{3, 0}, forever{0, 0};
    setsockopt(socket, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait);
    setsockopt(socket, SOL_SOCKET, SO_SNDTIMEO, &wait, sizeof wait);
    unsigned char random[16];
    const int source = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    const bool filled = source >= 0 && read(source, random, sizeof random) == sizeof random;
    if (source >= 0) close(source);
    if (!filled) return false;
    std::string mine;
    for (unsigned char byte : random)
        for (int shift : {4, 0}) mine += "0123456789abcdef"[byte >> shift & 15];

    std::string answer = "universalcheats-memory 1 " + mine + "\n";
    if (!send_all(socket, answer.data(), answer.size()) || !receive_line(socket, answer)) return false;
    // Its own random text, then the proof.
    if (answer.size() != 32 + 1 + 64 || answer[32] != ' ') return false;
    const std::string both = mine + answer.substr(0, 32);
    const std::string expected = sha256("trainer " + token + both);
    int different = 0;
    for (size_t i = 0; i < 64; i++) different |= answer[33 + i] ^ expected[i];
    if (different) return false;

    Image image;
    dl_iterate_phdr(visit, &image);
    char about[320];
    snprintf(about, sizeof about, "%s {\"begin\":%llu,\"end\":%llu,\"own_begin\":%llu,\"own_end\":%llu,\"wide\":%s,\"pid\":%d,\"hook\":%s}\n",
             sha256("game " + token + both).c_str(), (unsigned long long)image.begin, (unsigned long long)image.end,
             (unsigned long long)uintptr_t(&own), (unsigned long long)uintptr_t(&own + 1), sizeof(void*) == 8 ? "true" : "false",
             int(process), engine ? "true" : "false");
    if (!send_all(socket, about, strlen(about))) return false;
    setsockopt(socket, SOL_SOCKET, SO_RCVTIMEO, &forever, sizeof forever);
    return true;
}

}

size_t copy(bool write, uint64_t address, void* data, size_t size) {
    if (address > UINTPTR_MAX) return 0;
    const iovec here{data, size}, there{reinterpret_cast<void*>(uintptr_t(address)), size};
    const long count = syscall(write ? SYS_process_vm_writev : SYS_process_vm_readv, long(process), &here, 1L, &there, 1L, 0L);
    return count > 0 ? size_t(count) : 0;
}

namespace {

/// Every part begins with its size. One that is shorter than it could be is the
/// last one of this answer. Small answers are sent together.
bool send_memory(int socket, uint32_t count) {
    size_t used = 0;
    for (uint32_t i = 0; i < count; i++) {
        auto [address, size] = own.reads[i];
        while (size > 0) {
            const uint32_t wanted = std::min<uint32_t>(size, PART - 4);
            if (used + 4 + wanted > PART) {
                if (!send_all(socket, own.part, used)) return false;
                used = 0;
            }
            const auto done = uint32_t(copy(false, address, own.part + used + 4, wanted));
            memcpy(own.part + used, &done, 4);
            used += 4 + done;
            if (done < wanted) break;
            address += done;
            size -= done;
        }
    }
    return send_all(socket, own.part, used);
}

bool send_maps(int socket) {
    std::string text;
    char name[32];
    snprintf(name, sizeof name, "/proc/%d/maps", int(process));
    const int file = open(name, O_RDONLY | O_CLOEXEC);
    char part[4096];
    for (ssize_t count; file >= 0 && (count = read(file, part, sizeof part)) > 0;) text.append(part, size_t(count));
    if (file >= 0) close(file);
    const auto size = uint32_t(text.size());
    return send_all(socket, &size, 4) && send_all(socket, text.data(), size);
}

bool answer(int socket) {
    char what;
    uint32_t count;
    if (!receive_all(socket, &what, 1)) return false;
    switch (what) {
    case 'm': return send_maps(socket);
    case 'r':
        if (!receive_all(socket, &count, 4) || count > MOST_READS || !receive_all(socket, own.reads, count * sizeof *own.reads)) return false;
        return send_memory(socket, count);
    case 'w': {
        auto& write = own.write;
        if (!receive_all(socket, &write, 12) || write.size > MOST_WRITTEN || !receive_all(socket, write.bytes, write.size)) return false;
        const char done = copy(true, write.address, write.bytes, write.size) == write.size;
        return send_all(socket, &done, 1);
    }
    case 's': {
        // Zero only asks whether the speed can be changed.
        float speed;
        if (!receive_all(socket, &speed, 4)) return false;
        Clock* const clock = game_clock;
        const char possible = clock && clock->asked;
        if (possible && speed >= 0.25f && speed <= 10) clock->speed = speed;
        return send_all(socket, &possible, 1);
    }
    default: return engine && engine->answer(socket, what);
    }
}

/// One connection, from the handshake until the trainer or the game is gone.
void talk(int socket, const std::string& token) {
    fcntl(socket, F_SETFL, fcntl(socket, F_GETFL) & ~O_NONBLOCK);
    if (greet(socket, token))
        while (answer(socket))
            if (process != getpid() && kill(process, 0) != 0 && errno == ESRCH) break;
    if (Clock* const clock = game_clock) clock->speed = 1;
    if (engine) engine->left();
    platform::hang_up(socket);
}

/// What the network thread needs. It frees this when it ends.
struct Session {
    std::string token;
    bool once;
};

void* serve(void* data) {
    auto* const session = static_cast<Session*>(data);
    if (!session->once) platform::sleep(1000);
    for (int missed = 0; !session->once || missed < 30; missed++) {
        const int socket = platform::dial(trainer::PORT);
        if (socket >= 0) {
            talk(socket, session->token);
            if (session->once) break;
        }
        platform::sleep(session->once ? 500 : 2000);
    }
    delete session;
    return nullptr;
}

}

bool serve(pid_t of, const std::string& token) {
    process = of;
    const int socket = platform::dial(trainer::PORT);
    if (socket < 0) return false;
    talk(socket, token);
    return true;
}

void start(const Engine* own_engine, const std::string& token) {
    process = getpid();
    engine = own_engine;
    auto* const session = new Session{token.empty() ? trainer::token() : token, !token.empty()};
    pthread_t thread;
    if (!session->token.empty() && pthread_create(&thread, nullptr, serve, session) == 0) pthread_detach(thread);
    else delete session;
}

}
