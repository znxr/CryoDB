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

cat > "$OUT/ui.swift" <<'SWIFT'
import AppKit
import Vision

let args = CommandLine.arguments
let screen = CGDisplayBounds(CGMainDisplayID())

func post(_ event: CGEvent?) {
    event?.post(tap: .cghidEventTap)
    usleep(100_000)
}

if args[1] == "scroll" {
    let point = CGPoint(x: Double(args[2])!, y: Double(args[3])!)
    post(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left))
    for _ in 0..<Int(args[4])! {
        post(CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: -5, wheel2: 0, wheel3: 0))
    }
    exit(0)
}

if args[1] == "drag" {
    var point = CGPoint(x: Double(args[2])!, y: Double(args[3])!)
    post(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left))
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left))
    for _ in 0..<10 {
        point.x += 4
        point.y += 4
        post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDragged, mouseCursorPosition: point, mouseButton: .left))
    }
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left))
    exit(0)
}

let capture = Process()
capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
capture.arguments = ["-x", NSTemporaryDirectory() + "ui.png"]
try capture.run()
capture.waitUntilExit()
let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: NSTemporaryDirectory() + "ui.png") as CFURL, nil)!
let image = CGImageSourceCreateImageAtIndex(source, 0, nil)!
let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
try VNImageRequestHandler(cgImage: image).perform([request])
for observation in request.results ?? [] {
    guard observation.topCandidates(1).first?.string == args[2] else { continue }
    let box = observation.boundingBox
    let point = CGPoint(x: box.midX * screen.width, y: (1 - box.midY) * screen.height)
    post(CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left))
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left))
    post(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left))
    print("clicked \(args[2]) at \(Int(point.x)),\(Int(point.y))")
    exit(0)
}
print("not found: \(args[2])")
exit(1)
SWIFT
swiftc -O "$OUT/ui.swift" -o "$OUT/ui" || true

events "set frontmost of $app to true"
press 36
sleep 5
shot 1-title-bar
for offset in 10 36; do
  before=$(events "get position of window 1 of $app")
  "$OUT/ui" drag $((${before%%,*} + 250)) $((${before##*, } + offset)) || true
  sleep 1
  echo "title bar drag at $offset: $before moved to $(events "get position of window 1 of $app")"
done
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
"$OUT/ui" scroll 800 500 10 || true
sleep 1
"$OUT/ui" tap "Install the cryo command" || true
sleep 4
shot 10-command-installed
ls -ld /usr/local/bin /usr/local/bin/cryo "$HOME/.local/bin/cryo" 2>&1 || true
for cryo in /usr/local/bin/cryo "$HOME/.local/bin/cryo"; do
  if [ -e "$cryo" ]; then "$cryo" --version; fi
done
kill -0 "$APP_PID"
kill "$APP_PID"
wait "$APP_PID" 2>/dev/null || true
picture=$(find "/System/Library/Desktop Pictures" -maxdepth 1 \( -name '*.heic' -o -name '*.jpg' -o -name '*.png' \) | head -1)
echo "wallpaper $picture"
events "tell every desktop to set picture to \"$picture\"" || true
sleep 3
shot 10b-wallpaper
printf '{"version": 1, "appearance": {"glass": true}}\n' > "$CRYO_CONFIG_DIR/settings.json"
"$MACOS/cryo" --connection=1 >> "$OUT/cryo.log" 2>&1 &
APP_PID=$!
sleep 20
app="(first application process whose unix id is $APP_PID)"
events "set frontmost of $app to true"
press 36
sleep 5
shot 11-glass
kill -0 "$APP_PID"
