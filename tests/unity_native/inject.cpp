// Starts a copy of a Windows game with the test build of the bridge inside.
//
//   inject.exe FULL_PATH_OF_BRIDGE_DLL GAME.exe [arguments...]
#include <windows.h>

#include <cstdio>
#include <string>

int main(int count, char** arguments) {
    if (count < 3) return 2;
    std::string line;
    for (int i = 2; i < count; i++) line += std::string(i > 2 ? " " : "") + "\"" + arguments[i] + "\"";
    STARTUPINFOA start{};
    start.cb = sizeof start;
    start.dwFlags = STARTF_USESTDHANDLES;
    start.hStdOutput = start.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    PROCESS_INFORMATION game{};
    if (!CreateProcessA(nullptr, line.data(), nullptr, nullptr, TRUE, 0, nullptr, nullptr, &start, &game)) {
        fprintf(stderr, "cannot start the game: %lu\n", GetLastError());
        return 1;
    }
    // Some games do not start if a library is added before they have begun.
    WaitForSingleObject(game.hProcess, 8000);
    const std::string bridge = arguments[1];
    void* text = VirtualAllocEx(game.hProcess, nullptr, bridge.size() + 1, MEM_COMMIT, PAGE_READWRITE);
    WriteProcessMemory(game.hProcess, text, bridge.c_str(), bridge.size() + 1, nullptr);
    auto load = reinterpret_cast<LPTHREAD_START_ROUTINE>(reinterpret_cast<void*>(GetProcAddress(GetModuleHandleA("kernel32"), "LoadLibraryA")));
    HANDLE thread = CreateRemoteThread(game.hProcess, nullptr, 0, load, text, 0, nullptr);
    WaitForSingleObject(thread, INFINITE);
    DWORD loaded = 0;
    GetExitCodeThread(thread, &loaded);
    fprintf(stderr, "bridge %s\n", loaded ? "loaded" : "NOT loaded");
    WaitForSingleObject(game.hProcess, INFINITE);
    DWORD result = 0;
    GetExitCodeProcess(game.hProcess, &result);
    fprintf(stderr, "the game ended with %lx\n", result);
    return int(result);
}
