#!/usr/bin/env bash
# Run only under a private Xvfb server. The test binary never sees a live
# desktop profile, physical microphone, or the user's PulseAudio server.
set -euo pipefail

binary=$(realpath -- "${1:?expected a compiled library test binary}")
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
export HOME="$profile" XDG_RUNTIME_DIR="$profile/runtime" XDG_CONFIG_HOME="$profile/config"
export XDG_DATA_HOME="$profile/data" XDG_CACHE_HOME="$profile/cache"
export PULSE_SERVER="unix:$profile/pulse" XDG_SESSION_TYPE=x11
unset WAYLAND_DISPLAY WAYLAND_SOCKET PIPEWIRE_REMOTE ALSA_CONFIG_PATH
if [[ -d /dev/snd ]]; then echo "Use a container without physical sound devices" >&2; exit 1; fi
mkdir -m 700 "$XDG_RUNTIME_DIR"
printf 'pcm.!default { type pulse }\n' > "$HOME/.asoundrc"

cat > "$HOME/editor.py" <<'PY'
import gi
from pathlib import Path
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
w = Gtk.Window(title="SottoPasteTest")
entry = Gtk.Entry()
entry.connect("changed", lambda e: (Path.home() / "result").write_text(e.get_text()))
entry.connect("activate", lambda e: (Path.home() / "submitted").write_text(e.get_text()))
w.add(entry)
w.show_all()
entry.grab_focus()
Gtk.main()
PY

xvfb-run -a dbus-run-session -- bash -eu -s -- "$binary" <<'SH'
  pulseaudio -n --daemonize=no --use-pid-file=no --exit-idle-time=-1 \
    -L "module-native-protocol-unix socket=$HOME/pulse" \
    -L "module-null-sink sink_name=synthetic rate=48000" >"$HOME/pulse.log" 2>&1 &
  server=$!
  trap "kill $server 2>/dev/null || true" EXIT
  for n in {1..50}; do
    if pactl set-default-source synthetic.monitor 2>/dev/null; then break; fi
    sleep .1
  done
  pactl set-default-source synthetic.monitor
  # The null sink suspends when there is no writer.
  pacat --latency-msec=20 --playback --rate=48000 --channels=2 < /dev/zero &
  writer=$!
  trap "kill $writer $server 2>/dev/null || true" EXIT
  sleep 2
  "$1" native_microphone_repeated_sessions_preserve_duration --ignored --nocapture

  python3 "$HOME/editor.py" &
  editor=$!
  trap "kill $editor $writer $server 2>/dev/null || true" EXIT
  timeout 10 xdotool search --sync --onlyvisible --name "^SottoPasteTest$" windowfocus --sync
  printf "Sotto тест" | xclip -selection clipboard
  printf "another selection" >"$HOME/replacement"
  xdotool keydown Control_L
  (cd "$HOME" && "$1" native_x11_changed_selection --ignored --nocapture)
  sleep .5
  test ! -f "$HOME/result"
  test ! -f "$HOME/submitted"
  test "$(xclip -selection clipboard -o)" = "another selection"
  printf "Sotto тест" | xclip -selection clipboard
  "$1" native_x11_modifier_pressed_during_read --ignored --nocapture
  test ! -f "$HOME/result"
  test ! -f "$HOME/submitted"
  setxkbmap -layout de
  "$1" native_x11_physical_modifiers --ignored
  unset SOTTO_TEST_ENTER
  printf "foreign selection" | xclip -selection primary
  for layout in us ru us; do
    if [[ "$layout" == ru ]]; then export SOTTO_TEST_NO_V=1; else unset SOTTO_TEST_NO_V; fi
    setxkbmap -layout "$layout"
    "$1" native_x11_paste --ignored
    sleep .5
    if [[ "$layout" == ru || -z "${SOTTO_TEST_ENTER:-}" ]]; then
      test ! -f "$HOME/submitted"
      export SOTTO_TEST_ENTER=1
    fi
  done
  test "$(cat "$HOME/submitted")" = "Sotto тестSotto тест"
  test "$(cat "$HOME/result")" = "Sotto тестSotto тест"
  printf synthetic | xclip -quiet -selection clipboard 2>/dev/null &
  owner=$!
  for _ in {1..20}; do
    if [[ "$(xclip -selection clipboard -o)" == synthetic ]]; then break; fi
    sleep .05
  done
  test "$(xclip -selection clipboard -o)" = synthetic
  kill -STOP "$owner"
  trap 'kill -CONT "$owner"; kill "$owner" "$editor" "$writer" "$server" 2>/dev/null || true' EXIT
  "$1" native_x11_stalled_read --ignored
SH
