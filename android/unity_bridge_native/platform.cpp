// Android and Linux.
#include "platform.h"

#include <arpa/inet.h>
#include <cerrno>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <dlfcn.h>
#include <fcntl.h>
#include <link.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#ifdef __ANDROID__
#include <android/log.h>
#endif

namespace platform {

const char* const IL2CPP[] = {"libil2cpp.so", "GameAssembly.so", nullptr};
const char* const MONO[] = {"libmonobdwgc-2.0.so", "libmonosgen-2.0.so", "libmono.so", nullptr};
const char* const UNITY[] = {"libunity.so", "UnityPlayer.so", nullptr};

namespace {

struct Search {
    const char* name;
    std::string path;
    std::vector<Range> writable;
    bool found;
};

int visit(dl_phdr_info* info, size_t, void* data) {
    auto& search = *static_cast<Search*>(data);
    if (!info->dlpi_name) return 0;
    // Libraries may be loaded straight from the APK: base.apk!/lib/<abi>/x.so
    const char* slash = strrchr(info->dlpi_name, '/');
    if (strcmp(slash ? slash + 1 : info->dlpi_name, search.name) != 0) return 0;
    search.found = true;
    search.path = info->dlpi_name;
    Range sealed{};
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        if (part.p_type != PT_GNU_RELRO) continue;
        char* begin = reinterpret_cast<char*>(info->dlpi_addr + part.p_vaddr);
        sealed = {begin, begin + part.p_memsz};
    }
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        if (part.p_type != PT_LOAD || !(part.p_flags & PF_W)) continue;
        char* begin = reinterpret_cast<char*>(info->dlpi_addr + part.p_vaddr);
        char* end = begin + part.p_memsz;
        // The linker seals whole pages at the start of a segment.
        if (sealed.begin >= begin && sealed.begin < end) {
            const auto page = static_cast<uintptr_t>(sysconf(_SC_PAGESIZE));
            begin = reinterpret_cast<char*>((reinterpret_cast<uintptr_t>(sealed.end) + page - 1) & ~(page - 1));
        }
        // Pointers are aligned.
        const uintptr_t step = sizeof(void*) - 1;
        begin = reinterpret_cast<char*>((reinterpret_cast<uintptr_t>(begin) + step) & ~step);
        end = reinterpret_cast<char*>(reinterpret_cast<uintptr_t>(end) & ~step);
        if (begin < end) search.writable.push_back({begin, end});
    }
    return 1;
}

Search look(const char* name) {
    Search search{name, {}, {}, false};
    dl_iterate_phdr(visit, &search);
    return search;
}

}

void* library(const char* const* names) {
    for (; *names; names++) {
        if (void* handle = dlopen(*names, RTLD_NOLOAD | RTLD_NOW)) return handle;
        auto search = look(*names);
        if (search.found)
            if (void* handle = dlopen(search.path.c_str(), RTLD_NOLOAD | RTLD_NOW)) return handle;
    }
    return nullptr;
}

void* symbol(void* library, const char* name) { return dlsym(library, name); }

std::vector<Range> writable(const char* const* names) {
    for (; *names; names++) {
        auto search = look(*names);
        if (search.found) return search.writable;
    }
    return {};
}

int dial(uint16_t port) {
    int s = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (s < 0) return -1;
    sockaddr_in to{};
    to.sin_family = AF_INET;
    to.sin_port = htons(port);
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (connect(s, reinterpret_cast<sockaddr*>(&to), sizeof to) != 0) {
        close(s);
        return -1;
    }
    int on = 1;
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &on, sizeof on);
    fcntl(s, F_SETFL, fcntl(s, F_GETFL) | O_NONBLOCK);
    return s;
}

void hang_up(int socket) { close(socket); }

int wait(int socket, bool sending, int milliseconds) {
    pollfd entry{socket, static_cast<short>(sending ? POLLIN | POLLOUT : POLLIN), 0};
    if (poll(&entry, 1, milliseconds) <= 0) return 0;
    // An error is noticed by the next read.
    return (entry.revents & (POLLIN | POLLHUP | POLLERR) ? READABLE : 0) | (entry.revents & POLLOUT ? WRITABLE : 0);
}

static long moved(ssize_t count) {
    if (count >= 0) return static_cast<long>(count);
    return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR ? 0 : -1;
}

long receive(int socket, char* data, size_t size) {
    ssize_t count = recv(socket, data, size, 0);
    return count == 0 ? -1 : moved(count);
}

long send(int socket, const char* data, size_t size) { return moved(::send(socket, data, size, MSG_NOSIGNAL)); }

int64_t microseconds() {
    timespec now{};
    clock_gettime(CLOCK_MONOTONIC, &now);
    return int64_t(now.tv_sec) * 1000000 + now.tv_nsec / 1000;
}

int64_t milliseconds() { return microseconds() / 1000; }

void sleep(int milliseconds) { usleep(static_cast<useconds_t>(milliseconds) * 1000); }

void log(const std::string& text) {
#ifdef __ANDROID__
    __android_log_write(ANDROID_LOG_INFO, "UniversalCheats", text.c_str());
#else
    fprintf(stderr, "UniversalCheats: %s\n", text.c_str());
#endif
}

std::string preferences() {
#ifdef __ANDROID__
    char name[256] = "";
    if (FILE* file = fopen("/proc/self/cmdline", "re")) {
        size_t size = fread(name, 1, sizeof name - 1, file);
        name[size] = 0;
        fclose(file);
    }
    // A game can run in a process such as com.example.game:unity.
    if (char* colon = strchr(name, ':')) *colon = 0;
    if (!*name || strchr(name, '/')) return {};
    const std::string package = name;
    // Each Android user, such as a work profile, has 100000 IDs.
    const std::string folders[] = {"/data/user/" + std::to_string(getuid() / 100000) + "/", "/data/data/"};
    for (const auto& folder : folders)
        for (const char* suffix : {".v2.playerprefs.xml", ".xml"}) {
            auto path = folder + package + "/shared_prefs/" + package + suffix;
            if (access(path.c_str(), R_OK) == 0) return path;
        }
    return {};
#else
    const char* path = getenv("UNIVERSALCHEATS_PREFS");
    return path ? path : "";
#endif
}

}
