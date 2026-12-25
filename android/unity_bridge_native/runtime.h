// The scripting runtime of a Unity game. IL2CPP and Mono export nearly the same
// C functions, so everything above this layer exists only once.
#pragma once
#include <cstdint>
#include <cstring>
#include <memory>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

struct Class;
struct Field;
struct Image;
struct Method;
struct Object;
struct Type;
struct String;

struct Api {
    bool mono;

    Class* (*class_from_name)(const Image*, const char* space, const char* name);
    Class* (*class_from_type)(const Type*);
    Class* (*class_get_element_class)(Class*);
    Class* (*class_get_parent)(Class*);
    Class* (*class_get_declaring_type)(Class*);
    const Image* (*class_get_image)(Class*);
    const char* (*class_get_name)(Class*);
    const char* (*class_get_namespace)(Class*);
    const Type* (*class_get_type)(Class*);
    Field* (*class_get_fields)(Class*, void** position);
    Method* (*class_get_methods)(Class*, void** position);
    int (*class_is_valuetype)(Class*);
    int (*class_is_enum)(Class*);
    int (*class_value_size)(Class*, uint32_t* align);
    int (*array_element_size)(Class*);
    uintptr_t (*array_length)(const void*);
    const char* (*field_get_name)(Field*);
    const Type* (*field_get_type)(Field*);
    int (*field_get_flags)(Field*);
    size_t (*field_get_offset)(Field*);
    int (*type_get_type)(const Type*);
    Class* (*object_get_class)(const void*);
    const char* (*method_get_name)(const Method*);
    Class* (*method_get_class)(const Method*);
    Object* (*runtime_invoke)(const Method*, void* self, void** arguments, Object** exception);
    const char* (*image_get_name)(const Image*);
    const char16_t* (*string_chars)(const void*);
    int (*string_length)(const void*);
    // 32 bits wide in older versions, a pointer since Unity 2023.2. Only pass
    // handles back, as the unused upper half can hold anything.
    uintptr_t (*gchandle_new)(void*, int pinned);
    uintptr_t (*gchandle_new_weakref)(void*, int track_resurrection);
    void* (*gchandle_get_target)(uintptr_t);
    void (*gchandle_free)(uintptr_t);

    // IL2CPP
    void* (*domain_get)();
    const Image* (*get_corlib)();
    void* const* (*domain_get_assemblies)(void* domain, size_t* count);
    const Image* (*assembly_get_image)(void* assembly);
    size_t (*image_get_class_count)(const Image*);
    Class* (*image_get_class)(const Image*, size_t index);
    char* (*class_get_static_field_data)(Class*);
    void (*field_static_get_value)(Field*, void* value);
    int (*array_object_header_size)();
    uint32_t (*method_get_param_count)(const Method*);
    const Type* (*method_get_param)(const Method*, uint32_t index);
    Object* (*type_get_object)(const Type*);
    String* (*string_new_utf16)(const char16_t*, int length);
    void (*wbarrier_set_field)(void* object, void** at, void* value);
    void* (*thread_attach)(void* domain);
    void (*thread_detach)(void* thread);
    int (*is_vm_thread)(void* thread);
    void* (*resolve_icall)(const char* name);

    // Mono
    void* (*get_root_domain)();
    void (*assembly_foreach)(void (*visit)(void* assembly, void* data), void* data);
    int (*image_get_table_rows)(const Image*, int table);
    Class* (*class_get)(const Image*, uint32_t token);
    void* (*class_try_get_vtable)(void* domain, Class*);
    void* (*class_vtable)(void* domain, Class*);
    char* (*vtable_get_static_field_data)(void* vtable);
    char* (*array_addr_with_size)(const void*, int size, uintptr_t index);
    void* (*method_signature)(const Method*);
    uint32_t (*signature_get_param_count)(void*);
    const Type* (*signature_get_params)(void*, void** position);
    Object* (*mono_type_get_object)(void* domain, const Type*);
    String* (*mono_string_new_utf16)(void* domain, const char16_t*, int length);
    void (*wbarrier_generic_store)(void** at, void* value);
    void (*mono_field_static_get_value)(void* vtable, Field*, void* value);
};
extern Api api;

/// Fills "api". False if the game hides the functions it needs.
bool load_runtime(void* library, bool mono);
/// Whether IL2CPP is up, so that its other functions can be called.
bool runtime_started();
/// Must run once on Unity's thread, or an attached one, before anything below.
void prepare_runtime();

template <typename T> T load(const void* at) {
    // Fields of 64 bits are not always aligned on 32-bit devices.
    T value;
    memcpy(&value, at, sizeof value);
    return value;
}

std::vector<const Image*> images();
Class* find_class(const char* space, const char* name);
/// Compares the names of the parameter types, as methods can share a name.
Method* find_method(Class*, const char* name, std::initializer_list<const char*> types);
/// Null if it failed. Also null for a method without a result.
Object* invoke(const Method*, void* self = nullptr, void** arguments = nullptr);
Object* type_object(Class*);
String* new_string(const std::string&);
std::string text_of(const void* string);
/// The value inside a boxed object.
char* unbox(Object*);
/// The fields of a static class, or null if the game has not used it yet.
char* static_data(Class*);

// --- Values -------------------------------------------------------------------

enum class Kind : uint8_t {
    None, Bool, SByte, Byte, Short, UShort, Int, UInt, Long, ULong, Float, Double, Enum, String,
    Ref, // Another object
};

struct Value {
    Kind kind = Kind::None;
    int64_t whole = 0; // Also flags
    double real = 0;
    std::string text; // Also the name of an enum's number
};
const char* name_of(Kind);
bool parse(const std::string& kind, const std::string& text, Value&);
std::string show(const Value&);
/// A number or flag as 64 bits, for comparing. False for text.
bool sample(const char* at, Kind, int64_t& bits);
double real(int64_t bits);
std::string show(Kind, int64_t bits);

/// The names of an enum. Only read when they are needed.
struct Choices {
    Class* type = nullptr;
    Kind number = Kind::Int; // Its type
    bool loaded = false;
    std::vector<std::pair<int64_t, std::string>> list;

    /// Null for a number without one.
    const std::string* name(int64_t);
    /// Accepts a name or its number.
    bool find(const std::string& text, int64_t&);

private:
    void load();
};

// --- Classes ------------------------------------------------------------------

struct Member {
    std::string name; // "stats.hp" for a value in a nested struct
    uint32_t offset;
    Kind kind;
    bool engine; // Declared by a class of the engine
    Class* declaring;
    Kind number = kind; // How it is stored, if it is an enum
    Choices* choices = nullptr;
    bool vector = false; // Part of a vector of the engine
};

/// What the bridge reads of a class.
struct Info {
    Class* type;
    std::string name; // Namespace.Outer+Inner
    bool game = false;       // A class of the game with something to read
    bool collection = false; // A generic collection. Its own fields stay hidden
    bool array = false;
    bool unity = false;      // Derived from UnityEngine.Object
    bool behaviour = false;  // Derived from MonoBehaviour
    bool refs = false;       // Has references worth following
    // Of an object, of the static data, or of one element of an array.
    std::vector<Member> members;
    uint32_t stride = 0; // Size of an array element
    // Number of used elements of a list or dictionary: offset in the collection.
    uint32_t count = 0;
    // Dictionary entries: the key, and the fields which mark a removed entry.
    Member key{};
    uint32_t hash = 0, next = 0; // One more than the offset, or 0

    /// Worth visiting when something refers to it.
    bool open() const { return game || collection || array; }
};
Info* info_of(Class*);
Info* info_of_statics(Class*);
std::string name_of(Class*);
/// Part of the engine or a library of the system.
bool is_engine(Class*, const std::string& name);

// --- Objects ------------------------------------------------------------------

/// The active MonoBehaviour or class where a path begins.
struct Root {
    std::string owner, type;
    int64_t instance = 0;
    bool known = false; // Owner and instance are asked for when needed
    uint32_t order = 0;
};

/// An object and how it was reached. Objects never move, but may be collected
/// or destroyed between frames, so ask for the address each time.
struct Node {
    uintptr_t handle = 0; // Weak. Arrays and static fields have none
    char* at = nullptr;
    Node* parent = nullptr;
    Info* info = nullptr;
    std::unique_ptr<Root> root;
    uint32_t from = 0; // Offset in the parent
    uint32_t users = 0;
    uint8_t depth = 0;
};

class Ref {
public:
    Ref() = default;
    Ref(Node* node) : node(node) { if (node) node->users++; }
    Ref(const Ref& other) : Ref(other.node) {}
    Ref(Ref&& other) noexcept : node(std::exchange(other.node, nullptr)) {}
    Ref& operator=(Ref other) noexcept { std::swap(node, other.node); return *this; }
    ~Ref() { drop(node); }
    Node* operator->() const { return node; }
    Node* get() const { return node; }
    explicit operator bool() const { return node; }

private:
    static void drop(Node*);
    Node* node = nullptr;
};

Ref new_root(void* object, Info*);
Ref new_root(char* data, Info*, const std::string& type);
/// Must be followed by "hold" before the end of the frame if it is kept.
Ref new_child(const Ref& parent, uint32_t from, void* object, Info*);
void hold(Node*);
/// False for a component or asset that Unity has destroyed.
bool is_loaded(const void* unity_object);
/// The address, or null if the object is gone.
char* address(Node*);
/// Elements of an array that are in use.
uint32_t used(const Node* array, const char* at);
uint32_t array_data();
/// Whether an array offset belongs to a removed dictionary entry.
bool removed(const Info&, const char* element);
/// Whether every step from the root still leads here. An object which only
/// moved to another index of its list counts, and its index is updated.
bool intact(Node*);
Node* root_of(Node*);
/// Text which finds the same object after a rescan. Unique among live objects.
std::string identity(Node*);

/// One value in the game.
struct Slot {
    Ref node;
    const Member* member = nullptr; // Classes are never forgotten
    uint32_t offset = 0;
    // Of a search result: whether it matched, or only belongs to an object where
    // something else did, and the value at the last scan. Texts have a number.
    bool hit = false;
    int64_t last = 0;

    explicit operator bool() const { return bool(node); }
    Kind kind() const { return member->kind; }
    /// Where the value is right now, or null.
    char* at() const;
    bool read(Value&) const;
    bool write(Value) const;
    /// Unsigned 64-bit numbers are sent as Long. Finds the number of an enum.
    bool fits(Value&) const;
    /// Such as inventory.items[3].count
    std::string name() const;
    std::string id() const;
};

/// False if there is none, or if it is so long that it is data of the game.
bool text_at(const char* at, std::string& text);

/// Finds a value by a name as returned by Slot::name, starting at an object.
bool follow(const Ref& node, std::string_view name, Slot& found);
/// The class that declares the first part of a name, or null.
const Member* first_member(const Node*, std::string_view name);
void set_native_pointer(uint32_t offset);
