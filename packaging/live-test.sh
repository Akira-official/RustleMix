#!/bin/bash
# For the build server: starts a private PipeWire, sends sound through
# RustleMix's devices, then opens, drives, closes and crashes the real app.
set -euo pipefail
export XDG_RUNTIME_DIR=$(mktemp -d) XDG_SESSION_TYPE=x11
export RUSTLEMIX_HOME=$XDG_RUNTIME_DIR/settings
chmod 700 "$XDG_RUNTIME_DIR"
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
openbox 2>/dev/null & pipewire & sleep 1
wireplumber & sleep 1
pipewire-pulse & sleep 3
pactl load-module module-null-sink sink_name=speakers sink_properties=device.description=Speakers > /dev/null
pactl set-default-sink speakers
mkdir -p target/live

ours() { pactl list short modules | grep -c rustlemix || true; }
# Waits up to 15 seconds for a command to succeed.
until_true() { for _ in $(seq 75); do "$@" && return; sleep 0.2; done; echo "FAILED: $*"; exit 1; }
devices() { [ "$(ours)" = "$1" ]; }
muted() { [ "$(pactl get-source-mute @DEFAULT_SOURCE@)" = "Mute: $1" ]; }
gone() { ! kill -0 "$1" 2>/dev/null; }

cargo test --locked made_devices_carry_sound -- --ignored --nocapture
until_true devices 0

echo "== open"
target/debug/rustlemix & app=$!
until_true devices 4
until_true xdotool search --name '^RustleMix$' > /dev/null
pactl list short sinks; pactl list short sources
pactl set-default-source rustlemix
sleep 3
import -window root target/live/app.png

echo "== hotkey"
muted no
xdotool key ctrl+alt+m; until_true muted yes
sleep 1
xdotool key ctrl+alt+m; until_true muted no

echo "== close"
wmctrl -c RustleMix
until_true gone $app
until_true devices 0

echo "== crash"
target/debug/rustlemix & app=$!
until_true devices 4
kill -9 $app
until_true devices 0
echo "== all good"
