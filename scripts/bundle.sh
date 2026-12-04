#!/bin/sh
# Build target/release/Kit.app with the Kit icon.
#   scripts/bundle.sh            → build + bundle
#   open target/release/Kit.app --args ~/projects/some-repo
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p kit-app

APP=target/release/Kit.app
ICONSET=target/release/Kit.iconset
rm -rf "$APP" "$ICONSET"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$ICONSET"

# Icon: render the SVG once (headless Chrome), then derive every iconset size.
PNG=target/release/app-icon-1024.png
if [ ! -f "$PNG" ] || [ assets/app-icon.svg -nt "$PNG" ]; then
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless --disable-gpu \
    --hide-scrollbars --default-background-color=00000000 --window-size=1024,1024 \
    --screenshot="$PWD/$PNG" "file://$PWD/assets/app-icon.svg" >/dev/null 2>&1
fi
for s in 16 32 128 256 512; do
  sips -z $s $s "$PNG" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$PNG" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Kit.icns"
rm -rf "$ICONSET"

cp target/release/kit "$APP/Contents/MacOS/kit"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Kit</string>
  <key>CFBundleDisplayName</key><string>Kit</string>
  <key>CFBundleIdentifier</key><string>dev.kit-browser.Kit</string>
  <key>CFBundleExecutable</key><string>kit</string>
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
