// The Windows version of android/unity_bridge_native/platform.cpp. It only
// exists to test the bridge in real IL2CPP engines, which run under Wine.
#include "../../android/unity_bridge_native/platform.h"

#include <winsock2.h>
#include <ws2tcpip.h>

#include <windows.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace platform {

const char* const IL2CPP[] = {"GameAssembly.dll", nullptr};
const char* const MONO[] = {"mono-2.0-bdwgc.dll", nullptr};
const char* const UNITY[] = {"UnityPlayer.dll", nullptr};

void* library(const char* const* names) {
    for (; *names; names++)
        if (HMODULE found = GetModuleHandleA(*names)) return found;
    return nullptr;
}

void* symbol(void* library, const char* name) {
    return reinterpret_cast<void*>(GetProcAddress(static_cast<HMODULE>(library), name));
}

std::vector<Range> writable(const char* const* names) {
    std::vector<Range> found;
    auto* base = static_cast<char*>(library(names));
    if (!base) return found;
    auto* header = reinterpret_cast<IMAGE_NT_HEADERS*>(base + reinterpret_cast<IMAGE_DOS_HEADER*>(base)->e_lfanew);
    auto* section = IMAGE_FIRST_SECTION(header);
    for (int i = 0; i < header->FileHeader.NumberOfSections; i++)
        if (section[i].Characteristics & IMAGE_SCN_MEM_WRITE) {
            char* begin = base + section[i].VirtualAddress;
            found.push_back({begin, begin + (section[i].Misc.VirtualSize & ~size_t(7))});
        }
    return found;
}

int dial(uint16_t port) {
    static const bool started = [] {
        WSADATA data;
        return WSAStartup(MAKEWORD(2, 2), &data) == 0;
    }();
    SOCKET s = started ? socket(AF_INET, SOCK_STREAM, 0) : INVALID_SOCKET;
    if (s == INVALID_SOCKET) return -1;
    sockaddr_in to{};
    to.sin_family = AF_INET;
    to.sin_port = htons(port);
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (connect(s, reinterpret_cast<sockaddr*>(&to), sizeof to) != 0) {
        closesocket(s);
        return -1;
    }
    u_long on = 1;
    ioctlsocket(s, FIONBIO, &on);
    return int(s);
}

void hang_up(int socket) { closesocket(SOCKET(socket)); }

int wait(int socket, bool sending, int milliseconds) {
    WSAPOLLFD entry{SOCKET(socket), SHORT(sending ? POLLIN | POLLOUT : POLLIN), 0};
    if (WSAPoll(&entry, 1, milliseconds) <= 0) return 0;
    return (entry.revents & (POLLIN | POLLHUP | POLLERR) ? READABLE : 0) | (entry.revents & POLLOUT ? WRITABLE : 0);
}

static long moved(int count) { return count >= 0 ? count : WSAGetLastError() == WSAEWOULDBLOCK ? 0 : -1; }

long receive(int socket, char* data, size_t size) {
    const int count = recv(SOCKET(socket), data, int(size), 0);
    return count == 0 ? -1 : moved(count);
}

long send(int socket, const char* data, size_t size) { return moved(::send(SOCKET(socket), data, int(size), 0)); }

int64_t microseconds() {
    LARGE_INTEGER now, second;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&second);
    return int64_t(double(now.QuadPart) * 1e6 / double(second.QuadPart));
}

int64_t milliseconds() { return microseconds() / 1000; }
void sleep(int milliseconds) { Sleep(DWORD(milliseconds)); }

void log(const std::string& text) {
    fprintf(stderr, "UniversalCheats: %s\n", text.c_str());
    fflush(stderr);
}

std::string preferences() {
    const char* path = getenv("UNIVERSALCHEATS_PREFS");
    return path ? path : "";
}

}
