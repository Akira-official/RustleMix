#!/bin/sh
# Installs RustleMix for this user only. Run with --remove to take it out again.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
program=$HOME/.local/bin/rustlemix
entry=$data/applications/rustlemix.desktop
icon=$data/icons/hicolor/256x256/apps/rustlemix.png

if [ "${1:-}" = "--remove" ]; then
    rm -f "$program" "$entry" "$icon" "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/rustlemix.desktop"
    echo "RustleMix is removed. Your settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/rustlemix."
    exit
fi

mkdir -p "$(dirname "$program")" "$(dirname "$entry")" "$(dirname "$icon")"
# Copy beside it, then swap, so this also works while RustleMix is open.
cp "$here/rustlemix" "$program.new"
chmod 755 "$program.new"
mv "$program.new" "$program"
cp "$here/rustlemix.png" "$icon"
# Quoted, because a home folder can have spaces in its name.
sed "s|^Exec=.*|Exec=\"$program\"|" "$here/rustlemix.desktop" > "$entry"
command -v pactl >/dev/null || echo "RustleMix also needs pactl. Install the package pulseaudio-utils."
if command -v ldconfig >/dev/null && ! ldconfig -p | grep -q libxkbcommon-x11; then
    echo "On X11, RustleMix also needs libxkbcommon-x11 (on Ubuntu: libxkbcommon-x11-0)."
fi
command -v ffmpeg >/dev/null || echo "To record clips, install ffmpeg."
echo "RustleMix is installed. Open it from your app menu, or run $program"
