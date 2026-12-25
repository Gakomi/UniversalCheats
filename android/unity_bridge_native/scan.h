// What a scan keeps. The same rules as in src/scan.rs of the trainer, and tested
// with the same lines: tests/scan_rules.txt.
#pragma once
#include "runtime.h"
#include "text.h"

/// What was asked for. Numbers and flags are compared as from "sample".
class Goal {
public:
    /// Returns an error text, or null.
    const char* set(const Command&);
    /// Whether values of a type are compared at all.
    bool covers(Kind kind) const { return covered[size_t(kind)]; }
    /// "last" is the value at the last scan, or null if there was none.
    bool keeps(Kind, int64_t now, const int64_t* last, Choices*) const;
    bool keeps(const std::string& now, const std::string* last) const;

private:
    enum Mode { EXACT, GREATER, LESS, UNKNOWN, CHANGED, UNCHANGED, INCREASED, DECREASED, INCREASED_BY, DECREASED_BY } mode = EXACT;
    enum { NOTHING, FLAG, TEXT, NUMBER } want = NOTHING;
    bool number(const std::string& text);
    std::string text;
    bool flag = false, has_whole = false;
    int64_t whole = 0;
    // The unit is the last digit: 1 for 25 and 0.1 for 25.5.
    double real = 0, unit = 1, tolerance = -1;
    bool covered[size_t(Kind::Ref) + 1] = {};
};

/// The parts of names which a scan looks for.
struct Names {
    std::string object, type, field;

    void set(const Command&);
    bool any() const { return object.empty() && type.empty() && field.empty(); }
};
