#!/usr/bin/env bash
# Runs a copy of a real game together with probe.py, away from the user's own
# session: no real home folder, no network, no sound and no visible window.
#
#   game.sh SCRATCH_FOLDER MINUTES COMMAND...
#
# Set VIRTUAL=1 for games that need a display. Never point it at an installed
# game, only at a copy.
set -euo pipefail
scratch=$(realpath "$1")
minutes=$2
shift 2
here=$(dirname "$(realpath "$0")")
mkdir -p "$scratch"/home/{config,cache,data,run}
chmod 700 "$scratch/home/run"
export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/home/config" XDG_CACHE_HOME="$scratch/home/cache"
export XDG_DATA_HOME="$scratch/home/data" XDG_RUNTIME_DIR="$scratch/home/run"
# A sound card that plays nothing.
printf '%s\n' 'pcm.!default { type null }' 'ctl.!default { type hw card 0 }' > "$scratch/silent.conf"
export SDL_AUDIODRIVER=dummy PULSE_SERVER=none ALSA_CONFIG_PATH="$scratch/silent.conf" WINEDEBUG=${WINEDEBUG:--all}
export UNIVERSALCHEATS_SESSION=/0123456789abcdef0123456789abcdef0123456789abcdef
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS PIPEWIRE_REMOTE SteamAppId SteamGameId
[[ -z ${VIRTUAL:-} ]] || set -- dbus-run-session kwin_wayland --virtual --xwayland --width 1280 --height 720 --exit-with-session "$(printf '%q ' "$@")"
export here minutes scratch
# The namespace ends with this script, and takes every process with it.
exec unshare --user --map-root-user --net --pid --fork --kill-child --mount-proc bash -euc '
    ip link set lo up
    mount -t tmpfs tmpfs /tmp # Also hides the sockets of the real desktop
    mkdir -m 1777 /tmp/.X11-unix
    "$@" > "$scratch/game.log" 2>&1 &
    python3 "$here/${PROBE:-probe.py}" "$minutes" &
    wait -n -p first || { echo "ended with $?"; exit 1; }
' _ "$@"
