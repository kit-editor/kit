#!/bin/sh
# Run an isolated, freshly built debug version without reinstalling Kit.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP="$ROOT/target/debug/Kit Dev.app"

if pgrep -x kit-dev >/dev/null 2>&1; then
  echo 'Quit Kit Dev before rebuilding it (installed Kit can stay open).' >&2
  exit 1
fi

"$ROOT/scripts/bundle.sh" --dev >/dev/null
export KIT_DEV=1
export KIT_DISABLE_UPDATES=1
export KIT_SETTINGS="${KIT_SETTINGS:-$HOME/Library/Application Support/Kit Dev/settings.json}"
# Review messages must not reach real T3 threads during development. Override
# KIT_T3 deliberately when developing the actual integration.
export KIT_T3="${KIT_T3:-/usr/bin/false}"
unset KIT_SOCKET

[ "$#" -gt 0 ] || set -- "$PWD"
exec "$APP/Contents/MacOS/kit-dev" "$@"
