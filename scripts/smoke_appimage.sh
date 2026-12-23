#!/usr/bin/env bash
# Starts an AppImage on a virtual display, clicks in its window and checks that the web process
# survives. The first click starts the audio player (see app/ui/src/sound.ts), and WebKitGTK aborts
# the whole web process when its GStreamer plugins are missing.
# Needs xvfb, xdotool and dbus. Usage: scripts/smoke_appimage.sh <file.AppImage>
set -euo pipefail

if [ "${SMOKE_INNER:-}" != 1 ]; then
  [ $# -eq 1 ] || { echo "usage: $0 <file.AppImage>" >&2; exit 2; }
  image="$(realpath "$1")"
  chmod +x "$image"
  export SMOKE_INNER=1
  exec xvfb-run -a -s "-screen 0 1440x900x24" dbus-run-session -- "$0" "$image"
fi

work="$(mktemp -d)"
log="$work/app.log"
export HOME="$work/home" XDG_RUNTIME_DIR="$work/run"
unset XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

fail() {
  echo "FAIL: $1" >&2
  echo "--- app log" >&2
  cat "$log" >&2
  exit 1
}

# No FUSE on CI runners.
APPIMAGE_EXTRACT_AND_RUN=1 setsid "$1" >"$log" 2>&1 &
app=$!
trap 'kill -- "-$app" 2>/dev/null || true' EXIT

web=""
window=""
for _ in $(seq 60); do
  kill -0 "$app" 2>/dev/null || fail "the app exited before its window opened"
  web="$(pgrep -g "$app" -f WebKitWebProcess | head -n1 || true)"
  window="$(xdotool search --onlyvisible --name '^Sandchart$' 2>/dev/null | head -n1 || true)"
  [ -n "$web" ] && [ -n "$window" ] && break
  sleep 1
done
[ -n "$web" ] && [ -n "$window" ] || fail "no window or web process after 60 s"

# Let the page load, so the click reaches its listener.
sleep 10
kill -0 "$web" 2>/dev/null || fail "the web process died before the click"
xdotool mousemove --window "$window" 700 450 click 1
sleep 10

kill -0 "$web" 2>/dev/null || fail "the web process died after the click"
if grep -q 'GStreamer element .* not found' "$log"; then fail "a GStreamer element is missing"; fi
echo "OK: the web process survived the click"
