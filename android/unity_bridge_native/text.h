#pragma once
#include <cstdint>
#include <string>
#include <string_view>

std::string to_utf8(const char16_t* text, size_t length);
std::u16string to_utf16(const std::string& text);
/// Appends a JSON string.
void quote(std::string& out, const std::string& text);

std::string trimmed(const std::string& text);
/// Class names are compared without case, as in the desktop plugin.
bool same(std::string_view a, std::string_view b);
bool contains(const std::string& text, const std::string& part);

/// The shortest text which reads back as the same number.
std::string show(double value, bool single);
/// Plain decimal numbers only, whatever language the system uses.
bool parse(const std::string& text, double& value);
bool parse(const std::string& text, int64_t& value);

struct Command {
    std::string op, cmd, type, action, id, kind, value;
    // Only in edits of characters, and the first one in scans.
    std::string field, index;
    double speed = 0;
    // Only in scans, see src/scan.rs.
    std::string step, scope, mode, tolerance, object, type_name;
    int64_t limit = 0;
};
bool parse(const std::string& line, Command& command);

/// Names of the entries of an Android preference file with their type, as
/// "int", "float" or "string".
struct Entry {
    std::string type, name;
};
bool next_entry(const std::string& xml, size_t& at, Entry& entry);
