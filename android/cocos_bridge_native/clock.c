// Changes the speed of a Cocos2d-x game of any version. Part of the starter
// library, on which nothing but the game's library depends.
//
// Android looks for the functions that a library needs in the one that was asked
// for first. That is the starter, so the game finds these functions here instead
// of in the system. They answer as the system does, except on the thread which
// draws, once the trainer has set another speed. The engine then believes that
// more or less time went by since the last frame. Music, downloads and other
// threads keep the real time.
#include "clock.h"

#include <dlfcn.h>
#include <jni.h>
#include <pthread.h>
#include <stdint.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define OPEN __attribute__((visibility("default")))
#define SECOND INT64_C(1000000000)

static struct Clock state = {1, 0};
static pthread_t renderer;
static _Atomic int known_renderer;
/// Only used on that thread: whether it draws a frame, and whether this frame
/// has asked for each kind of time.
static int drawing;
static int steady_seen, wall_seen;

/// A clock that runs at the speed of the game, once it was changed.
struct Flow {
    int64_t real, shown;
};
static struct Flow monotonic, raw, boot, wall;

static int ask_system(clockid_t clock, struct timespec* time) {
    static _Atomic(int (*)(clockid_t, struct timespec*)) known;
    int (*function)(clockid_t, struct timespec*) = known;
    if (!function) {
#ifdef __ANDROID__
        void* system = dlopen("libc.so", RTLD_NOW);
#else
        void* system = dlopen("libc.so.6", RTLD_NOW);
#endif
        function = system ? (int (*)(clockid_t, struct timespec*))dlsym(system, "clock_gettime") : 0;
        // The game's library can start before this one is ready.
        if (!function) return (int)syscall(SYS_clock_gettime, clock, time);
        known = function;
    }
    return function(clock, time);
}

static int64_t flow(struct Flow* flow, int64_t now, float speed) {
    if (!flow->real) {
        if (speed == 1) return now;
        flow->real = flow->shown = now;
    }
    // It never goes back, not even when the speed is normal again.
    flow->shown += (int64_t)((double)(now - flow->real) * speed);
    flow->real = now;
    return flow->shown;
}

static int64_t shown(clockid_t clock, int64_t now) {
    if (!known_renderer || !pthread_equal(pthread_self(), renderer)) return now;
    const float speed = state.speed;
    if (drawing) state.asked = 1;
    switch (clock) {
    case CLOCK_MONOTONIC: steady_seen = 1; return flow(&monotonic, now, speed);
    case CLOCK_MONOTONIC_RAW: steady_seen = 1; return flow(&raw, now, speed);
    case CLOCK_BOOTTIME: steady_seen = 1; return flow(&boot, now, speed);
    case CLOCK_REALTIME:
        // Older engines measure their frames with the time of day, and ask for it
        // before anything else does. Everyone else gets the real one, as a game
        // could save it. At normal speed the engine does too: a step back
        // counts as no time.
        if (!drawing || steady_seen || wall_seen) return now;
        wall_seen = 1;
        if (speed == 1) wall.real = 0;
        return flow(&wall, now, speed);
    default: return now;
    }
}

OPEN int clock_gettime(clockid_t clock, struct timespec* time) {
    const int result = ask_system(clock, time);
    if (result == 0) {
        const int64_t now = shown(clock, time->tv_sec * SECOND + time->tv_nsec);
        time->tv_sec = (time_t)(now / SECOND);
        time->tv_nsec = (long)(now % SECOND);
    }
    return result;
}

#ifdef __ANDROID__
OPEN int gettimeofday(struct timeval* time, struct timezone* zone) {
#else
OPEN int gettimeofday(struct timeval* time, void* zone) {
#endif
    if (zone) return (int)syscall(SYS_gettimeofday, time, zone);
    struct timespec now;
    if (time && clock_gettime(CLOCK_REALTIME, &now) == 0) {
        time->tv_sec = now.tv_sec;
        time->tv_usec = (suseconds_t)(now.tv_nsec / 1000);
    }
    return 0;
}

// std::chrono, for games whose C++ library was loaded before and asks the system
// itself. Both return a class with one number.
struct Point {
    long long ticks;
};
OPEN struct Point steady_now(void) __asm__("_ZNSt6__ndk16chrono12steady_clock3nowEv");
OPEN struct Point system_now(void) __asm__("_ZNSt6__ndk16chrono12system_clock3nowEv");

struct Point steady_now(void) {
    struct timespec now = {0};
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (struct Point){now.tv_sec * SECOND + now.tv_nsec};
}

struct Point system_now(void) {
    struct timespec now = {0};
    clock_gettime(CLOCK_REALTIME, &now);
    return (struct Point){(now.tv_sec * SECOND + now.tv_nsec) / 1000};
}

/// Every frame of Cocos2d-x 2 to 4 and of Cocos Creator 2 starts here.
OPEN void Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender(JNIEnv* env, jclass type) {
    static void (*render)(JNIEnv*, jclass);
    if (!render) render = (void (*)(JNIEnv*, jclass))original("Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender");
    if (!render) return;
    if (!known_renderer || !pthread_equal(pthread_self(), renderer)) {
        known_renderer = 0;
        renderer = pthread_self();
        known_renderer = 1;
    }
    steady_seen = wall_seen = 0;
    drawing = 1;
    render(env, type);
    drawing = 0;
}

/// The engine starts to count again here, from the real time of day.
OPEN void Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeOnResume(JNIEnv* env, jclass type) {
    void (*resume)(JNIEnv*, jclass) = (void (*)(JNIEnv*, jclass))original("Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeOnResume");
    wall.real = 0;
    if (resume) resume(env, type);
}

void loaded(void* bridge) {
    void (*use)(struct Clock*) = bridge ? (void (*)(struct Clock*))dlsym(bridge, "universalcheats_clock") : 0;
    if (use) use(&state);
}
