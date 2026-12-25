#include "text.h"

#include <algorithm>
#include <cerrno>
#include <clocale>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>

static void append(std::string& out, uint32_t c) {
    if (c < 0x80) {
        out += char(c);
    } else if (c < 0x800) {
        out += char(0xc0 | c >> 6);
        out += char(0x80 | (c & 63));
    } else if (c < 0x10000) {
        out += char(0xe0 | c >> 12);
        out += char(0x80 | (c >> 6 & 63));
        out += char(0x80 | (c & 63));
    } else {
        out += char(0xf0 | c >> 18);
        out += char(0x80 | (c >> 12 & 63));
        out += char(0x80 | (c >> 6 & 63));
        out += char(0x80 | (c & 63));
    }
}

std::string to_utf8(const char16_t* text, size_t length) {
    std::string out;
    out.reserve(length);
    for (size_t i = 0; i < length; i++) {
        uint32_t c = text[i];
        if (c >= 0xd800 && c < 0xe000) {
            const bool pair = c < 0xdc00 && i + 1 < length && text[i + 1] >= 0xdc00 && text[i + 1] < 0xe000;
            c = pair ? 0x10000 + ((c - 0xd800) << 10) + (text[++i] - 0xdc00) : 0xfffd;
        }
        append(out, c);
    }
    return out;
}

std::u16string to_utf16(const std::string& text) {
    std::u16string out;
    out.reserve(text.size());
    for (size_t i = 0; i < text.size();) {
        const auto first = static_cast<unsigned char>(text[i++]);
        const int more = first < 0x80 ? 0 : first >= 0xf0 ? 3 : first >= 0xe0 ? 2 : first >= 0xc0 ? 1 : -1;
        uint32_t c = more == 0 ? first : more < 0 ? 0xfffd : first & (0x3f >> more);
        for (int k = 0; k < more; k++) {
            if (i >= text.size() || (text[i] & 0xc0) != 0x80) {
                c = 0xfffd;
                break;
            }
            c = c << 6 | (text[i++] & 0x3f);
        }
        if (c < 0x10000) {
            out += char16_t(c);
        } else {
            c -= 0x10000;
            out += char16_t(0xd800 + (c >> 10 & 0x3ff));
            out += char16_t(0xdc00 + (c & 0x3ff));
        }
    }
    return out;
}

void quote(std::string& out, const std::string& text) {
    out += '"';
    for (char c : text) {
        if (c == '"' || c == '\\') {
            out += '\\';
            out += c;
        } else if (static_cast<unsigned char>(c) < 0x20) {
            char code[8];
            snprintf(code, sizeof code, "\\u%04x", c);
            out += code;
        } else {
            out += c;
        }
    }
    out += '"';
}

std::string trimmed(const std::string& text) {
    const char* blank = " \t\r\n";
    const size_t begin = text.find_first_not_of(blank);
    return begin == std::string::npos ? "" : text.substr(begin, text.find_last_not_of(blank) - begin + 1);
}

static char lower(char c) { return c >= 'A' && c <= 'Z' ? char(c + 32) : c; }

bool same(std::string_view a, std::string_view b) {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); i++)
        if (lower(a[i]) != lower(b[i])) return false;
    return true;
}

bool contains(const std::string& text, const std::string& part) {
    for (size_t i = 0; i + part.size() <= text.size(); i++)
        if (same(std::string_view(text).substr(i, part.size()), part)) return true;
    return false;
}

// The C library follows the system's language, and some games turn that on.
static char point() {
#ifdef __ANDROID__
    return '.';
#else
    return *localeconv()->decimal_point;
#endif
}

bool parse(const std::string& text, double& value) {
    std::string plain = trimmed(text);
    size_t i = 0, digits = 0;
    auto sign = [&] { if (i < plain.size() && (plain[i] == '+' || plain[i] == '-')) i++; };
    auto run = [&] { while (i < plain.size() && plain[i] >= '0' && plain[i] <= '9') i++, digits++; };
    sign();
    run();
    if (i < plain.size() && plain[i] == '.') {
        plain[i++] = point();
        run();
    }
    if (!digits) return false;
    if (i < plain.size() && lower(plain[i]) == 'e') {
        i++;
        sign();
        digits = 0;
        run();
        if (!digits) return false;
    }
    if (i != plain.size()) return false;
    value = strtod(plain.c_str(), nullptr);
    return std::isfinite(value);
}

bool parse(const std::string& text, int64_t& value) {
    const std::string plain = trimmed(text);
    const size_t begin = !plain.empty() && (plain[0] == '-' || plain[0] == '+');
    if (plain.size() == begin || plain.find_first_not_of("0123456789", begin) != std::string::npos) return false;
    errno = 0;
    value = strtoll(plain.c_str(), nullptr, 10);
    return errno == 0;
}

std::string show(double value, bool single) {
    char text[40];
    if (std::fabs(value) < (single ? 1e7 : 1e15) && value == std::trunc(value)) {
        snprintf(text, sizeof text, "%lld", static_cast<long long>(value));
        return text;
    }
    for (int digits = single ? 6 : 15;; digits++) {
        snprintf(text, sizeof text, "%.*g", digits, value);
        if (digits == (single ? 9 : 17)) break;
        const double back = strtod(text, nullptr);
        if (single ? float(back) == float(value) : back == value) break;
    }
    if (char* comma = point() == '.' ? nullptr : strchr(text, point())) *comma = '.';
    return text;
}

// --- Commands are flat JSON objects with strings and numbers -----------------

namespace {

struct Reader {
    const std::string& line;
    size_t at = 0;

    char peek() {
        while (at < line.size() && strchr(" \t\r", line[at]) && line[at]) at++;
        return at < line.size() ? line[at] : 0;
    }
    bool take(char c) {
        if (peek() != c) return false;
        at++;
        return true;
    }
    bool hex(uint32_t& c) {
        c = 0;
        for (int i = 0; i < 4; i++) {
            const char d = at < line.size() ? lower(line[at++]) : 0;
            if (d >= '0' && d <= '9') c = c * 16 + uint32_t(d - '0');
            else if (d >= 'a' && d <= 'f') c = c * 16 + uint32_t(d - 'a' + 10);
            else return false;
        }
        return true;
    }
    bool text(std::string& out) {
        if (!take('"')) return false;
        out.clear();
        while (at < line.size()) {
            char c = line[at++];
            if (c == '"') return true;
            if (c != '\\') {
                out += c;
                continue;
            }
            if (at >= line.size()) return false;
            c = line[at++];
            uint32_t code, low;
            switch (c) {
                case 'n': out += '\n'; break;
                case 't': out += '\t'; break;
                case 'r': out += '\r'; break;
                case 'b': out += '\b'; break;
                case 'f': out += '\f'; break;
                case 'u':
                    if (!hex(code)) return false;
                    if (code >= 0xd800 && code < 0xdc00 && line.compare(at, 2, "\\u") == 0) {
                        at += 2;
                        if (!hex(low)) return false;
                        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                    }
                    append(out, code >= 0xd800 && code < 0xe000 ? 0xfffd : code);
                    break;
                default: out += c;
            }
        }
        return false;
    }
};

}

bool parse(const std::string& line, Command& command) {
    Reader in{line};
    if (!in.take('{')) return false;
    if (in.take('}')) return true;
    do {
        std::string key, value;
        if (!in.text(key) || !in.take(':')) return false;
        if (in.peek() == '"') {
            if (!in.text(value)) return false;
        } else {
            while (in.at < line.size() && !strchr(",}", line[in.at])) value += line[in.at++];
        }
        if (key == "op") command.op = value;
        else if (key == "cmd") command.cmd = value;
        else if (key == "type") command.type = value;
        else if (key == "action") command.action = value;
        else if (key == "id") command.id = value;
        else if (key == "kind") command.kind = value;
        else if (key == "value") command.value = value;
        else if (key == "field") command.field = value;
        else if (key == "index") command.index = value;
        else if (key == "step") command.step = value;
        else if (key == "scope") command.scope = value;
        else if (key == "mode") command.mode = value;
        else if (key == "tolerance") command.tolerance = value;
        else if (key == "object") command.object = value;
        else if (key == "class") command.type_name = value;
        else if (key == "limit") parse(value, command.limit);
        else if (key == "speed" && !parse(value, command.speed)) return false;
    } while (in.take(','));
    return in.take('}');
}

// --- Preferences --------------------------------------------------------------

// Unity stores names as in a web address, and Android escapes them for XML.
static std::string decoded(const std::string& text) {
    std::string plain;
    for (size_t i = 0; i < text.size(); i++) {
        const size_t end = text[i] == '&' ? text.find(';', i) : std::string::npos;
        if (end == std::string::npos) {
            plain += text[i];
            continue;
        }
        const std::string name = text.substr(i + 1, end - i - 1);
        if (name == "amp") plain += '&';
        else if (name == "lt") plain += '<';
        else if (name == "gt") plain += '>';
        else if (name == "quot") plain += '"';
        else if (name == "apos") plain += '\'';
        else if (name.size() > 1 && name[0] == '#')
            append(plain, uint32_t(name[1] == 'x' ? strtoul(name.c_str() + 2, nullptr, 16) : strtoul(name.c_str() + 1, nullptr, 10)) & 0x1fffff);
        i = end;
    }
    std::string out;
    for (size_t i = 0; i < plain.size(); i++) {
        const std::string code = plain[i] == '%' ? plain.substr(i + 1, 2) : "";
        if (code.size() == 2 && isxdigit(static_cast<unsigned char>(code[0])) && isxdigit(static_cast<unsigned char>(code[1]))) {
            out += char(strtoul(code.c_str(), nullptr, 16));
            i += 2;
        } else {
            out += plain[i];
        }
    }
    return out;
}

bool next_entry(const std::string& xml, size_t& at, Entry& entry) {
    while ((at = xml.find('<', at)) != std::string::npos) {
        const size_t end = xml.find('>', at), begin = at + 1;
        if (end == std::string::npos) return false;
        at = end;
        const size_t space = xml.find(' ', begin);
        const size_t name = xml.find(" name=\"", begin);
        if (space > end || name > end) continue;
        const size_t close = xml.find('"', name + 7);
        if (close == std::string::npos) return false;
        entry = {xml.substr(begin, space - begin), decoded(xml.substr(name + 7, close - name - 7))};
        // A quoted name may contain a >.
        at = std::max(at, close);
        return true;
    }
    return false;
}
