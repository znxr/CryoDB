#!/usr/bin/env bash
set -uo pipefail

cd "$(dirname "$0")/../.."

OUT="${OUT:-dist/rehearsal}"
RELEASE="${RELEASE:-target/release/cryo-release}"
CRYO_TAR="${CRYO_TAR:?path to the Cryo.app tar.gz}"
BRIDGE_TAR="${BRIDGE_TAR:?path to the CryoDB 0.6.0 bridge tar.gz}"
LEGACY="${LEGACY:?folder with 0.4.0/ and 0.5.0/ CryoDB tarballs}"
WORK="$HOME/cryo-rehearsal"
WWW="$WORK/www"
PORT=18732
BASE="http://127.0.0.1:$PORT"
SUPPORT="$HOME/Library/Application Support/Cryo"
RESULTS="$OUT/results.txt"
STEP=0

rm -rf "$WORK" "$OUT"
mkdir -p "$OUT/shots" "$OUT/frames" "$WWW"
: > "$RESULTS"

note() { echo "== $*" | tee -a "$RESULTS"; }
pass() { echo "PASS $*" | tee -a "$RESULTS"; }
fail() { echo "FAIL $*" | tee -a "$RESULTS"; }
check() {
  local name="$1"
  shift
  if "$@" >/dev/null 2>&1; then pass "$name"; else fail "$name"; fi
}
shot() {
  STEP=$((STEP + 1))
  screencapture -x "$(printf '%s/shots/%02d-%s.png' "$OUT" "$STEP" "$1")" 2>/dev/null || true
}
wait_until() {
  local end=$((SECONDS + $1))
  shift
  while [ "$SECONDS" -lt "$end" ]; do
    "$@" >/dev/null 2>&1 && return 0
    sleep 1
  done
  return 1
}
version_of() { defaults read "$1/Contents/Info.plist" CFBundleShortVersionString 2>/dev/null; }
is_version() { [ "$(version_of "$1")" = "$2" ]; }
bounds() {
  osascript -e "tell application \"System Events\" to tell (first process whose bundle identifier is \"$1\") to get {position, size} of window 1" 2>/dev/null | tr -d ' '
}
has_window() { [ -n "$(bounds "$1")" ]; }
click_window() {
  local id="$1" anchor="$2" dx="$3" dy="$4" x y w h px py
  IFS=, read -r x y w h <<<"$(bounds "$id")"
  [ -n "${h:-}" ] || return 1
  case "$anchor" in
    topright) px=$((x + w - dx)); py=$((y + dy)) ;;
    topleft) px=$((x + dx)); py=$((y + dy)) ;;
    center) px=$((x + w / 2 + dx)); py=$((y + h / 2 + dy)) ;;
  esac
  cliclick "m:$px,$py" "w:300" "c:$px,$py"
}
new_cryo_pid() { pgrep -x cryo | grep -vx "$1"; }
no_quarantine() { ! xattr -p com.apple.quarantine "$1"; }
no_leftovers() { ! ls -A "$1" | grep -q '^\.cryo-update-'; }
backup_without_passwords() {
  local file
  file="$(ls "$SUPPORT"/cryodb-backup/*/favorites.toml 2>/dev/null | head -1)"
  [ -n "$file" ] && grep -q "Shop SQLite" "$file" && ! grep -q "rehearsal-secret" "$file"
}
imported_connections() {
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); c=d.get("connections", d) if isinstance(d, dict) else d; sys.exit(0 if len(c) >= 2 else 1)' "$SUPPORT/connections.json"
}

record() {
  local index=0
  while [ ! -f "$OUT/frames/.stop" ]; do
    screencapture -x -t jpg "$(printf '%s/frames/%05d.jpg' "$OUT" "$index")" 2>/dev/null
    index=$((index + 1))
    sleep 1
  done
}

quit_all() {
  osascript -e 'tell application "CryoDB" to quit' >/dev/null 2>&1
  osascript -e 'tell application "Cryo" to quit' >/dev/null 2>&1
  sleep 2
  pkill -x cryodb >/dev/null 2>&1
  pkill -x cryo >/dev/null 2>&1
  sleep 1
}

seed() {
  rm -rf "$HOME/.config/cryodb" "$SUPPORT"
  mkdir -p "$HOME/.config/cryodb"
  local db="$HOME/.config/cryodb/shop.sqlite"
  sqlite3 "$db" "CREATE TABLE orders (id integer PRIMARY KEY, status text NOT NULL); INSERT INTO orders (status) VALUES ('paid'), ('paid'), ('shipped'), ('pending');"
  local entry
  {
    printf 'schema_version = 1\ndefault_connection = "Shop SQLite"\n\n'
    for entry in profiles favorites; do
      printf '[[%s]]\nname = "Shop SQLite"\ndriver = "sqlite"\nsqlite_path = "%s"\nhost = ""\nport = ""\ndatabase = ""\nusername = ""\npassword = ""\ntls_mode = "Prefer"\ntls_ca_cert_path = ""\ntls_client_cert_path = ""\ntls_client_key_path = ""\ntags = ["local"]\n\n' "$entry" "$db"
      printf '[[%s]]\nname = "Warehouse"\ndriver = "postgresql"\nsqlite_path = ""\nhost = "127.0.0.1"\nport = "5432"\ndatabase = "analytics"\nusername = "etl"\npassword = "rehearsal-secret"\ntls_mode = "Prefer"\ntls_ca_cert_path = ""\ntls_client_cert_path = ""\ntls_client_key_path = ""\ntags = []\n\n' "$entry"
    done
  } > "$HOME/.config/cryodb/favorites.toml"
  printf 'appearance_revision = 3\nlanguage = "English"\nonboarding_completed = true\n' > "$HOME/.config/cryodb/settings.toml"
}

move_to_cryo() {
  local legacy="$1"
  note "CryoDB $legacy"
  quit_all
  rm -rf /Applications/CryoDB.app /Applications/Cryo.app "$HOME/Applications/Cryo.app"
  cp "$WWW/cryo-1.0.0.json" "$WWW/cryo.json"
  seed
  tar -xzf "$LEGACY/$legacy/cryodb-macos-arm64.tar.gz" -C /Applications
  check "$legacy: real CryoDB $legacy is installed" is_version /Applications/CryoDB.app "$legacy"
  check "$legacy: its signature is valid" codesign --verify --deep /Applications/CryoDB.app
  open /Applications/CryoDB.app
  check "$legacy: CryoDB opened" wait_until 90 has_window dev.znxr.cryodb
  sleep 12
  shot "$legacy-offers-the-bridge"
  local attempt
  for attempt in 1 2 3; do
    click_window dev.znxr.cryodb topright 110 40
    wait_until 90 is_version /Applications/CryoDB.app 0.6.0 && break
    shot "$legacy-update-attempt-$attempt"
  done
  check "$legacy: CryoDB replaced itself with the 0.6.0 bridge" is_version /Applications/CryoDB.app 0.6.0
  check "$legacy: the bridge reopened" wait_until 90 has_window dev.znxr.cryodb
  sleep 12
  shot "$legacy-bridge-offers-cryo"
  for attempt in 1 2 3; do
    click_window dev.znxr.cryodb topright 110 40
    wait_until 120 test -x /Applications/Cryo.app/Contents/MacOS/cryo && break
    shot "$legacy-install-attempt-$attempt"
  done
  check "$legacy: the bridge installed Cryo.app next to CryoDB" test -x /Applications/Cryo.app/Contents/MacOS/cryo
  check "$legacy: CryoDB is still installed" is_version /Applications/CryoDB.app 0.6.0
  check "$legacy: bridge.json records both apps" grep -q Cryo.app "$HOME/.config/cryodb/bridge.json"
  check "$legacy: Cryo.app signature is valid" codesign --verify --deep /Applications/Cryo.app
  check "$legacy: Cryo.app carries no quarantine flag" no_quarantine /Applications/Cryo.app
  check "$legacy: Cryo opened" wait_until 90 has_window dev.cryo.Cryo
  sleep 10
  shot "$legacy-cryo-first-run"
}

import_and_update() {
  note "Cryo import and self-update"
  click_window dev.cryo.Cryo center 302 130
  sleep 3
  click_window dev.cryo.Cryo center 302 191
  sleep 3
  shot "onboarding-get-started"
  click_window dev.cryo.Cryo center -40 37
  sleep 8
  shot "imported"
  check "Cryo imported the CryoDB connections" imported_connections
  check "the CryoDB backup keeps the data without passwords" backup_without_passwords
  click_window dev.cryo.Cryo center 313 108
  sleep 3
  cp "$WWW/cryo-1.0.1.json" "$WWW/cryo.json"
  click_window dev.cryo.Cryo topright 22 19
  sleep 4
  click_window dev.cryo.Cryo topleft 68 373
  sleep 4
  click_window dev.cryo.Cryo topleft 340 535
  sleep 8
  shot "update-available"
  local before
  before="$(pgrep -x cryo | head -1)"
  click_window dev.cryo.Cryo topleft 340 535
  check "Cryo restarted into the update" wait_until 180 new_cryo_pid "$before"
  sleep 10
  check "Cryo.app is complete after the update" test -x /Applications/Cryo.app/Contents/MacOS/cryo
  check "Cryo.app signature is valid after the update" codesign --verify --deep /Applications/Cryo.app
  check "no update leftovers in /Applications" no_leftovers /Applications
  shot "updated"
}

swap_test() {
  note "Cryo.app swap with rollback"
  quit_all
  local e2e="$HOME/cryo-e2e"
  rm -rf "$e2e"
  mkdir -p "$e2e/apps" "$e2e/new" "$e2e/broken" "$e2e/served"
  tar -xzf "$CRYO_TAR" -C "$e2e/apps"
  printf 'old\n' > "$e2e/apps/Cryo.app/Contents/Resources/stamp"
  tar -xzf "$CRYO_TAR" -C "$e2e/new"
  printf 'new\n' > "$e2e/new/Cryo.app/Contents/Resources/stamp"
  tar -czf "$e2e/served/Cryo-new.tar.gz" -C "$e2e/new" Cryo.app
  tar -xzf "$CRYO_TAR" -C "$e2e/broken"
  printf '#!/bin/sh\nexit 3\n' > "$e2e/broken/Cryo.app/Contents/MacOS/cryo"
  chmod +x "$e2e/broken/Cryo.app/Contents/MacOS/cryo"
  tar -czf "$e2e/served/Cryo-broken.tar.gz" -C "$e2e/broken" Cryo.app
  python3 -m http.server 18733 --bind 127.0.0.1 --directory "$e2e/served" >"$WORK/e2e-http.log" 2>&1 &
  local server=$!
  sleep 1
  if CRYO_UPDATE_MANIFEST_URL="http://127.0.0.1:18733/cryo.json" \
    CRYO_E2E_APP="$e2e/apps/Cryo.app" CRYO_E2E_BASE="http://127.0.0.1:18733" CRYO_E2E_SERVED="$e2e/served" \
    cargo test --release -p updater --test macapp_e2e -- --ignored >"$OUT/macapp_e2e.log" 2>&1; then
    pass "Cryo.app swaps, starts, rolls back a broken update and rejects a bad checksum"
  else
    fail "Cryo.app swaps, starts, rolls back a broken update and rejects a bad checksum"
  fi
  kill "$server" >/dev/null 2>&1
  quit_all
}

"$RELEASE" keygen > "$WORK/test.key"
PUB="$(awk '/^public/ {print $2}' "$WORK/test.key")"
cp "$CRYO_TAR" "$WWW/Cryo-macos-arm64.tar.gz"
cp "$BRIDGE_TAR" "$WWW/cryodb-macos-arm64.tar.gz"
(
  cd "$WWW" || exit 1
  sign() { "$OLDPWD/$RELEASE" sign --key "$WORK/test.key" --base-url "$BASE" "$@"; }
  sign --version 0.6.0 --artifact macos-arm64=cryodb-macos-arm64.tar.gz --out latest.json
  sign --version 1.0.0 --artifact cryo-macos-arm64=Cryo-macos-arm64.tar.gz --out cryo-1.0.0.json
  sign --version 1.0.1 --artifact cryo-macos-arm64=Cryo-macos-arm64.tar.gz --out cryo-1.0.1.json
)
python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$WWW" >"$WORK/http.log" 2>&1 &
HTTP=$!
launchctl setenv CRYODB_UPDATE_PUBKEY "$PUB"
launchctl setenv CRYO_UPDATE_PUBKEY "$PUB"
launchctl setenv CRYODB_UPDATE_MANIFEST_URL "$BASE/latest.json"
launchctl setenv CRYO_UPDATE_MANIFEST_URL "$BASE/cryo.json"
sleep 1
check "test feeds are served" curl -fsS "$BASE/latest.json"

record &
RECORDER=$!

swap_test
move_to_cryo 0.5.0
import_and_update
move_to_cryo 0.4.0

touch "$OUT/frames/.stop"
wait "$RECORDER" 2>/dev/null
quit_all
kill "$HTTP" >/dev/null 2>&1
for name in CRYODB_UPDATE_PUBKEY CRYO_UPDATE_PUBKEY CRYODB_UPDATE_MANIFEST_URL CRYO_UPDATE_MANIFEST_URL; do
  launchctl unsetenv "$name"
done
log show --last 45m --style compact \
  --predicate 'process == "cryodb" OR process == "cryo" OR (subsystem == "com.apple.TCC" AND eventMessage CONTAINS[c] "cryo")' \
  > "$OUT/system.log" 2>/dev/null
cp "$WORK/http.log" "$OUT/" 2>/dev/null

echo
cat "$RESULTS"
! grep -q '^FAIL' "$RESULTS"
