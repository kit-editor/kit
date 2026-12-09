#!/bin/bash
# Package Kit.app and an Applications shortcut into a drag-and-drop macOS installer.
set -euo pipefail
APP=${1:?Pass the Kit.app bundle}
DMG=${2:?Pass the output .dmg path}
[[ -d "$APP/Contents/MacOS" && "$DMG" == *.dmg ]]

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$APP" "$stage/Kit.app"
ln -s /Applications "$stage/Applications"
mkdir -p "$(dirname "$DMG")"
hdiutil create -volname Kit -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$DMG"
hdiutil verify "$DMG"
