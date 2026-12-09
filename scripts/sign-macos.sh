#!/bin/bash
# Sign the Rust-built bundle and obtain an Apple notarization ticket. Intended for the
# ephemeral GitHub Actions runner; no signing credentials are stored in the repository.
set -euo pipefail
APP=${1:?Pass the Kit.app bundle}
DMG=${2:-}
: "${KIT_UPDATE_TEAM_ID:?Set the Apple Developer Team ID}"
: "${MACOS_SIGNING_IDENTITY:?Set the Developer ID Application signing identity}"
: "${MACOS_CERTIFICATE_P12:?Set the base64-encoded Developer ID p12}"
: "${MACOS_CERTIFICATE_PASSWORD:?Set the p12 password}"
: "${MACOS_NOTARY_KEY:?Set the base64-encoded App Store Connect p8 key}"
: "${MACOS_NOTARY_KEY_ID:?Set the notary API key ID}"
: "${MACOS_NOTARY_ISSUER_ID:?Set the notary API issuer ID}"
[[ "$KIT_UPDATE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]]

tmp=$(mktemp -d)
keychain="$tmp/kit-sign.keychain-db"
password=$(openssl rand -hex 32)
original_keychains=()
while IFS= read -r entry; do
  [[ -n "$entry" ]] && original_keychains+=("$entry")
done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"(.*)"[[:space:]]*$/\1/')
cleanup() {
  # Restore the runner's search list before removing the temporary keychain.
  security list-keychains -d user -s ${original_keychains[@]+"${original_keychains[@]}"} >/dev/null 2>&1 || true
  security delete-keychain "$keychain" >/dev/null 2>&1 || true
  /bin/rm -f "$tmp/certificate.p12" "$tmp/notary.p8" "$tmp/Kit.zip"
  rmdir "$tmp" 2>/dev/null || true
}
trap cleanup EXIT
umask 077
printf '%s' "$MACOS_CERTIFICATE_P12" | base64 -D > "$tmp/certificate.p12"
printf '%s' "$MACOS_NOTARY_KEY" | base64 -D > "$tmp/notary.p8"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$tmp/certificate.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
# codesign searches the standard keychain list for the intermediate CA even
# when --keychain restricts the signing identity itself.
security list-keychains -d user -s "$keychain" ${original_keychains[@]+"${original_keychains[@]}"}
security find-identity -v -p codesigning "$keychain" | grep -F "$MACOS_SIGNING_IDENTITY"

codesign --force --options runtime --timestamp --keychain "$keychain" --sign "$MACOS_SIGNING_IDENTITY" "$APP"
requirement="anchor apple generic and identifier \"dev.kit-browser.Kit\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"$KIT_UPDATE_TEAM_ID\""
codesign --verify --strict --deep -R="$requirement" "$APP"
ditto -c -k --keepParent "$APP" "$tmp/Kit.zip"
xcrun notarytool submit "$tmp/Kit.zip" --key "$tmp/notary.p8" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER_ID" --wait
xcrun stapler staple "$APP"
xcrun stapler validate "$APP"
spctl --assess --type execute "$APP"

if [[ -n "$DMG" ]]; then
  # Keep the app separately stapled for the updater's ZIP. The installer itself
  # is a second signed and notarized distribution container.
  "$(dirname "$0")/create-dmg.sh" "$APP" "$DMG"
  codesign --force --timestamp --keychain "$keychain" --sign "$MACOS_SIGNING_IDENTITY" "$DMG"
  codesign --verify --strict "$DMG"
  xcrun notarytool submit "$DMG" --key "$tmp/notary.p8" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER_ID" --wait
  xcrun stapler staple "$DMG"
  xcrun stapler validate "$DMG"
  spctl --assess --type open --context context:primary-signature "$DMG"
fi
