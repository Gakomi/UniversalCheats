#include "scan.h"

#include <algorithm>
#include <cmath>

namespace {

bool is_real(Kind kind) { return kind == Kind::Float || kind == Kind::Double; }
bool is_whole(Kind kind) { return kind >= Kind::SByte && kind <= Kind::ULong; }

bool near(double a, double b, double by) { return a == b || (std::isnan(a) && std::isnan(b)) || std::fabs(a - b) <= by; }

}

// Also names of numbers which "parse" does not accept, as a game can hold them.
bool Goal::number(const std::string& typed) {
    const size_t sign = !typed.empty() && (typed[0] == '-' || typed[0] == '+');
    const std::string_view word = std::string_view(typed).substr(sign);
    if (same(word, "nan")) {
        real = NAN;
        return true;
    }
    if (same(word, "inf") || same(word, "infinity")) {
        real = typed[0] == '-' ? -INFINITY : INFINITY;
        return true;
    }
    if (!parse(typed, real)) return false;
    const size_t dot = typed.find('.');
    if (dot != std::string::npos) unit = std::pow(10, -double(std::min<size_t>(typed.size() - dot - 1, 15)));
    has_whole = parse(typed, whole);
    if (!has_whole && real == std::trunc(real) && std::fabs(real) < 9007199254740992.) {
        whole = int64_t(real);
        has_whole = true;
    }
    return true;
}

const char* Goal::set(const Command& request) {
    static const char* const MODES[] = {"exact", "greater", "less", "unknown", "changed", "unchanged",
                                        "increased", "decreased", "increased_by", "decreased_by"};
    const auto known = std::find(std::begin(MODES), std::end(MODES), request.mode);
    if (known == std::end(MODES)) return "Invalid command";
    mode = Mode(known - std::begin(MODES));
    const bool first = request.step == "first", numeric = mode == GREATER || mode == LESS || mode >= INCREASED_BY;
    const std::string &types = request.kind, entered = trimmed(request.value);
    if (first && mode > UNKNOWN) return "This needs an earlier scan to compare with.";
    const bool texts = types == "Text" || types == "String" || types == "Name";
    if (numeric && (texts || types == "Bool" || types == "Enum")) return "Only numbers can be compared like this.";
    if (mode == EXACT || numeric) {
        flag = same(entered, "true");
        const bool is_flag = flag || same(entered, "false");
        if (texts) {
            want = TEXT;
            text = request.value;
        } else if (types == "Bool") {
            want = FLAG;
            if (!is_flag && entered != "0" && entered != "1") return "Enter true or false.";
            flag = flag || entered == "1";
        } else if (number(entered)) {
            want = NUMBER;
        } else if (numeric || entered.empty() || (!types.empty() && types != "Enum")) {
            return "Enter a number.";
        } else if (is_flag && types.empty()) {
            want = FLAG;
        } else {
            want = TEXT;
            text = entered;
        }
    }
    if (want == NUMBER && mode != EXACT) {
        if (!std::isfinite(real)) return "Enter a number.";
        if (mode >= INCREASED_BY && real <= 0) return "Enter a number above 0.";
    }
    if (!trimmed(request.tolerance).empty() && (!parse(request.tolerance, tolerance) || tolerance < 0))
        return "The tolerance has to be a number of 0 or more.";
    for (size_t i = size_t(Kind::Bool); i < size_t(Kind::Ref); i++) {
        const Kind kind = Kind(i);
        const bool number = is_whole(kind) || is_real(kind);
        // A scan of everything would record all texts of the game.
        const bool fits = types.empty() ? kind != Kind::String || !first || want == TEXT
            : types == "Number" ? number : types == "Whole" ? is_whole(kind) : types == "Decimal" ? is_real(kind)
            : types == "Text" ? kind == Kind::String : types == name_of(kind);
        const bool wanted = want == NOTHING || (want == FLAG && kind == Kind::Bool)
            || (want == TEXT && (kind == Kind::String || kind == Kind::Enum))
            // The number of an enum is not on screen, so it has to be asked for.
            || (want == NUMBER && (number || (kind == Kind::Enum && types == "Enum")));
        covered[i] = fits && wanted;
    }
    return nullptr;
}

// Infinity is larger than every number. NaN equals only itself and is neither
// larger nor smaller.
bool Goal::keeps(Kind kind, int64_t now, const int64_t* last, Choices* choices) const {
    if (!covers(kind)) return false;
    const bool decimals = is_real(kind);
    if (mode <= UNKNOWN) {
        if (want == NOTHING) return true;
        if (want == FLAG) return (now != 0) == flag;
        if (want == TEXT) {
            const std::string* name = choices ? choices->name(now) : nullptr;
            return name && same(*name, text);
        }
        if (decimals) {
            const double value = ::real(now);
            if (mode != EXACT) return mode == GREATER ? value > real : value < real;
            // As the game would store it.
            return near(value, kind == Kind::Float ? double(float(real)) : real, tolerance < 0 ? unit / 2 : tolerance);
        }
        if (mode == EXACT) return has_whole && now == whole;
        if (has_whole) return mode == GREATER ? now > whole : now < whole;
        return mode == GREATER ? double(now) > real : double(now) < real;
    }
    if (!last) return false;
    int64_t before = *last;
    if (mode == CHANGED || mode == UNCHANGED)
        return (decimals ? near(::real(now), ::real(before), std::max(tolerance, 0.)) : now == before) == (mode == UNCHANGED);
    // Turned around, a decrease is an increase.
    if (mode == DECREASED || mode == DECREASED_BY) std::swap(now, before);
    if (!decimals) return now > before && (mode < INCREASED_BY || (has_whole && uint64_t(now) - uint64_t(before) == uint64_t(whole)));
    const double grown = ::real(now) - ::real(before);
    if (!(::real(now) > ::real(before))) return false;
    // Both ends were rounded on screen, so a whole digit may be missing.
    return mode < INCREASED_BY ? grown > std::max(tolerance, 0.) : std::fabs(grown - real) <= (tolerance < 0 ? unit : tolerance);
}

bool Goal::keeps(const std::string& now, const std::string* last) const {
    if (!covers(Kind::String)) return false;
    if (mode <= UNKNOWN) return want == NOTHING || same(now, text);
    return last && (mode == CHANGED || mode == UNCHANGED) && (now == *last) == (mode == UNCHANGED);
}

void Names::set(const Command& request) {
    object = trimmed(request.object);
    type = trimmed(request.type_name);
    field = trimmed(request.field);
}
