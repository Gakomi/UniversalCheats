// The few parts of Unity's own API which the bridge needs. IL2CPP builds lack
// every method that the game never calls, so each has a way around that.
#pragma once
#include "runtime.h"

namespace engine {

void prepare();

/// False if this game has no working function for it.
bool time_scale(float& value);
bool set_time_scale(float value);
/// Whether the speed can be changed.
bool has_time_scale();
/// Whether changes by the game are noticed. If not, "time_scale" returns what
/// was set here, so a speed to hold has to be set in every frame.
bool sees_time_scale();

/// Asks Unity to go on while the trainer beside it has the focus. Many games
/// lack the function.
void run_in_background();

/// An array of all loaded components, or null.
Object* behaviours();
bool is_active(void* behaviour);
/// Asks for the name of the object and its instance ID, once.
Root& root(Node*);
/// Changes when a scene is loaded or unloaded. False if it cannot be known.
bool scene(int64_t& key);

/// A type the preference has, or None. Tries only "known" if it is given.
bool read_pref(const std::string& key, Value&, Kind known = Kind::None);
bool write_pref(const std::string& key, const Value&);
void save_prefs();
bool has_prefs();

}
