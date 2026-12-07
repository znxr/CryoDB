#!/usr/bin/env bash
set -euo pipefail

SIGNER="${1:?usage: sign.sh SIGNER KEY_FILE VERSION BASE_URL DIST}"
KEY="${2:?}"
VERSION="${3:?}"
BASE="${4:?}"
DIST="${5:?}"

APPIMAGE="$DIST/Cryo-$VERSION-x86_64.AppImage"
SETUP="$DIST/Cryo-$VERSION-windows-x64-setup.exe"
PAYLOAD="$DIST/Cryo-$VERSION-macos-arm64.tar.gz"
DMG="$DIST/Cryo-$VERSION-macos-arm64.dmg"

for file in "$APPIMAGE" "$SETUP" "$PAYLOAD" "$DMG"; do
  [ -f "$file" ] || { echo "missing $file" >&2; exit 1; }
done

"$SIGNER" sign --version "$VERSION" --key "$KEY" --base-url "$BASE" \
  --artifact "cryo-linux-x64=$APPIMAGE" \
  --artifact "cryo-windows-x64=$SETUP" \
  --artifact "cryo-macos-arm64=$PAYLOAD" \
  --out "$DIST/cryo.json"

(cd "$DIST" && sha256sum Cryo-* > SHA256SUMS)
