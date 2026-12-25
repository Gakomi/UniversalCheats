// The parts of libchrono.so that the bridge uses, rebuilt from what the real
// functions do. It gets the build ID of the real library when it is linked.
#include <algorithm>
#include <cstdint>
#include <functional>
#include <mutex>
#include <vector>

#define NAMED(name) __asm__(name) __attribute__((visibility("default")))

struct Scheduler {
    char gap[0x24];
    float speed = 1;
    std::mutex lock;
    std::vector<std::function<void()>> functions;
};
struct Director {
    char gap[0xa0];
    Scheduler* scheduler;
    char more[0x98];
    void* scene;
};
static_assert(offsetof(Scheduler, speed) == 0x24 && offsetof(Director, scene) == 0x140);

Director* get_director() NAMED("_ZN7cocos2d8Director11getInstanceEv");
Director* get_director() {
    static auto* director = new Director{{}, new Scheduler, {}, nullptr};
    return director;
}
void perform(Scheduler* self, const std::function<void()>& function) NAMED("_ZN7cocos2d9Scheduler28performFunctionInCocosThreadERKNSt6__ndk18functionIFvvEEE");
void perform(Scheduler* self, const std::function<void()>& function) {
    std::lock_guard<std::mutex> guard(self->lock);
    self->functions.push_back(function);
}
void update(Scheduler* self, float) NAMED("_ZN7cocos2d9Scheduler6updateEf");
void update(Scheduler* self, float) {
    std::vector<std::function<void()>> now;
    {
        std::lock_guard<std::mutex> guard(self->lock);
        now.swap(self->functions);
    }
    for (auto& function : now) function();
}
void* get_children(char* node) NAMED("_ZN7cocos2d4Node11getChildrenEv");
void* get_children(char* node) { return node + 0x178; }

#define TABLE(name) extern "C" __attribute__((visibility("default"))) void* const name[4] = {nullptr, nullptr, nullptr, nullptr};
TABLE(_ZTV10FieldScene) TABLE(_ZTV10WorldScene) TABLE(_ZTV10TitleScene) TABLE(_ZTV9MenuScene) TABLE(_ZTV9ShopScene) TABLE(_ZTV6Battle)

extern "C" {
#define DATA __attribute__((visibility("default"))) extern const
__attribute__((visibility("default"))) char* _ZN12ChronoCanvas10mpInstanceE;
DATA int32_t _ZN8cSfcWork8TopIndexE[6] = {0, 111, 161, 200, 259, 302};
DATA int32_t _ZN8cSfcWork7ItemMaxE[6] = {111, 50, 39, 59, 43, 45};
DATA int32_t _ZN8cSfcWork12LvUpPlusRateE[7][7] = {
    {140, 165, 0, 30, 38, 42, 160}, {30, 70, 0, 30, 36, 90, 172}, {28, 80, 0, 42, 32, 100, 168}, {160, 178, 0, 42, 30, 52, 130},
    {130, 160, 0, 32, 42, 52, 163}, {150, 172, 0, 72, 80, 30, 152}, {120, 100, 0, 78, 66, 113, 175}};
// Not the numbers of the game, as no test depends on them.
__attribute__((visibility("default"))) int32_t _ZN8cSfcWork10LvExpTalbeE[100];
}
__attribute__((constructor)) static void fill() {
    for (int i = 1; i < 99; i++) _ZN8cSfcWork10LvExpTalbeE[i] = 20 + i * i * 5;
}

static int32_t* who(char* work, int i) { return reinterpret_cast<int32_t*>(work + 0x10 + i * 0x120); }

#define WORK(name, symbol) void name(char* work, int i, int value) NAMED(symbol); void name(char* work, int i, int value)

void renew(char* work, int i) NAMED("_ZN8cSfcWork10RenewParamEi");
void renew(char* work, int i) {
    int32_t* c = who(work, i);
    const auto* rate = _ZN8cSfcWork12LvUpPlusRateE[i];
    auto grown = [&](int k, int bonus) { return std::min(99, (c[16] - 1) * rate[k] / 100 + c[bonus]); };
    c[9] = grown(0, 39), c[10] = grown(1, 40), c[13] = grown(3, 41), c[14] = grown(4, 42), c[12] = grown(5, 43), c[15] = grown(6, 44);
    c[4] = std::clamp(c[8], 1, 999);
    c[5] = std::clamp(c[5], 0, c[4]);
}
WORK(set_hp, "_ZN8cSfcWork5SetHpEii") { who(work, i)[5] = std::clamp(value, 0, who(work, i)[4]); }
WORK(set_mp, "_ZN8cSfcWork5SetMpEii") { who(work, i)[7] = std::clamp(value, 0, who(work, i)[6]); }
WORK(set_max_mp, "_ZN8cSfcWork8SetMaxMpEii") { who(work, i)[6] = std::clamp(value, 1, 99); }
WORK(add_exp, "_ZN8cSfcWork7ExpPlusEii") { who(work, i)[17] = std::min(9999999, who(work, i)[17] + value); }
WORK(strength, "_ZN8cSfcWork14SetStandardSTREii") { who(work, i)[39] = value, renew(work, i); }
WORK(vitality, "_ZN8cSfcWork14SetStandardVITEii") { who(work, i)[40] = value, renew(work, i); }
WORK(agility, "_ZN8cSfcWork14SetStandardAGLEii") { who(work, i)[11] = value, renew(work, i); }
WORK(dexterity, "_ZN8cSfcWork14SetStandardDEXEii") { who(work, i)[41] = value, renew(work, i); }
WORK(evasion, "_ZN8cSfcWork14SetStandardEVAEii") { who(work, i)[42] = value, renew(work, i); }
WORK(magic, "_ZN8cSfcWork14SetStandardMGCEii") { who(work, i)[43] = value, renew(work, i); }
WORK(protection, "_ZN8cSfcWork17SetStandardMagDefEii") { who(work, i)[44] = value, renew(work, i); }
int level_up(char* work, int i, int* exp) NAMED("_ZN8cSfcWork14ExperiencePlusEiPi");
int level_up(char* work, int i, int* exp) {
    int32_t* c = who(work, i);
    if (c[16] >= 99) return *exp = 0;
    if (c[37] > *exp) {
        c[37] -= *exp;
        return *exp = 0;
    }
    *exp -= c[37];
    c[16]++;
    c[37] = _ZN8cSfcWork10LvExpTalbeE[c[16]];
    c[8] = std::min(999, c[8] + 10);
    c[6] = std::min(99, c[6] + 1);
    return 1;
}
