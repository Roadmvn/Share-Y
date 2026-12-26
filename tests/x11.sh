#!/usr/bin/env bash
# Never send a key to a user's X server. Start a new server even inside X11.
set -euo pipefail
if [[ $# -eq 1 ]]; then
    exec xvfb-run -a -s "-screen 0 800x600x24 -nolisten tcp" bash "$0" "$1" --inside
fi
[[ $# -eq 2 && $2 == --inside && $DISPLAY =~ ^:[1-9][0-9]*$ ]]
[[ $XAUTHORITY == */xvfb-run.*/Xauthority ]]
read -r server < "/tmp/.X${DISPLAY#:}-lock"
[[ $(cat "/proc/$server/comm") == Xvfb ]]
grep -Fxq "$XAUTHORITY" < <(tr '\0' '\n' < "/proc/$server/cmdline")

unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_SESSION_TYPE=x11 DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
export XDG_RUNTIME_DIR="$XAUTHORITY.runtime" XDG_CONFIG_HOME="$XAUTHORITY.config"
mkdir -m 700 "$XDG_RUNTIME_DIR"
export SLINT_SCALE_FACTOR=1

window() {
    timeout 6 xdotool search --sync --onlyvisible --name '^ShareY$' | head -n 1
}
dimensions() {
    # Read just the width and height fields from the PNG returned to another process.
    xclip -selection clipboard -o -t image/png | od -An -v -tx1 | awk 'NR==2{print $1$2$3$4 $5$6$7$8}'
}
check_size() {
    for _ in {1..50}; do
        if [[ $(dimensions 2>/dev/null) == "$1" ]]; then return 0; fi
        sleep 0.1
    done
    echo "Expected PNG dimensions $1, got $(dimensions)" >&2
    exit 1
}

start_sharey() {
    "$1" &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true' EXIT
    id=$(window)
    xdotool windowfocus "$id"
    sleep 0.4
}
quit_sharey() {
    xdotool windowfocus "$(window)"
    xdotool key shift+Escape
    timeout 5 tail --pid="$pid" -f /dev/null
    wait "$pid"
    trap - EXIT
}

start_sharey "$1"
config="$XDG_CONFIG_HOME/ShareY/shortcuts.txt"
xdotool mousemove --window "$id" 352 274 click 1
xdotool key ctrl+alt+p
sleep 0.2
[[ ! -e "$config" ]] # Already assigned to the other action
xdotool key Escape
xdotool mousemove --window "$id" 352 274 click 1
xdotool key ctrl+shift+k
sleep 0.25
grep -q '^zone=.*KeyK$' "$config"
xdotool key ctrl+alt+p
check_size 0000032000000258 # 800 x 600
xdotool key ctrl+shift+k
sleep 0.5
xdotool mousemove 160 140 mousedown 1 mousemove 10 20 mouseup 1
check_size 0000009700000079 # 151 x 121, including both endpoints
[[ $(xclip -selection clipboard -o -t x-kde-passwordManagerHint) == secret ]]
xdotool key ctrl+shift+k
sleep 0.4
xdotool key Escape
sleep 0.2
check_size 0000009700000079
timeout 5 "$1"
id=$(window)
xdotool windowfocus "$id"
xdotool mousemove --window "$id" 352 341 click 1
# Xvfb keycode 74 is physical F8. Some xdotool versions add Alt to the F8 keysym.
xdotool key 74
sleep 0.25
grep -q '^screen=F8$' "$config"
quit_sharey

start_sharey "$1"
xdotool key ctrl+shift+k
sleep 0.5
xdotool mousemove 10 20 mousedown 1 mousemove 160 140 mouseup 1
check_size 0000009700000079
xdotool key ctrl+alt+p # The previous full-screen binding must be inactive.
sleep 0.4
check_size 0000009700000079
xdotool key 74
check_size 0000032000000258
timeout 5 "$1"
quit_sharey
echo 'Shortcut conflict, edit, fullscreen, both drags, paste, cancellation and restart passed on Xvfb.'
