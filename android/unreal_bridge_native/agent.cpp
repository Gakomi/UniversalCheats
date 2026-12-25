// Passes the memory of a game on to the trainer from outside, where Android
// allows that: for root, and with run-as for a debuggable game.
//
//   agent PROCESS < token
#include "../cocos_bridge_native/memory.h"

#include <cstdio>
#include <cstdlib>
#include <string>

int main(int count, char** arguments) {
    std::string token;
    const int process = count == 2 ? atoi(arguments[1]) : 0;
    char line[128] = "";
    // Not an argument, as those are visible to other programs.
    if (process <= 0 || !fgets(line, sizeof line, stdin)) {
        fputs("Usage: agent PROCESS < token\n", stderr);
        return 2;
    }
    token = line;
    while (!token.empty() && token.back() <= ' ') token.pop_back();
    if (memory::serve(process, token)) return 0;
    fputs("No trainer is listening.\n", stderr);
    return 1;
}
