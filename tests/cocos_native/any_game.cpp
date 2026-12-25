// Stands in for the library of a Cocos2d-x game of which nothing is known. It
// keeps its values as they do, behind pointers, and measures its frames with the
// clock of new or old versions of the engine.
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <jni.h>
#include <sys/time.h>
#include <time.h>

#define OPEN extern "C" __attribute__((visibility("default")))

namespace {

/// Between two objects, as neighbours would be found without their pointers.
template <class T>
T* apart(const T& value = {}) {
    static char* gap;
    gap = new char[90000];
    gap[0] = 1;
    return new T(value);
}

struct Purse {
    int64_t gap[5];
    int32_t gold = 4711;
    float hp = 37.5f;
};
struct Player {
    int64_t gap[7];
    Purse* purse = apart<Purse>();
};
struct Game {
    int64_t gap[3];
    Player* player = apart<Player>();
};
Game* game;

bool old_clock;
double shown, off;

double seconds(const timeval& time) { return double(time.tv_sec) + double(time.tv_usec) / 1e6; }
double wall() {
    timeval now;
    gettimeofday(&now, nullptr);
    return seconds(now);
}

}

/// What else is in the memory of an app, all around the objects of the game.
void crowd() {
    struct Thing {
        Thing* links[4];
    };
    static Thing* last[1024];
    for (unsigned i = 0, random = 1; i < 100000; i++) {
        auto next = [&] { return random = random * 1103515245 + 12345, random >> 16; };
        auto* thing = static_cast<Thing*>(calloc(1, sizeof(Thing) + next() % 200));
        for (auto*& link : thing->links) link = last[next() % 1024];
        last[next() % 1024] = thing;
    }
    // Nothing of the game leads there.
    memset(last, 0, sizeof last);
}

OPEN jint JNI_OnLoad(JavaVM*, void*) {
    crowd();
    game = apart<Game>();
    crowd();
    return JNI_VERSION_1_4;
}

OPEN void Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeRender(JNIEnv*, jclass) {
    using Steady = std::chrono::steady_clock;
    static Steady::time_point last;
    static double last_wall;
    // The old engine gives up time that goes back.
    const double now_wall = old_clock ? wall() : 0;
    const auto now = old_clock ? last : Steady::now();
    if (old_clock && last_wall != 0) shown += now_wall > last_wall ? now_wall - last_wall : 0;
    if (!old_clock && last != Steady::time_point{}) shown += std::chrono::duration<double>(now - last).count();
    last = now, last_wall = now_wall;
    // What a game would save. It must be right at any speed.
    timespec real;
    clock_gettime(CLOCK_REALTIME_COARSE, &real);
    off = wall() - double(real.tv_sec) - double(real.tv_nsec) / 1e9;
}

/// The real one starts the engine's clock again.
OPEN void Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeOnResume(JNIEnv*, jclass) {}

/// Commands of the test, and its answer.
OPEN const char* test(const char* command, long value) {
    Purse& purse = *game->player->purse;
    if (!strcmp(command, "gold")) purse.gold = int32_t(value);
    if (!strcmp(command, "move")) game->player->purse = apart(purse);
    if (!strcmp(command, "old")) old_clock = value;
    static char answer[128];
    snprintf(answer, sizeof answer, "%d %g %.3f %.3f", purse.gold, double(purse.hp), shown, off);
    return answer;
}

#ifdef ENGINE_SIZE
// In an app. No engine is as small as this file.
__attribute__((used)) static const char engine[ENGINE_SIZE] = "Cocos2d-x";

OPEN jstring Java_org_cocos2dx_lib_Cocos2dxRenderer_nativeTest(JNIEnv* env, jclass, jstring command, jlong value) {
    const char* text = env->GetStringUTFChars(command, nullptr);
    const char* answer = test(text, long(value));
    env->ReleaseStringUTFChars(command, text);
    return env->NewStringUTF(answer);
}
#endif
