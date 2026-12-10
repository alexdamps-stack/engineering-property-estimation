#!/usr/bin/env bash
set -euo pipefail

if [[ ${1:-} == --desktop ]]; then
    shift
    dbus-update-activation-environment DISPLAY XAUTHORITY XDG_CURRENT_DESKTOP XDG_CONFIG_HOME
    openbox >"$2/openbox.log" 2>&1 &
    exec /usr/bin/python3 /smoke-ui.py "$@"
fi

archive=$1
report=$2
mkdir -p "$report"
if command -v cargo || command -v thermo-desktop; then
    echo "The runtime image contains a development toolchain or the simulator." >&2
    exit 1
fi

export HOME
HOME=$(mktemp -d)
export XDG_RUNTIME_DIR="$HOME/runtime"
export XDG_CONFIG_HOME="$HOME/.config"
export XDG_CURRENT_DESKTOP=GNOME
export LIBGL_ALWAYS_SOFTWARE=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal" "$HOME/app"
printf '[preferred]\ndefault=gtk\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
tar -xzf "$archive" -C "$HOME/app" --strip-components=1
test -s "$HOME/app/quick-start.md"
for file in Inter-Regular.ttf Inter-SemiBold.ttf Inter-OFL.txt \
    JetBrainsMono-Regular.ttf JetBrainsMono-SemiBold.ttf JetBrainsMono-Italic.ttf JetBrainsMono-OFL.txt; do
    test -s "$HOME/app/notices/$file"
done
launcher="$HOME/app/block-flow"

"$launcher" --self-test "$report"
"$launcher" --performance-check "$report/performance.txt"
cat "$report/performance.txt"
xvfb-run -a -s '-screen 0 1440x1000x24' dbus-run-session -- \
    bash /smoke-block-flow.sh --desktop "$launcher" "$report"
