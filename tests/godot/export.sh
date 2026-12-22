#!/bin/sh
# Exports the test game: export.sh 3|4 EDITOR TEMPLATE OUTPUT [PLATFORM] [EMBED]
# Needs an official Godot editor and a release template of the same version.
set -e
out=$(realpath -m "$4")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache"
mkdir -p "$HOME" "$work/game" "$(dirname "$4")"
[ "$1" = 3 ] && other=4 || other=3
for file in Global Player Item; do
	sed "/ #$other\$/d; s/ #$1\$//" "$here/$file.gd" > "$work/game/$file.gd"
done
cd "$work/game"
if [ "$1" = 3 ]; then
	config=4 scene=2 run=--no-window mode=--export platform=${5:-Linux/X11}
else
	config=5 scene=3 run=--headless mode=--export-release platform=${5:-Linux}
	[ "$platform" = Linux ] && "$2" --version | grep -q '^4\.[012]\.' && platform=Linux/X11
fi
cat > project.godot <<END
config_version=$config

[application]
config/name="UniversalCheats Test"
run/main_scene="res://main.tscn"

[autoload]
Global="*res://Global.gd"
END
cat > main.tscn <<END
[gd_scene load_steps=2 format=$scene]
[ext_resource path="res://Player.gd" type="Script" id=1]
[node name="Main" type="Node"]
[node name="Player" type="Node" parent="."]
script = ExtResource(1)
END
cat > export_presets.cfg <<END
[preset.0]
name="test"
platform="$platform"
runnable=true
export_filter="all_resources"
include_filter=""
exclude_filter=""
export_path=""

[preset.0.options]
custom_template/release="$3"
custom_template/debug="$3"
binary_format/embed_pck=${6:-false}
binary_format/architecture="x86_64"
END
[ "$1" = 4 ] && timeout 60 "$2" $run --path . --editor --quit > "$work/import.log" 2>&1 || true
timeout 120 "$2" $run --path . $mode test "$out" > "$work/export.log" 2>&1 || true
[ -f "$out" ] || { cat "$work"/*.log; exit 1; }
