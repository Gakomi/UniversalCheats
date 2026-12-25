#include "walk.h"

#include "engine.h"

#include <algorithm>

// --- Memory -------------------------------------------------------------------

size_t Seen::place(const Table& table, uintptr_t key) {
    const size_t mask = table.cells.size() - 1;
    size_t i = (key * 0x9e3779b1u >> 7) & mask;
    while (table.cells[i] && table.cells[i] != key) i = (i + 1) & mask;
    return i;
}

bool Seen::insert(const void* object) {
    // Objects are aligned, so the lowest bits are always the same.
    const uintptr_t key = reinterpret_cast<uintptr_t>(object) >> 3;
    Table& table = tables[(key ^ key >> 9) & 255];
    if (table.used * 2 >= table.cells.size()) {
        Table larger;
        larger.cells.resize(table.cells.empty() ? 16 : table.cells.size() * 2);
        for (uintptr_t cell : table.cells)
            if (cell) larger.cells[place(larger, cell)] = cell;
        larger.used = table.used;
        table = std::move(larger);
    }
    uintptr_t& cell = table.cells[place(table, key)];
    if (cell) return false;
    cell = key;
    table.used++;
    count++;
    return true;
}

Trash& trash = *new Trash;

void Trash::add(std::deque<Slot>&& list) { if (!list.empty()) slots.push_back(std::move(list)); }
void Trash::add(std::deque<Ref>&& list) { if (!list.empty()) nodes.push_back(std::move(list)); }
void Trash::add(std::deque<std::string>&& list) { if (!list.empty()) texts.push_back(std::move(list)); }

template <typename T> static void shrink(std::deque<std::deque<T>>& lists) {
    if (lists.empty()) return;
    auto& list = lists.front();
    for (int i = 0; i < 32 && !list.empty(); i++) list.pop_back();
    if (list.empty()) lists.pop_front();
}

void Trash::step() {
    shrink(slots);
    shrink(nodes);
    shrink(texts);
}

// --- Static fields ------------------------------------------------------------

namespace {

/// Classes of the game with static fields that can hold something. Collected
/// once, as it means looking at every class.
struct Catalog {
    struct Entry {
        Class* type;
        std::string name;
    };
    std::deque<Entry> entries;
    std::vector<const Image*> files;
    size_t file = 0;
    uint32_t index = 0;
    bool started = false;

    bool step() {
        if (!started) {
            started = true;
            for (const Image* image : images()) {
                // Any class of it tells whether this is a library of the engine.
                Class* first = type_at(image, 0);
                if (first && !is_engine(first, "")) files.push_back(image);
            }
        }
        if (file >= files.size()) return false;
        if (index >= size(files[file])) {
            file++;
            index = 0;
        } else if (Class* type = type_at(files[file], index++)) {
            add(type);
        }
        return true;
    }

private:
    Seen known;

    static uint32_t size(const Image* image) {
        if (api.mono) return api.image_get_table_rows ? uint32_t(api.image_get_table_rows(image, 2)) : 0;
        return api.image_get_class_count && api.image_get_class ? uint32_t(api.image_get_class_count(image)) : 0;
    }

    static Class* type_at(const Image* image, uint32_t index) {
        if (index >= size(image)) return nullptr;
        return api.mono ? api.class_get(image, 0x02000001 + index) : api.image_get_class(image, index);
    }

    void add(Class* type) {
        const std::string name = name_of(type);
        // A generic class has no fields until its parameters are known. Those in
        // use, such as Singleton<Player>, are found as parents of other classes.
        if (name.find('`') != std::string::npos || is_engine(type, name)) return;
        for (Class* t = type; t; t = api.class_get_parent(t)) {
            const bool generic = t != type && strchr(api.class_get_name(t), '`');
            if (t != type && !generic) continue;
            if (t != type && is_engine(t, name_of(t))) break;
            if (has_statics(t) && known.insert(t)) entries.push_back({t, name});
        }
    }

    static bool has_statics(Class* type) {
        void* position = nullptr;
        while (Field* field = api.class_get_fields(type, &position))
            if ((api.field_get_flags(field) & 0x50) == 0x10) return true; // Static, not a constant
        return false;
    }
};

Catalog& catalog = *new Catalog;
// A scan of a huge game must come to an end.
constexpr size_t MAX_OBJECTS = 4000000;

}

// --- Walking ------------------------------------------------------------------

Walk::~Walk() {
    if (list) api.gchandle_free(list);
    trash.add(std::move(queue));
    trash.add(std::move(inside));
}

void Walk::progress(size_t& done, size_t& total) const {
    done = stage == COMPONENTS ? index : count + visited;
    total = count + std::max(seen.size(), visited);
}

void Walk::component(size_t index) {
    const char* array = static_cast<const char*>(api.gchandle_get_target(list));
    void* object = array ? load<void*>(array + array_data() + index * sizeof(void*)) : nullptr;
    if (!object) return;
    Info* info = info_of(api.object_get_class(object));
    if (!info->behaviour || !(info->game || (engine && !info->members.empty())) || !engine::is_active(object)) return;
    seen.insert(object);
    Ref root = new_root(object, info);
    root->root->order = order++;
    begin(std::move(root));
}

bool Walk::step() {
    switch (stage) {
        case START:
            if (Object* found = engine::behaviours()) {
                list = api.gchandle_new(found, 0);
                count = uint32_t(api.array_length(found));
            }
            stage = COMPONENTS;
            return true;
        case COMPONENTS:
            if (index < count) {
                component(index++);
                return !stopped;
            }
            if (list) api.gchandle_free(list);
            list = 0;
            index = 0;
            stage = CLASSES;
            return true;
        case CLASSES:
            if (catalog.step()) return true;
            if (index < catalog.entries.size()) {
                const auto& entry = catalog.entries[index++];
                char* data = static_data(entry.type);
                if (!data) return true;
                Info* info = info_of_statics(entry.type);
                if (info->members.empty()) return true;
                Ref root = new_root(data, info, entry.name);
                root->root->order = order++;
                begin(std::move(root));
                return !stopped;
            }
            stage = VALUES;
            return true;
        case VALUES: break;
    }
    if (!current) {
        cut = seen.size() > MAX_OBJECTS;
        if (by_root && !turned && inside.empty() && !queue.empty()) {
            turn();
            return turned = true;
        }
        turned = false;
        auto& next = inside.empty() ? queue : inside;
        if (next.empty() || cut) return false;
        current = std::move(next.front());
        next.pop_front();
        visited++;
        element = 0;
    }
    if (char* at = address(current.get())) {
        const uint32_t end = parts(current, at), stop = std::min(end, element + 32);
        visit(current, at, element, stop);
        element = stop;
        if (stop < end) return !stopped;
    }
    current = {};
    return !stopped;
}

uint32_t Walk::parts(const Ref& node, const char* object) const {
    return node->info->array ? std::min(used(node.get(), object), elements) : 1;
}

void Walk::visit(const Ref& node, const char* object, uint32_t from, uint32_t to) {
    const Info& info = *node->info;
    for (uint32_t i = from; i < to && !stopped; i++) {
        const uint32_t base = info.array ? array_data() + i * info.stride : 0;
        if (info.array && removed(info, object + base)) continue;
        for (const auto& member : info.members) {
            if (stopped) return;
            if (member.engine && !engine) continue;
            if (member.kind == Kind::Ref) refer(node, object, base + member.offset);
            else if (!value(node, object, base + member.offset, member)) stopped = true;
        }
    }
}

// Something of the game that a visited object refers to.
void Walk::refer(const Ref& from, const char* object, uint32_t offset) {
    void* target = load<void*>(object + offset);
    if (!target) return;
    Info* info = info_of(api.object_get_class(target));
    if (!info->open() || from->depth >= depth || !seen.insert(target)) return;
    Ref node = new_child(from, offset, target, info);
    // Destroyed by Unity, but still referred to.
    if (info->unity && !is_loaded(target)) return;
    if (info->refs || ordered) {
        hold(node.get());
        (by_root ? inside : queue).push_back(std::move(node));
        return;
    }
    // Most objects end here. A handle is only needed if a value was kept.
    const char* at = static_cast<char*>(target);
    visit(node, at, 0, parts(node, at));
    if (node->users > 1) hold(node.get());
}
