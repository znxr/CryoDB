#!/usr/bin/env bash
set -euo pipefail

MACOS="${1:?path to Cryo.app/Contents/MacOS}"
OUT="${RUNNER_TEMP:-/tmp}/cryo-screenshots"
APP_PID=""
rm -rf "$OUT"
mkdir -p "$OUT/config"
export CRYO_CONFIG_DIR="$OUT/config"

sqlite3 "$OUT/shop.db" "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT, email TEXT);
CREATE TABLE orders(id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users(id), total INTEGER);
CREATE TABLE user_addresses(id INTEGER PRIMARY KEY, user_id INTEGER, city TEXT);
CREATE TABLE products(id INTEGER PRIMARY KEY, name TEXT);"
"$MACOS/cryo-cli" connections add Shop --file "$OUT/shop.db"

trap '[ -z "$APP_PID" ] || kill "$APP_PID" 2>/dev/null || true' EXIT
"$MACOS/cryo" --connection=1 > "$OUT/cryo.log" 2>&1 &
APP_PID=$!
sleep 20

events() {
  perl -e 'alarm 30; exec @ARGV' osascript -e "tell application \"System Events\" to $1"
  sleep 1.5
}
app="(first application process whose unix id is $APP_PID)"
using() { [ -z "${1:-}" ] || printf ' using {%s}' "$1"; }
press() { events "key code $1$(using "${2:-}")"; }
keys() { events "keystroke \"$1\"$(using "${2:-}")"; }
shot() { screencapture -x "$OUT/$1.png"; echo "saved $1"; }

events "set frontmost of $app to true"
press 36
sleep 5
shot 1-title-bar
keys e "command down, shift down"
keys user
sleep 2
shot 2-filter-expanded
press 125
press 125
press 123
shot 3-filter-collapsed
keys t "command down"
sleep 2
keys "SELECT name, email FROM users"
press 123 "option down, shift down"
shot 4-option-shift-left
press 124
press 123 "command down, shift down"
shot 5-command-shift-left
press 124
press 51 "option down"
shot 6-option-delete
keys a "control down"
keys "-- "
shot 7-control-a
events "click menu bar item 2 of menu bar 1 of $app"
shot 8-cryo-menu
events "click menu item 2 of menu 1 of menu bar item 2 of menu bar 1 of $app"
sleep 6
shot 9-check-for-updates
kill -0 "$APP_PID"
