// Stands in for Android and the engine's Java part: loads the starter library as
// a patched game does and lets it draw. The test in
// src/bridges/generic_memory/remote/tests.rs sends commands on standard input.
#include <cstdio>
#include <cstdlib>
#include <dlfcn.h>
#include <jni.h>
#include <poll.h>
#include <pthread.h>
#include <string>
#include <unistd.h>

static void* starter;

template <class T>
static T find(const char* name) {
    void* symbol = dlsym(starter, name);
    if (!symbol) {
        fprintf(stderr, "%s is missing\n", name);
        exit(1);
    }
    return reinterpret_cast<T>(symbol);
}

static void* draw(void*) {
    auto test = find<const char* (*)(const char*, long)>("test");
    auto render = find<void (*)(JNIEnv*, jclass)>("Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender");
    puts("ready");
    std::string input;
    for (;;) {
        pollfd entry{0, POLLIN, 0};
        if (poll(&entry, 1, 0) > 0) {
            char part[256];
            const ssize_t size = read(0, part, sizeof part);
            if (size <= 0) exit(0);
            input.append(part, size_t(size));
        }
        for (size_t end; (end = input.find('\n')) != std::string::npos; input.erase(0, end + 1)) {
            const std::string line = input.substr(0, end);
            const size_t space = line.find(' ');
            puts(test(line.substr(0, space).c_str(), space == std::string::npos ? 0 : atol(line.c_str() + space)));
        }
        render(nullptr, nullptr);
        usleep(8000);
    }
}

int main(int count, char** arguments) {
    if (count != 2) return 2;
    setvbuf(stdout, nullptr, _IOLBF, 0);
    starter = dlopen(arguments[1], RTLD_NOW);
    if (!starter) return fprintf(stderr, "%s\n", dlerror()), 1;
    find<jint (*)(JavaVM*, void*)>("JNI_OnLoad")(nullptr, nullptr);
    // The engine draws on a thread of its own.
    pthread_t thread;
    pthread_create(&thread, nullptr, draw, nullptr);
    pthread_join(thread, nullptr);
}
