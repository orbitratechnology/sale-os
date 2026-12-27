#!/usr/bin/env bash
# Opens the till's real window on a virtual screen, in an empty home folder, and checks that it
# shows its first page and keeps running. Linux only; what the pages do is covered by the
# headless tests of `pos-app`.
#
#   cargo build -p pos-app && scripts/window-smoke.sh [screenshot.png]
#
# Needs: xvfb, dbus-x11, xdotool, imagemagick.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SHOT="${1:-$ROOT/target/window.png}"
HOME_DIR="$(mktemp -d)"
trap 'rm -rf "$HOME_DIR"' EXIT
export HOME="$HOME_DIR" XDG_DATA_HOME="$HOME_DIR/data" XDG_CONFIG_HOME="$HOME_DIR/config" XDG_RUNTIME_DIR="$HOME_DIR/run"
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
# Drawn without a graphics card.
export GSK_RENDERER=cairo GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
export APP="$ROOT/target/debug/sale-os" SHOT

xvfb-run -a -s "-screen 0 1366x768x24" dbus-run-session -- bash -euo pipefail -c '
  "$APP" & app=$!
  trap "kill $app 2>/dev/null || true" EXIT
  for _ in $(seq 60); do
    window="$(xdotool search --onlyvisible --name "Sale OS" 2>/dev/null | tail -1 || true)"
    [ -n "$window" ] && break
    kill -0 $app || { echo "the till closed by itself"; exit 1; }
    sleep 0.5
  done
  [ -n "$window" ] || { echo "no window after 30 seconds"; exit 1; }
  sleep 4
  kill -0 $app || { echo "the till closed by itself"; exit 1; }
  import -window root "$SHOT"
  # Closing keeps a backup, and has to end before the message bus of this session does.
  kill $app
  for _ in $(seq 60); do kill -0 $app 2>/dev/null || exit 0; sleep 0.5; done
  echo "the till did not close within 30 seconds"; exit 1
'
# A page with text and buttons has many colours; an empty window has one or two.
colours="$(identify -format %k "$SHOT")"
[ "$colours" -gt 20 ] || { echo "the window is empty ($colours colours)"; exit 1; }
echo "the till opened its window ($colours colours): $SHOT"
