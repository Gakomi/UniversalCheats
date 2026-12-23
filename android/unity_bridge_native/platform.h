// What differs between systems. The Windows version is in tests/unity_native
// and only exists to test the bridge inside real Windows games.
#pragma once
#include <cstdint>
#include <string>
#include <vector>

namespace platform {

struct Range {
    char* begin;
    char* end;
};

/// Null-terminated lists of file names, in order of preference.
extern const char* const IL2CPP[];
extern const char* const MONO[];
extern const char* const UNITY[];

/// The first of these libraries that the game has loaded. Never loads one.
void* library(const char* const* names);
void* symbol(void* library, const char* name);
/// Data the library can write to, without what the linker made read-only.
std::vector<Range> writable(const char* const* names);

/// A non-blocking connection to this device, or -1.
int dial(uint16_t port);
void hang_up(int socket);
/// Waits for data, or for room to send. Returns READABLE and WRITABLE bits.
enum { READABLE = 1, WRITABLE = 2 };
int wait(int socket, bool sending, int milliseconds);
/// Bytes moved, 0 if it would block, or -1 when the connection is over.
long receive(int socket, char* data, size_t size);
long send(int socket, const char* data, size_t size);

int64_t milliseconds();
int64_t microseconds();
void sleep(int milliseconds);
void log(const std::string& text);
/// The file where Unity keeps PlayerPrefs, or an empty string.
std::string preferences();

}
