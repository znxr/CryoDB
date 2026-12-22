#!/usr/bin/env bash
set -euo pipefail

APP="${1:?path to the cryo binary}"
OUT="${RUNNER_TEMP:-/tmp}/cryo-system-theme"
CONFIG="$OUT/config"
APP_PID=""
rm -rf "$OUT"
mkdir -p "$CONFIG"
printf '{"version": 1, "appearance": {"theme": "System"}}\n' > "$CONFIG/settings.json"

dark() {
  perl -e 'alarm 30; exec @ARGV' osascript \
    -e "tell application \"System Events\" to tell appearance preferences to set dark mode to $1"
}

shade() {
  screencapture -x "$OUT/$1.png"
  sips -c 400 400 "$OUT/$1.png" --out "$OUT/$1-center.png" >/dev/null
  sips -s format bmp -z 16 16 "$OUT/$1-center.png" --out "$OUT/$1.bmp" >/dev/null
  python3 "$(dirname "$0")/shade.py" "$OUT/$1.bmp"
}

expect() {
  local value
  value=$(shade "$1")
  echo "$1: $value"
  if [ "$2" = light ]; then
    [ "$value" -gt 150 ] || { echo "::error::Cryo did not turn light with the system ($value)"; exit 1; }
  else
    [ "$value" -lt 90 ] || { echo "::error::Cryo did not turn dark with the system ($value)"; exit 1; }
  fi
}

trap '[ -z "$APP_PID" ] || kill "$APP_PID" 2>/dev/null || true; dark false || true' EXIT

dark false
CRYO_CONFIG_DIR="$CONFIG" "$APP" &
APP_PID=$!
sleep 20
expect start-light light
dark true
sleep 5
expect now-dark dark
dark false
sleep 5
expect light-again light
kill -0 "$APP_PID"
kill "$APP_PID"
APP_PID=""
dark true
CRYO_CONFIG_DIR="$CONFIG" "$APP" &
APP_PID=$!
sleep 20
expect start-dark dark
