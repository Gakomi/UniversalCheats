// Stands in for the app: loads a library of Chrono Trigger and the bridge, sets
// up the data that the game would have, and runs frames. The library is either
// the mock or, on a device, the real one. Nothing is read from the disk, so no
// save of the game is involved. test_bridge.py sends commands on standard input.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <map>
#include <poll.h>
#include <sstream>
#include <string>
#include <unistd.h>
#include <vector>

struct Node {
    const void* table;
    char gap[0x170];
    Node **begin, **end, **room;
    char rest[0x300];
    std::vector<Node*> children;

    void set(std::vector<Node*> nodes) {
        children = std::move(nodes);
        begin = children.data();
        end = room = begin + children.size();
    }
};
static_assert(offsetof(Node, begin) == 0x178);

static void* library;

template <class T>
static T find(const char* name) {
    void* symbol = dlsym(library, name);
    if (!symbol) {
        fprintf(stderr, "%s is missing\n", name);
        exit(1);
    }
    return reinterpret_cast<T>(symbol);
}

static Node* node(const char* name) {
    auto* out = new Node{};
    // A scene itself has no name that matters.
    out->table = name ? find<const char*>(name) + 16 : nullptr;
    return out;
}

static void place(char* at, const std::string& text) {
    // As libc++ keeps short and long strings.
    if (text.size() < 23) {
        at[0] = char(text.size() << 1);
        memcpy(at + 1, text.c_str(), text.size() + 1);
        return;
    }
    const size_t room = (text.size() | 15) + 2, size = text.size();
    const char* data = strdup(text.c_str());
    memcpy(at, &room, 8);
    memcpy(at + 8, &size, 8);
    memcpy(at + 16, &data, 8);
}

int main(int count, char** arguments) {
    if (count != 3) return 2;
    setvbuf(stdout, nullptr, _IOLBF, 0);
    library = dlopen(arguments[1], RTLD_NOW | RTLD_GLOBAL);
    if (!library) return fprintf(stderr, "%s\n", dlerror()), 1;
    char* director = find<char* (*)()>("_ZN7cocos2d8Director11getInstanceEv")();
    char*& scheduler = *reinterpret_cast<char**>(director + 0xa0);
    auto update = find<void (*)(void*, float)>("_ZN7cocos2d9Scheduler6updateEf");

    static char canvas[0x20000], tables[0x20000];
    static int32_t memory[0x2000];
    char* work = canvas + 0x40;
    int32_t* scripts = memory;
    memcpy(work, &scripts, 8);
    // What equipment adds, which is nothing here: cSfcWork::GetEquipParam.
    for (int offset : {0xfe00, 0xfe08, 0xfe10, 0xfe18, 0xfe28, 0xfe30, 0xfe38, 0xfef8}) {
        char* zeros = tables;
        memcpy(work + offset, &zeros, 8);
    }
    const auto* first = find<const int32_t*>("_ZN8cSfcWork8TopIndexE");
    const auto* number = find<const int32_t*>("_ZN8cSfcWork7ItemMaxE");
    const int items = first[5] + number[5];
    auto* names = static_cast<char*>(calloc(size_t(items), 0x18));
    for (int i = 0; i < items; i++) place(names + i * 0x18, "<ICON_ITEM>Item " + std::to_string(i) + (i % 2 ? "" : ", which has a long name"));
    memcpy(work + 0xfe58, &names, 8);
    memcpy(work + 0xfe60, &items, 4);
    const char* const people[] = {"Crono", "Marle", "Lucca", "Robo", "Frog", "Ayla", "Magus"};
    auto renew = find<void (*)(char*, int)>("_ZN8cSfcWork10RenewParamEi");
    for (int i = 0; i < 7; i++) {
        place(work + 0x18e8 + i * 0x18, people[i]);
        int32_t* who = reinterpret_cast<int32_t*>(work + 0x10 + i * 0x120);
        who[0] = i;
        who[5] = 50;              // HP
        who[6] = 8, who[7] = 8;   // MP
        who[8] = 70 + i;          // Maximum HP
        who[11] = 10;             // Speed
        who[16] = 1;              // Level
        who[34] = 0x1001, who[35] = 0x2001, who[36] = 0x3001;
        who[33] = 1;
        who[37] = 20;             // EXP to the next level
        for (int k = 39; k < 45; k++) who[k] = 5;
        renew(work, i);
    }
    // Crono, Marle and Frog, with Lucca in reserve.
    const int party[] = {0, 1, 4, 2, 0x80, 0x80, 0x80, 0x80, 0x80};
    for (int k = 0; k < 9; k++) memory[0x871 + k] = party[k];
    memory[0] = 7;
    *reinterpret_cast<int32_t*>(work + 0x1a04) = 200;

    std::map<std::string, Node*> layers;
    for (const char* name : {"10FieldScene", "10WorldScene", "10TitleScene", "9MenuScene", "9ShopScene", "6Battle"})
        layers[name] = node((std::string("_ZTV") + name).c_str());
    std::vector<char> fight(0x400);
    char* fighters = canvas + 0x15e00;
    memcpy(fight.data() + 0x68, &fighters, 8);
    char* battle = reinterpret_cast<char*>(layers["6Battle"]);
    char* scene_battle = fight.data();
    memcpy(battle + 0x320, &scene_battle, 8);
    Node* scene = node(nullptr);
    static const void* no_table[64];
    scene->table = no_table;
    scene->set({layers["10TitleScene"]});
    *reinterpret_cast<Node**>(director + 0x140) = scene;
    *find<char**>("_ZN12ChronoCanvas10mpInstanceE") = canvas;
    if (!dlopen(arguments[2], RTLD_NOW)) return fprintf(stderr, "%s\n", dlerror()), 1;
    puts("ready");

    bool frozen = false;
    std::string input;
    for (;;) {
        pollfd entry{0, POLLIN, 0};
        if (poll(&entry, 1, 0) > 0) {
            char part[4096];
            const ssize_t size = read(0, part, sizeof part);
            if (size <= 0) return 0;
            input.append(part, size_t(size));
        }
        for (size_t end; (end = input.find('\n')) != std::string::npos; input.erase(0, end + 1)) {
            std::istringstream line(input.substr(0, end));
            std::string word;
            size_t offset;
            line >> word;
            if (word == "scene") {
                line >> word;
                scene->set({layers.at(word)});
            } else if (word == "battle") {
                line >> word;
                const bool on = word == "1";
                layers["10FieldScene"]->set(on ? std::vector<Node*>{layers["6Battle"]} : std::vector<Node*>{});
                battle[0x31d] = on;
            } else if (word == "write") { // Offset in ChronoCanvas and bytes
                line >> offset;
                for (unsigned value; line >> value;) canvas[offset++] = char(value);
            } else if (word == "read") {
                int size;
                line >> offset >> size;
                for (int i = 0; i < size; i++) printf("%d ", static_cast<unsigned char>(canvas[offset + size_t(i)]));
                puts("");
                continue;
            } else if (word == "memory") {
                int value;
                line >> offset >> value;
                memory[offset] = value;
            } else if (word == "speed") {
                float speed;
                memcpy(&speed, scheduler + 0x24, 4);
                printf("%g\n", double(speed));
                continue;
            } else if (word == "freeze") {
                line >> frozen;
            }
            puts("ok");
        }
        if (!frozen) update(scheduler, 1 / 60.f);
        usleep(4000);
    }
}
