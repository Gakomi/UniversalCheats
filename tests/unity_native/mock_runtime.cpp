// A tiny scripting runtime with a tiny game in it, to test the bridge without
// Unity. Built with IL2CPP names, or with those of Mono if MONO is defined.
//
// Memory of collected objects is really freed, so that AddressSanitizer finds
// any use of it. test_mock.py writes to Game.Control.action to make things
// happen in the game, see "act".
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <map>
#include <string>
#include <utility>
#include <vector>
#include <unistd.h>

#ifdef MONO
#define API(name) mono_##name
#else
#define API(name) il2cpp_##name
#endif
#define EXPORT extern "C" __attribute__((visibility("default")))

// --- Types --------------------------------------------------------------------

struct Class;
struct Type {
    int code;
    Class* type;
};
struct Field {
    std::string name;
    Type* type;
    int flags;
    size_t offset;
    int64_t constant = 0;
};
struct Object;
struct Method {
    void* code[2]; // As in IL2CPP, where the bridge replaces these
    std::string name;
    Class* owner;
    std::vector<Type*> parameters;
    std::function<Object*(void*, void**)> call;
};
struct Image {
    std::string name;
    std::vector<Class*> classes;
};
struct Class {
    std::string space, name;
    Image* image;
    Class* parent = nullptr;
    Class* outer = nullptr;
    Class* element = nullptr;
    Type type;
    std::deque<Field> fields;
    std::deque<Method> methods;
    size_t size; // With the header, also for a struct
    bool is_enum = false;
    std::vector<char> statics;
    bool started = true;
};
struct Object {
    Class* type;
    void* monitor;
};
struct Array : Object {
    void* bounds;
    uintptr_t length;
};
struct String : Object {
    int32_t length;
    char16_t text[1];
};

constexpr size_t HEADER = sizeof(Object), P = sizeof(void*);
enum { STATIC = 0x10, READ_ONLY = 0x20, LITERAL = 0x40, THREAD = 0x10000, PACKED = 0x20000 };
enum { VALUE = 0x11, CLASS = 0x12, GENERIC = 0x15, OBJECT = 0x1c, LIST = 0x1d };

#ifdef MONO
#define DLL ""
#else
#define DLL ".dll"
#endif
Image corlib{"mscorlib" DLL, {}}, engine{"UnityEngine.CoreModule" DLL, {}}, game{"Assembly-CSharp" DLL, {}};
Image* const files[] = {&corlib, &engine, &game};
// Only the native functions exist, as in a game which never uses these methods.
const bool stripped = getenv("MOCK_STRIPPED");

Class* add(Image& image, const char* space, const char* name, Class* parent, int code = CLASS, size_t size = 0) {
    auto* type = new Class{};
    type->space = space;
    type->name = name;
    type->image = &image;
    type->parent = parent;
    type->type = {code, type};
    type->size = size ? HEADER + size : parent ? parent->size : HEADER;
    image.classes.push_back(type);
    return type;
}

bool is_struct(const Class* type) { return type->type.code < 0x0e || type->type.code == VALUE; }
size_t width(const Class* type) { return is_struct(type) ? type->size - HEADER : P; }

size_t field(Class* type, const char* name, Class* of, int flags = 0) {
    size_t offset = size_t(-1);
    if (flags & THREAD) {
        flags = STATIC;
    } else if (flags & STATIC && !(flags & LITERAL)) {
        offset = (type->statics.size() + 7) & ~size_t(7);
        type->statics.resize(offset + width(of));
    } else if (!(flags & LITERAL)) {
        // PACKED: 64-bit values which are not aligned, as on 32-bit devices.
        const size_t align = std::min(width(of), flags & PACKED ? size_t(4) : P) ?: 1;
        size_t unit = 1;
        while (unit * 2 <= align) unit *= 2;
        offset = (type->size + unit - 1) & ~(unit - 1);
        type->size = offset + width(of);
    }
    type->fields.push_back({name, &of->type, flags & 0xffff, offset});
    return offset;
}

void constant(Class* type, const char* name, int64_t value) {
    field(type, name, type, STATIC | LITERAL);
    type->fields.back().constant = value;
}

/// Constants can be read without starting a class. Nothing else is asked for.
void read_constant(const Field* field, void* value) {
    if (!(field->flags & LITERAL)) abort();
    const int code = field->type->type->fields[0].type->code;
    memcpy(value, &field->constant, code == 0x04 || code == 0x05 ? 1 : 4);
}

void method(Class* type, const char* name, std::vector<Class*> parameters, std::function<Object*(void*, void**)> call) {
    std::vector<Type*> types;
    for (Class* parameter : parameters) types.push_back(&parameter->type);
    type->methods.push_back({{&corlib, &corlib}, name, type, types, std::move(call)});
}

Class* array_of(Class* element) {
    static std::map<Class*, Class*> known;
    Class*& type = known[element];
    if (!type) {
        type = add(corlib, element->space.c_str(), (element->name + "[]").c_str(), nullptr, LIST);
        type->element = element;
        corlib.classes.pop_back();
    }
    return type;
}

// --- Objects ------------------------------------------------------------------

struct Handle {
    Object* target;
    bool weak, used;
};
std::deque<Handle> handles{{}}; // 0 is not a handle
std::vector<uintptr_t> free_handles;
int live_handles;

Object* create(Class* type) {
    auto* object = static_cast<Object*>(calloc(1, type->size));
    object->type = type;
    return object;
}

void collect(void* memory) {
    auto* object = static_cast<Object*>(memory);
    for (auto& handle : handles)
        if (handle.used && handle.target == object) {
            if (!handle.weak) return; // Leaks, which does not matter here
            handle.target = nullptr;
        }
    memset(memory, 0xdd, HEADER);
    free(memory);
}

/// A field, which may lie at an address that is not aligned.
template <typename T> struct Place {
    char* where;
    explicit Place(char* where) : where(where) {}
    Place(const Place&) = default;
    operator T() const {
        T value;
        memcpy(&value, where, sizeof value);
        return value;
    }
    Place& operator=(T value) {
        memcpy(where, &value, sizeof value);
        return *this;
    }
    Place& operator=(const Place& other) { return *this = T(other); }
    Place& operator+=(T value) { return *this = T(*this) + value; }
};
template <typename T> Place<T> at(void* object, size_t offset) { return Place<T>(static_cast<char*>(object) + offset); }

Array* create_array(Class* element, size_t count) {
    Class* type = array_of(element);
    auto* array = static_cast<Array*>(calloc(1, sizeof(Array) + count * width(element)));
    array->type = type;
    array->length = count;
    return array;
}
template <typename T> Place<T> item(Array* array, size_t index) { return at<T>(array, sizeof(Array) + index * width(array->type->element)); }

Class *object_type, *string_type, *bool_type, *sbyte_type, *byte_type, *short_type, *ushort_type, *int_type, *uint_type, *long_type,
    *ulong_type, *float_type, *double_type, *type_type;

String* text(const std::u16string& value) {
    auto* string = static_cast<String*>(calloc(1, sizeof(String) + value.size() * 2));
    string->type = string_type;
    string->length = int32_t(value.size());
    memcpy(string->text, value.data(), value.size() * 2);
    return string;
}
String* text(const char* value) { return text(std::u16string(value, value + strlen(value))); }
std::string narrow(const void* string) {
    auto* s = static_cast<const String*>(string);
    return s ? std::string(s->text, s->text + s->length) : "";
}

template <typename T> Object* box(Class* type, T value) {
    Object* object = create(type);
    memcpy(static_cast<void*>(object + 1), &value, sizeof value);
    return object;
}

// --- The engine ---------------------------------------------------------------

struct Scene { int32_t handle; };
struct Pref { char type; int whole; float number; std::u16string words; };
std::map<std::string, Pref> prefs;
float time_scale = 1;
int32_t scene = 77;
Class *unity_object, *behaviour, *scene_type;
size_t native_pointer;

struct Component {
    Object* object;
    std::string name;
    int id;
    bool active;
};
std::deque<Component> components;

Component* component_of(void* object) {
    for (auto& component : components)
        if (component.object == object) return &component;
    return nullptr;
}

Object* spawn(Class* type, const std::string& name, bool active = true) {
    static int next = 1000;
    Object* object = create(type);
    components.push_back({object, name, next += 2, active});
    at<void*>(object, native_pointer) = &components.back();
    return object;
}

struct Garbage { void* object; int frames; };
std::deque<Garbage> garbage;
template <typename T> T* later(T* object) {
    garbage.push_back({object, 20});
    return object;
}

void destroy(Object* object) {
    at<void*>(object, native_pointer) = nullptr;
    for (size_t i = 0; i < components.size(); i++)
        if (components[i].object == object) components[i].object = nullptr;
    later(object);
}

Array* find_components() {
    std::vector<Object*> found;
    // Unity finds what is in an active object, even if it is switched off itself.
    for (auto& component : components)
        if (component.object) found.push_back(component.object);
    auto* array = create_array(unity_object, found.size());
    for (size_t i = 0; i < found.size(); i++) item<Object*>(array, i) = found[i];
    return array;
}

struct Span { const char16_t* text; int length; };
std::string narrow(const Span* span) { return std::string(span->text, span->text + span->length); }
int saves;

int get_int(const std::string& key, int missing) { return prefs.count(key) && prefs[key].type == 'i' ? prefs[key].whole : missing; }
float get_float(const std::string& key, float missing) { return prefs.count(key) && prefs[key].type == 'f' ? prefs[key].number : missing; }

// The native functions of Unity 6, for "stripped".
void* native(const std::string& name) {
    if (!stripped) return nullptr;
#define NATIVE(which, ...) if (name == which) return reinterpret_cast<void*>(+__VA_ARGS__)
    NATIVE("UnityEngine.Time::get_timeScale", []() { return time_scale; });
    NATIVE("UnityEngine.Time::set_timeScale", [](float value) { time_scale = value; });
    NATIVE("UnityEngine.Behaviour::get_isActiveAndEnabled_Injected", [](void* self) { return static_cast<Component*>(self)->active; });
    NATIVE("UnityEngine.Object::FindObjectsByType", [](Object*, int, int) { return later(find_components()); });
    NATIVE("UnityEngine.PlayerPrefs::GetInt_Injected", [](Span* key, int missing) { return get_int(narrow(key), missing); });
    NATIVE("UnityEngine.PlayerPrefs::GetFloat_Injected", [](Span* key, float missing) { return get_float(narrow(key), missing); });
    NATIVE("UnityEngine.PlayerPrefs::TrySetInt_Injected", [](Span* key, int value) { prefs[narrow(key)] = {'i', value, 0, {}}; return true; });
    NATIVE("UnityEngine.PlayerPrefs::TrySetFloat_Injected", [](Span* key, float value) { prefs[narrow(key)] = {'f', 0, value, {}}; return true; });
    NATIVE("UnityEngine.PlayerPrefs::Save", []() { saves++; });
    NATIVE("UnityEngine.SceneManagement.SceneManager::GetActiveScene_Injected", [](Scene* out) { out->handle = scene; });
#undef NATIVE
    return nullptr;
}

bool throws;
Method* tasks;

void execute_tasks(void*, void*) {
    if (!throws) return;
    throws = false;
    throw 1; // Passes through whatever called this, as an exception of the game
}

void build_engine() {
    object_type = add(corlib, "System", "Object", nullptr, OBJECT);
    auto basic = [](const char* name, int code, size_t size) { return add(corlib, "System", name, object_type, code, size); };
    bool_type = basic("Boolean", 0x02, 1);
    sbyte_type = basic("SByte", 0x04, 1);
    byte_type = basic("Byte", 0x05, 1);
    short_type = basic("Int16", 0x06, 2);
    ushort_type = basic("UInt16", 0x07, 2);
    int_type = basic("Int32", 0x08, 4);
    uint_type = basic("UInt32", 0x09, 4);
    long_type = basic("Int64", 0x0a, 8);
    ulong_type = basic("UInt64", 0x0b, 8);
    float_type = basic("Single", 0x0c, 4);
    double_type = basic("Double", 0x0d, 8);
    string_type = basic("String", 0x0e, 8);
    type_type = basic("Type", CLASS, P);
    const size_t empty = field(string_type, "Empty", string_type, STATIC);
    at<void*>(string_type->statics.data(), empty) = text("");

    unity_object = add(engine, "UnityEngine", "Object", object_type);
    native_pointer = field(unity_object, "m_CachedPtr", add(corlib, "System", "IntPtr", object_type, 0x18, P));
    Class* component = add(engine, "UnityEngine", "Component", unity_object);
    Class* switchable = add(engine, "UnityEngine", "Behaviour", component);
    behaviour = add(engine, "UnityEngine", "MonoBehaviour", switchable);
    Class* time = add(engine, "UnityEngine", "Time", object_type);
    Class* player_prefs = add(engine, "UnityEngine", "PlayerPrefs", object_type);
    Class* manager = add(engine, "UnityEngine.SceneManagement", "SceneManager", object_type);
    scene_type = add(engine, "UnityEngine.SceneManagement", "Scene", object_type, VALUE, sizeof(Scene));
    Class* mode = add(engine, "UnityEngine", "FindObjectsSortMode", object_type, VALUE, 4);
    mode->is_enum = true;
    Class* context = add(engine, "UnityEngine", "UnitySynchronizationContext", object_type);
    method(context, "ExecuteTasks", {}, [](void*, void**) { execute_tasks(nullptr, nullptr); return nullptr; });
    tasks = &context->methods.back();
    tasks->code[0] = tasks->code[1] = reinterpret_cast<void*>(execute_tasks);
    // Never removed, as it overrides a method of the system.
    method(unity_object, "ToString", {}, [](void* self, void**) -> Object* {
        return text((component_of(self)->name + " (" + static_cast<Object*>(self)->type->name + ")").c_str());
    });
    if (stripped) return;
    method(unity_object, "get_name", {}, [](void* self, void**) -> Object* { return text(component_of(self)->name.c_str()); });
    method(unity_object, "GetInstanceID", {}, [](void* self, void**) { return box(int_type, component_of(self)->id); });
    // One with the same name and another parameter must not be taken.
    method(unity_object, "FindObjectsByType", {mode}, [](void*, void**) -> Object* { abort(); });
    method(unity_object, "FindObjectsByType", {type_type, mode}, [](void*, void**) -> Object* { return find_components(); });
    method(switchable, "get_isActiveAndEnabled", {}, [](void* self, void**) { return box(bool_type, component_of(self)->active); });
    method(time, "get_timeScale", {}, [](void*, void**) { return box(float_type, time_scale); });
    method(time, "set_timeScale", {float_type}, [](void*, void** a) -> Object* { time_scale = *static_cast<float*>(a[0]); return nullptr; });
    method(manager, "GetActiveScene", {}, [](void*, void**) { return box(scene_type, Scene{scene}); });
    method(manager, "get_sceneCount", {}, [](void*, void**) { return box(int_type, 1); });
    method(player_prefs, "GetInt", {string_type, int_type}, [](void*, void** a) { return box(int_type, get_int(narrow(a[0]), *static_cast<int*>(a[1]))); });
    method(player_prefs, "GetFloat", {string_type, float_type}, [](void*, void** a) { return box(float_type, get_float(narrow(a[0]), *static_cast<float*>(a[1]))); });
    method(player_prefs, "GetString", {string_type, string_type}, [](void*, void** a) -> Object* {
        const auto found = prefs.find(narrow(a[0]));
        return found != prefs.end() && found->second.type == 's' ? text(found->second.words) : static_cast<Object*>(a[1]);
    });
    method(player_prefs, "SetInt", {string_type, int_type}, [](void*, void** a) -> Object* { prefs[narrow(a[0])] = {'i', *static_cast<int*>(a[1]), 0, {}}; return nullptr; });
    method(player_prefs, "SetFloat", {string_type, float_type}, [](void*, void** a) -> Object* { prefs[narrow(a[0])] = {'f', 0, *static_cast<float*>(a[1]), {}}; return nullptr; });
    method(player_prefs, "SetString", {string_type, string_type}, [](void*, void** a) -> Object* {
        auto* value = static_cast<String*>(a[1]);
        prefs[narrow(a[0])] = {'s', 0, 0, std::u16string(value->text, size_t(value->length))};
        return nullptr;
    });
    method(player_prefs, "Save", {}, [](void*, void**) -> Object* { saves++; return nullptr; });
}

// --- The game -----------------------------------------------------------------

namespace control { size_t action, done, saves, handles; }
namespace creature { size_t health; }
namespace player { size_t speed, score, gold, huge, tiny, title, clock, falling, ammo, stats, items, counts, bag, level, parts, state, position; }
namespace stats { size_t hp, mana, deep; }
namespace thing { size_t count, label; }
namespace list { size_t items, size; }
namespace dictionary { size_t entries, count; }
namespace entry { size_t hash, next, key, value; }
Class *control_type, *creature_type, *player_type, *enemy_type, *text_type, *thing_type, *list_type, *entry_type, *dictionary_type, *grid_type;
Object* hero;
int spawned;

Object* new_thing(int count, const char* label) {
    Object* object = create(thing_type);
    at<int>(object, thing::count) = count;
    at<void*>(object, thing::label) = text(label);
    return object;
}

void fill(Object* object) {
    spawned++;
    at<int>(object, creature::health) = 100;
    at<float>(object, player::speed) = 99.6f;
    at<double>(object, player::score) = 1234.5;
    at<int64_t>(object, player::gold) = 5000000000 + spawned;
    at<uint64_t>(object, player::huge) = 3000000000;
    at<int8_t>(object, player::tiny) = -5;
    at<void*>(object, player::title) = text(u"H\u00e9ro \"\U0001f600\"");
    at<int>(object, player::level) = 3;
    at<int8_t>(object, player::state) = -1;
    for (size_t i = 0; i < 3; i++) at<float>(object, player::position + i * 4) = 7.25f + float(i);
    auto* ammo = create_array(int_type, 3);
    for (int i = 0; i < 3; i++) item<int>(ammo, size_t(i)) = 31 + i;
    at<void*>(object, player::ammo) = ammo;
    at<int>(object, player::stats + stats::hp - HEADER) = 41;
    at<float>(object, player::stats + stats::mana - HEADER) = 42.5f;
    at<int64_t>(object, player::stats + stats::deep - HEADER) = 43;
    at<void*>(object, player::bag) = new_thing(51, "bag");
    Object* items = create(list_type);
    auto* array = create_array(thing_type, 4);
    item<void*>(array, 0) = new_thing(61, "sword");
    item<void*>(array, 1) = new_thing(62, "potion");
    item<void*>(array, 2) = new_thing(66, "removed"); // Beyond the size of the list
    at<void*>(items, list::items) = array;
    at<int>(items, list::size) = 2;
    at<void*>(object, player::items) = items;
    Object* counts = create(dictionary_type);
    auto* entries = create_array(entry_type, 4);
    const char* names[] = {"wood", "gone", "stone/raw"};
    for (int i = 0; i < 3; i++) {
        char* e = item<char>(entries, size_t(i)).where - HEADER;
        at<int>(e, entry::hash) = i == 1 ? -1 : 7;
        at<int>(e, entry::next) = i == 1 ? -2 : -1;
        at<void*>(e, entry::key) = text(names[i]);
        at<int>(e, entry::value) = 71 + i;
    }
    at<void*>(counts, dictionary::entries) = entries;
    at<int>(counts, dictionary::count) = 3;
    at<void*>(object, player::counts) = counts;
}

void load_scene() {
    hero = spawn(player_type, "Hero");
    fill(hero);
    for (int i = 0; i < 3; i++) at<int>(spawn(enemy_type, "Enemy", i != 2), creature::health) = 81 + i;
    at<int>(spawn(text_type, "Label"), text_type->fields[0].offset) = 24;
}

void build_game() {
    list_type = add(corlib, "System.Collections.Generic", "List`1", object_type, GENERIC);
    dictionary_type = add(corlib, "System.Collections.Generic", "Dictionary`2", object_type, GENERIC);
    entry_type = add(corlib, "", "Entry", object_type, VALUE);
    entry_type->outer = dictionary_type;
    Class* vector = add(engine, "UnityEngine", "Vector3", object_type, VALUE);
    for (const char* name : {"x", "y", "z"}) field(vector, name, float_type);
    text_type = add(engine, "UnityEngine.UI", "Text", behaviour);
    field(text_type, "m_FontSize", int_type);

    control_type = add(game, "Game", "Control", object_type);
    control::action = field(control_type, "action", int_type, STATIC);
    control::done = field(control_type, "done", int_type, STATIC);
    control::saves = field(control_type, "saves", int_type, STATIC);
    control::handles = field(control_type, "handles", int_type, STATIC);
    field(control_type, "Limit", int_type, STATIC | LITERAL);
    field(control_type, "perThread", int_type, THREAD);
    // A class which the game has not used yet.
    Class* unused = add(game, "Game", "Unused", object_type);
    field(unused, "number", int_type, STATIC);
    unused->started = false;

    thing_type = add(game, "Game", "Thing", object_type);
    thing::count = field(thing_type, "count", int_type);
    thing::label = field(thing_type, "label", string_type);
    Class* inner = add(game, "Game", "Inner", object_type, VALUE);
    stats::deep = field(inner, "deep", long_type, PACKED);
    Class* stats_type = add(game, "Game", "Stats", object_type, VALUE);
    stats::hp = field(stats_type, "hp", int_type);
    stats::mana = field(stats_type, "mana", float_type);
    stats::deep += field(stats_type, "inner", inner, PACKED) - HEADER;

    creature_type = add(game, "Game", "Creature", behaviour);
    creature::health = field(creature_type, "health", int_type);
    enemy_type = add(game, "Game", "Enemy", creature_type);
    player_type = add(game, "Game", "Player", creature_type);
    player::speed = field(player_type, "speed", float_type);
    player::score = field(player_type, "score", double_type, PACKED);
    field(player_type, "alive", bool_type);
    player::gold = field(player_type, "gold", long_type, PACKED);
    player::huge = field(player_type, "huge", ulong_type, PACKED);
    player::tiny = field(player_type, "tiny", sbyte_type);
    player::title = field(player_type, "title", string_type);
    player::clock = field(player_type, "clock", float_type);
    player::falling = field(player_type, "falling", int_type);
    player::level = field(player_type, "<Level>k__BackingField", int_type);
    field(player_type, "fixed", int_type, READ_ONLY);
    Class* state = add(game, "Game", "State", object_type, VALUE);
    field(state, "value__", sbyte_type);
    state->is_enum = true;
    constant(state, "Falling", -1);
    constant(state, "Idle", 0);
    constant(state, "Running", 2);
    player::state = field(player_type, "state", state);
    player::position = field(player_type, "position", vector);
    player::ammo = field(player_type, "ammo", array_of(int_type));
    player::stats = field(player_type, "stats", stats_type, PACKED);
    player::bag = field(player_type, "bag", thing_type);
    player::items = field(player_type, "items", list_type);
    player::counts = field(player_type, "counts", dictionary_type);
    player::parts = field(player_type, "me", player_type);

    list::items = field(list_type, "_items", array_of(thing_type));
    list::size = field(list_type, "_size", int_type);
    entry::hash = field(entry_type, "hashCode", int_type);
    entry::next = field(entry_type, "next", int_type);
    entry::key = field(entry_type, "key", string_type);
    entry::value = field(entry_type, "value", int_type);
    dictionary::entries = field(dictionary_type, "_entries", array_of(entry_type));
    dictionary::count = field(dictionary_type, "_count", int_type);
    grid_type = add(game, "Game", "Grid", object_type);
    field(grid_type, "cells", array_of(array_of(int_type)), STATIC);

    prefs["coins"] = {'i', 12, 0, {}};
    prefs["volume"] = {'f', 0, 0.5f, {}};
    prefs["name"] = {'s', 0, 0, u"An\u00e9 & Co"};
    prefs["hidden"] = {'i', 5, 0, {}};
    load_scene();
}

void replace_hero() {
    Object* old = hero;
    destroy(old);
    hero = spawn(player_type, "Hero");
    fill(hero);
}

int paused;

void act(int action) {
    Object* items = hero ? static_cast<Object*>(at<Object*>(hero, player::items)) : nullptr;
    switch (action) {
        case 1: // The hero is hit
            at<int>(hero, creature::health) += -10;
            at<float>(hero, player::speed) += 1;
            at<int8_t>(hero, player::state) = 2;
            break;
        case 2: replace_hero(); break;
        case 3: // Another scene
            for (size_t i = 0; i < components.size(); i++)
                if (components[i].object) destroy(components[i].object);
            scene++;
            load_scene();
            break;
        case 4: // Another bag, while the old one is still in memory for a while
            later<void>(at<void*>(hero, player::bag));
            at<void*>(hero, player::bag) = new_thing(52, "bag");
            break;
        case 5: { // The list grows, and something new comes first
            Array* old = at<Array*>(items, list::items);
            auto* array = create_array(thing_type, 8);
            const int count = at<int>(items, list::size);
            for (int i = 0; i < count; i++) item<void*>(array, size_t(i) + 1) = item<void*>(old, size_t(i));
            item<void*>(array, 0) = new_thing(60 - count, "new");
            at<void*>(items, list::items) = array;
            at<int>(items, list::size) = count + 1;
            later(old);
            break;
        }
        case 6: paused = 300; break;
        case 7: throws = true; break;
        case 8: { // More values than a scan keeps
            auto* cells = create_array(array_of(int_type), 130);
            for (size_t y = 0; y < 130; y++) {
                auto* row = create_array(int_type, 4096);
                for (size_t x = 0; x < 4096; x++) item<int>(row, x) = 777;
                item<void*>(cells, y) = row;
            }
            at<void*>(grid_type->statics.data(), 0) = cells;
            break;
        }
        case 9: {
            Array* cells = at<Array*>(grid_type->statics.data(), 0);
            for (size_t y = 0; y < 130; y++) later<void>(item<void*>(cells, y));
            later(cells);
            at<void*>(grid_type->statics.data(), 0) = nullptr;
            break;
        }
        case 10: destroy(hero); hero = nullptr; break; // Gone, for now
        case 12: at<float>(hero, player::speed) = NAN; break;
        case 11: hero = spawn(player_type, "Hero"); fill(hero); break;
    }
}

// --- Exports ------------------------------------------------------------------

// How far il2cpp_init has come, which takes a while on a slow phone: nothing,
// the classes, everything.
std::atomic<int> started{0};

EXPORT void mock_start() {
#ifdef MONO
    build_engine();
#else
    usleep(1500000);
    build_engine();
    void* text;
    char* const empty = string_type->statics.data();
    memcpy(&text, empty, sizeof text);
    memset(empty, 0, sizeof text);
    started = 1;
    usleep(700000);
    memcpy(empty, &text, sizeof text);
#endif
    build_game();
    started = 2;
}

EXPORT Method* mock_tasks() { return tasks; }

/// One frame of the game. Returns how many milliseconds it hangs.
EXPORT int mock_frame() {
    char* statics = control_type->statics.data();
    if (int action = at<int>(statics, control::action)) {
        at<int>(statics, control::action) = 0;
        act(action);
        at<int>(statics, control::done) += 1;
    }
    at<int>(statics, control::saves) = saves;
    at<int>(statics, control::handles) = live_handles;
    if (hero) {
        at<float>(hero, player::clock) += time_scale / 100;
        at<int>(hero, player::falling) += -1;
    }
    for (auto& entry : garbage) entry.frames--;
    while (!garbage.empty() && garbage.front().frames <= 0) {
        collect(garbage.front().object);
        garbage.pop_front();
    }
    return std::exchange(paused, 0) * 10;
}

template <typename T> T* next(std::deque<T>& list, void** position) {
    auto& index = *reinterpret_cast<uintptr_t*>(position);
    return index < list.size() ? &list[index++] : nullptr;
}

EXPORT Class* API(class_from_name)(const Image* image, const char* space, const char* name) {
    for (Class* type : image->classes)
        if (!type->outer && type->space == space && type->name == name) return type;
    return nullptr;
}
#ifdef MONO
EXPORT Class* mono_class_from_mono_type(const Type* type) { return type->type; }
EXPORT Class* mono_class_get_nesting_type(Class* type) { return type->outer; }
#else
EXPORT Class* il2cpp_class_from_type(const Type* type) { return type->type; }
EXPORT Class* il2cpp_class_get_declaring_type(Class* type) { return type->outer; }
#endif
EXPORT Class* API(class_get_element_class)(Class* type) { return type->element ? type->element : type; }
EXPORT Class* API(class_get_parent)(Class* type) { return type->parent; }
EXPORT const Image* API(class_get_image)(Class* type) { return type->image; }
EXPORT const char* API(class_get_name)(Class* type) { return type->name.c_str(); }
EXPORT const char* API(class_get_namespace)(Class* type) { return type->space.c_str(); }
EXPORT const Type* API(class_get_type)(Class* type) { return &type->type; }
EXPORT Field* API(class_get_fields)(Class* type, void** position) { return next(type->fields, position); }
EXPORT Method* API(class_get_methods)(Class* type, void** position) { return next(type->methods, position); }
EXPORT int API(class_is_valuetype)(Class* type) { return is_struct(type); }
EXPORT int API(class_is_enum)(Class* type) { return type->is_enum; }
EXPORT int API(class_value_size)(Class* type, uint32_t* align) { *align = 4; return int(type->size - HEADER); }
EXPORT int API(array_element_size)(Class* type) { return int(width(type->element)); }
EXPORT uintptr_t API(array_length)(const Array* array) { return array->length; }
EXPORT const char* API(field_get_name)(Field* field) { return field->name.c_str(); }
EXPORT const Type* API(field_get_type)(Field* field) { return field->type; }
EXPORT int API(field_get_flags)(Field* field) { return field->flags; }
EXPORT size_t API(field_get_offset)(Field* field) { return field->offset; }
EXPORT int API(type_get_type)(const Type* type) { return type->code; }
EXPORT Class* API(object_get_class)(const Object* object) { return object->type; }
EXPORT const char* API(method_get_name)(const Method* method) { return method->name.c_str(); }
EXPORT Class* API(method_get_class)(const Method* method) { return method->owner; }
EXPORT const char* API(image_get_name)(const Image* image) { return image->name.c_str(); }
EXPORT const char16_t* API(string_chars)(const String* string) { return string->text; }
EXPORT int API(string_length)(const String* string) { return string->length; }

EXPORT Object* API(runtime_invoke)(const Method* method, void* self, void** arguments, Object**) {
#ifndef MONO
    // Code compiled by IL2CPP is called through the method.
    if (method == tasks) {
        reinterpret_cast<void (*)(void*, const void*)>(method->code[0])(self, method);
        return nullptr;
    }
#endif
    Object* result = method->call(self, arguments);
    if (result && !component_of(result)) later(result);
    return result;
}

uintptr_t new_handle(void* object, bool weak) {
    live_handles++;
    if (free_handles.empty()) {
        free_handles.push_back(handles.size());
        handles.push_back({});
    }
    const uintptr_t handle = free_handles.back();
    free_handles.pop_back();
    handles[handle] = {static_cast<Object*>(object), weak, true};
    return handle;
}
EXPORT uintptr_t API(gchandle_new)(void* object, int) { return new_handle(object, false); }
EXPORT uintptr_t API(gchandle_new_weakref)(void* object, int) { return new_handle(object, true); }
EXPORT void* API(gchandle_get_target)(uintptr_t handle) {
    if (!handles.at(handle).used) abort();
    return handles[handle].target;
}
EXPORT void API(gchandle_free)(uintptr_t handle) {
    if (!handle || !handles.at(handle).used) abort();
    handles[handle] = {};
    free_handles.push_back(handle);
    live_handles--;
}
EXPORT const Image* API(assembly_get_image)(void* assembly) { return static_cast<Image*>(assembly); }

#ifdef MONO
EXPORT void* mono_get_root_domain() { return &corlib; }
EXPORT void mono_assembly_foreach(void (*visit)(void*, void*), void* data) { for (Image* image : files) visit(image, data); }
EXPORT int mono_image_get_table_rows(const Image* image, int) { return int(image->classes.size()); }
EXPORT Class* mono_class_get(const Image* image, uint32_t token) { return image->classes.at(token - 0x02000001); }
EXPORT void* mono_unity_class_try_get_vtable(void*, Class* type) { return type->started ? type : nullptr; }
EXPORT void* mono_class_vtable(void*, Class* type) { return type; }
EXPORT void mono_field_static_get_value(void*, Field* field, void* value) { read_constant(field, value); }
EXPORT char* mono_vtable_get_static_field_data(void* table) { return static_cast<Class*>(table)->statics.data(); }
EXPORT char* mono_array_addr_with_size(const Array* array, int size, uintptr_t index) {
    return reinterpret_cast<char*>(reinterpret_cast<uintptr_t>(array) + sizeof(Array) + uintptr_t(size) * index);
}
EXPORT void* mono_method_signature(const Method* method) { return const_cast<Method*>(method); }
EXPORT uint32_t mono_signature_get_param_count(void* method) { return uint32_t(static_cast<Method*>(method)->parameters.size()); }
EXPORT const Type* mono_signature_get_params(void* method, void** position) {
    auto& index = *reinterpret_cast<uintptr_t*>(position);
    return static_cast<Method*>(method)->parameters.at(index++);
}
EXPORT Object* mono_type_get_object(void*, const Type*) { static Object* object = create(type_type); return object; }
EXPORT String* mono_string_new_utf16(void*, const char16_t* value, int length) { return text(std::u16string(value, size_t(length))); }
EXPORT void mono_gc_wbarrier_generic_store(void** at, void* value) { *at = value; }
#else
EXPORT void* il2cpp_domain_get() { return &corlib; }
EXPORT void* const* il2cpp_domain_get_assemblies(void*, size_t* count) { *count = 3; return reinterpret_cast<void* const*>(files); }
EXPORT size_t il2cpp_image_get_class_count(const Image* image) { return image->classes.size(); }
EXPORT Class* il2cpp_image_get_class(const Image* image, size_t index) { return image->classes.at(index); }
EXPORT char* il2cpp_class_get_static_field_data(Class* type) { return type->started ? type->statics.data() : nullptr; }
EXPORT void il2cpp_field_static_get_value(Field* field, void* value) { read_constant(field, value); }
EXPORT int il2cpp_array_object_header_size() { return sizeof(Array); }
EXPORT uint32_t il2cpp_method_get_param_count(const Method* method) { return uint32_t(method->parameters.size()); }
EXPORT const Type* il2cpp_method_get_param(const Method* method, uint32_t index) { return method->parameters.at(index); }
EXPORT Object* il2cpp_type_get_object(const Type*) { static Object* object = create(type_type); return object; }
EXPORT String* il2cpp_string_new_utf16(const char16_t* value, int length) { return text(std::u16string(value, size_t(length))); }
EXPORT void il2cpp_gc_wbarrier_set_field(void*, void** at, void* value) { *at = value; }
EXPORT void* il2cpp_thread_attach(void*) { return &corlib; }
EXPORT void il2cpp_thread_detach(void*) {}
EXPORT const Image* il2cpp_get_corlib() { return started ? &corlib : nullptr; }
// Unity 6 reads the data of the finalizer here, which does not exist before.
EXPORT bool il2cpp_is_vm_thread(void*) {
    if (started < 2) abort();
    return true;
}
EXPORT void* il2cpp_resolve_icall(const char* name) { return native(name); }
#endif
