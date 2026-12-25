// Chrono Trigger 2.1.5 (215000) for Android, ARM64. The layout was read from
// the game's own functions, which are named where it is used. README.md tells
// how to check it for another version.
#include "cocos.h"
#include "game.h"

#include "../unity_bridge_native/platform.h"

#include <algorithm>
#include <cstring>

namespace game {

const char* const LIBRARIES[] = {"libuniversalcheats_main.so", "libchrono.so", nullptr};

namespace {

constexpr const char* BUILD = "227bf5c808d16ee3aa584ec0e6fad1a69bb44bcf";

constexpr int CHARACTERS = 7, PARTY = 9, ACTIVE = 3;
constexpr int MAX_HP = 999, MAX_MP = 99, MAX_STAT = 99, MAX_LEVEL = 99, MAX_COUNT = 99, MAX_TOTAL = 9999999;

// --- cSfcWork, the part of ChronoCanvas with everything that is saved ---------

constexpr size_t WORK = 0x40;
/// Pointer to the memory of the field scripts, one byte in each 32-bit number.
constexpr size_t MEMORY = 0;
/// Saved bytes of the story, then the party: three active members and six in
/// reserve. nsAchievement::checkSenarioProgress takes the chapter from the
/// first byte, and SceneBattle::st_copy the active members from the party.
constexpr int EVENTS = 512, MEMBERS = 0x871;
constexpr size_t NAMES = 0x18e8, GOLD = 0x1a04, SECONDS = 0x1a10;
/// FieldImpl::iteminc_kok and ShopScene::buyItem.
constexpr size_t SLOTS = 0x7f0, OBTAINED = 0x65fc;
constexpr int MAX_OBTAINED = 0x15f;
/// cSfcWork::getItemNameMB.
constexpr size_t ITEM_NAMES = 0xfe58, ITEM_NAME_COUNT = 0xfe60;

/// cSfcWork::GetCharaParam, RenewParam and the functions that set one value.
struct Character {
    int32_t id, unknown[2], state;
    int32_t max_hp, hp, max_mp, mp, base_max_hp; // The first one with equipment
    int32_t power, stamina, speed, magic, hit, evade, magic_defense;
    int32_t level, exp, tp;
    char other[0x38];
    int32_t equipment[4]; // Numbers as in the slots below
    int32_t next_exp, next_tp;
    int32_t bonus[6];
    char rest[0x6c];
};
constexpr size_t CHARACTER = 0x10;
static_assert(offsetof(Character, base_max_hp) == 0x20 && offsetof(Character, level) == 0x40 && offsetof(Character, equipment) == 0x84
              && offsetof(Character, bonus) == 0x9c && sizeof(Character) == 0x120);

/// ITEM_DATa
struct Slot {
    int32_t id, count; // The category from bit 12 on, then the number in it
    int32_t flags;
};

/// libc++'s std::string, which this library may not share with the game.
struct Text {
    unsigned char bytes[0x18];

    std::string str() const {
        size_t size = bytes[0] >> 1;
        const char* data = reinterpret_cast<const char*>(bytes) + 1;
        if (bytes[0] & 1) {
            memcpy(&size, bytes + 8, sizeof size);
            memcpy(&data, bytes + 16, sizeof data);
        }
        return data && size < 256 ? std::string(data, size) : std::string();
    }
};

// --- Battles ------------------------------------------------------------------

/// Battle::update and Battle::isActive. Its SceneBattle is gone afterwards.
constexpr size_t BATTLE_ACTIVE = 0x31d, BATTLE_SCENE = 0x320, BATTLE_FIGHTERS = 0x68, FIGHTERS = 0x15e00;
/// SceneBattle::getNCharaParam and st_copy. The party comes first.
constexpr size_t FIGHTER = 0x80, FIGHTER_HP = 3, FIGHTER_MAX_HP = 5, FIGHTER_MP = 7;

struct Class {
    const char* name;
    const void* table;
};
Class field{"_ZTV10FieldScene", nullptr}, world{"_ZTV10WorldScene", nullptr}, title{"_ZTV10TitleScene", nullptr};
Class battle{"_ZTV6Battle", nullptr}, menu{"_ZTV9MenuScene", nullptr}, shop{"_ZTV9ShopScene", nullptr};

char** canvas;
/// First name of each category and how many items it has. Each category also
/// has as many slots as items, at the same place.
const int32_t *item_first, *item_count;
/// EXP from each level to the next.
const int32_t* level_exp;
/// Hundredths that a value grows with each level, see "Growing".
const int32_t (*growth)[7];

using Set = void (*)(char* work, int character, int value);
Set set_hp, set_mp, set_max_mp, add_exp;
void (*renew)(char* work, int character);
int (*level_up)(char* work, int character, int* exp);

constexpr int CATEGORIES = 6, KEY_ITEMS = 5;

/// Power and its kin are the growth at this level plus a bonus.
struct Growing {
    const char* symbol;
    int rate;
    Set set;
};
// By stat number. Speed never grows, so its function sets the value itself.
Growing growing[] = {
    {"_ZN8cSfcWork14SetStandardSTREii", 0, nullptr}, {"_ZN8cSfcWork14SetStandardVITEii", 1, nullptr},
    {"_ZN8cSfcWork14SetStandardAGLEii", -1, nullptr}, {"_ZN8cSfcWork14SetStandardMGCEii", 5, nullptr},
    {"_ZN8cSfcWork14SetStandardDEXEii", 3, nullptr}, {"_ZN8cSfcWork14SetStandardEVAEii", 4, nullptr},
    {"_ZN8cSfcWork17SetStandardMagDefEii", 6, nullptr},
};
/// The first two stats are the maximum HP and MP.
constexpr int GROWING = 2, STATS = 9;

struct Now {
    bool loaded = false, fighting = false, menu = false, shop = false;
    /// The party in the battle, or null while it is set up.
    char* fighters = nullptr;
} now;

char* work() { return *canvas + WORK; }

template <class T>
T& at(size_t offset) {
    return *reinterpret_cast<T*>(work() + offset);
}

int32_t memory(int index) { return at<int32_t*>(MEMORY)[index]; }
Character& character(int i) { return (&at<Character>(CHARACTER))[i]; }

bool in_party(int i) {
    for (int k = 0; k < PARTY; k++)
        if (memory(MEMBERS + k) == i) return true;
    return false;
}

/// Bytes of a party member in the current battle, or null.
char* fighter(int i) {
    if (!now.fighters) return nullptr;
    for (int k = 0; k < ACTIVE; k++) {
        char* data = now.fighters + k * FIGHTER;
        uint16_t max;
        memcpy(&max, data + FIGHTER_MAX_HP, sizeof max);
        // The battle has not filled it yet if it differs.
        if (memory(MEMBERS + k) == i) return max == character(i).max_hp ? data : nullptr;
    }
    return nullptr;
}

int fighter_value(const char* data, size_t offset) {
    uint16_t value;
    memcpy(&value, data + offset, sizeof value);
    return value;
}

int32_t* stat(int i, int index) {
    Character& who = character(i);
    int32_t* const all[STATS] = {&who.base_max_hp, &who.max_mp, &who.power, &who.stamina, &who.speed, &who.magic, &who.hit, &who.evade, &who.magic_defense};
    return index >= 0 && index < STATS ? all[index] : nullptr;
}

/// Names can start with a tag for an icon, such as <ICON_SWORD>.
std::string item_name(int index) {
    if (index < 0 || index >= at<int32_t>(ITEM_NAME_COUNT) || !at<const Text*>(ITEM_NAMES)) return {};
    std::string name = at<const Text*>(ITEM_NAMES)[index].str();
    for (size_t end; !name.empty() && name[0] == '<' && (end = name.find('>')) != std::string::npos;) name.erase(0, end + 1);
    return trimmed(name);
}

int category_of(int item) {
    for (int c = 0; c < CATEGORIES; c++)
        // The first entry of each category stands for nothing.
        if (item > item_first[c] && item < item_first[c] + item_count[c]) return c;
    return -1;
}

Slot* slots(int category) { return &at<Slot>(SLOTS) + item_first[category]; }

Slot* find_slot(int item, int category) {
    const int id = category << 12 | (item - item_first[category]);
    for (Slot* slot = slots(category); slot < slots(category) + item_count[category]; slot++)
        if (slot->id == id && slot->count > 0) return slot;
    return nullptr;
}

// --- Changing values ----------------------------------------------------------

// More than the game allows becomes its maximum, as when the game adds to a
// value. Less than the minimum is refused.

std::string too_low(const char* what, int64_t low, int64_t high) {
    return std::string(what) + " has to be from " + std::to_string(low) + " to " + std::to_string(high) + ".";
}

/// As after a battle: SceneBattle adds the points, then raises the level until
/// none are left, and calculates the rest from the level.
void gain(int i, int exp) {
    add_exp(work(), i, exp);
    for (int step = 0; step < MAX_LEVEL && level_up(work(), i, &exp); step++) {}
    renew(work(), i);
}

std::string set_level(int i, int64_t level) {
    const Character& who = character(i);
    level = std::min<int64_t>(level, MAX_LEVEL);
    if (level < who.level) return "Levels can only be raised.";
    if (level == who.level) return {};
    int64_t exp = who.next_exp;
    for (int64_t k = who.level + 1; k < level; k++) exp += level_exp[k];
    if (exp <= 0 || exp > MAX_TOTAL) return "The EXP of this character make no sense.";
    gain(i, int(exp));
    return {};
}

std::string set_stat(int i, int index, int64_t value) {
    Character& who = character(i);
    if (index == 0) {
        if (value < 1) return too_low("The maximum HP", 1, MAX_HP);
        who.base_max_hp = int32_t(std::min<int64_t>(value, MAX_HP));
        renew(work(), i);
        return {};
    }
    if (index == 1) {
        if (value < 1) return too_low("The maximum MP", 1, MAX_MP);
        set_max_mp(work(), i, int(std::min<int64_t>(value, MAX_MP)));
        set_mp(work(), i, who.mp);
        return {};
    }
    const Growing& kind = growing[index - GROWING];
    const int grown = kind.rate < 0 ? 0 : (who.level - 1) * growth[i][kind.rate] / 100;
    const int low = std::max(grown, 1);
    if (value < low) return too_low("At this level, the value", low, MAX_STAT);
    kind.set(work(), i, int(std::min<int64_t>(value, MAX_STAT)) - grown);
    return {};
}

std::string set_item(int item, int64_t count) {
    const int category = category_of(item);
    if (category < 0 || item_name(item).empty()) return "Unknown item.";
    if (category == KEY_ITEMS) return "Key items belong to the story and cannot be changed.";
    if (count < 0) return too_low("The number", 0, MAX_COUNT);
    count = std::min<int64_t>(count, MAX_COUNT);
    Slot* slot = find_slot(item, category);
    if (slot) {
        slot->count = int32_t(count);
        if (count == 0) slot->id = 0;
        return {};
    }
    if (count == 0) return {};
    Slot* const end = slots(category) + item_count[category];
    slot = std::find_if(slots(category), end, [](const Slot& slot) { return slot.count == 0; });
    if (slot == end) return "There is no room for another kind of item.";
    slot->id = category << 12 | (item - item_first[category]);
    slot->count = int32_t(count);
    if (item <= MAX_OBTAINED) (&at<int32_t>(OBTAINED))[item / 8] |= 1 << item % 8;
    return {};
}

/// Number of the character that an edit names, or -1.
int chosen(const Command& edit) {
    int64_t id;
    return parse(edit.id, id) && id >= 1 && id <= CHARACTERS && in_party(int(id) - 1) ? int(id) - 1 : -1;
}

int stat_index(const Command& edit) {
    int64_t index;
    return parse(edit.index, index) && index >= 0 && index < STATS ? int(index) : -1;
}

void named(std::string& out, bool& first, int id, const std::string& name, const std::string& value, bool fixed) {
    if (!first) out += ',';
    first = false;
    out += '"' + std::to_string(id) + "\":{\"name\":";
    quote(out, name);
    out += ",\"value\":" + value + (fixed ? ",\"read_only\":true}" : "}");
}

template <class T>
bool find_symbol(void* library, T& place, const char* name) {
    place = reinterpret_cast<T>(platform::symbol(library, name));
    return place;
}

}

bool attach(void* library) {
    if (!find_symbol(library, canvas, "_ZN12ChronoCanvas10mpInstanceE") || cocos::build_id(canvas) != BUILD) return false;
    bool complete = cocos::attach(library)
        && find_symbol(library, item_first, "_ZN8cSfcWork8TopIndexE") && find_symbol(library, item_count, "_ZN8cSfcWork7ItemMaxE")
        && find_symbol(library, level_exp, "_ZN8cSfcWork10LvExpTalbeE") && find_symbol(library, growth, "_ZN8cSfcWork12LvUpPlusRateE")
        && find_symbol(library, set_hp, "_ZN8cSfcWork5SetHpEii") && find_symbol(library, set_mp, "_ZN8cSfcWork5SetMpEii")
        && find_symbol(library, set_max_mp, "_ZN8cSfcWork8SetMaxMpEii") && find_symbol(library, renew, "_ZN8cSfcWork10RenewParamEi")
        && find_symbol(library, add_exp, "_ZN8cSfcWork7ExpPlusEii") && find_symbol(library, level_up, "_ZN8cSfcWork14ExperiencePlusEiPi");
    for (auto& kind : growing) complete = complete && find_symbol(library, kind.set, kind.symbol);
    for (Class* type : {&field, &world, &title, &battle, &menu, &shop}) {
        type->table = cocos::table(library, type->name);
        complete = complete && type->table;
    }
    return complete;
}

bool started() { return canvas && __atomic_load_n(canvas, __ATOMIC_ACQUIRE); }

bool playing() {
    now.fighting = now.menu = now.shop = false;
    now.fighters = nullptr;
    if (!*canvas) return now.loaded = false;
    cocos::each([](cocos::Node* node, const void* table) {
        // At the title, the values are those of a new game or of the last one.
        if (table == title.table) now.loaded = false;
        if (table == field.table || table == world.table) now.loaded = true;
        now.menu |= table == menu.table;
        now.shop |= table == shop.table;
        const char* data = reinterpret_cast<const char*>(node);
        if (table == battle.table && data[BATTLE_ACTIVE]) {
            now.fighting = true;
            char* scene = *reinterpret_cast<char* const*>(data + BATTLE_SCENE);
            char* fighters = scene ? *reinterpret_cast<char**>(scene + BATTLE_FIGHTERS) : nullptr;
            if (fighters == *canvas + FIGHTERS) now.fighters = fighters;
        }
    });
    if (now.loaded)
        for (int i = 0; i < CHARACTERS; i++)
            // The game counts on this too.
            if (character(i).level < 1 || character(i).level > MAX_LEVEL) return false;
    return now.loaded && at<int32_t*>(MEMORY);
}

const char* busy(const Command& edit) {
    const bool vital = edit.type == "actor" && (edit.field == "hp" || edit.field == "mp");
    if (now.fighting && vital) {
        const int i = chosen(edit);
        bool active = false;
        for (int k = 0; k < ACTIVE; k++) active |= memory(MEMBERS + k) == i;
        if (i < 0 || !active) return nullptr;
        const char* data = fighter(i);
        if (!data) return "The battle is just beginning.";
        // Reviving is more than a number.
        if (fighter_value(data, FIGHTER_HP) == 0) return "This character is knocked out.";
    } else if (now.fighting && edit.type != "gold") {
        return "This can be changed after the battle.";
    }
    // The menu and the shop work with copies of the items.
    if (edit.type == "item" && (now.menu || now.shop)) return "Close the menu of the game first.";
    return nullptr;
}

bool read(const Command& edit, int64_t& value) {
    if (edit.type == "gold") {
        value = at<int32_t>(GOLD);
        return true;
    }
    if (edit.type == "item") {
        int64_t item;
        if (!parse(edit.id, item) || item < 0 || item > INT32_MAX) return false;
        const int category = category_of(int(item));
        if (category < 0) return false;
        const Slot* slot = find_slot(int(item), category);
        value = slot ? slot->count : 0;
        return true;
    }
    const int i = chosen(edit);
    if (i < 0) return false;
    if (edit.type == "stat") {
        const int32_t* place = stat(i, stat_index(edit));
        if (place) value = *place;
        return place;
    }
    if (edit.type != "actor") return false;
    const Character& who = character(i);
    const char* data = fighter(i);
    if (edit.field == "hp") value = data ? fighter_value(data, FIGHTER_HP) : who.hp;
    else if (edit.field == "mp") value = data ? fighter_value(data, FIGHTER_MP) : who.mp;
    else if (edit.field == "level") value = who.level;
    else if (edit.field == "exp") value = who.exp;
    else return false;
    return true;
}

std::string apply(const Command& edit) {
    if (edit.type == "variable" || edit.type == "switch") return "Values of the story cannot be changed.";
    int64_t value;
    if (!parse(edit.value, value)) return "Enter a whole number.";
    if (edit.type == "gold") {
        if (value < 0) return too_low("Gold", 0, MAX_TOTAL);
        at<int32_t>(GOLD) = int32_t(std::min<int64_t>(value, MAX_TOTAL));
        return {};
    }
    if (edit.type == "item") {
        int64_t item;
        return parse(edit.id, item) && item >= 0 && item <= INT32_MAX ? set_item(int(item), value) : "Unknown item.";
    }
    const int i = chosen(edit);
    if (i < 0) return "This character is not in the party.";
    if (edit.type == "stat") {
        const int index = stat_index(edit);
        return index < 0 ? "Unknown value." : set_stat(i, index, value);
    }
    if (edit.type != "actor") return "Unknown value.";
    const Character& who = character(i);
    if (edit.field == "hp" || edit.field == "mp") {
        const bool hp = edit.field == "hp";
        const int low = hp ? 1 : 0, high = hp ? who.max_hp : who.max_mp;
        if (value < low) return too_low(hp ? "HP" : "MP", low, high);
        const auto wanted = uint16_t(std::min<int64_t>(value, high));
        if (char* data = fighter(i)) memcpy(data + (hp ? FIGHTER_HP : FIGHTER_MP), &wanted, sizeof wanted);
        else (hp ? set_hp : set_mp)(work(), i, wanted);
        return {};
    }
    if (edit.field == "level") return set_level(i, value);
    if (edit.field == "exp") {
        value = std::min<int64_t>(value, MAX_TOTAL);
        if (value < who.exp) return "EXP can only be raised.";
        if (value > who.exp) gain(i, int(value) - who.exp);
        return {};
    }
    return "Unknown value.";
}

void write_state(std::string& out) {
    out += "\"gold\":" + std::to_string(at<int32_t>(GOLD)) + ",\"actors\":{";
    std::string names[CHARACTERS];
    bool first = true;
    for (int i = 0; i < CHARACTERS; i++) {
        names[i] = trimmed((&at<Text>(NAMES))[i].str());
        if (!in_party(i)) continue;
        const Character& who = character(i);
        const char* data = fighter(i);
        const int hp = data ? fighter_value(data, FIGHTER_HP) : who.hp, mp = data ? fighter_value(data, FIGHTER_MP) : who.mp;
        if (!first) out += ',';
        first = false;
        out += '"' + std::to_string(i + 1) + "\":{\"name\":";
        quote(out, names[i]);
        out += ",\"level\":" + std::to_string(who.level) + ",\"hp\":" + std::to_string(std::max(hp, 0)) + ",\"mp\":" + std::to_string(std::max(mp, 0));
        out += ",\"exp\":" + std::to_string(std::max(who.exp, 0)) + ",\"stats\":[";
        for (int k = 0; k < STATS; k++) out += (k ? "," : "") + std::to_string(*stat(i, k));
        out += "]}";
    }
    out += "},\"items\":{";
    first = true;
    for (int c = 0; c < CATEGORIES; c++)
        for (int item = item_first[c] + 1; item < item_first[c] + item_count[c]; item++) {
            const std::string name = item_name(item);
            if (name.empty()) continue;
            const Slot* slot = find_slot(item, c);
            named(out, first, item, name, std::to_string(slot ? slot->count : 0), c == KEY_ITEMS);
        }
    out += "},\"switches\":{},\"variables\":{";
    first = true;
    auto text = [&](int id, const std::string& name, const std::string& value) {
        std::string quoted;
        quote(quoted, value);
        named(out, first, id, name, quoted, true);
    };
    for (int k = 0; k < EVENTS; k++) named(out, first, k, k == 0 ? "Story progress" : "", std::to_string(memory(k)), true);
    for (int k = 0; k < PARTY; k++) {
        const int i = memory(MEMBERS + k);
        text(1001 + k, k < ACTIVE ? "Party " + std::to_string(k + 1) : "Reserve " + std::to_string(k - ACTIVE + 1), i >= 0 && i < CHARACTERS ? names[i] : "-");
    }
    const char* const parts[] = {"weapon", "armor", "helmet", "accessory"};
    for (int i = 0; i < CHARACTERS; i++)
        for (int part = 0; in_party(i) && part < 4; part++) {
            const int id = character(i).equipment[part], number = id & 0xfff;
            const std::string name = id >> 12 == part && number > 0 && number < item_count[part] ? item_name(item_first[part] + number) : "";
            text(1011 + i * 10 + part, names[i] + ": " + parts[part], name.empty() ? "-" : name);
        }
    named(out, first, 1100, "Played seconds", std::to_string(at<int32_t>(SECONDS)), true);
    out += '}';
}

}
