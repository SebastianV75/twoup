#!/usr/bin/env bash
# Drives the real window on a screen nobody sees: a headless sway, wtype for the keys and grim for
# the pictures. Nothing shows up on the desktop, and it works without one. Linux only.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
TASK="${VERIFY_TASK:-$(basename "$ROOT")}"
E="${HOME}/.cache/agent-scratch/twoup-verify-${TASK}"
W="$E/window"

usage() {
  cat <<'EOT'
Usage: .claude/skills/verify-twoup/window.sh <command>

  open [--size WxH] [--theme dark|light]  Start the window that `verify.sh cli` built (1440x900)
  key KEY...                              Press keys in order: r, Tab, Return, Escape, ctrl+Return
  type TEXT                               Type TEXT
  shot NAME                               Save a picture of the screen as <evidence>/NAME.png
  close                                   Close the window and its screen

TWOUP_DIR is <evidence>/inbox, and TWOUP_GH and TWOUP_T3 are off, unless you set them.
Links the window opens are written to <evidence>/window/opened instead.

Example, asking for changes on the first pull request:
  window.sh open
  window.sh key r
  window.sh type "Make the button lighter"
  window.sh key ctrl+Return
  window.sh shot sent
  window.sh close
EOT
}

die() {
  printf 'status: failed: %s\n' "$1" >&2
  exit 1
}

# alive NAME : the process saved as NAME still runs, and it is ours, not one that reused its number.
alive() {
  local pid
  pid=$(cat "$W/$1.pid" 2>/dev/null) || return 1
  tr '\0' ' ' 2>/dev/null <"/proc/$pid/cmdline" | grep -qF "$E/"
}

stop() {
  local name pid
  for name in app sway; do
    alive "$name" || continue
    pid=$(cat "$W/$name.pid")
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 50); do
      alive "$name" || break
      sleep 0.1
    done
    if alive "$name"; then kill -9 "$pid" 2>/dev/null || true; fi
  done
  rm -f "$W/app.pid" "$W/sway.pid" "$W/session"
}

# Reaches the screen that `open` started, and only that one.
session() {
  { alive app && alive sway; } || die "no window is open (see $W/app.log); run window.sh open"
  WAYLAND_DISPLAY=$(sed -n 1p "$W/session")
  export WAYLAND_DISPLAY
}

cmd_open() {
  local size=1440x900 theme="" tool
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --size) size=${2:-}; [[ "$size" =~ ^[0-9]+x[0-9]+$ ]] || die "--size takes WxH, such as 960x600" ;;
      --theme) theme=${2:-}; [[ "$theme" == dark || "$theme" == light ]] || die "--theme takes dark or light" ;;
      *) die "unknown option '$1'" ;;
    esac
    shift 2
  done
  for tool in sway swaymsg wtype grim; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is not installed"
  done
  [[ -x "$E/bin/twoup" ]] || die "no binary in $E/bin; run scripts/verify.sh cli first"
  ! alive app || die "a window is already open; run window.sh close"
  # A screen whose window crashed goes first.
  stop

  export TWOUP_DIR="${TWOUP_DIR:-$E/inbox}" TWOUP_GH="${TWOUP_GH:-off}" TWOUP_T3="${TWOUP_T3:-off}"
  mkdir -p "$W/bin" "$TWOUP_DIR"
  if [[ -n "$theme" ]]; then
    printf '{"dark":%s}\n' "$([[ "$theme" == dark ]] && echo true || echo false)" >"$TWOUP_DIR/settings.json"
  fi
  # A link must not reach the browser of the person.
  printf '#!/bin/sh\nprintf "%%s\\n" "$@" >>"$(dirname "$0")/../opened"\n' >"$W/bin/xdg-open"
  chmod +x "$W/bin/xdg-open"
  printf 'printf "%%s\\n" "$WAYLAND_DISPLAY" >"$(dirname "$0")/session"\n' >"$W/ready.sh"
  cat >"$W/sway.conf" <<EOT
xwayland disable
output * resolution $size
default_border none
exec sh '$W/ready.sh'
EOT

  # The sockets stay in the usual runtime folder: their paths have a short limit.
  export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
  [[ -d "$XDG_RUNTIME_DIR" && -w "$XDG_RUNTIME_DIR" ]] || die "no runtime folder at $XDG_RUNTIME_DIR"
  # Nothing of the person's session: not their screen, and not their notifications or portals.
  unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE
  export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent

  trap stop EXIT
  WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
    setsid sway --unsupported-gpu -c "$W/sway.conf" >"$W/sway.log" 2>&1 </dev/null &
  echo $! >"$W/sway.pid"
  for _ in $(seq 100); do
    [[ -s "$W/session" ]] && break
    sleep 0.1
  done
  [[ -s "$W/session" ]] || die "sway did not start, see $W/sway.log"

  WAYLAND_DISPLAY=$(cat "$W/session") PATH="$W/bin:$PATH" BROWSER="$W/bin/xdg-open" \
    setsid "$E/bin/twoup" >"$W/app.log" 2>&1 </dev/null &
  echo $! >"$W/app.pid"
  local shown=0
  for _ in $(seq 200); do
    alive app || die "twoup closed, see $W/app.log"
    if SWAYSOCK="$XDG_RUNTIME_DIR/sway-ipc.$(id -u).$(cat "$W/sway.pid").sock" swaymsg -t get_tree 2>/dev/null |
      grep -q '"app_id": *"[^"]*[Tt]woup'; then
      shown=1
      break
    fi
    sleep 0.1
  done
  [[ "$shown" -eq 1 ]] || die "the window did not show up, see $W/app.log"
  # The first frames, before a key can be heard.
  sleep 1
  trap - EXIT
  printf 'status: ok\nwindow: %s, TWOUP_DIR=%s TWOUP_GH=%s TWOUP_T3=%s\n' "$size" "$TWOUP_DIR" "$TWOUP_GH" "$TWOUP_T3"
}

# press KEY : one key, or a chord such as ctrl+Return. The pauses matter: sent all at once, the
# window can miss that a modifier was held.
press() {
  local key=${1##*+} mods="" down=() up=() mod
  [[ "$1" != *+* ]] || mods=${1%+*}
  for mod in ${mods//+/ }; do
    down+=(-M "$mod" -s 300)
    up+=(-m "$mod")
  done
  wtype -s 300 ${down[@]+"${down[@]}"} -P "$key" -s 200 -p "$key" ${up[@]+"${up[@]}"} || die "could not press '$1'"
}

[[ "$TASK" =~ ^[A-Za-z0-9._-]+$ ]] ||
  die "the task name '$TASK' may only have letters, digits, '.', '_' and '-'; set VERIFY_TASK"
cmd="${1:-}"
shift || true
case "$cmd" in
  open) cmd_open "$@" ;;
  key)
    [[ $# -gt 0 ]] || die "key takes at least one key"
    session
    for k in "$@"; do press "$k"; done
    sleep 0.5
    ;;
  type)
    [[ $# -eq 1 ]] || die "type takes one text; quote it"
    session
    printf '%s' "$1" | wtype -s 300 -d 20 -
    sleep 0.5
    ;;
  shot)
    [[ $# -eq 1 && "$1" =~ ^[A-Za-z0-9._-]+$ ]] || die "shot takes a name: letters, digits, '.', '_' and '-'"
    session
    sleep 0.5
    grim "$E/$1.png"
    printf 'picture: %s\n' "$E/$1.png"
    ;;
  close)
    stop
    printf 'status: ok\n'
    ;;
  -h | --help | help | "") usage ;;
  *) die "unknown command '$cmd'; run window.sh --help" ;;
esac
