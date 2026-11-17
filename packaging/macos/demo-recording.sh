#!/usr/bin/env bash
set -uo pipefail

cd "$(dirname "$0")/../.."

FRAMES="dist/demo-frames"
DATABASE="/tmp/shop-demo.sqlite"
mkdir -p "$FRAMES"
rm -f "$DATABASE"

sqlite3 "$DATABASE" <<'SQL'
CREATE TABLE customers (id integer PRIMARY KEY, name text NOT NULL, city text);
CREATE TABLE orders (id integer PRIMARY KEY, customer_id integer NOT NULL REFERENCES customers(id), status text NOT NULL, total real NOT NULL, placed_at text NOT NULL);
INSERT INTO customers VALUES (1,'Ana Rojas','Santiago'),(2,'Luis Vega','Lima'),(3,'Marta Soto','Madrid'),(4,'Diego Mora','Quito');
INSERT INTO orders VALUES (1,1,'paid',129.90,'2026-03-02 10:15'),(2,2,'shipped',54.00,'2026-03-03 16:40'),(3,1,'pending',18.50,'2026-03-05 09:05'),(4,3,'delivered',349.00,'2026-03-06 12:30'),(5,4,'paid',89.00,'2026-03-08 18:20'),(6,2,'cancelled',27.00,'2026-03-09 08:45');
SQL

brew install cliclick >/dev/null 2>&1 || true

record() {
  local index=0
  while [ ! -f "$FRAMES/.stop" ]; do
    screencapture -x -C -t jpg "$(printf '%s/frame-%05d.jpg' "$FRAMES" "$index")" 2>/dev/null
    index=$((index + 1))
    sleep 0.25
  done
}
record &
RECORDER=$!
screencapture -x -C -v -V 85 dist/demo.mov >/dev/null 2>&1 &
VIDEO=$!

key() {
  osascript -e "tell application \"System Events\" to key code $1 $2" || true
  sleep "${3:-1}"
}
type_text() {
  osascript -e "tell application \"System Events\" to keystroke \"$1\"" || true
  sleep "${2:-1}"
}

sleep 2
hdiutil attach dist/*.dmg >/dev/null
open /Volumes/Cryo
sleep 5

if command -v cliclick >/dev/null 2>&1; then
  cliclick -e 900 dd:370,353 dm:420,335 dm:500,330 dm:600,338 dm:690,353 du:690,353 || true
fi
sleep 12
if [ ! -d /Applications/Cryo.app ]; then
  echo "the drag did not copy the app; copying it directly"
  cp -R /Volumes/Cryo/Cryo.app /Applications/
fi
ls -ld /Applications/Cryo.app
osascript -e 'tell application "Finder" to close every window' || true
sleep 1

open -a /Applications/Cryo.app
sleep 14
osascript -e 'tell application "System Events" to set frontmost of (first process whose name is "cryo") to true' || true
sleep 2

key 36 "" 2.5
key 36 "" 2.5
key 36 "" 3
key 124 "using option down" 0.8
key 124 "using option down" 0.8
key 124 "using option down" 1.5
key 48 "" 1
type_text "$DATABASE" 2
key 36 "" 6
osascript -e 'tell application "System Events" to keystroke "k" using command down' || true
sleep 2
type_text "orders" 2
key 36 "" 6

sleep 2
touch "$FRAMES/.stop"
wait "$RECORDER" 2>/dev/null || true
wait "$VIDEO" 2>/dev/null || true
ls -la dist/demo.mov || echo "no video was recorded"
rm -f "$FRAMES/.stop"
pgrep -lf cryo || echo "cryo is not running"
ls "$FRAMES" | wc -l
ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -i cryo || true
