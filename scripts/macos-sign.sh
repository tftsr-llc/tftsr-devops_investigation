#!/bin/sh
# Signs and notarizes a macOS app, then packs it into a signed, notarized DMG.
# A DMG is left behind only if every step, including Gatekeeper's check, passed.
#
# Usage: macos-sign.sh <app bundle> <dmg to create>
#
# APPLE_SIGNING_IDENTITY  "Developer ID Application: ..." in the keychain (required)
# NOTARY_PROFILE          notarytool keychain profile (default trcaa-notary)
# NOTARY_KEYCHAIN         keychain holding the profile (default login keychain)
#
# One-time setup on the build Mac is in docs/wiki/CICD-Pipeline.md.
set -eu

if [ "$#" -ne 2 ]; then
    echo "usage: $0 <app bundle> <dmg to create>" >&2
    exit 2
fi
APP=$1
DMG=$2
# The persistent runner caches the bundle folder: an old DMG must not be uploaded.
rm -f "$DMG"

die() {
    echo "ERROR: $1" >&2
    exit 1
}

[ -d "$APP" ] || die "no app bundle at $APP"
IDENTITY=${APPLE_SIGNING_IDENTITY:-}
case "$IDENTITY" in
    "Developer ID Application: "*) ;;
    *) die "APPLE_SIGNING_IDENTITY must name a Developer ID Application certificate" ;;
esac
PROFILE=${NOTARY_PROFILE:-trcaa-notary}
KEYCHAIN=${NOTARY_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}
# spctl lives in /usr/sbin, which a launchd job may not have on its PATH.
PATH="$PATH:/usr/sbin"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# Sends a zip or dmg to Apple and fails unless the answer is "Accepted".
notarize() {
    result=$(xcrun notarytool submit "$1" --keychain-profile "$PROFILE" \
        --keychain "$KEYCHAIN" --wait --timeout 30m --output-format json) ||
        die "notarization submission failed for $1: $result"
    echo "$result"
    case "$result" in
        *'"status":"Accepted"'* | *'"status": "Accepted"'*) return 0 ;;
    esac
    id=$(printf '%s' "$result" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')
    if [ -n "$id" ]; then
        xcrun notarytool log "$id" --keychain-profile "$PROFILE" --keychain "$KEYCHAIN" || true
    fi
    die "Apple did not accept $1"
}

codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"
ditto -c -k --keepParent "$APP" "$WORK/app.zip"
notarize "$WORK/app.zip"
# Stapling lets the app open on a Mac that cannot reach Apple.
xcrun stapler staple "$APP"
spctl --assess --type execute --verbose=2 "$APP"

# Built here and moved into place only once it has passed every check.
image="$WORK/$(basename "$DMG")"
name=$(basename "$APP" .app)
hdiutil create -volname "$name" -srcfolder "$APP" -ov -format UDZO "$image"
codesign --force --timestamp --sign "$IDENTITY" "$image"
notarize "$image"
xcrun stapler staple "$image"
spctl --assess --type open --context context:primary-signature --verbose=2 "$image"

mkdir -p "$(dirname "$DMG")"
mv "$image" "$DMG"
echo "Signed and notarized: $DMG"
