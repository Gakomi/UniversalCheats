#include "runtime.h"

#include "platform.h"
#include "text.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <unordered_map>

Api api;

namespace {

constexpr uint32_t HEADER = 2 * sizeof(void*);
constexpr int STRING = 0x0e;
uint32_t array_begin;
// UnityEngine.Object.m_CachedPtr. Null once the object is destroyed.
uint32_t native_pointer;
// Where Il2CppClass keeps static_fields, for versions which do not tell.
uint32_t statics_at;

struct Import {
    void* to;
    const char* il2cpp;
    const char* mono;
    bool needed;
};

const Import IMPORTS[] = {
    {&api.class_from_name, "class_from_name", "class_from_name", true},
    {&api.class_from_type, "class_from_type", "class_from_mono_type", true},
    {&api.class_get_element_class, "class_get_element_class", "class_get_element_class", true},
    {&api.class_get_parent, "class_get_parent", "class_get_parent", true},
    {&api.class_get_declaring_type, "class_get_declaring_type", "class_get_nesting_type", true},
    {&api.class_get_image, "class_get_image", "class_get_image", true},
    {&api.class_get_name, "class_get_name", "class_get_name", true},
    {&api.class_get_namespace, "class_get_namespace", "class_get_namespace", true},
    {&api.class_get_type, "class_get_type", "class_get_type", true},
    {&api.class_get_fields, "class_get_fields", "class_get_fields", true},
    {&api.class_get_methods, "class_get_methods", "class_get_methods", true},
    {&api.class_is_valuetype, "class_is_valuetype", "class_is_valuetype", true},
    {&api.class_is_enum, "class_is_enum", "class_is_enum", true},
    {&api.class_value_size, "class_value_size", "class_value_size", true},
    {&api.array_element_size, "array_element_size", "array_element_size", true},
    {&api.array_length, "array_length", "array_length", true},
    {&api.field_get_name, "field_get_name", "field_get_name", true},
    {&api.field_get_type, "field_get_type", "field_get_type", true},
    {&api.field_get_flags, "field_get_flags", "field_get_flags", true},
    {&api.field_get_offset, "field_get_offset", "field_get_offset", true},
    {&api.type_get_type, "type_get_type", "type_get_type", true},
    {&api.object_get_class, "object_get_class", "object_get_class", true},
    {&api.method_get_name, "method_get_name", "method_get_name", true},
    {&api.method_get_class, "method_get_class", "method_get_class", true},
    {&api.runtime_invoke, "runtime_invoke", "runtime_invoke", true},
    {&api.image_get_name, "image_get_name", "image_get_name", true},
    {&api.string_chars, "string_chars", "string_chars", true},
    {&api.string_length, "string_length", "string_length", true},
    {&api.gchandle_new, "gchandle_new", "gchandle_new", true},
    {&api.gchandle_new_weakref, "gchandle_new_weakref", "gchandle_new_weakref", true},
    {&api.gchandle_get_target, "gchandle_get_target", "gchandle_get_target", true},
    {&api.gchandle_free, "gchandle_free", "gchandle_free", true},

    {&api.domain_get, "domain_get", nullptr, true},
    {&api.get_corlib, "get_corlib", nullptr, false},
    {&api.domain_get_assemblies, "domain_get_assemblies", nullptr, true},
    {&api.assembly_get_image, "assembly_get_image", "assembly_get_image", true},
    {&api.image_get_class_count, "image_get_class_count", nullptr, false},
    {&api.image_get_class, "image_get_class", nullptr, false},
    {&api.class_get_static_field_data, "class_get_static_field_data", nullptr, false},
    {&api.field_static_get_value, "field_static_get_value", nullptr, true},
    {&api.array_object_header_size, "array_object_header_size", nullptr, false},
    {&api.method_get_param_count, "method_get_param_count", nullptr, true},
    {&api.method_get_param, "method_get_param", nullptr, true},
    {&api.type_get_object, "type_get_object", nullptr, true},
    {&api.string_new_utf16, "string_new_utf16", nullptr, true},
    {&api.wbarrier_set_field, "gc_wbarrier_set_field", nullptr, false},
    {&api.thread_attach, "thread_attach", nullptr, true},
    {&api.thread_detach, "thread_detach", nullptr, true},
    {&api.is_vm_thread, "is_vm_thread", nullptr, true},
    {&api.resolve_icall, "resolve_icall", nullptr, false},

    {&api.get_root_domain, nullptr, "get_root_domain", true},
    {&api.assembly_foreach, nullptr, "assembly_foreach", true},
    {&api.image_get_table_rows, nullptr, "image_get_table_rows", false},
    {&api.class_get, nullptr, "class_get", true},
    {&api.class_try_get_vtable, nullptr, "unity_class_try_get_vtable", false},
    {&api.class_vtable, nullptr, "class_vtable", true},
    {&api.vtable_get_static_field_data, nullptr, "vtable_get_static_field_data", false},
    {&api.array_addr_with_size, nullptr, "array_addr_with_size", true},
    {&api.method_signature, nullptr, "method_signature", true},
    {&api.signature_get_param_count, nullptr, "signature_get_param_count", true},
    {&api.signature_get_params, nullptr, "signature_get_params", true},
    {&api.mono_type_get_object, nullptr, "type_get_object", true},
    {&api.mono_string_new_utf16, nullptr, "string_new_utf16", true},
    {&api.wbarrier_generic_store, nullptr, "gc_wbarrier_generic_store", false},
    {&api.mono_field_static_get_value, nullptr, "field_static_get_value", false},
};

// C++ returns bool in 8 bits and leaves the others undefined. Mono returns int.
bool yes(int result) { return api.mono ? result != 0 : (result & 0xff) != 0; }

bool starts(std::string_view text, std::string_view with) { return text.substr(0, with.size()) == with; }

}

bool load_runtime(void* library, bool mono) {
    api.mono = mono;
    for (const auto& import : IMPORTS) {
        const char* name = mono ? import.mono : import.il2cpp;
        if (!name) continue;
        void* found = platform::symbol(library, (std::string(mono ? "mono_" : "il2cpp_") + name).c_str());
        if (!found && import.needed) {
            platform::log(std::string("missing ") + name);
            return false;
        }
        memcpy(import.to, &found, sizeof found);
    }
    return true;
}

// A slow device can take seconds to get here. Nothing below reads anything that
// may not exist yet: IL2CPP publishes corlib once it can look up classes, and
// fills String.Empty right after it has started the finalizer.
bool runtime_started() {
    if (api.get_corlib && api.class_get_static_field_data) {
        const Image* corlib = api.get_corlib();
        Class* string = corlib ? api.class_from_name(corlib, "System", "String") : nullptr;
        const char* data = string ? api.class_get_static_field_data(string) : nullptr;
        if (!data) return false;
        void* position = nullptr;
        while (Field* field = api.class_get_fields(string, &position)) {
            if (strcmp(api.field_get_name(field), "Empty") != 0) continue;
            if (!load<void*>(data + int(api.field_get_offset(field)))) return false;
            break;
        }
    }
    // Asks for the thread of the finalizer. Since Unity 6 this crashes if there
    // is no finalizer yet.
    return (api.is_vm_thread(nullptr) & 0xff) != 0;
}

// Unity before 2019.3 has no function for static_fields. It is word 23 of the
// class since 2018.3. String.Empty always exists, so it can prove that.
static void find_static_fields() {
    if (api.mono || api.class_get_static_field_data) return;
    Class* string = find_class("System", "String");
    void* position = nullptr;
    while (Field* field = string ? api.class_get_fields(string, &position) : nullptr) {
        if (strcmp(api.field_get_name(field), "Empty") != 0) continue;
        void* empty = nullptr;
        api.field_static_get_value(field, &empty);
        const uint32_t at = 23 * sizeof(void*);
        const char* data = load<char*>(reinterpret_cast<char*>(string) + at);
        const int offset = int(api.field_get_offset(field));
        if (empty && data && offset >= 0 && load<void*>(data + offset) == empty) statics_at = at;
        return;
    }
}

void prepare_runtime() {
    // The class, monitor, bounds and length, aligned for 64-bit elements.
    array_begin = 4 * sizeof(void*);
    if (!api.mono && api.array_object_header_size) array_begin = uint32_t(api.array_object_header_size());
    if (api.mono) array_begin = uint32_t(reinterpret_cast<uintptr_t>(api.array_addr_with_size(nullptr, 1, 0)));
    find_static_fields();
}

uint32_t array_data() { return array_begin; }
void set_native_pointer(uint32_t offset) { native_pointer = offset; }

std::vector<const Image*> images() {
    std::vector<const Image*> found;
    if (api.mono) {
        api.assembly_foreach([](void* assembly, void* list) {
            if (const Image* image = api.assembly_get_image(assembly)) static_cast<std::vector<const Image*>*>(list)->push_back(image);
        }, &found);
        return found;
    }
    size_t count = 0;
    void* const* assemblies = api.domain_get_assemblies(api.domain_get(), &count);
    for (size_t i = 0; assemblies && i < count; i++)
        if (const Image* image = api.assembly_get_image(assemblies[i])) found.push_back(image);
    return found;
}

Class* find_class(const char* space, const char* name) {
    // Unity spreads its classes over different modules in each version.
    for (const Image* image : images())
        if (Class* found = api.class_from_name(image, space, name)) return found;
    return nullptr;
}

Method* find_method(Class* type, const char* name, std::initializer_list<const char*> types) {
    void* position = nullptr;
    while (Method* method = type ? api.class_get_methods(type, &position) : nullptr) {
        if (strcmp(api.method_get_name(method), name) != 0) continue;
        void* signature = api.mono ? api.method_signature(method) : nullptr;
        if (api.mono && !signature) continue;
        const uint32_t count = api.mono ? api.signature_get_param_count(signature) : api.method_get_param_count(method);
        if (count != types.size()) continue;
        void* parameter = nullptr;
        uint32_t i = 0;
        bool fits = true;
        for (const char* wanted : types) {
            const Type* given = api.mono ? api.signature_get_params(signature, &parameter) : api.method_get_param(method, i++);
            Class* actual = given ? api.class_from_type(given) : nullptr;
            fits = fits && actual && strcmp(api.class_get_name(actual), wanted) == 0;
        }
        // The first word of an IL2CPP method is its code, which may be stripped.
        if (fits && (api.mono || load<void*>(method))) return method;
    }
    return nullptr;
}

Object* invoke(const Method* method, void* self, void** arguments) {
    Object* exception = nullptr;
    Object* result = api.runtime_invoke(method, self, arguments, &exception);
    return exception ? nullptr : result;
}

Object* type_object(Class* type) {
    const Type* t = api.class_get_type(type);
    return api.mono ? api.mono_type_get_object(api.get_root_domain(), t) : api.type_get_object(t);
}

String* new_string(const std::string& text) {
    const auto wide = to_utf16(text);
    const int length = int(wide.size());
    return api.mono ? api.mono_string_new_utf16(api.get_root_domain(), wide.data(), length) : api.string_new_utf16(wide.data(), length);
}

std::string text_of(const void* string) {
    if (!string) return {};
    const int length = api.string_length(string);
    return length > 0 ? to_utf8(api.string_chars(string), size_t(length)) : "";
}

char* unbox(Object* object) { return reinterpret_cast<char*>(object) + HEADER; }

char* static_data(Class* type) {
    if (api.mono) {
        if (!api.vtable_get_static_field_data) return nullptr;
        // Creating the table reserves the fields, but runs no code of the game.
        void* table = (api.class_try_get_vtable ? api.class_try_get_vtable : api.class_vtable)(api.get_root_domain(), type);
        return table ? api.vtable_get_static_field_data(table) : nullptr;
    }
    // Null until the game uses the class, so nothing has to be started here.
    if (api.class_get_static_field_data) return api.class_get_static_field_data(type);
    return statics_at ? load<char*>(reinterpret_cast<char*>(type) + statics_at) : nullptr;
}

// --- Values -------------------------------------------------------------------

namespace {

const char* const NAMES[] = {
    "", "Bool", "SByte", "Byte", "Short", "UShort", "Int", "UInt", "Long", "Long", "Float", "Double", "Enum", "String", "",
};

bool is_real(Kind kind) { return kind == Kind::Float || kind == Kind::Double; }

int64_t bits_of(double value) { return load<int64_t>(&value); }

/// Whole numbers and flags.
int64_t whole(const char* at, Kind kind) {
    switch (kind) {
        case Kind::Bool: return load<uint8_t>(at) != 0;
        case Kind::SByte: return load<int8_t>(at);
        case Kind::Byte: return load<uint8_t>(at);
        case Kind::Short: return load<int16_t>(at);
        case Kind::UShort: return load<uint16_t>(at);
        case Kind::Int: return load<int32_t>(at);
        case Kind::UInt: return load<uint32_t>(at);
        default: return load<int64_t>(at);
    }
}

template <typename T> void put(char* at, T value) { memcpy(at, &value, sizeof value); }

bool within(int64_t value, int64_t low, int64_t high) { return value >= low && value <= high; }

}

const char* name_of(Kind kind) { return NAMES[size_t(kind)]; }
double real(int64_t bits) { return load<double>(&bits); }

bool parse(const std::string& kind, const std::string& text, Value& value) {
    for (Kind k : {Kind::Bool, Kind::SByte, Kind::Byte, Kind::Short, Kind::UShort, Kind::Int, Kind::UInt, Kind::Long,
                   Kind::Float, Kind::Double, Kind::Enum, Kind::String})
        if (kind == name_of(k)) value.kind = k;
    int64_t n = 0;
    switch (value.kind) {
        case Kind::None: return false;
        case Kind::Enum: case Kind::String: value.text = text; return true;
        case Kind::Bool: value.whole = same(trimmed(text), "true"); return value.whole || same(trimmed(text), "false");
        case Kind::Float:
            if (!parse(text, value.real)) return false;
            value.real = float(value.real);
            return std::isfinite(value.real);
        case Kind::Double: return parse(text, value.real);
        default: if (!parse(text, n)) return false;
    }
    value.whole = n;
    switch (value.kind) {
        case Kind::SByte: return within(n, INT8_MIN, INT8_MAX);
        case Kind::Byte: return within(n, 0, UINT8_MAX);
        case Kind::Short: return within(n, INT16_MIN, INT16_MAX);
        case Kind::UShort: return within(n, 0, UINT16_MAX);
        case Kind::Int: return within(n, INT32_MIN, INT32_MAX);
        case Kind::UInt: return within(n, 0, UINT32_MAX);
        default: return true;
    }
}

bool sample(const char* at, Kind kind, int64_t& bits) {
    if (is_real(kind)) {
        bits = bits_of(kind == Kind::Float ? double(load<float>(at)) : load<double>(at));
        return true;
    }
    if (kind == Kind::None || kind >= Kind::Enum) return false;
    bits = whole(at, kind);
    // The trainer has no unsigned 64-bit type.
    return kind != Kind::ULong || bits >= 0;
}

std::string show(Kind kind, int64_t bits) {
    if (is_real(kind)) {
        const double value = real(bits);
        if (!std::isfinite(value)) return std::isnan(value) ? "NaN" : value > 0 ? "Infinity" : "-Infinity";
        return show(value, kind == Kind::Float);
    }
    if (kind == Kind::Bool) return bits ? "True" : "False";
    return std::to_string(bits);
}

std::string show(const Value& value) {
    if (value.kind >= Kind::Enum) return value.text;
    return show(value.kind, is_real(value.kind) ? bits_of(value.real) : value.whole);
}

enum { STATIC = 0x10, READ_ONLY = 0x20, LITERAL = 0x40 };

void Choices::load() {
    loaded = true;
    void* const table = api.mono && api.mono_field_static_get_value ? api.class_vtable(api.get_root_domain(), type) : nullptr;
    void* position = nullptr;
    while (Field* field = api.class_get_fields(type, &position)) {
        // The names are constants, so nothing has to be started for them.
        if (!(api.field_get_flags(field) & LITERAL)) continue;
        int64_t value = 0, bits;
        if (table) api.mono_field_static_get_value(table, field, &value);
        else if (!api.mono) api.field_static_get_value(field, &value);
        else return;
        if (sample(reinterpret_cast<char*>(&value), number, bits)) list.emplace_back(bits, api.field_get_name(field));
    }
}

const std::string* Choices::name(int64_t wanted) {
    if (!loaded) load();
    for (const auto& [value, text] : list)
        if (value == wanted) return &text;
    return nullptr;
}

bool Choices::find(const std::string& typed, int64_t& found) {
    if (!loaded) load();
    const std::string plain = trimmed(typed);
    const bool whole = parse(plain, found);
    for (const auto& [value, text] : list)
        if (whole ? value == found : same(text, plain)) {
            found = value;
            return true;
        }
    return whole && list.empty();
}

// --- Classes ------------------------------------------------------------------

namespace {

auto& infos = *new std::unordered_map<Class*, Info*>;

Kind scalar(int type) {
    switch (type) {
        case 0x02: return Kind::Bool;
        case 0x04: return Kind::SByte;
        case 0x05: return Kind::Byte;
        case 0x06: return Kind::Short;
        case 0x07: return Kind::UShort;
        case 0x08: return Kind::Int;
        case 0x09: return Kind::UInt;
        case 0x0a: return Kind::Long;
        case 0x0b: return Kind::ULong;
        case 0x0c: return Kind::Float;
        case 0x0d: return Kind::Double;
        case STRING: return Kind::String;
        default: return Kind::None;
    }
}

int kind_of(Class* type) { return api.type_get_type(api.class_get_type(type)); }
bool is_array(int type) { return type == 0x14 || type == 0x1d; }

// Collections, and a value that may be missing. Only what they hold is of
// interest, not their sizes and versions.
bool is_collection(std::string_view name) {
    return starts(name, "System.Nullable`1") || (starts(name, "System.Collections.") && name.find('`') != std::string_view::npos);
}

bool is_tuple(std::string_view name) { return starts(name, "System.ValueTuple`") || starts(name, "System.Tuple`"); }

bool is_vector(std::string_view name) {
    for (const char* known : {"Vector2", "Vector3", "Vector4", "Vector2Int", "Vector3Int"})
        if (starts(name, "UnityEngine.") && name.substr(12) == known) return true;
    return false;
}

// Structs which are worth looking into.
bool is_open_struct(Class* type, const std::string& name) {
    return is_collection(name) || is_tuple(name) || is_vector(name) || !is_engine(type, name);
}

Kind number_of(Class* choices) {
    void* position = nullptr;
    while (Field* field = api.class_get_fields(choices, &position))
        if (strcmp(api.field_get_name(field), "value__") == 0) return scalar(api.type_get_type(api.field_get_type(field)));
    return Kind::None;
}

Choices* choices_of(Class* type) {
    static auto& known = *new std::unordered_map<Class*, Choices*>;
    auto& choices = known[type];
    if (!choices) choices = new Choices{type, number_of(type), false, {}};
    return choices;
}

// Fields of these types can hold an object of the game's own class.
bool may_hold_game_object(Class* type, const std::string& name) {
    for (const char* base : {"System.Object", "UnityEngine.Object", "UnityEngine.Component", "UnityEngine.Behaviour",
                             "UnityEngine.MonoBehaviour", "UnityEngine.ScriptableObject"})
        if (name == base) return true;
    return is_collection(name) || is_tuple(name) || !is_engine(type, name) || !api.class_get_parent(type);
}

std::string plain_name(const char* raw) {
    const std::string name = raw;
    const size_t end = name.find(">k__BackingField");
    return !name.empty() && name[0] == '<' && end != std::string::npos ? name.substr(1, end - 1) : name;
}

std::string joined(const std::string& prefix, const std::string& part) {
    if (part.empty()) return prefix;
    return prefix.empty() || part[0] == '[' ? prefix + part : prefix + "." + part;
}

struct Layout {
    Info& info;
    std::vector<Member>& out;
    bool statics;

    // "base" is added to the offsets of the fields.
    void add(Class* type, const std::string& prefix, int base, int depth, bool engine, bool read_only, bool vector = false) {
        const std::string declaring = name_of(type);
        const bool collection = is_collection(declaring);
        const bool entry = collection && (declaring.find("+Entry") != std::string::npos || declaring.find("+Slot") != std::string::npos);
        void* position = nullptr;
        while (Field* field = api.class_get_fields(type, &position)) {
            const int flags = api.field_get_flags(field);
            const bool wanted = statics && depth == 0;
            if (((flags & STATIC) != 0) != wanted || flags & LITERAL) continue;
            // Negative for fields which every thread has for itself.
            const int offset = int(api.field_get_offset(field));
            if (offset < (wanted ? 0 : int(HEADER))) continue;
            const auto at = uint32_t(base + offset);
            const Type* t = api.field_get_type(field);
            const int code = api.type_get_type(t);
            std::string name = plain_name(api.field_get_name(field));
            Kind kind = scalar(code);
            Class* inner = nullptr;
            if (kind == Kind::None) {
                const bool reference = code == 0x12 || code == 0x1c || is_array(code);
                if (!reference && code != 0x11 && code != 0x15) continue;
                inner = api.class_from_type(t);
                if (!inner) continue;
                if (reference || !yes(api.class_is_valuetype(inner))) kind = Kind::Ref;
                else if (yes(api.class_is_enum(inner)) && choices_of(inner)->number != Kind::None) kind = Kind::Enum;
            }
            if (collection) {
                // _items, m_slots and Item name the same things in other versions.
                size_t begin = starts(name, "m_") ? 2 : starts(name, "_") ? 1 : 0;
                const std::string role = name.substr(begin);
                if (same(role, "key")) {
                    key(kind, inner, at, type);
                    continue;
                }
                if (entry && kind == Kind::Int && role == "hashCode") info.hash = at + 1;
                if (entry && kind == Kind::Int && role == "next") info.next = at + 1;
                if (kind == Kind::Int && ((starts(declaring, "System.Collections.Generic.List`1") && role == "size")
                                          || (starts(declaring, "System.Collections.Generic.Dictionary`2") && role == "count")))
                    info.count = at;
                const bool value = same(role, "value") || same(role, "item");
                if (kind == Kind::Ref ? !holds_values(role, inner, code) : !value) continue;
                name.clear();
            }
            const std::string full = joined(prefix, name);
            if (kind == Kind::Ref) {
                if (engine) continue;
                if (is_array(code) || may_hold_game_object(inner, name_of(inner))) {
                    out.push_back({full, at, kind, engine, type});
                    info.refs = true;
                }
            } else if (kind != Kind::None) {
                // The game cannot change these. In a struct it replaces them all.
                if (read_only || (depth == 0 && flags & READ_ONLY && !collection)) continue;
                Choices* choices = kind == Kind::Enum ? choices_of(inner) : nullptr;
                out.push_back({full, at, kind, engine, type, choices ? choices->number : kind, choices, vector});
            } else if (depth < 4) {
                const std::string struct_name = name_of(inner);
                if (is_open_struct(inner, struct_name)) {
                    // Also lets IL2CPP finish the class, which sets the offsets.
                    uint32_t align;
                    api.class_value_size(inner, &align);
                    add(inner, full, int(at) - int(HEADER), depth + 1, engine, read_only || (depth == 0 && flags & READ_ONLY),
                        vector || is_vector(struct_name));
                }
            }
        }
    }

    void key(Kind kind, Class* inner, uint32_t at, Class* type) {
        // The number of an enum key stays the same when entries move.
        if (kind == Kind::Enum) kind = choices_of(inner)->number;
        if (kind >= Kind::SByte && kind != Kind::Float && kind != Kind::Double && kind != Kind::Ref) info.key = {"", at, kind, false, type};
    }

    // Skips hash tables, comparers and lists of keys inside a collection.
    static bool holds_values(std::string_view role, Class* inner, int code) {
        for (const char* other : {"keySlots", "keys", "syncRoot", "comparer", "keyComparer", "valueCollection", "keyCollection"})
            if (same(role, other)) return false;
        if (!is_array(code)) return true;
        Class* element = api.class_get_element_class(inner);
        const Kind kind = element ? scalar(kind_of(element)) : Kind::None;
        if (kind == Kind::None) return true;
        for (const char* known : {"items", "array", "values", "valueSlots"})
            if (same(role, known)) return true;
        return false;
    }
};

Info* describe(Class* type) {
    auto* info = new Info{};
    info->type = type;
    const int code = kind_of(type);
    if (is_array(code)) {
        Class* element = api.class_get_element_class(type);
        const int size = api.array_element_size(type);
        if (!element || size <= 0) return info;
        info->stride = uint32_t(size);
        info->array = true;
        info->name = name_of(element) + "[]";
        const Kind kind = scalar(kind_of(element));
        if (kind != Kind::None) {
            info->members.push_back({"", 0, kind, false, element});
        } else if (!yes(api.class_is_valuetype(element))) {
            const int inner = kind_of(element);
            if (is_array(inner) || may_hold_game_object(element, name_of(element))) {
                info->members.push_back({"", 0, Kind::Ref, false, element});
                info->refs = true;
            }
        } else if (yes(api.class_is_enum(element))) {
            Choices* choices = choices_of(element);
            if (choices->number != Kind::None) info->members.push_back({"", 0, Kind::Enum, false, element, choices->number, choices});
        } else {
            const std::string name = name_of(element);
            if (is_open_struct(element, name)) {
                uint32_t align;
                api.class_value_size(element, &align);
                Layout{*info, info->members, false}.add(element, "", -int(HEADER), 1, false, false, is_vector(name));
            }
        }
        info->array = !info->members.empty();
        return info;
    }
    info->name = name_of(type);
    // Boxed values and texts have no fields of interest.
    if (code == STRING || yes(api.class_is_valuetype(type))) return info;
    for (Class* t = type; t; t = api.class_get_parent(t)) {
        const std::string name = name_of(t);
        info->unity |= name == "UnityEngine.Object";
        info->behaviour |= name == "UnityEngine.MonoBehaviour";
    }
    const bool own = is_tuple(info->name) || !is_engine(type, info->name);
    info->collection = is_collection(info->name);
    if (!own && !info->collection && !info->behaviour) return info;
    Layout layout{*info, info->members, false};
    for (Class* t = type; t; t = api.class_get_parent(t)) {
        const std::string name = name_of(t);
        if (name == "UnityEngine.MonoBehaviour" || name == "UnityEngine.ScriptableObject" || name == "System.Object") break;
        layout.add(t, "", 0, 0, !is_collection(name) && !is_tuple(name) && is_engine(t, name), false);
    }
    for (const auto& member : info->members) info->game |= own && !member.engine;
    return info;
}

}

std::string name_of(Class* type) {
    const std::string name = api.class_get_name(type);
    if (Class* outer = api.class_get_declaring_type(type)) return name_of(outer) + "+" + name;
    const char* space = api.class_get_namespace(type);
    return space && *space ? std::string(space) + "." + name : name;
}

bool is_engine(Class* type, const std::string& name) {
    if (name.find('<') != std::string::npos) return true; // Generated by the compiler.
    static const char* const SPACES[] = {"UnityEngine.", "Unity.", "TMPro.", "System.", "Mono.", "Microsoft.", "mscorlib.", "netstandard."};
    auto listed = [](const std::string& text) {
        for (const char* space : SPACES)
            if (starts(text, space)) return true;
        return false;
    };
    // Files are called UnityEngine.CoreModule.dll, and in Mono just mscorlib.
    const Image* image = api.class_get_image(type);
    return listed(name) || (image && listed(std::string(api.image_get_name(image)) + "."));
}

Info* info_of(Class* type) {
    auto& info = infos[type];
    if (!info) info = describe(type);
    return info;
}

Info* info_of_statics(Class* type) {
    // A class can be listed long before the game reads its fields.
    static auto& known = *new std::unordered_map<Class*, Info*>;
    auto& info = known[type];
    if (info) return info;
    info = new Info{};
    info->type = type;
    info->name = name_of(type);
    info->game = true;
    Layout{*info, info->members, true}.add(type, "", 0, 0, false, false);
    return info;
}

// --- Objects ------------------------------------------------------------------

void Ref::drop(Node* node) {
    while (node && --node->users == 0) {
        Node* parent = node->parent;
        if (node->handle) api.gchandle_free(node->handle);
        delete node;
        node = parent;
    }
}

Ref new_root(void* object, Info* info) {
    auto* node = new Node{};
    node->handle = api.gchandle_new_weakref(object, 0);
    node->at = static_cast<char*>(object);
    node->info = info;
    node->root = std::make_unique<Root>();
    node->root->type = info->name;
    return node;
}

Ref new_root(char* data, Info* info, const std::string& type) {
    auto* node = new Node{};
    node->at = data;
    node->info = info;
    node->root = std::make_unique<Root>();
    *node->root = {"static", type, 0, true, 0};
    return node;
}

Ref new_child(const Ref& parent, uint32_t from, void* object, Info* info) {
    auto* node = new Node{};
    node->at = static_cast<char*>(object);
    node->parent = parent.get();
    node->parent->users++;
    node->info = info;
    node->from = from;
    // The array in a list is not a step of its own.
    node->depth = uint8_t(parent->depth + !(parent->info->collection && info->array));
    return node;
}

void hold(Node* node) {
    // An array is found through its owner, which may replace it at any time.
    if (!node->handle && !node->info->array) node->handle = api.gchandle_new_weakref(node->at, 0);
}

bool is_loaded(const void* unity_object) { return load<void*>(static_cast<const char*>(unity_object) + native_pointer); }

Node* root_of(Node* node) {
    while (node->parent) node = node->parent;
    return node;
}

uint32_t used(const Node* array, const char* at) {
    auto count = uint32_t(api.array_length(at));
    if (const Node* holder = array->parent; holder && holder->info->count) {
        const int valid = load<int>(holder->at + holder->info->count);
        count = std::min(count, uint32_t(std::max(valid, 0)));
    }
    return count;
}

bool removed(const Info& info, const char* element) {
    // Older .NET versions mark the hash code, newer ones the link.
    return (info.hash && load<int>(element + info.hash - 1) < 0) || (info.next && load<int>(element + info.next - 1) < -1);
}

static bool inside(const Node* node, const char* at, uint32_t offset) {
    return !node->info->array || (offset - array_begin) / node->info->stride < used(node, at);
}

char* address(Node* node) {
    if (node->info->array && node->parent) {
        char* owner = address(node->parent);
        if (!owner || !inside(node->parent, owner, node->from)) return nullptr;
        void* now = load<void*>(owner + node->from);
        if (!now) return nullptr;
        if (now != node->at) {
            // A list which grew has a new array.
            if (api.object_get_class(now) != node->info->type) return nullptr;
            node->at = static_cast<char*>(now);
        }
        return node->at;
    }
    if (!node->handle) return node->at;
    auto* at = static_cast<char*>(api.gchandle_get_target(node->handle));
    if (!at || (node->info->unity && !is_loaded(at))) return nullptr;
    return at;
}

bool intact(Node* node) {
    if (!address(node)) return false;
    for (; node->parent; node = node->parent) {
        if (node->info->array) continue; // Checked with its address.
        Node* holder = node->parent;
        char* at = address(holder);
        if (!at) return false;
        if (inside(holder, at, node->from) && load<char*>(at + node->from) == node->at) continue;
        if (!holder->info->array) return false;
        const uint32_t stride = holder->info->stride, field = (node->from - array_begin) % stride;
        const uint32_t count = used(holder, at);
        uint32_t i = 0;
        while (i < count && load<char*>(at + array_begin + size_t(i) * stride + field) != node->at) i++;
        if (i == count) return false;
        node->from = array_begin + i * stride + field;
    }
    return true;
}

std::string identity(Node* node) {
    char text[40];
    if (node->info->array && node->parent) {
        snprintf(text, sizeof text, ".%x", node->from);
        return identity(node->parent) + text;
    }
    // The class tells apart objects which got the memory of an older one.
    snprintf(text, sizeof text, "%llx:%x", static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(node->at)),
             unsigned(reinterpret_cast<uintptr_t>(node->info->type) >> 3 & 0xffffff));
    return text;
}

// --- Names --------------------------------------------------------------------

static std::string key_of(const Info& info, const char* element, uint32_t index) {
    std::string text;
    int64_t number;
    if (info.key.kind == Kind::String) {
        if (void* string = load<void*>(element + info.key.offset); string && api.string_length(string) <= 100) text = "\"" + text_of(string) + "\"";
    } else if (sample(element + info.key.offset, info.key.kind, number)) {
        text = std::to_string(number);
    }
    return text.empty() ? std::to_string(index) : text;
}

// The step from an object to what it holds at an offset: a value, or else the
// reference which is there.
static std::string step(Node* node, uint32_t offset, const Member* member = nullptr) {
    const Info& info = *node->info;
    static const std::string none;
    const uint32_t inner = info.array ? (offset - array_begin) % info.stride : offset;
    for (const auto& other : info.members)
        if (!member && other.offset == inner && other.kind == Kind::Ref) member = &other;
    const std::string& name = member ? member->name : none;
    if (!info.array) return name;
    const uint32_t index = (offset - array_begin) / info.stride;
    const char* at = info.key.kind == Kind::None ? nullptr : address(node);
    const std::string key = at && inside(node, at, offset) ? key_of(info, at + array_begin + size_t(index) * info.stride, index) : std::to_string(index);
    return joined("[" + key + "]", name);
}

static std::string path_to(Node* node) {
    return node->parent ? joined(path_to(node->parent), step(node->parent, node->from)) : "";
}

std::string Slot::name() const { return joined(path_to(node.get()), step(node.get(), offset, member)); }

std::string Slot::id() const {
    char text[32];
    snprintf(text, sizeof text, ".%x", offset);
    return std::to_string(root_of(node.get())->root->instance) + ":" + identity(node.get()) + text;
}

char* Slot::at() const {
    char* base = node ? address(node.get()) : nullptr;
    return base && inside(node.get(), base, offset) ? base + offset : nullptr;
}

bool text_at(const char* at, std::string& text) {
    // Showing a part of a long one would damage it.
    void* string = load<void*>(at);
    if (!string || api.string_length(string) > 256) return false;
    text = text_of(string);
    return true;
}

bool Slot::read(Value& value) const {
    const char* place = at();
    if (!place) return false;
    value.kind = kind();
    if (value.kind == Kind::String) return text_at(place, value.text);
    if (!sample(place, member->number, value.whole)) return false;
    if (is_real(value.kind)) value.real = real(value.whole);
    if (value.kind == Kind::Enum) {
        const std::string* name = member->choices->name(value.whole);
        value.text = name ? *name : std::to_string(value.whole);
    }
    return true;
}

bool Slot::fits(Value& value) const {
    if (value.kind == Kind::Enum && kind() == Kind::Enum) return member->choices->find(value.text, value.whole);
    return value.kind == kind() || (kind() == Kind::ULong && value.kind == Kind::Long && value.whole >= 0);
}

bool Slot::write(Value value) const {
    if (!fits(value)) return false;
    // Creating a string can run the garbage collector, so ask for the place after.
    String* string = kind() == Kind::String ? new_string(value.text) : nullptr;
    char* place = at();
    if (!place) return false;
    switch (member->number) {
        case Kind::Bool: case Kind::SByte: case Kind::Byte: put(place, uint8_t(value.whole)); break;
        case Kind::Short: case Kind::UShort: put(place, uint16_t(value.whole)); break;
        case Kind::Int: case Kind::UInt: put(place, uint32_t(value.whole)); break;
        case Kind::Long: case Kind::ULong: put(place, value.whole); break;
        case Kind::Float: put(place, float(value.real)); break;
        case Kind::Double: put(place, value.real); break;
        case Kind::String: {
            // An incremental collector must learn about new references.
            auto** field = reinterpret_cast<void**>(place);
            if (api.mono && api.wbarrier_generic_store) api.wbarrier_generic_store(field, string);
            else if (!api.mono && api.wbarrier_set_field) api.wbarrier_set_field(address(node.get()), field, string);
            else put(place, string);
            break;
        }
        default: return false;
    }
    return true;
}

// Whether a name begins with this part. "rest" is what follows it.
static bool begins(std::string_view name, const std::string& part, std::string_view& rest) {
    if (name.size() < part.size() || !same(name.substr(0, part.size()), part)) return false;
    rest = name.substr(part.size());
    if (part.empty() || rest.empty() || rest[0] == '[') return true;
    if (rest[0] != '.') return false;
    rest.remove_prefix(1);
    return true;
}

// A path saved by the desktop plugin can have the name of a hidden field.
static std::string tidy(std::string_view name) {
    std::string text(name);
    for (size_t end; (end = text.find(">k__BackingField")) != std::string::npos;) {
        text.erase(end, 16);
        const size_t begin = text.rfind('<', end);
        if (begin != std::string::npos) text.erase(begin, 1);
    }
    return text;
}

const Member* first_member(const Node* node, std::string_view name) {
    const std::string plain = tidy(name);
    std::string_view rest;
    for (const auto& member : node->info->members)
        if (!member.name.empty() && begins(plain, member.name, rest)) return &member;
    return nullptr;
}

static bool descend(const Ref& node, std::string_view name, Slot& found) {
    char* at = address(node.get());
    if (!at || node->depth > 12) return false;
    const Info& info = *node->info;
    uint32_t base = 0;
    if (info.array) {
        const bool text = name.substr(0, 2) == "[\"";
        const size_t end = name.find(text ? "\"]" : "]", text ? 2 : 1);
        if (name.empty() || name[0] != '[' || end == std::string_view::npos) return false;
        const std::string key(name.substr(1, end + text - 1));
        const uint32_t count = used(node.get(), at);
        uint32_t i = 0;
        int64_t index;
        if (info.key.kind != Kind::None) {
            for (; i < count; i++) {
                const char* element = at + array_begin + size_t(i) * info.stride;
                if (!removed(info, element) && key_of(info, element, i) == key) break;
            }
        } else {
            i = parse(key, index) && index >= 0 && index < count ? uint32_t(index) : count;
        }
        if (i == count) return false;
        base = array_begin + i * info.stride;
        name.remove_prefix(end + (text ? 2 : 1));
        if (!name.empty() && name[0] == '.') name.remove_prefix(1);
    }
    for (const auto& member : info.members) {
        std::string_view rest;
        if (!begins(name, member.name, rest)) continue;
        const uint32_t offset = base + member.offset;
        if (member.kind != Kind::Ref) {
            if (!rest.empty()) continue;
            found = {node, &member, offset};
            return true;
        }
        void* object = load<void*>(at + offset);
        if (!object) continue;
        Info* inner = info_of(api.object_get_class(object));
        if (!inner->open()) continue;
        const Ref child = new_child(node, offset, object, inner);
        hold(child.get());
        if (descend(child, rest, found)) return true;
    }
    return false;
}

bool follow(const Ref& node, std::string_view name, Slot& found) { return descend(node, tidy(name), found); }
