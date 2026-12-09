#!/bin/sh
# Build Kit.app with the Kit icon.
#   scripts/bundle.sh            → release build + bundle
#   scripts/bundle.sh --dev      → separate debug Kit Dev.app
#   open target/release/Kit.app --args ~/projects/some-repo
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
  --dev)
    PROFILE=debug
    NAME='Kit Dev'
    ID=dev.kit-browser.Kit.Dev
    EXECUTABLE=kit-dev
    cargo build --locked -p kit-app
    ;;
  '')
    PROFILE=release
    NAME=Kit
    ID=dev.kit-browser.Kit
    EXECUTABLE=kit
    cargo build --locked --release -p kit-app
    ;;
  *) echo "Usage: $0 [--dev]" >&2; exit 2 ;;
esac

APP="target/$PROFILE/$NAME.app"
ICONSET="target/$PROFILE/$NAME.iconset"
rm -rf "$APP" "$ICONSET"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$ICONSET"

PNG=assets/app-icon.png
for s in 16 32 128 256 512; do
  sips -z $s $s "$PNG" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$PNG" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Kit.icns"
rm -rf "$ICONSET"

cp "target/$PROFILE/kit" "$APP/Contents/MacOS/$EXECUTABLE"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$ID</string>
  <key>CFBundleExecutable</key><string>$EXECUTABLE</string>
  <key>CFBundleIconFile</key><string>Kit</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
touch "$APP"
echo "$APP"
