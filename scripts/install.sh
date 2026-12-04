#!/bin/sh
# Install Kit: Kit.app in /Applications and a `kit` command on the PATH.
#   scripts/install.sh             → app + `kit`
#   scripts/install.sh --t3 trae   → also `trae` → kit
#
# T3 Code's "Open in" menu has a fixed editor list; it shows an editor when its command is on
# the PATH. Until it knows Kit, Kit poses as one you don't have (Trae: VS Code-style
# `--goto file:line:col`, which `kit` understands), and shows up there as "Trae".
set -eu
cd "$(dirname "$0")/.."
ALIAS=""
[ "${1:-}" = "--t3" ] && ALIAS="${2:-trae}"

scripts/bundle.sh >/dev/null

DEST=/Applications
[ -w "$DEST" ] || { DEST="$HOME/Applications"; mkdir -p "$DEST"; }
for d in /opt/homebrew/bin /usr/local/bin "$HOME/.local/bin"; do
  if [ -d "$d" ] && [ -w "$d" ]; then BIN="$d"; break; fi
done
: "${BIN:?no writable bin directory on the PATH}"

# Quit a running Kit (it would keep the old version alive).
pkill -f "Kit.app/Contents/MacOS/kit" 2>/dev/null || true
rm -rf "$DEST/Kit.app"
cp -R target/release/Kit.app "$DEST/Kit.app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST/Kit.app" 2>/dev/null || true

shim() {
  printf '#!/bin/sh\n# Installed by kit/scripts/install.sh\nexec "%s/Kit.app/Contents/MacOS/kit" "$@"\n' "$DEST" > "$BIN/$1"
  chmod +x "$BIN/$1"
  echo "$BIN/$1"
}
shim kit
if [ -n "$ALIAS" ]; then
  if [ -e "$BIN/$ALIAS" ] && ! grep -q "install.sh" "$BIN/$ALIAS"; then
    echo "$BIN/$ALIAS bestaat al en is niet van Kit; niet overschreven" >&2
  else
    shim "$ALIAS"
  fi
fi
echo "$DEST/Kit.app"
