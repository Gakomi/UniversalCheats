#include "engine.h"

#include "text.h"

namespace engine {

namespace {

// Text as native code receives it since Unity 6.
struct Span {
    const char16_t* text;
    int length;
};

void* native(const char* name) { return !api.mono && api.resolve_icall ? api.resolve_icall(name) : nullptr; }

template <typename F> F as(void* function) {
    F typed;
    memcpy(&typed, &function, sizeof typed);
    return typed;
}

/// A managed method, or the native function behind it if it was removed.
struct Function {
    Method* method = nullptr;
    void* code = nullptr;
    void* modern = nullptr; // Since Unity 6, with native pointers and spans
    explicit operator bool() const { return method || code || modern; }

    void find(Class* type, const char* name, std::initializer_list<const char*> types, const char* icall = nullptr) {
        method = find_method(type, name, types);
        if (method || !icall) return;
        code = native(icall);
        if (!code) modern = native((std::string(icall) + "_Injected").c_str());
    }
};

Class* behaviour;
Function get_scale, set_scale, set_background, active, name, to_string, instance, entity, active_scene, scene_count;
Function get_int, get_float, get_string, set_int, set_float, set_string, save;
uint32_t native_pointer;

struct Finder {
    const char* space;
    const char* type;
    const char* name;
    std::initializer_list<const char*> types;
};
// The newest first, as the old ones were removed over time.
const Finder FINDERS[] = {
    {"UnityEngine", "Object", "FindObjectsByType", {"Type", "FindObjectsInactive", "FindObjectsSortMode"}},
    {"UnityEngine", "Object", "FindObjectsByType", {"Type", "FindObjectsSortMode"}},
    {"UnityEngine", "Object", "FindObjectsByType", {"Type", "FindObjectsInactive"}},
    {"UnityEngine", "Object", "FindObjectsByType", {"Type"}},
    {"UnityEngine", "Object", "FindObjectsOfType", {"Type", "Boolean"}},
    {"UnityEngine", "Object", "FindObjectsOfType", {"Type"}},
};
// Unused parameters do no harm, so one call fits all versions.
const char* const NATIVE_FINDERS[] = {
    "UnityEngine.Object::FindObjectsByType",
    "UnityEngine.Object::FindObjectsOfType",
    "UnityEngine.ResourcesAPIInternal::FindObjectsOfTypeAll",
    "UnityEngine.Resources::FindObjectsOfTypeAll",
};
// What the trainer set, for games that only ever change the time scale.
float last_scale = 1;
Method* finder;
void* native_finder;

}

void prepare() {
    Class* object = find_class("UnityEngine", "Object");
    Class* time = find_class("UnityEngine", "Time");
    behaviour = find_class("UnityEngine", "MonoBehaviour");
    void* position = nullptr;
    while (Field* field = object ? api.class_get_fields(object, &position) : nullptr)
        if (strcmp(api.field_get_name(field), "m_CachedPtr") == 0) native_pointer = uint32_t(api.field_get_offset(field));
    set_native_pointer(native_pointer);
    get_scale.find(time, "get_timeScale", {}, "UnityEngine.Time::get_timeScale");
    set_scale.find(time, "set_timeScale", {"Single"}, "UnityEngine.Time::set_timeScale");
    set_background.find(find_class("UnityEngine", "Application"), "set_runInBackground", {"Boolean"}, "UnityEngine.Application::set_runInBackground");
    active.find(find_class("UnityEngine", "Behaviour"), "get_isActiveAndEnabled", {}, "UnityEngine.Behaviour::get_isActiveAndEnabled");
    name.find(object, "get_name", {}, "UnityEngine.Object::GetName");
    // "Player (PlayerStats)". Never removed, as it overrides a system method.
    to_string.find(object, "ToString", {});
    instance.find(object, "GetInstanceID", {});
    entity.find(object, "GetEntityId", {});
    Class* scenes = find_class("UnityEngine.SceneManagement", "SceneManager");
    active_scene.find(scenes, "GetActiveScene", {}, "UnityEngine.SceneManagement.SceneManager::GetActiveScene");
    scene_count.find(scenes, "get_sceneCount", {}, "UnityEngine.SceneManagement.SceneManager::get_sceneCount");

    Class* prefs = find_class("UnityEngine", "PlayerPrefs");
    get_int.find(prefs, "GetInt", {"String", "Int32"}, "UnityEngine.PlayerPrefs::GetInt");
    get_float.find(prefs, "GetFloat", {"String", "Single"}, "UnityEngine.PlayerPrefs::GetFloat");
    get_string.find(prefs, "GetString", {"String", "String"}, "UnityEngine.PlayerPrefs::GetString");
    // Its result has to be released in a way that differs between versions.
    get_string.modern = nullptr;
    set_int.find(prefs, "SetInt", {"String", "Int32"}, "UnityEngine.PlayerPrefs::TrySetInt");
    set_float.find(prefs, "SetFloat", {"String", "Single"}, "UnityEngine.PlayerPrefs::TrySetFloat");
    set_string.find(prefs, "SetString", {"String", "String"}, "UnityEngine.PlayerPrefs::TrySetSetString");
    save.find(prefs, "Save", {}, "UnityEngine.PlayerPrefs::Save");

    for (const auto& way : FINDERS)
        if (!finder) finder = find_method(find_class(way.space, way.type), way.name, way.types);
    for (const char* way : NATIVE_FINDERS)
        if (!native_finder) native_finder = native(way);
}

// --- Time ---------------------------------------------------------------------

bool has_time_scale() { return bool(set_scale); }
bool sees_time_scale() { return get_scale.method || get_scale.code; }

bool time_scale(float& value) {
    if (!sees_time_scale()) {
        value = last_scale;
        return has_time_scale();
    }
    if (get_scale.method) {
        Object* result = invoke(get_scale.method);
        if (result) value = load<float>(unbox(result));
        return result;
    }
    value = as<float (*)()>(get_scale.code)();
    return true;
}

bool set_time_scale(float value) {
    last_scale = value;
    if (set_scale.method) {
        void* arguments[] = {&value};
        invoke(set_scale.method, nullptr, arguments);
    } else if (set_scale.code) {
        as<void (*)(float)>(set_scale.code)(value);
    }
    return bool(set_scale);
}

void run_in_background() {
    bool on = true;
    void* arguments[] = {&on};
    if (set_background.method) invoke(set_background.method, nullptr, arguments);
    else if (set_background.code) as<void (*)(bool)>(set_background.code)(on);
}

// --- Objects ------------------------------------------------------------------

Object* behaviours() {
    if (!behaviour) return nullptr;
    Object* type = type_object(behaviour);
    if (finder) {
        // Every other parameter is an option, and its first value is right:
        // leave out inactive objects, in any order.
        int option = 0;
        void* arguments[] = {type, &option, &option};
        if (Object* found = invoke(finder, nullptr, arguments)) return found;
    }
    return native_finder ? as<Object* (*)(Object*, int, int)>(native_finder)(type, 0, 0) : nullptr;
}

bool is_active(void* object) {
    if (!is_loaded(object)) return false;
    if (active.method) {
        Object* result = invoke(active.method, object);
        return result && *unbox(result);
    }
    if (active.code) return as<int (*)(void*)>(active.code)(object) & 0xff;
    if (active.modern) return as<int (*)(void*)>(active.modern)(load<void*>(static_cast<char*>(object) + native_pointer)) & 0xff;
    return true;
}

Root& root(Node* node) {
    node = root_of(node);
    Root& root = *node->root;
    char* object = root.known ? nullptr : address(node);
    if (!object) return root;
    root.known = true;
    if (name.method || name.code) {
        root.owner = text_of(name.method ? invoke(name.method, object) : as<Object* (*)(void*)>(name.code)(object));
    } else if (to_string.method) {
        root.owner = text_of(invoke(to_string.method, object));
        const size_t type = root.owner.rfind(" (");
        if (type != std::string::npos) root.owner.resize(type);
    }
    Object* id = instance.method ? invoke(instance.method, object) : entity.method ? invoke(entity.method, object) : nullptr;
    uint32_t align;
    if (id) root.instance = api.class_value_size(api.object_get_class(id), &align) >= 8 ? load<int64_t>(unbox(id)) : load<int32_t>(unbox(id));
    else root.instance = int64_t(reinterpret_cast<uintptr_t>(object) >> 3);
    return root;
}

bool scene(int64_t& key) {
    key = 0;
    if (active_scene.method) {
        Object* result = invoke(active_scene.method);
        uint32_t align;
        if (!result) return false;
        const bool wide = api.class_value_size(api.object_get_class(result), &align) >= 8;
        key = wide ? load<int64_t>(unbox(result)) : load<int32_t>(unbox(result));
    } else if (active_scene.modern) {
        as<void (*)(int64_t*)>(active_scene.modern)(&key);
    } else {
        return false;
    }
    int count = 0;
    if (scene_count.method) {
        if (Object* result = invoke(scene_count.method)) count = load<int32_t>(unbox(result));
    } else if (scene_count.code) {
        count = as<int (*)()>(scene_count.code)();
    }
    key = key * 31 + count;
    return true;
}

// --- Preferences --------------------------------------------------------------

namespace {

// Calls a getter, whichever way it exists. T is int or float.
template <typename T> bool get(const Function& from, const std::string& key, T missing, T& value) {
    if (from.method) {
        void* arguments[] = {new_string(key), &missing};
        Object* result = invoke(from.method, nullptr, arguments);
        if (result) value = load<T>(unbox(result));
        return result;
    }
    if (from.code) value = as<T (*)(String*, T)>(from.code)(new_string(key), missing);
    if (from.modern) {
        const auto wide = to_utf16(key);
        Span span{wide.data(), int(wide.size())};
        value = as<T (*)(Span*, T)>(from.modern)(&span, missing);
    }
    return from.code || from.modern;
}

bool get(const Function& from, const std::string& key, const std::string& missing, std::string& value) {
    void* arguments[] = {new_string(key), new_string(missing)};
    Object* result = nullptr;
    if (from.method) result = invoke(from.method, nullptr, arguments);
    else if (from.code) result = as<Object* (*)(void*, void*)>(from.code)(arguments[0], arguments[1]);
    if (result) value = text_of(result);
    return result;
}

// A key exists with a type if two defaults give the same result. HasKey would
// not tell the type, and is missing in many games.
template <typename T> bool exists(const Function& from, const std::string& key, T one, T other, T& value) {
    T second{};
    return get(from, key, one, value) && get(from, key, other, second) && value == second;
}

template <typename T> bool set(const Function& to, const std::string& key, T value) {
    if (to.method) {
        void* arguments[] = {new_string(key), &value};
        invoke(to.method, nullptr, arguments);
    } else if (to.code) {
        as<int (*)(String*, T)>(to.code)(new_string(key), value);
    } else if (to.modern) {
        const auto wide = to_utf16(key);
        Span span{wide.data(), int(wide.size())};
        as<int (*)(Span*, T)>(to.modern)(&span, value);
    }
    return bool(to);
}

}

bool has_prefs() { return get_int || get_float || get_string; }

bool read_pref(const std::string& key, Value& value, Kind known) {
    const bool any = known == Kind::None;
    int whole = 0;
    float number = 0;
    value = {};
    if ((any || known == Kind::Int) && exists(get_int, key, 0, 1, whole)) {
        value.kind = Kind::Int;
        value.whole = whole;
    } else if ((any || known == Kind::Float) && exists(get_float, key, 0.f, 1.f, number)) {
        value.kind = Kind::Float;
        value.real = number;
    } else if ((any || known == Kind::String) && exists<std::string>(get_string, key, "", "?", value.text)) {
        value.kind = Kind::String;
    }
    return value.kind != Kind::None;
}

bool write_pref(const std::string& key, const Value& value) {
    if (value.kind == Kind::Int) return set(set_int, key, int(value.whole));
    if (value.kind == Kind::Float) return set(set_float, key, float(value.real));
    if (value.kind != Kind::String) return false;
    void* arguments[] = {new_string(key), new_string(value.text)};
    if (set_string.method) {
        invoke(set_string.method, nullptr, arguments);
    } else if (set_string.code) {
        as<int (*)(void*, void*)>(set_string.code)(arguments[0], arguments[1]);
    } else if (set_string.modern) {
        const auto wide = to_utf16(key), text = to_utf16(value.text);
        Span spans[] = {{wide.data(), int(wide.size())}, {text.data(), int(text.size())}};
        as<int (*)(Span*, Span*)>(set_string.modern)(&spans[0], &spans[1]);
    }
    return bool(set_string);
}

void save_prefs() {
    if (save.method) invoke(save.method);
    else if (save.code) as<void (*)()>(save.code)();
}

}
