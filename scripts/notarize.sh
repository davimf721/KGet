#!/usr/bin/env bash
# Sends a file to Apple's notary service with an App Store Connect API key,
# waits for the result and staples the ticket.
#
#   scripts/notarize.sh <file to submit> [<staple target>]
#
# <file to submit> is a .dmg, or a .zip of an .app (ditto -c -k --keepParent);
# the ticket is stapled to <staple target>, by default the submitted file (for
# a .zip, pass the .app). Needs, in the environment:
#   KGET_NOTARY_KEY     path to the API key (.p8 file)
#   KGET_NOTARY_KEY_ID  its Key ID
#   KGET_NOTARY_ISSUER  the Issuer ID of the App Store Connect account
# Exits 1, after printing Apple's log, unless the status is Accepted.
# Used by build-native-macos.sh and .github/actions/macos-dmg.
set -euo pipefail

FILE=${1:?usage: $0 <file to submit> [<staple target>]}
TARGET=${2:-$1}
: "${KGET_NOTARY_KEY:?KGET_NOTARY_KEY is not set}"
: "${KGET_NOTARY_KEY_ID:?KGET_NOTARY_KEY_ID is not set}"
: "${KGET_NOTARY_ISSUER:?KGET_NOTARY_ISSUER is not set}"
AUTH=(--key "$KGET_NOTARY_KEY" --key-id "$KGET_NOTARY_KEY_ID" --issuer "$KGET_NOTARY_ISSUER")

RESULT=$(mktemp)
trap 'rm -f "$RESULT"' EXIT
echo "Notarizing $FILE"
# notarytool may exit non-zero on a rejected submission; the status decides.
xcrun notarytool submit "$FILE" "${AUTH[@]}" --wait --timeout 1h --output-format json > "$RESULT" || true
cat "$RESULT"
json() { python3 -c 'import json,sys
try: print(json.load(open(sys.argv[1])).get(sys.argv[2], ""))
except ValueError: print("")' "$RESULT" "$1"; }
STATUS=$(json status)
if [ "$STATUS" != "Accepted" ]; then
    ID=$(json id)
    [ -z "$ID" ] || xcrun notarytool log "$ID" "${AUTH[@]}" || true
    echo "::error::Notarization of $FILE ended with status '${STATUS:-none}'"
    exit 1
fi
xcrun stapler staple "$TARGET"
xcrun stapler validate "$TARGET"
