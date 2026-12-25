#include "cocos.h"

#include "../unity_bridge_native/platform.h"

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <link.h>

namespace cocos {

struct Director;
struct Scheduler;

namespace {

// Cocos2d-x 3.14.1 for ARM64, from Director::setScheduler, Director::drawScene
// and Scheduler::update. A game library is checked by its build ID first, so
// these are never used with another version.
constexpr size_t DIRECTOR_SCHEDULER = 0xa0, DIRECTOR_SCENE = 0x140, SCHEDULER_SPEED = 0x24;
/// Far more than a scene has, in case that the tree makes no sense.
constexpr int NODES = 4000;

Director* (*get_director)();
void (*perform)(Scheduler*, const std::function<void()>&);
/// Returns a cocos2d::Vector, which starts with the pointers of a std::vector.
struct Children {
    Node **begin, **end;
};
Children& (*get_children)(Node*);

template <class T>
T& at(void* object, size_t offset) {
    return *reinterpret_cast<T*>(static_cast<char*>(object) + offset);
}

template <class T>
bool find_function(void* library, T& function, const char* name) {
    function = reinterpret_cast<T>(platform::symbol(library, name));
    return function;
}

struct Query {
    const char* inside;
    std::string id;
};

int visit_library(dl_phdr_info* info, size_t, void* data) {
    auto& query = *static_cast<Query*>(data);
    auto start = [&](const ElfW(Phdr)& part) { return reinterpret_cast<const char*>(info->dlpi_addr + part.p_vaddr); };
    bool found = false;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        found |= part.p_type == PT_LOAD && query.inside >= start(part) && query.inside < start(part) + part.p_memsz;
    }
    if (!found) return 0;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const auto& part = info->dlpi_phdr[i];
        if (part.p_type != PT_NOTE) continue;
        const char *next = start(part), *end = next + part.p_memsz;
        while (end - next >= long(sizeof(ElfW(Nhdr)))) {
            ElfW(Nhdr) note;
            memcpy(&note, next, sizeof note);
            const char* name = next + sizeof note;
            const size_t names = (size_t(note.n_namesz) + 3) & ~size_t(3), room = size_t(end - name);
            if (names > room || note.n_descsz > room - names) break;
            next = name + std::min(room, names + ((size_t(note.n_descsz) + 3) & ~size_t(3)));
            if (note.n_type != NT_GNU_BUILD_ID || note.n_namesz != 4 || memcmp(name, "GNU", 4) != 0) continue;
            for (size_t j = 0; j < note.n_descsz; j++)
                for (int shift : {4, 0}) query.id += "0123456789abcdef"[static_cast<unsigned char>(name[names + j]) >> shift & 15];
            return 1;
        }
    }
    return 1;
}

void walk(Node* node, int depth, int& left, const std::function<void(Node*, const void*)>& visit) {
    if (!node || left-- <= 0) return;
    visit(node, at<const void*>(node, 0));
    if (depth == 0) return;
    const Children& children = get_children(node);
    for (Node** child = children.begin; child != children.end; child++) walk(*child, depth - 1, left, visit);
}

}

std::string build_id(const void* inside) {
    Query query{static_cast<const char*>(inside), {}};
    dl_iterate_phdr(visit_library, &query);
    return query.id;
}

bool attach(void* library) {
    return find_function(library, get_director, "_ZN7cocos2d8Director11getInstanceEv")
        && find_function(library, perform, "_ZN7cocos2d9Scheduler28performFunctionInCocosThreadERKNSt6__ndk18functionIFvvEEE")
        && find_function(library, get_children, "_ZN7cocos2d4Node11getChildrenEv");
}

void post(void (*function)()) {
    if (auto* scheduler = at<Scheduler*>(get_director(), DIRECTOR_SCHEDULER)) perform(scheduler, function);
}

float speed() {
    auto* scheduler = at<Scheduler*>(get_director(), DIRECTOR_SCHEDULER);
    const float value = scheduler ? at<float>(scheduler, SCHEDULER_SPEED) : 0;
    return value > 0 && value <= 100 ? value : 0;
}

void set_speed(float value) {
    if (speed() > 0) at<float>(at<Scheduler*>(get_director(), DIRECTOR_SCHEDULER), SCHEDULER_SPEED) = value;
}

const void* table(void* library, const char* mangled) {
    // The offset to the top of the object and its type information come first.
    auto* start = static_cast<const char*>(platform::symbol(library, mangled));
    return start ? start + 2 * sizeof(void*) : nullptr;
}

void each(const std::function<void(Node*, const void*)>& visit) {
    int left = NODES;
    walk(at<Node*>(get_director(), DIRECTOR_SCENE), 2, left, visit);
}

}
