#!/usr/bin/env bash
# Run each package with a fresh desktop session and synthetic application state.
set -euo pipefail

binary=$(realpath -- "$1")
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
export HOME="$profile" XDG_CONFIG_HOME="$profile/config" XDG_DATA_HOME="$profile/data"
export XDG_CACHE_HOME="$profile/cache" XDG_RUNTIME_DIR="$profile/runtime" SOTTO_DATA_DIR="$profile/sotto"
export SOTTO_MODELS_DIR="$profile/models" SOTTO_LOG_DIR="$profile/logs"
mkdir -m 700 "$XDG_RUNTIME_DIR"
# A nonempty config would otherwise mark onboarding complete on first launch.
mkdir -p "$XDG_CONFIG_HOME/com.sotto.app"
printf '%s\n' '{"telemetry_enabled":false,"onboarding_completed":false,"onboarding_step":0}' \
  > "$XDG_CONFIG_HOME/com.sotto.app/config.json"

xvfb-run -a dbus-run-session -- bash -eu -c '
  "$1" > "$HOME/startup.log" 2>&1 &
  pid=$!
  trap "kill $pid 2>/dev/null || true; wait $pid 2>/dev/null || true" EXIT
  for ((n=0; n<45; n++)); do
    kill -0 "$pid" 2>/dev/null || break
    if xdotool search --onlyvisible --name "^Sotto$" >/dev/null; then
      sleep 2
      if kill -0 "$pid" 2>/dev/null; then exit 0; fi
      break
    fi
    sleep 1
  done
  cat "$HOME/startup.log" >&2
  exit 1
' _ "$binary"
