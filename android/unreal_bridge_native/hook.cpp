#include "hook.h"

#include "../cocos_bridge_native/memory.h"
#include "../unity_bridge_native/platform.h"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <link.h>
#include <memory>
#include <mutex>
#include <sys/syscall.h>
#include <unistd.h>
#include <vector>

extern "C" {
/// In thunks.S.
extern const char universalcheats_thunks[] __attribute__((visibility("hidden")));
__attribute__((visibility("hidden"), used)) void* universalcheats_enter(uint32_t index, float delta);
}

namespace hook {
namespace {

#ifdef __x86_64__
constexpr size_t THUNK = 16;
#else
constexpr size_t THUNK = 8;
#endif
/// The offset to the whole object and its type come before the functions.
constexpr size_t BEFORE = 2;

struct Table {
    void* before[BEFORE];
    void* functions[SLOTS];
};

/// Code of all loaded libraries. The linker knows it better than /proc/self/maps,
/// where another processor's code is only data while Android translates it.
int visit(dl_phdr_info* info, size_t, void* data) {
    auto& code = *static_cast<std::vector<platform::Range>*>(data);
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        if (part.p_type != PT_LOAD || !(part.p_flags & PF_X)) continue;
        char* begin = reinterpret_cast<char*>(info->dlpi_addr + part.p_vaddr);
        code.push_back({begin, begin + part.p_memsz});
    }
    return 0;
}

/// What was seen of one virtual function while the right one is not known yet.
struct Seen {
    uint32_t calls;
    long thread;
    bool wrong;
    double sum;
    int64_t first, last;
};

/// Both tables stay forever, as a thread may be about to use them.
struct Hooked {
    uint64_t object;
    uint64_t original;
    uint32_t count;
    void* functions[SLOTS];
    Table table;
    Seen seen[SLOTS];
};

std::mutex guard;
std::atomic<Hooked*> hooked{nullptr};
std::atomic<uint32_t> chosen{UNKNOWN}, frame_count{0};
std::atomic<long> game_thread{0};
std::atomic<uint8_t> current{OFF};
int64_t began = 0;

struct Job {
    std::string in, out;
    Result result = LATE;
    bool started = false, done = false;
};
std::mutex jobs_guard;
std::condition_variable finished;
std::shared_ptr<Job> waiting;
std::string standing;
std::atomic<bool> work{false};

long self() { return syscall(SYS_gettid); }

/// Reads the parts of a job. After the end everything is zero and `ok` is false.
struct Reader {
    const char* at;
    const char* end;
    bool ok = true;

    const char* bytes(size_t size) {
        if (!ok || size > size_t(end - at)) {
            ok = false;
            return nullptr;
        }
        const char* from = at;
        at += size;
        return from;
    }
    template <typename T> T next() {
        T value{};
        if (const char* from = bytes(sizeof value)) memcpy(&value, from, sizeof value);
        return value;
    }
};

/// Whether the memory a job relies on is still the same.
bool holds(Reader& in) {
    bool same = true;
    for (auto count = in.next<uint32_t>(); in.ok && count > 0; count--) {
        const auto address = in.next<uint64_t>(), wanted = in.next<uint64_t>();
        const auto size = in.next<uint32_t>();
        uint64_t now = 0;
        if (size > sizeof now) in.ok = false;
        if (in.ok && same) same = memory::copy(false, address, &now, size) == size && now == wanted;
    }
    return same && in.ok;
}

/// Writes only what is different, so that untouched pages stay as they are.
bool put(uint64_t address, const char* bytes, uint32_t size) {
    char now[256];
    if (size <= sizeof now && memory::copy(false, address, now, size) == size && memcmp(now, bytes, size) == 0) return true;
    return memory::copy(true, address, const_cast<char*>(bytes), size) == size;
}

Result write(Reader& in) {
    const bool same = holds(in);
    bool done = true;
    for (auto count = in.next<uint32_t>(); in.ok && count > 0; count--) {
        const auto address = in.next<uint64_t>();
        const auto size = in.next<uint32_t>();
        const char* bytes = in.bytes(size);
        if (same && bytes) done &= put(address, bytes, size);
    }
    return !in.ok ? INVALID : same && done ? DONE : CHANGED;
}

/// Calls UObject::ProcessEvent, a virtual function itself.
Result call(Reader& in, std::string& out) {
    const bool same = holds(in);
    const auto object = in.next<uint64_t>(), function = in.next<uint64_t>();
    const auto index = in.next<uint32_t>(), size = in.next<uint32_t>();
    const char* bytes = in.bytes(size);
    if (!in.ok || index >= SLOTS) return INVALID;
    if (!same) return CHANGED;
    void* const target = reinterpret_cast<void*>(uintptr_t(object));
    void* const* table = nullptr;
    if (memory::copy(false, object, &table, sizeof table) != sizeof table) return CHANGED;
    void* event = nullptr;
    if (memory::copy(false, uint64_t(uintptr_t(table + index)), &event, sizeof event) != sizeof event || !event) return CHANGED;
    // Parameters can need the alignment of vectors.
    std::vector<max_align_t> room((size + sizeof(max_align_t) - 1) / sizeof(max_align_t) + 1);
    memcpy(room.data(), bytes, size);
    reinterpret_cast<void (*)(void*, void*, void*)>(event)(target, reinterpret_cast<void*>(uintptr_t(function)), room.data());
    out.assign(reinterpret_cast<char*>(room.data()), size);
    return DONE;
}

void frame() {
    frame_count.fetch_add(1, std::memory_order_relaxed);
    if (!work.load(std::memory_order_acquire)) return;
    std::shared_ptr<Job> job;
    std::string list;
    {
        std::lock_guard<std::mutex> lock(jobs_guard);
        job.swap(waiting);
        if (job) job->started = true;
        list = standing;
        work = !list.empty();
    }
    if (job) {
        Reader in{job->in.data(), job->in.data() + job->in.size()};
        const auto kind = in.next<uint8_t>();
        const Result result = kind == 1 ? write(in) : kind == 2 ? call(in, job->out) : INVALID;
        std::lock_guard<std::mutex> lock(jobs_guard);
        job->result = result;
        job->done = true;
        finished.notify_all();
    }
    Reader in{list.data(), list.data() + list.size()};
    for (auto count = in.next<uint32_t>(); in.ok && count > 0; count--) write(in);
}

/// The function which gets the length of a frame, as often as there are frames:
/// the sum of what it was given is the time that has passed.
uint32_t find(const Hooked& hook) {
    uint32_t best = UNKNOWN;
    double least = 0.15;
    for (uint32_t i = 0; i < hook.count; i++) {
        const auto& seen = hook.seen[i];
        const double passed = double(seen.last - seen.first) / 1e6;
        if (seen.calls < 12 || seen.wrong || passed < 0.4) continue;
        const double error = seen.sum > passed ? seen.sum / passed - 1 : 1 - seen.sum / passed;
        if (error < least) {
            least = error;
            best = i;
        }
    }
    return best;
}

void restore(const Hooked& hook) {
    uint64_t now = 0;
    const uint64_t own = uintptr_t(hook.table.functions);
    // Only if nothing else has replaced it in the meantime.
    if (memory::copy(false, hook.object, &now, sizeof(void*)) != sizeof(void*) || now != own) return;
    void* original = reinterpret_cast<void*>(uintptr_t(hook.original));
    memory::copy(true, hook.object, &original, sizeof original);
}

/// All functions but the chosen one go straight to the game again.
void settle(Hooked& hook, uint32_t index, long thread) {
    game_thread = thread;
    chosen = index;
    for (uint32_t i = 0; i < hook.count; i++)
        if (i != index) __atomic_store_n(&hook.table.functions[i], hook.functions[i], __ATOMIC_RELEASE);
    current = READY;
}

void* enter(uint32_t index, float delta) {
    Hooked* const hook = hooked.load(std::memory_order_acquire);
    void* const target = hook->functions[index];
    const auto state = current.load(std::memory_order_acquire);
    if (state == READY) {
        if (index != chosen.load(std::memory_order_relaxed)) return target;
        const long thread = self();
        long known = game_thread.load(std::memory_order_relaxed);
        if (known == 0) game_thread.compare_exchange_strong(known, thread), known = game_thread;
        thread_local bool busy = false;
        if (thread != known || busy) return target;
        busy = true;
        frame();
        busy = false;
    } else if (state == LEARNING) {
        const int64_t now = platform::microseconds();
        const long thread = self();
        std::lock_guard<std::mutex> lock(guard);
        auto& seen = hook->seen[index];
        if (seen.calls++ == 0) {
            seen.thread = thread;
            seen.first = now;
            // Its length was over before this call.
            seen.sum = 0;
        } else {
            seen.sum += delta;
        }
        seen.last = now;
        // Also false for what is not a number.
        if (seen.thread != thread || !(delta > 0 && delta <= 5)) seen.wrong = true;
    }
    return target;
}

}

bool install(uint64_t object, uint32_t index) {
    remove();
    uint64_t original = 0;
    if (memory::copy(false, object, &original, sizeof(void*)) != sizeof(void*) || original % sizeof(void*) != 0) return false;
    auto* const hook = new Hooked{};
    hook->object = object;
    hook->original = original;
    // What follows the functions is copied as well, but never as a function.
    const size_t before = BEFORE * sizeof(void*);
    if (original < before) return false;
    if (memory::copy(false, original - before, hook->table.before, before) != before) return false;
    const size_t size = memory::copy(false, original, hook->functions, sizeof hook->functions);
    std::vector<platform::Range> ranges;
    dl_iterate_phdr(visit, &ranges);
    for (; hook->count < size / sizeof(void*); hook->count++) {
        const auto address = reinterpret_cast<char*>(hook->functions[hook->count]);
        bool code = false;
        for (const auto& range : ranges) code |= range.begin <= address && address < range.end;
        if (!code) break;
    }
    if (hook->count < 16 || (index != UNKNOWN && index >= hook->count)) return false;
    for (uint32_t i = 0; i < SLOTS; i++)
        hook->table.functions[i] = i < hook->count ? const_cast<char*>(universalcheats_thunks) + i * THUNK : hook->functions[i];
    std::lock_guard<std::mutex> lock(guard);
    frame_count = 0;
    game_thread = 0;
    chosen = UNKNOWN;
    began = platform::milliseconds();
    hooked = hook;
    current = LEARNING;
    // The thread is noted in its first call.
    if (index != UNKNOWN) settle(*hook, index, 0);
    void* own = hook->table.functions;
    if (memory::copy(true, object, &own, sizeof own) == sizeof own) return true;
    current = FAILED;
    return false;
}

void remove() {
    {
        std::lock_guard<std::mutex> lock(guard);
        if (current == LEARNING || current == READY) restore(*hooked);
        current = OFF;
    }
    std::lock_guard<std::mutex> lock(jobs_guard);
    waiting = nullptr;
    standing.clear();
    work = false;
}

State state() {
    std::lock_guard<std::mutex> lock(guard);
    if (current == LEARNING) {
        Hooked& hook = *hooked;
        const uint32_t index = find(hook);
        if (index != UNKNOWN) {
            settle(hook, index, hook.seen[index].thread);
        } else if (platform::milliseconds() - began > 20000) {
            restore(hook);
            current = FAILED;
        }
    }
    return State(current.load());
}

uint32_t slot() { return chosen; }
uint32_t frames() { return frame_count; }

Result run(const std::string& text, std::string& out, int milliseconds) {
    if (current != READY) return LATE;
    auto job = std::make_shared<Job>();
    job->in = text;
    std::unique_lock<std::mutex> lock(jobs_guard);
    waiting = job;
    work = true;
    const auto over = [&] { return job->done; };
    finished.wait_for(lock, std::chrono::milliseconds(milliseconds), over);
    if (!job->started) {
        waiting = nullptr;
        return LATE;
    }
    // A function of the game takes as long as it takes.
    finished.wait_for(lock, std::chrono::seconds(20), over);
    if (!job->done) return LATE;
    out = job->out;
    return job->result;
}

bool keep(const std::string& list) {
    Reader in{list.data(), list.data() + list.size()};
    std::lock_guard<std::mutex> lock(jobs_guard);
    standing = in.next<uint32_t>() == 0 ? "" : list;
    if (!standing.empty()) work = true;
    return in.ok && current == READY;
}

}

void* universalcheats_enter(uint32_t index, float delta) { return hook::enter(index, delta); }
