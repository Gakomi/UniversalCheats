// Checks the rules of a scan with tests/scan_rules.txt, which all bridges share.
#include "../../android/unity_bridge_native/scan.h"

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <vector>

static Kind kind_named(const std::string& name) {
    // Unity has no names of its own.
    if (name == "Name") return Kind::String;
    for (size_t i = 1; i < size_t(Kind::Ref); i++)
        if (name == name_of(Kind(i))) return Kind(i);
    printf("no such type: %s\n", name.c_str());
    exit(1);
}

static int64_t bits(Kind kind, const std::string& text) {
    if (kind == Kind::Bool) return text == "true";
    if (kind == Kind::Float || kind == Kind::Double) {
        const double value = kind == Kind::Float ? double(strtof(text.c_str(), nullptr)) : strtod(text.c_str(), nullptr);
        return load<int64_t>(&value);
    }
    return strtoll(text.c_str(), nullptr, 10);
}

int main(int, char** arguments) {
    std::ifstream file(arguments[1]);
    int count = 0;
    for (std::string line; std::getline(file, line);) {
        if (line.empty() || line[0] == '#') continue;
        std::vector<std::string> parts{""};
        for (char c : line)
            if (c == '|') parts.push_back("");
            else parts.back() += c;
        for (auto& part : parts) part = trimmed(part);
        Command request;
        request.mode = parts[0];
        request.value = parts[1];
        request.tolerance = parts[2];
        request.kind = parts[3];
        request.step = parts[4];
        if (parts[5] == "Name" && !(parts[3].empty() || parts[3] == "Name" || parts[3] == "Text")) continue;
        Goal goal;
        if (const char* error = goal.set(request)) {
            printf("%s: %s\n", line.c_str(), error);
            return 1;
        }
        const Kind kind = kind_named(parts[5]);
        const bool next = parts[4] == "next";
        const int64_t now = bits(kind, parts[7]), last = bits(kind, parts[6]);
        Choices choices{nullptr, Kind::Int, true, {}};
        if (kind == Kind::Enum) choices.list.push_back({now, parts[7].substr(parts[7].find(':') + 1)});
        const bool kept = kind == Kind::String ? goal.keeps(parts[7], next ? &parts[6] : nullptr) : goal.keeps(kind, now, next ? &last : nullptr, &choices);
        if (kept != (parts[8] == "yes")) {
            printf("wrong: %s\n", line.c_str());
            return 1;
        }
        count++;
    }
    // What has to be refused.
    const char* const wrong[][4] = {{"first", "changed", "", ""}, {"next", "greater", "nan", ""}, {"next", "increased_by", "0", ""},
                                    {"next", "decreased_by", "-3", ""}, {"next", "exact", "", ""}, {"next", "exact", "2", "Bool"},
                                    {"next", "greater", "1", "Text"}, {"next", "exact", "infinitely", "Float"}, {"next", "larger", "1", ""}};
    for (const auto& [step, mode, value, kind] : wrong) {
        Command request;
        request.step = step;
        request.mode = mode;
        request.value = value;
        request.kind = kind;
        if (Goal().set(request)) continue;
        printf("accepted: %s %s %s\n", mode, value, kind);
        return 1;
    }
    printf("%d rules hold\n", count);
    return count > 90 ? 0 : 1;
}
