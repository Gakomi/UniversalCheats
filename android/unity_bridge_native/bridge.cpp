// Runs inside a Unity game on Android and talks to the trainer, which listens
// on 127.0.0.1:18492. See README.md.
#include "engine.h"
#include "platform.h"
#include "text.h"
#include "walk.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <map>
#include <memory>
#include <mutex>
#include <pthread.h>
#include <unordered_map>
#include <unordered_set>

// The APK patcher writes the session token over this text. It is volatile so
// that the compiler reads it from the file instead of remembering it.
extern "C" __attribute__((used)) const volatile char universalcheats_token[50] = "/@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@";

#if __has_cpp_attribute(clang::musttail)
#define TAIL [[clang::musttail]] return
#else
#define TAIL return
#endif

namespace {

constexpr uint16_t PORT = 18492;
constexpr size_t MAX_FIELDS = 4096, MAX_FOUND = 50000, MAX_UNKNOWN = 500000, SHOWN = 500, MAX_COMMANDS = 2048;
// A snapshot has to stay below the 8 MB which the trainer accepts.
constexpr size_t MAX_SNAPSHOT = 6000000, MAX_PREF = 16384;
constexpr int64_t SECOND = 1000;

// --- Shared by the network thread and Unity's thread --------------------------

struct Link {
    std::mutex lock;
    std::deque<Command> commands;
    std::string latest;
    // Counts connections. Odd while connected.
    std::atomic<uint32_t> session{0};
};
// Never destroyed, as both threads may still run while the game exits.
Link& shared = *new Link;

// --- State of a connection, used on Unity's thread only -----------------------

struct Row {
    Slot slot;
    std::string id, head; // Written when first shown
};
using Rows = std::vector<Row>;

struct Track {
    std::string pref;
    std::string owner, rest; // Class.name
    bool has_owner = false, is_pref = false;
    int index = 1, left = 0;
    Row row;
    // Where to look again when the game replaces an object on the way.
    std::string name;
    int64_t retry = 0;
    // The object was not where its name says when it was pinned.
    bool loose = false;
};

struct Lock {
    std::string action, id;
    Value value;
    Row row;
};

struct Goal {
    enum Mode { ANY, EXACT, INCREASED, DECREASED, CHANGED, UNCHANGED } mode = ANY;
    double number = 0, tolerance = 0;
    int64_t whole = 0;
    bool has_whole = false;

    // A number matches what a game displays: 100 finds 99.6 and 25.5 finds 25.52.
    bool exact(const std::string& typed) {
        const std::string text = trimmed(typed);
        mode = EXACT;
        if (!parse(text, number)) return false;
        has_whole = parse(text, whole);
        if (!has_whole && number == std::trunc(number) && std::fabs(number) < 9e18) {
            whole = int64_t(number);
            has_whole = true;
        }
        const size_t dot = text.find('.');
        tolerance = 0.5 * std::pow(10, dot == std::string::npos ? 0 : -double(std::min<size_t>(text.size() - dot - 1, 15)));
        return true;
    }

    /// "last" becomes the value of this moment.
    bool matches(const char* at, Kind kind, int64_t& last) const {
        const int64_t before = last;
        if (!sample(at, kind, last)) return false;
        const bool decimal = kind == Kind::Float || kind == Kind::Double;
        if (mode == EXACT) return decimal ? std::fabs(real(last) - number) <= tolerance : kind != Kind::Bool && has_whole && last == whole;
        const int order = decimal ? (real(last) > real(before)) - (real(last) < real(before)) : (last > before) - (last < before);
        switch (mode) {
            case INCREASED: return order > 0;
            case DECREASED: return order < 0;
            case CHANGED: return order != 0;
            case UNCHANGED: return order == 0;
            default: return true;
        }
    }
};

struct State {
    uint32_t session = 0;
    bool prepared = false;
    std::string message, view, filter;
    std::vector<std::pair<std::string, Kind>> prefs;
    std::unordered_map<std::string, size_t> pref_index;
    std::map<std::string, Lock> locks;
    std::map<std::string, Track> tracks;
    std::shared_ptr<Rows> fields = std::make_shared<Rows>(), shown = std::make_shared<Rows>();
    std::deque<Slot> found;
    size_t matches = 0;
    std::unique_ptr<Job> search, scan, bind;
    bool stale = true, has_scenes = true;
    int64_t scene = 0;
    int64_t quiet_until = 0, next_scene = 0, next_snapshot = 0, next_prefs = 0, next_bind = 0, bind_delay = 0;
    float speed = 0; // 0 if the game's own speed is untouched
    bool scaled = false;
    float original = 1, applied = 1;
};
State& state = *new State;
constexpr int64_t FIRST_BIND = 5 * SECOND;

void bind_soon() {
    state.next_bind = 0;
    state.bind_delay = FIRST_BIND;
}

void add_pref(const std::string& key, Kind kind) {
    const auto [entry, added] = state.pref_index.try_emplace(key, state.prefs.size());
    if (added) state.prefs.emplace_back(key, kind);
    else state.prefs[entry->second].second = kind;
}

// The type is asked for again if the game changed it.
bool read_pref(const std::string& key, Value& value) {
    const auto known = state.pref_index.find(key);
    if (known == state.pref_index.end()) return engine::read_pref(key, value);
    Kind& kind = state.prefs[known->second].second;
    if (kind != Kind::None && engine::read_pref(key, value, kind)) return true;
    if (!engine::read_pref(key, value)) return false;
    kind = value.kind;
    return true;
}

// Unity cannot list its keys, so they come from the file that Android keeps.
void discover_prefs() {
    const std::string path = platform::preferences();
    FILE* file = path.empty() ? nullptr : fopen(path.c_str(), "rb");
    if (!file) return;
    std::string xml;
    char part[16384];
    for (size_t size; xml.size() < 16 * 1024 * 1024 && (size = fread(part, 1, sizeof part, file)) > 0;) xml.append(part, size);
    fclose(file);
    Entry entry;
    for (size_t at = 0; next_entry(xml, at, entry);) {
        const Kind kind = entry.type == "int" ? Kind::Int : entry.type == "float" ? Kind::Float : entry.type == "string" ? Kind::String : Kind::None;
        if (kind != Kind::None && entry.name.find("__UNITY_PLAYERPREFS") != 0) add_pref(entry.name, kind);
    }
    if (!state.prefs.empty() && !engine::has_prefs()) state.message = "This game lacks the functions to read its PlayerPrefs.";
}

// --- Jobs ---------------------------------------------------------------------

void show_found() {
    auto rows = std::make_shared<Rows>();
    for (size_t i = 0; i < state.found.size() && i < SHOWN; i++) rows->push_back({state.found[i], {}, {}});
    state.shown = std::move(rows);
    state.matches = state.found.size();
}

class Find : public Walk {
public:
    explicit Find(const Goal& goal) : goal(goal), limit(goal.mode == Goal::ANY ? MAX_UNKNOWN : MAX_FOUND) {}
    ~Find() override { trash.add(std::move(kept)); }

    bool value(const Ref& node, const char* object, uint32_t offset, const Member& member) override {
        int64_t now = 0;
        if (!goal.matches(object + offset, member.kind, now)) return true;
        kept.push_back({node, offset, member.kind, now});
        return kept.size() < limit;
    }

    void finish() override {
        const std::string number = std::to_string(limit);
        if (kept.size() == limit)
            state.message = goal.mode == Goal::ANY ? "Only the first " + number + " values were recorded, so the right one may be missing."
                                                   : "Too many matches. Change the value in game and scan again.";
        else if (cut) state.message = "This game has too many objects. Some were not searched.";
        state.found = std::move(kept);
        kept.clear();
        show_found();
    }

private:
    Goal goal;
    size_t limit;
    std::deque<Slot> kept;
};

class Narrow : public Job {
public:
    explicit Narrow(const Goal& goal) : goal(goal), left(std::move(state.found)) { state.found.clear(); }
    ~Narrow() override {
        trash.add(std::move(left));
        trash.add(std::move(kept));
    }

    bool step() override {
        if (left.empty()) return false;
        Slot slot = std::move(left.front());
        left.pop_front();
        const char* at = slot.at();
        if (at && goal.matches(at, slot.kind, slot.last)) kept.push_back(std::move(slot));
        return true;
    }

    void finish() override {
        state.found = std::move(kept);
        kept.clear();
        show_found();
    }

private:
    Goal goal;
    std::deque<Slot> left, kept;
};

/// Fields for the inspector. Those of the objects themselves come first, then
/// what is inside them as far as there is room.
class Listing : public Walk {
public:
    Listing() : filter(state.filter), rows(std::make_shared<Rows>()) {
        engine = !filter.empty();
        depth = 3;
        elements = filter.empty() ? 64 : 512;
        ordered = true;
    }

    void begin(Ref&& root) override {
        const bool fits = filter.empty() || contains(root->root->type, filter) || contains(engine::root(root.get()).owner, filter);
        if (fits) Walk::begin(std::move(root));
    }

    bool value(const Ref& node, const char*, uint32_t offset, const Member& member) override {
        // Leave room for static fields, which come after all components.
        if (filter.empty() && node->handle && !node->parent && rows->size() >= MAX_FIELDS * 3 / 4) return left_out = true;
        if (rows->size() == MAX_FIELDS) {
            left_out = true;
            return false;
        }
        rows->push_back({{node, offset, member.kind, 0}, {}, {}});
        return true;
    }

    void finish() override {
        if (left_out) state.message = "Showing the first " + std::to_string(MAX_FIELDS) + " fields. Find a class or object by name.";
        std::stable_sort(rows->begin(), rows->end(), [](const Row& a, const Row& b) {
            return root_of(a.slot.node.get())->root->order < root_of(b.slot.node.get())->root->order;
        });
        state.fields = std::move(rows);
    }

private:
    std::string filter;
    std::shared_ptr<Rows> rows;
    bool left_out = false;
};

// --- Pinned values ------------------------------------------------------------

bool missing(const Track& track) { return !track.is_pref && !track.row.slot; }

// Whether a class can be meant by this text. The namespace may be left out.
bool is_type(const std::string& full, std::string_view text) {
    if (full.size() < text.size() || !same(std::string_view(full).substr(full.size() - text.size()), text)) return false;
    return full.size() == text.size() || strchr(".+", full[full.size() - text.size() - 1]);
}

void place(Track& track, const std::string& path, Slot&& slot) {
    track.name = slot.name();
    track.loose = !intact(slot.node.get());
    track.row = {std::move(slot), path, {}};
}

// Looks for "Class.name" in an object. Both the class and the name can contain dots.
bool find_in(const Track& track, const Ref& node, Slot& slot) {
    const std::string& text = track.rest;
    const size_t end = std::min(text.find('['), text.size());
    for (size_t dot = text.find('.'); dot < end; dot = text.find('.', dot + 1)) {
        const std::string_view type = std::string_view(text).substr(0, dot), name = std::string_view(text).substr(dot + 1);
        const bool own = is_type(node->root->type, type);
        const Member* first = own ? nullptr : first_member(node.get(), name);
        // Also the class which declares the value, as the desktop plugin does.
        if (!own && !(first && is_type(name_of(first->declaring), type))) continue;
        if (track.has_owner && !same(engine::root(node.get()).owner, track.owner)) continue;
        if (follow(node, name, slot)) return true;
    }
    return false;
}

class Bind : public Walk {
public:
    Bind() {
        engine = true;
        for (auto& [path, track] : state.tracks)
            if (missing(track)) {
                track.left = track.index;
                open.push_back(path);
            }
    }

    void begin(Ref&& root) override {
        size_t done = 0;
        for (const auto& path : open) {
            const auto entry = state.tracks.find(path);
            if (entry == state.tracks.end() || !entry->second.left) {
                done++;
                continue;
            }
            Track& track = entry->second;
            Slot slot;
            if (find_in(track, root, slot) && --track.left == 0) place(track, path, std::move(slot));
        }
        stopped = done == open.size();
    }

    bool value(const Ref&, const char*, uint32_t, const Member&) override { return true; }
    void finish() override {}

private:
    std::vector<std::string> open;
};

// Follows a pinned value when the game replaces an object on the way to it,
// such as after loading a save. Without that a lock would go on changing the
// old object until the garbage collector removes it.
void refresh(Track& track, const std::string& path, int64_t now) {
    if (!track.row.slot) return;
    Node* node = track.row.slot.node.get();
    if (address(node) && (track.loose || intact(node))) return;
    Node* root = root_of(node);
    if (address(root)) {
        if (now < track.retry) return;
        track.retry = now + SECOND / 2;
        Slot slot;
        if (follow(root, track.name, slot)) place(track, path, std::move(slot));
        return;
    }
    track.row = {};
    state.next_bind = std::min(state.next_bind, now + SECOND);
}

/// Whether the value of a track is where its path says.
bool present(const Track& track) {
    const Slot& slot = track.row.slot;
    return slot && slot.at() && (track.loose || intact(slot.node.get()));
}

// --- Commands -----------------------------------------------------------------

// Each returns an error text, or null.
using Result = const char*;
constexpr Result GONE = "This value disappeared. Scan again.";

Result find_slot(const std::string& group, const std::string& id, Slot& slot) {
    if (group == "path") {
        const auto track = state.tracks.find(id);
        if (track != state.tracks.end() && present(track->second)) slot = track->second.row.slot;
    }
    const auto& rows = group == "field" ? state.fields : group == "match" ? state.shown : std::make_shared<Rows>();
    for (const auto& row : *rows)
        if (!slot && row.id == id) slot = row.slot;
    const auto held = state.locks.find(group + "\n" + id);
    if (!slot && held != state.locks.end()) slot = held->second.row.slot;
    return slot.at() ? nullptr : GONE;
}

Result set_track(const Command& command) {
    Track track;
    const std::string prefs = "PlayerPrefs/";
    if (command.id.compare(0, prefs.size(), prefs) == 0) {
        track.is_pref = true;
        track.pref = command.id.substr(prefs.size());
    } else {
        std::string text = command.id;
        // " [2]" at the end means the second object which fits.
        const size_t open = text.rfind(" [");
        int64_t index;
        if (open != std::string::npos && text.back() == ']' && parse(text.substr(open + 2, text.size() - open - 3), index) && index >= 0 && index < 10000) {
            track.index = int(index);
            text.resize(open);
        }
        // A key such as ["a/b"] can contain a slash, but not the class.
        const size_t slash = text.rfind('/', text.find("[\""));
        if (slash != std::string::npos) {
            track.has_owner = true;
            track.owner = text.substr(0, slash);
            text.erase(0, slash + 1);
        }
        const size_t dot = text.find('.');
        if (dot == 0 || dot == std::string::npos || dot + 1 == text.size()) return "Enter a path such as PlayerStats.hp";
        track.rest = text;
        // Pinned from a list: this very object, until it is gone.
        Slot slot;
        if (!command.value.empty() && !find_slot(command.kind, command.value, slot)) place(track, command.id, std::move(slot));
        if (missing(track)) bind_soon();
    }
    state.tracks[command.id] = std::move(track);
    return nullptr;
}

const std::string* pref_of(const std::string& action, const std::string& id) {
    if (action == "pref") return &id;
    const auto track = action == "path" ? state.tracks.find(id) : state.tracks.end();
    return track != state.tracks.end() && track->second.is_pref ? &track->second.pref : nullptr;
}

void set_scale(float scale) {
    float now;
    if (!state.scaled && engine::time_scale(now)) state.original = now;
    state.scaled = true;
    engine::set_time_scale(scale);
    state.applied = scale;
}

Result set_lock(const Command& command) {
    const std::string key = command.action + "\n" + command.id;
    if (command.op != "lock") {
        state.locks.erase(key);
        return nullptr;
    }
    Lock lock{command.action, command.id, {}, {{}, command.id, {}}};
    if (!parse(command.kind, command.value, lock.value)) return "Invalid value";
    if (command.action == "scale") {
        if (lock.value.kind != Kind::Float) return "Invalid value";
        if (lock.value.real < 0 || lock.value.real > 10) return "Expected 0–10";
    }
    // A saved lock can come before its value exists.
    if (command.action == "path" && !state.tracks.count(command.id)) {
        Command track;
        track.id = command.id;
        if (Result error = set_track(track)) return error;
    }
    if (command.action == "field" || command.action == "match") {
        // Keep the object, so that the lock outlives another scan.
        const auto held = state.locks.find(key);
        if (held != state.locks.end() && held->second.row.slot.at()) lock.row = held->second.row;
        else if (Result error = find_slot(command.action, command.id, lock.row.slot)) return error;
        if (!lock.row.slot.fits(lock.value)) return "Value changed type";
    }
    state.locks[key] = std::move(lock);
    return nullptr;
}

void start_search(std::unique_ptr<Job> job) { state.search = std::move(job); }

void forget_found() {
    state.search = nullptr;
    trash.add(std::move(state.found));
    state.found.clear();
    show_found();
}

Result apply(const Command& command) {
    const std::string& action = command.action;
    if (command.cmd == "set_speed" && command.speed >= 0.25 && command.speed <= 10) {
        const auto speed = float(command.speed);
        if (!engine::set_time_scale(speed)) return "This game lacks the function to change its speed.";
        state.scaled = false;
        state.speed = speed == 1 ? 0 : speed;
        return nullptr;
    }
    if (command.type != "unity") return nullptr;
    if (action == "scan" || action == "class") {
        if (action == "scan") discover_prefs();
        else state.filter = trimmed(command.id);
        state.scan = nullptr;
        state.stale = true;
        return nullptr;
    }
    if (action == "find") {
        Goal goal;
        if (!command.value.empty() && !goal.exact(command.value)) return "Enter a number";
        forget_found();
        start_search(std::make_unique<Find>(goal));
        return nullptr;
    }
    if (action == "filter") {
        if (state.search) return "The previous scan is still running";
        Goal goal;
        goal.mode = command.kind == "increased" ? Goal::INCREASED : command.kind == "decreased" ? Goal::DECREASED
            : command.kind == "changed" ? Goal::CHANGED : command.kind == "unchanged" ? Goal::UNCHANGED : Goal::EXACT;
        if (goal.mode == Goal::EXACT && !goal.exact(command.value)) return "Enter a number";
        start_search(std::make_unique<Narrow>(goal));
        return nullptr;
    }
    if (action == "clear") {
        forget_found();
        return nullptr;
    }
    if (action == "lookup") {
        Value value;
        if (!engine::has_prefs()) return "This game lacks the functions to read its PlayerPrefs.";
        if (!engine::read_pref(command.id, value)) return "PlayerPrefs key not found";
        add_pref(command.id, value.kind);
        return nullptr;
    }
    Value value;
    if (action == "scale") {
        if (!parse("Float", command.value, value)) return "Invalid value";
        if (value.real < 0 || value.real > 10) return "Expected 0–10";
        state.speed = 0;
        set_scale(float(value.real));
        return nullptr;
    }
    if (!parse(command.kind, command.value, value)) return "Invalid value";
    if (const std::string* pref = pref_of(action, command.id)) {
        Value now;
        if (read_pref(*pref, now) && now.kind == value.kind) {
            if (!engine::write_pref(*pref, value)) return "This game lacks the function to change this preference.";
            engine::save_prefs();
            return nullptr;
        }
    } else if (action == "field" || action == "match" || action == "path") {
        Slot slot;
        if (Result error = find_slot(action, command.id, slot)) return error;
        if (slot.write(value)) return nullptr;
    }
    return "Value disappeared or changed type. Refresh the inspector.";
}

void run(const Command& command) {
    Result error = nullptr;
    if (!command.op.empty()) {
        error = set_lock(command);
    } else if (command.action == "view") {
        state.view = command.id;
        state.stale = true;
    } else if (command.action == "track") {
        error = set_track(command);
    } else if (command.action == "untrack") {
        state.tracks.erase(command.id);
    } else {
        state.message.clear();
        error = apply(command);
    }
    if (error) state.message = error;
}

// --- Every frame --------------------------------------------------------------

bool equal(const Value& a, const Value& b) {
    return a.kind == Kind::String ? a.text == b.text : a.kind == Kind::Float || a.kind == Kind::Double ? a.real == b.real : a.whole == b.whole;
}

void hold_locks(int64_t now) {
    if (state.locks.empty()) return;
    // Preferences are slower to read, so look at them less often.
    const bool prefs = now >= state.next_prefs;
    if (prefs) state.next_prefs = now + 100;
    for (auto& [key, lock] : state.locks) {
        if (lock.action == "scale") {
            float scale;
            if (!engine::sees_time_scale() || (engine::time_scale(scale) && scale != float(lock.value.real))) set_scale(float(lock.value.real));
            continue;
        }
        Value value;
        if (const std::string* pref = pref_of(lock.action, lock.id)) {
            // Unity writes preferences to disk by itself on exit.
            if (prefs && read_pref(*pref, value) && value.kind == lock.value.kind && !equal(value, lock.value)) engine::write_pref(*pref, lock.value);
            continue;
        }
        const Slot* slot = &lock.row.slot;
        if (lock.action == "path") {
            const auto track = state.tracks.find(lock.id);
            if (track == state.tracks.end() || !present(track->second)) continue;
            slot = &track->second.row.slot;
        }
        if (*slot && slot->fits(lock.value) && slot->read(value) && !equal(value, lock.value)) slot->write(lock.value);
    }
}

/// Text of the current values. Written in parts, as there can be thousands.
class Snapshot {
public:
    Snapshot() : fields(state.fields), shown(state.shown) {}

    void begin() {
        for (auto& [path, track] : state.tracks) {
            if (track.is_pref) pref("path", path, track.pref);
            else if (present(track)) field("path", track.row);
        }
        for (auto& [key, lock] : state.locks) {
            if (lock.action == "pref") pref("pref", lock.id, lock.id);
            else if (lock.row.slot) field(lock.action.c_str(), lock.row);
        }
    }

    /// Writes some rows. False once the text is complete.
    bool step() {
        const bool all = state.view.empty();
        if (rows.size() > MAX_SNAPSHOT) return false;
        if (part == 0 && next(all || state.view == "pref", state.prefs.size())) {
            const std::string key = state.prefs[index++].first;
            pref("pref", key, key);
        } else if (part == 1 && next(all || state.view == "field", fields->size())) {
            field("field", (*fields)[index++]);
        } else if (part == 2 && next(all || state.view == "match", shown->size())) {
            field("match", (*shown)[index++]);
        }
        return part < 3;
    }

    std::string text() const {
        float scale = 1;
        const bool speed = engine::time_scale(scale) && engine::has_time_scale();
        std::string out = R"({"type":"unity","unity":{"scale":)" + show(double(std::isfinite(scale) ? scale : 1), true);
        out += std::string(R"(,"speed_available":)") + (speed ? "true" : "false") + R"(,"message":)";
        quote(out, state.message);
        out += ",\"matches\":" + std::to_string(state.matches) + ",\"searching\":" + (state.search ? "true" : "false") + ",\"rows\":[";
        return out + rows + "]}}\n";
    }

private:
    bool next(bool wanted, size_t size) {
        if (wanted && index < size) return true;
        index = 0;
        part++;
        return false;
    }

    // Pinned and locked values are sent first, whichever list is open.
    bool first(const char* group, const std::string& id) {
        if (part > 0 && sent.empty()) return true;
        return sent.insert(std::string(group) + "\n" + id).second;
    }

    void add(const std::string& head, const std::string& value, const std::string* previous) {
        if (!rows.empty()) rows += ',';
        rows += head;
        quote(rows, value);
        if (previous) {
            rows += ",\"previous\":";
            quote(rows, *previous);
        }
        rows += '}';
    }

    static std::string head(const std::string& id, const char* group, const Root& root, const std::string& name, Kind kind) {
        std::string out = "{\"id\":";
        quote(out, id);
        out += std::string(",\"group\":\"") + group + "\",\"owner\":";
        quote(out, root.owner);
        out += ",\"className\":";
        quote(out, root.type);
        out += ",\"instance\":" + std::to_string(root.instance) + ",\"name\":";
        quote(out, name);
        return out + ",\"kind\":\"" + name_of(kind) + "\",\"value\":";
    }

    void pref(const char* group, const std::string& id, const std::string& key) {
        Value value;
        if (!read_pref(key, value) || value.text.size() > MAX_PREF || !first(group, id)) return;
        if (!state.pref_index.count(key)) add_pref(key, value.kind);
        add(head(id, group, Root{}, key, value.kind), show(value), nullptr);
    }

    void field(const char* group, Row& row) {
        Value value;
        if (!row.slot.read(value)) return;
        if (row.head.empty()) {
            const Root& root = engine::root(row.slot.node.get());
            if (row.id.empty()) row.id = row.slot.id();
            row.head = head(row.id, group, root, row.slot.name(), row.slot.kind);
        }
        if (!first(group, row.id)) return;
        const bool match = strcmp(group, "match") == 0;
        const std::string previous = match ? show(row.slot.kind, row.slot.last) : "";
        add(row.head, show(value), match ? &previous : nullptr);
    }

    std::shared_ptr<Rows> fields, shown;
    std::string rows;
    std::unordered_set<std::string> sent;
    int part = 0;
    size_t index = 0;
};
std::unique_ptr<Snapshot>& snapshot = *new std::unique_ptr<Snapshot>;

// Undo the time scale and drop everything that belongs to a connection.
void release() {
    float now;
    if (state.speed) engine::set_time_scale(1);
    else if (state.scaled && engine::time_scale(now) && now == state.applied) engine::set_time_scale(state.original);
    snapshot = nullptr;
    trash.add(std::move(state.found));
    const bool prepared = state.prepared;
    state = {};
    state.prepared = prepared;
}

// Leave a new scene alone while its objects are still being set up.
bool settling(int64_t now) {
    if (state.has_scenes && now >= state.next_scene) {
        state.next_scene = now + 100;
        int64_t key = 0;
        state.has_scenes = engine::scene(key);
        if (state.has_scenes && key != state.scene) {
            // The scene in which the trainer connects has been there for a while.
            state.quiet_until = now + (state.scene ? 5 * SECOND / 2 : SECOND / 2);
            state.scene = key;
            state.scan = nullptr;
            state.bind = nullptr;
            state.stale = true;
            bind_soon();
        }
    }
    return now < state.quiet_until;
}

// True once the job is done.
bool work(Job& job, int64_t until) {
    do {
        for (int i = 0; i < 8; i++)
            if (!job.step()) return true;
    } while (platform::microseconds() < until);
    return false;
}

void advance(int64_t now, int64_t until) {
    if (settling(now)) return;
    if (state.search) {
        if (!work(*state.search, until)) return;
        // A job is done before its results replace the old ones.
        const auto done = std::move(state.search);
        done->finish();
        state.next_snapshot = 0;
    } else if (state.scan || (state.stale && (state.view.empty() || state.view == "field"))) {
        // Fields are listed on request and after a scene change, never on a timer.
        state.stale = false;
        if (!state.scan) state.scan = std::make_unique<Listing>();
        if (!work(*state.scan, until)) return;
        const auto done = std::move(state.scan);
        done->finish();
        state.next_snapshot = 0;
    } else if (state.bind || now >= state.next_bind) {
        if (!state.bind) {
            const bool any = std::any_of(state.tracks.begin(), state.tracks.end(), [](const auto& entry) { return missing(entry.second); });
            if (!any) {
                state.next_bind = now + SECOND;
                state.bind_delay = FIRST_BIND;
                return;
            }
            state.bind = std::make_unique<Bind>();
        }
        if (!work(*state.bind, until)) return;
        state.bind = nullptr;
        state.next_bind = now + state.bind_delay;
        // Listing all objects can take a few milliseconds.
        state.bind_delay = std::min(state.bind_delay * 2, 60 * SECOND);
        state.next_snapshot = 0;
    }
}

void frame() {
    const int64_t now = platform::milliseconds(), start = platform::microseconds();
    const uint32_t session = shared.session.load();
    if (state.session != session) {
        if (state.session & 1) release();
        state.session = session;
    }
    // Every handle counts for the garbage collector, so free them soon.
    for (int64_t until = start + 1000; !trash.empty() && platform::microseconds() < until;) trash.step();
    if (!(session & 1)) return;
    if (!state.prepared) {
        prepare_runtime();
        engine::prepare();
        engine::run_in_background();
        state.prepared = true;
    }
    if (!state.bind_delay) {
        // The trainer names the open list right after the first snapshot.
        state.quiet_until = now + SECOND / 2;
        bind_soon();
        discover_prefs();
    }
    // A fifth of the time if frames take long anyway, or work would never end.
    static int64_t last = start;
    const int64_t share = std::min<int64_t>((start - last) / 5, 30000);
    last = start;
    const int64_t until = start + std::max<int64_t>(state.search ? 6000 : 3000, share);
    std::deque<Command> commands;
    {
        std::lock_guard<std::mutex> guard(shared.lock);
        commands.swap(shared.commands);
    }
    while (!commands.empty() && platform::microseconds() < until) {
        run(commands.front());
        commands.pop_front();
        state.next_snapshot = 0;
    }
    if (!commands.empty()) {
        std::lock_guard<std::mutex> guard(shared.lock);
        shared.commands.insert(shared.commands.begin(), std::make_move_iterator(commands.begin()), std::make_move_iterator(commands.end()));
    }
    for (auto& [path, track] : state.tracks) refresh(track, path, now);
    if (platform::microseconds() < until) advance(now, until);
    hold_locks(now);
    float scale;
    if (state.speed && (!engine::sees_time_scale() || (engine::time_scale(scale) && scale != state.speed))) engine::set_time_scale(state.speed);
    if (!snapshot && now >= state.next_snapshot) {
        state.next_snapshot = now + 350;
        snapshot = std::make_unique<Snapshot>();
        snapshot->begin();
    }
    const int64_t end = std::max(until, platform::microseconds() + 1000);
    while (snapshot && platform::microseconds() < end) {
        for (int i = 0; snapshot && i < 16; i++) {
            if (snapshot->step()) continue;
            std::string text = snapshot->text();
            snapshot = nullptr;
            std::lock_guard<std::mutex> guard(shared.lock);
            shared.latest = std::move(text);
        }
    }
}

// Nothing to do, not even to clean up.
bool idle() { return !((shared.session.load(std::memory_order_relaxed) | state.session) & 1) && trash.empty(); }

// When the last frame of the game began, or 0.
std::atomic<int64_t> ticked{0};

// Runs once per frame on Unity's thread, right before Unity's own method.
void tick() {
    ticked.store(platform::milliseconds(), std::memory_order_relaxed);
    static bool inside = false;
    static const pthread_t unity = pthread_self();
    if (idle()) return;
    if (inside || !pthread_equal(unity, pthread_self())) return;
    inside = true;
#ifdef UNIVERSALCHEATS_TIMING // Set by the tests
    const bool searching = bool(state.search), listing = bool(state.scan), binding = bool(state.bind);
    const int64_t start = platform::microseconds();
    frame();
    const int64_t spent = platform::microseconds() - start;
    static int64_t total = 0, frames = 0;
    total += spent;
    frames++;
    if (spent > 8000)
        platform::log("slow frame " + std::to_string(spent) + " us, search " + std::to_string(searching) + " list " + std::to_string(listing)
                      + " bind " + std::to_string(binding) + ", average " + std::to_string(total / frames) + " us of " + std::to_string(frames));
#else
    frame();
#endif
    inside = false;
}

// --- Getting onto Unity's thread ----------------------------------------------

// UnitySynchronizationContext.ExecuteTasks takes no arguments. Older IL2CPP
// versions pass an unused one before the method.
using Tasks = void (*)(void*, void*);
Tasks tasks;

// The original runs after our own frame is gone from the stack. An exception
// of the game can pass through it, which this code could not handle.
void execute_tasks(void* a, void* b) {
    tick();
    TAIL tasks(a, b);
}

using Invoke = Object* (*)(const Method*, void*, void**, Object**);
std::atomic<Invoke> invoke_original;

bool runs_tasks(const Method* method) {
    static std::atomic<const Method*> known{nullptr};
    if (const Method* found = known.load(std::memory_order_relaxed)) return method == found;
    if (!method || strcmp(api.method_get_name(method), "ExecuteTasks") != 0) return false;
    if (strcmp(api.class_get_name(api.method_get_class(method)), "UnitySynchronizationContext") != 0) return false;
    known = method;
    return true;
}

bool is_behaviour(Class* type) {
    for (; type; type = api.class_get_parent(type))
        if (strcmp(api.class_get_name(type), "MonoBehaviour") == 0) return true;
    return false;
}

// Unity 7 runs its tasks in a way that cannot be seen here. The first script
// with an Update method then marks where a frame begins, until it is gone.
bool begins_frame(const Method* method, void* self) {
    static std::atomic<const Method*> first{nullptr};
    static std::atomic<void*> object{nullptr};
    if (idle() || !method || !self) return false;
    if (method == first.load(std::memory_order_relaxed) && self == object.load(std::memory_order_relaxed)) return true;
    if (platform::milliseconds() - ticked.load(std::memory_order_relaxed) < SECOND / 2) return false;
    const char* name = api.method_get_name(method);
    if ((strcmp(name, "Update") != 0 && strcmp(name, "LateUpdate") != 0) || !is_behaviour(api.method_get_class(method))) return false;
    object = self;
    first = method;
    return true;
}

Object* invoke_and_tick(const Method* method, void* self, void** arguments, Object** exception) {
    if (runs_tasks(method) || begins_frame(method, self)) tick();
    TAIL invoke_original.load(std::memory_order_relaxed)(method, self, arguments, exception);
}

// Unity keeps the address of this function in its data, as it looks up all
// functions of the runtime by name.
bool replace_invoke() {
    void* const original = platform::symbol(platform::library(api.mono ? platform::MONO : platform::IL2CPP), api.mono ? "mono_runtime_invoke" : "il2cpp_runtime_invoke");
    invoke_original = api.runtime_invoke;
    int places = 0;
    for (const auto& range : platform::writable(platform::UNITY))
        for (auto** at = reinterpret_cast<void**>(range.begin); at < reinterpret_cast<void**>(range.end); at++)
            if (__atomic_load_n(at, __ATOMIC_RELAXED) == original) {
                __atomic_store_n(at, reinterpret_cast<void*>(invoke_and_tick), __ATOMIC_RELEASE);
                places++;
            }
    return places > 0;
}

bool replace_tasks() {
    void* thread = api.thread_attach(api.domain_get());
    if (!thread) return false;
    auto** code = reinterpret_cast<void**>(find_method(find_class("UnityEngine", "UnitySynchronizationContext"), "ExecuteTasks", {}));
    if (code) {
        void* const original = code[0];
        tasks = reinterpret_cast<Tasks>(original);
        // Since Unity 2021.2 a second address is used for virtual calls.
        if (code[1] == original) __atomic_store_n(&code[1], reinterpret_cast<void*>(execute_tasks), __ATOMIC_RELEASE);
        __atomic_store_n(&code[0], reinterpret_cast<void*>(execute_tasks), __ATOMIC_RELEASE);
    }
    api.thread_detach(thread);
    return code;
}

/// Called again until it is done. Sets "problem" if this game is not supported.
class Entrance {
public:
    const char* problem = nullptr;

    void step() {
        const int64_t now = platform::milliseconds();
        if (done && !ticked && !api.mono && !invokes && now >= next) {
            invokes = true;
            replace_invoke();
        }
        if (done || problem || now < next) return;
        next = now + SECOND / 4;
        if (!loaded) {
            void* library = platform::library(platform::IL2CPP);
            const bool mono = !library;
            if (mono) library = platform::library(platform::MONO);
            if (!library) return;
            if (!load_runtime(library, mono)) {
                problem = mono ? "This game hides its Mono functions, so its values cannot be read."
                               : "This game hides its IL2CPP functions, so its values cannot be read.";
                return;
            }
            loaded = true;
        }
        if (api.mono) {
            // Unity may still be about to look up the functions.
            done = replace_invoke();
            if (!done && ++tries > 40) problem = "This version of Unity is not supported.";
            return;
        }
        // Asks for the thread of the finalizer, which starts last.
        if (!(api.is_vm_thread(nullptr) & 0xff) || ++tries < 4) return;
        done = replace_tasks();
        // Enough time for a few frames of a game that is not paused.
        next = now + 2 * SECOND;
        if (!done) done = invokes = replace_invoke();
        if (!done) problem = "This version of Unity is not supported.";
    }

private:
    bool loaded = false, done = false, invokes = false;
    int tries = 0;
    int64_t next = 0;
};

// --- Network ------------------------------------------------------------------

std::string token() {
    std::string text;
    for (size_t i = 0; universalcheats_token[i]; i++) text += universalcheats_token[i];
    if (text[1] != '@') return text;
    const char* given = getenv("UNIVERSALCHEATS_SESSION");
    return given ? given : "";
}

void open_session(bool open) {
    std::lock_guard<std::mutex> guard(shared.lock);
    if ((shared.session & 1) == open) return;
    shared.commands.clear();
    shared.latest.clear();
    shared.session++;
}

// False if the trainer sent more than the game can handle.
bool receive_lines(std::string& in) {
    size_t begin = 0;
    for (size_t end; (end = in.find('\n', begin)) != std::string::npos; begin = end + 1) {
        Command command;
        if (!parse(in.substr(begin, end - begin), command)) continue;
        std::lock_guard<std::mutex> guard(shared.lock);
        if (shared.commands.size() >= MAX_COMMANDS) return false;
        shared.commands.push_back(std::move(command));
    }
    in.erase(0, begin);
    return in.size() <= 65536;
}

void talk(int socket, const std::string& token, Entrance& entrance) {
    std::string in, out = token + "\n";
    size_t sent = 0;
    const int64_t start = platform::milliseconds();
    int64_t spoke = start;
    bool open = false;
    char part[16384];
    for (;;) {
        const int ready = platform::wait(socket, sent < out.size(), 30);
        const int64_t now = platform::milliseconds();
        if (ready & platform::READABLE) {
            const long size = platform::receive(socket, part, sizeof part);
            if (size < 0) return;
            in.append(part, size_t(size));
        }
        // Another program on this port, or an older trainer, hangs up at once.
        if (!open && (!in.empty() || now - start > 300)) {
            open = true;
            open_session(true);
        }
        if (open) {
            if (!receive_lines(in)) return;
            entrance.step();
        }
        if (sent == out.size()) {
            out.clear();
            sent = 0;
            {
                std::lock_guard<std::mutex> guard(shared.lock);
                out.swap(shared.latest);
            }
            if (!out.empty()) {
                spoke = now;
            } else if (open && now - spoke >= SECOND) {
                spoke = now;
                if (entrance.problem) {
                    out = R"({"type":"unity","unity":{"scale":1,"speed_available":false,"rows":[],"matches":0,"searching":false,"message":)";
                    quote(out, entrance.problem);
                    out += "}}\n";
                } else {
                    // Android stops Unity's thread while another app is open.
                    out = "{\"type\":\"beat\"}\n";
                }
            }
        }
        if (sent < out.size()) {
            const long size = platform::send(socket, out.data() + sent, out.size() - sent);
            if (size < 0) return;
            sent += size_t(size);
        }
    }
}

void* serve(void*) {
    const std::string session = token();
    if (session.empty()) return nullptr;
    auto& entrance = *new Entrance;
    // The game has just begun to load its own libraries.
    platform::sleep(1000);
    for (;;) {
        const int socket = platform::dial(PORT);
        if (socket >= 0) {
            talk(socket, session, entrance);
            open_session(false);
            platform::hang_up(socket);
        }
        platform::sleep(2000);
    }
}

__attribute__((constructor)) void start() {
    pthread_t thread;
    if (pthread_create(&thread, nullptr, serve, nullptr) == 0) pthread_detach(thread);
}

}
