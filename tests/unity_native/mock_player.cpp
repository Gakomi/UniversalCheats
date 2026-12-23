// Stands in for Unity itself. Built as UnityPlayer.so, and with MAIN defined as
// the program that starts it.
//
//   player RUNTIME.so UnityPlayer.so BRIDGE.so
#include <dlfcn.h>
#include <cstdio>
#include <unistd.h>

#ifdef MAIN

int main(int count, char** files) {
    if (count != 4) return 2;
    // On Android the bridge comes first, too.
    void* bridge = dlopen(files[3], RTLD_NOW);
    if (!bridge) return fprintf(stderr, "%s\n", dlerror()), 1;
    void* player = dlopen(files[2], RTLD_NOW);
    if (!player) return fprintf(stderr, "%s\n", dlerror()), 1;
    reinterpret_cast<void (*)(const char*)>(dlsym(player, "run"))(files[1]);
}

#else

struct Method;
// Unity looks up the functions of Mono by name and keeps them like this.
using Invoke = void* (*)(Method*, void*, void**, void**);
volatile Invoke invoke;

extern "C" void run(const char* runtime) {
    usleep(500000);
    void* library = dlopen(runtime, RTLD_NOW);
    if (!library) {
        fprintf(stderr, "%s\n", dlerror());
        return;
    }
    auto start = reinterpret_cast<void (*)()>(dlsym(library, "mock_start"));
    // A runtime without its usual functions, as in a protected game.
    while (!start) usleep(10000);
    start();
    auto frame = reinterpret_cast<int (*)()>(dlsym(library, "mock_frame"));
    Method* tasks = reinterpret_cast<Method* (*)()>(dlsym(library, "mock_tasks"))();
    void* found = dlsym(library, "mono_runtime_invoke");
    if (!found) found = dlsym(library, "il2cpp_runtime_invoke");
    invoke = reinterpret_cast<Invoke>(found);
    for (;;) {
        try {
            invoke(tasks, nullptr, nullptr, nullptr);
        } catch (int) {
            fprintf(stderr, "the game threw an exception\n");
        }
        usleep(static_cast<useconds_t>(5 + frame()) * 1000);
    }
}

#endif
