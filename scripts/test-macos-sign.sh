#!/bin/sh
# Tests scripts/macos-sign.sh with stand-ins for the Apple tools. No network,
# no keychain, so it also runs on Linux.
set -eu

SCRIPT="$(cd "$(dirname "$0")" && pwd)/macos-sign.sh"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
FAILED=0

check() {
    if [ "$2" = "$3" ]; then
        echo "ok   - $1"
    else
        echo "FAIL - $1 (expected '$2', got '$3')"
        FAILED=1
    fi
}

# Every stand-in logs its call. A call whose log line matches $FAIL_ON fails.
mkdir "$TMP/bin"
cat >"$TMP/bin/stub" <<'EOF'
#!/bin/sh
line="$(basename "$0") $*"
echo "$line" >>"$LOG"
if [ -n "${FAIL_ON:-}" ]; then
    case "$line" in *"$FAIL_ON"*) exit 1 ;; esac
fi
for last; do :; done
case "$line" in
    "ditto "* | "hdiutil create "*) : >"$last" ;;
    "xcrun notarytool submit "*)
        printf '{"id":"sub-1","status":"%s","message":"done"}\n' "${NOTARY_STATUS:-Accepted}" ;;
esac
EOF
chmod +x "$TMP/bin/stub"
for tool in codesign xcrun ditto hdiutil spctl; do
    ln -s stub "$TMP/bin/$tool"
done

APP="$TMP/My App.app"
DMG="$TMP/out/My App.dmg"
export LOG="$TMP/log"

# run [identity] -> exit status as 0 or 1
run() {
    : >"$LOG"
    PATH="$TMP/bin:$PATH" APPLE_SIGNING_IDENTITY="${1-Developer ID Application: T (TEAM)}" \
        NOTARY_KEYCHAIN="$TMP/kc" sh "$SCRIPT" "$APP" "$DMG" >"$TMP/output" 2>&1 && echo 0 || echo 1
}
called() { grep -qF -- "$1" "$LOG" && echo yes || echo no; }
line_of() { grep -nF -- "$1" "$LOG" | head -n 1 | cut -d: -f1; }
exists() { [ -e "$1" ] && echo yes || echo no; }

check "missing app fails" 1 "$(run)"
mkdir -p "$APP"

check "missing identity fails" 1 "$(run '')"
check "missing identity signs nothing" no "$(called codesign)"
check "ad-hoc identity is refused" 1 "$(run -)"

check "good run succeeds" 0 "$(run)"
check "dmg produced" yes "$(exists "$DMG")"
check "app signed with hardened runtime and timestamp" yes \
    "$(called "codesign --force --options runtime --timestamp --sign Developer ID Application: T (TEAM) $APP")"
check "app signature verified" yes "$(called "codesign --verify --deep --strict")"
check "notary profile and keychain used" yes "$(called "--keychain-profile trcaa-notary --keychain $TMP/kc")"
check "app stapled" yes "$(called "xcrun stapler staple $APP")"
check "dmg signed" yes "$(called "codesign --force --timestamp --sign Developer ID Application: T (TEAM) ")"
check "dmg stapled" yes "$(grep -q 'stapler staple .*\.dmg$' "$LOG" && echo yes || echo no)"
# A run that is killed must not leave an unchecked DMG where CI or a person finds it.
check "dmg is built away from its final path" no "$(called "$DMG")"
check "gatekeeper checks the app" yes "$(called "spctl --assess --type execute")"
check "gatekeeper checks the dmg" yes "$(called "spctl --assess --type open")"
staple=$(line_of "stapler staple $APP")
image=$(line_of "hdiutil create")
check "app is stapled before it goes in the dmg" yes "$([ "$staple" -lt "$image" ] && echo yes || echo no)"

export NOTARY_STATUS=Invalid
check "rejected notarization fails" 1 "$(run)"
check "rejection prints Apple's log" yes "$(called "notarytool log sub-1")"
check "rejected app is not stapled" no "$(called "stapler staple")"
check "rejection leaves no dmg, not even an old one" no "$(exists "$DMG")"
unset NOTARY_STATUS

for step in "codesign --verify" "notarytool submit" "stapler staple $APP" "hdiutil create" "spctl --assess --type open"; do
    export FAIL_ON="$step"
    check "failing '${step%% /*}' fails the run" 1 "$(run)"
    check "failing '${step%% /*}' leaves no dmg" no "$(exists "$DMG")"
done
unset FAIL_ON

exit "$FAILED"
