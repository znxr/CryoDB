#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
SOURCE="${1:?usage: prepare.sh CRYODB_CHECKOUT [OUT_DIR]}"
OUT="${2:-target/bridge}"

git -C "$SOURCE" rev-parse --verify --quiet "v0.5.0^{commit}" >/dev/null \
  || { echo "$SOURCE has no v0.5.0 tag" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT"
git -C "$SOURCE" archive v0.5.0 | tar -x -C "$OUT"
git -C "$OUT" init -q
git -C "$OUT" apply --whitespace=nowarn "$HERE/cryodb-0.6.0.patch"
rm -rf "$OUT/.git"
grep -q '^version = "0.6.0"' "$OUT/Cargo.toml"
echo "CryoDB 0.6.0 bridge source ready in $OUT"
