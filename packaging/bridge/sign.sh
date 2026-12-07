#!/usr/bin/env bash
set -euo pipefail

SIGNER="${1:?usage: sign.sh SIGNER KEY_FILE PUBKEY BASE_URL DIST}"
KEY="${2:?}"
PUBKEY="${3:?}"
BASE="${4:?}"
DIST="${5:?}"

for file in cryodb-linux-x64.AppImage cryodb-windows-x64.zip cryodb-macos-arm64.tar.gz; do
  [ -f "$DIST/$file" ] || { echo "missing $DIST/$file" >&2; exit 1; }
done

"$SIGNER" sign --version 0.6.0 --protocol 1 --key "$KEY" --base-url "$BASE" \
  --artifact "linux-x64-appimage=$DIST/cryodb-linux-x64.AppImage" \
  --artifact "windows-x64=$DIST/cryodb-windows-x64.zip" \
  --artifact "macos-arm64=$DIST/cryodb-macos-arm64.tar.gz" \
  --out "$DIST/latest.json"
"$SIGNER" verify --pubkey "$PUBKEY" "$DIST/latest.json"

python3 - "$DIST" <<'PY'
import hashlib
import json
import os
import sys

dist = sys.argv[1]
manifest = json.load(open(os.path.join(dist, "latest.json")))
assert manifest["version"] == "0.6.0" and manifest["protocol"] == 1
names = {
    "linux-x64-appimage": "cryodb-linux-x64.AppImage",
    "windows-x64": "cryodb-windows-x64.zip",
    "macos-arm64": "cryodb-macos-arm64.tar.gz",
}
assert set(manifest["artifacts"]) == set(names), sorted(manifest["artifacts"])
for kind, name in names.items():
    artifact = manifest["artifacts"][kind]
    data = open(os.path.join(dist, name), "rb").read()
    assert artifact["url"].endswith("/v0.6.0/" + name), artifact["url"]
    assert artifact["size"] == len(data), f"{kind}: size"
    assert artifact["sha256"] == hashlib.sha256(data).hexdigest(), f"{kind}: sha256"
    print(f"{kind}: {name} {len(data)} bytes, checksum matches")
PY

(cd "$DIST" && sha256sum cryodb-* > SHA256SUMS)
