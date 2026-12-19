#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."

VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
ARCH="$(uname -m)"
BINARY="target/release/cryo"
CLI="target/release/cryo-cli"
ICON="packaging/macos/Cryo-legacy.png"
ICON_COMPOSER="packaging/macos/Cryo.icon"
WORK="target/macos"
APP="$WORK/Cryo.app"
STAGE="$WORK/dmg"
DMG="dist/Cryo-${VERSION}-macos-${ARCH}.dmg"
PAYLOAD="dist/Cryo-${VERSION}-macos-${ARCH}.tar.gz"
IDENTITY="${CODESIGN_IDENTITY:--}"

[ "$(uname -s)" = "Darwin" ] || { echo "this script runs on macOS" >&2; exit 1; }
[ -x "$BINARY" ] || { echo "missing $BINARY; build it first with: cargo build --release -p cryo -p cli" >&2; exit 1; }
[ -x "$CLI" ] || { echo "missing $CLI; build it first with: cargo build --release -p cryo -p cli" >&2; exit 1; }

rm -rf "$WORK"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$STAGE/.background" dist

install -m 755 "$BINARY" "$APP/Contents/MacOS/cryo"
install -m 755 "$CLI" "$APP/Contents/MacOS/cryo-cli"
packaging/macos/check-libraries.sh "$APP/Contents/MacOS/cryo" "$APP/Contents/MacOS/cryo-cli"

ICONSET="$WORK/Cryo.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$ICON" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$ICON" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Cryo.icns"

ICON_NAME_KEY=""
if ACTOOL="$(xcrun --find actool 2>/dev/null)" \
  && "$ACTOOL" "$ICON_COMPOSER" \
    --compile "$APP/Contents/Resources" \
    --output-format human-readable-text --notices --warnings --errors \
    --output-partial-info-plist "$WORK/icon-partial.plist" \
    --app-icon Cryo --include-all-app-icons \
    --enable-on-demand-resources NO \
    --development-region en \
    --target-device mac \
    --minimum-deployment-target 12.0 \
    --platform macosx \
  && [ -f "$APP/Contents/Resources/Assets.car" ]; then
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Cryo.icns"
  ICON_NAME_KEY="<key>CFBundleIconName</key><string>Cryo</string>"
else
  rm -f "$APP/Contents/Resources/Assets.car"
  echo "no actool from Xcode 26: Cryo.app gets only the classic icon" >&2
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Cryo</string>
  <key>CFBundleDisplayName</key><string>Cryo</string>
  <key>CFBundleIdentifier</key><string>dev.cryo.Cryo</string>
  <key>CFBundleExecutable</key><string>cryo</string>
  <key>CFBundleIconFile</key><string>Cryo</string>
  ${ICON_NAME_KEY}
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Mauricio Orquin</string>
</dict>
</plist>
PLIST

codesign --force --deep --options runtime --sign "$IDENTITY" "$APP"

cp -R "$APP" "$STAGE/Cryo.app"
rm -f "$PAYLOAD"
tar -czf "$PAYLOAD" -C "$WORK" Cryo.app
ln -s /Applications "$STAGE/Applications"
tiffutil -cathidpicheck packaging/macos/background.png "packaging/macos/background@2x.png" \
  -out "$STAGE/.background/background.tiff"

RW="$WORK/Cryo-rw.dmg"
hdiutil create -volname "Cryo" -srcfolder "$STAGE" -fs HFS+ -format UDRW -ov "$RW" >/dev/null
DEVICE="$(hdiutil attach -readwrite -noverify -noautoopen "$RW" | awk '/Apple_HFS/ {print $1}')"

layout() {
  osascript <<'SCRIPT'
tell application "Finder"
  tell disk "Cryo"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 120, 860, 568}
    set viewOptions to the icon view options of container window
    set arrangement of viewOptions to not arranged
    set icon size of viewOptions to 128
    set text size of viewOptions to 13
    set background picture of viewOptions to file ".background:background.tiff"
    set position of item "Cryo.app" of container window to {170, 205}
    set position of item "Applications" of container window to {490, 205}
    close
    open
    update without registering applications
    delay 2
    close
  end tell
end tell
SCRIPT
}
layout || { sleep 5; layout; } || echo "warning: Finder layout was not applied" >&2

sync
hdiutil detach "$DEVICE" >/dev/null || { sleep 3; hdiutil detach -force "$DEVICE" >/dev/null; }
rm -f "$DMG"
hdiutil convert "$RW" -format UDZO -imagekey zlib-level=9 -o "$DMG" >/dev/null
codesign --force --sign "$IDENTITY" "$DMG"
ls -lh "$DMG" "$PAYLOAD"
