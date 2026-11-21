#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."

VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
BINARY="target/release/cryo"
CLI="target/release/cryo-cli"
ICON="assets/linux/dev.cryo.Cryo.png"
APPDIR="target/appimage/Cryo.AppDir"
OUTPUT="dist/Cryo-${VERSION}-x86_64.AppImage"
TOOL="${APPIMAGETOOL:-target/appimage/appimagetool}"

[ -x "$BINARY" ] || { echo "missing $BINARY; build it first with: cargo build --release -p cryo -p cli" >&2; exit 1; }
[ -x "$CLI" ] || { echo "missing $CLI; build it first with: cargo build --release -p cryo -p cli" >&2; exit 1; }

NEWEST_SOURCE="$(find crates Cargo.toml Cargo.lock assets -type f -newer "$BINARY" -print -quit)"
if [ -n "$NEWEST_SOURCE" ] && [ "${ALLOW_STALE:-0}" != 1 ]; then
  echo "$BINARY is older than $NEWEST_SOURCE; rebuild it first with: cargo build --release -p cryo" >&2
  echo "(set ALLOW_STALE=1 to package it anyway)" >&2
  exit 1
fi

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" dist

install -m 755 "$BINARY" "$APPDIR/usr/bin/cryo"
install -m 755 "$CLI" "$APPDIR/usr/bin/cryo-cli"
install -Dm644 packaging/linux/dev.cryo.Cryo.desktop "$APPDIR/usr/share/applications/dev.cryo.Cryo.desktop"
cp packaging/linux/dev.cryo.Cryo.desktop "$APPDIR/dev.cryo.Cryo.desktop"

for size in 16 24 32 48 64 128 256; do
  dir="$APPDIR/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$dir"
  if [ "$size" = 256 ]; then
    cp "$ICON" "$dir/dev.cryo.Cryo.png"
  else
    magick "$ICON" -resize "${size}x${size}" "$dir/dev.cryo.Cryo.png"
  fi
done
cp "$ICON" "$APPDIR/dev.cryo.Cryo.png"
cp "$ICON" "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" <<'APPRUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
if [ "${1:-}" = "--cli" ]; then
  shift
  exec "$HERE/usr/bin/cryo-cli" "$@"
fi
exec "$HERE/usr/bin/cryo" "$@"
APPRUN
chmod +x "$APPDIR/AppRun"

install -d "$APPDIR/usr/share/metainfo"
cat > "$APPDIR/usr/share/metainfo/dev.cryo.Cryo.metainfo.xml" <<METAINFO
<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>dev.cryo.Cryo</id>
  <name>Cryo</name>
  <summary>Fast multi-database client with an AI assistant</summary>
  <developer id="dev.cryo"><name>Mauricio Orquin</name></developer>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>LicenseRef-proprietary</project_license>
  <launchable type="desktop-id">dev.cryo.Cryo.desktop</launchable>
  <description>
    <p>
      Cryo is a desktop client for PostgreSQL, MySQL, MariaDB, SQLite, SQL Server
      and more, with result editing, server-side paging and Cryo AI.
    </p>
  </description>
  <releases>
    <release version="${VERSION}" date="$(date -u +%Y-%m-%d)"/>
  </releases>
</component>
METAINFO

if [ ! -x "$TOOL" ]; then
  mkdir -p "$(dirname "$TOOL")"
  curl -fsSL -o "$TOOL" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$TOOL"
fi

export APPIMAGE_EXTRACT_AND_RUN=1
ARCH=x86_64 "$TOOL" --no-appstream "$APPDIR" "$OUTPUT"

echo "built $OUTPUT"
ls -la "$OUTPUT"
