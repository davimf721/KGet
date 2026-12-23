#!/usr/bin/env bash
#
# Points a Homebrew formula at a KGet release, editing only the top-level
# url, sha256 and (if the formula has one) version lines.
#
# Usage: scripts/update-homebrew-formula.sh <kget.rb> <vX.Y.Z> <source-tarball-sha256>
#
# Fails without touching the file unless each line matches exactly once, and
# refuses to move the formula to an older version.
# Running it again with the same values leaves the file unchanged.

set -euo pipefail

die() { echo "error: $*" >&2; exit 1; }

[ $# -eq 3 ] || die "usage: $0 <kget.rb> <vX.Y.Z> <sha256>"
FORMULA=$1 TAG=$2 SHA=$3

[ -f "$FORMULA" ] || die "formula not found: $FORMULA"
[[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "tag '$TAG' is not vX.Y.Z"
[[ "$SHA" =~ ^[0-9a-f]{64}$ ]] || die "'$SHA' is not a sha256"

# Two-space indentation = top level of the class, so url/sha256 lines inside
# `resource` or `bottle` blocks are never touched.
URL_PREFIX='https://github.com/davimf721/KGet/archive/refs/tags/'
URL_RE="^  url \"${URL_PREFIX//./\\.}v[0-9]+\\.[0-9]+\\.[0-9]+\\.tar\\.gz\""
SHA_RE='^  sha256 "[0-9a-f]{64}"'
VERSION_RE='^  version "[^"]*"'

count() { grep -cE "$1" "$FORMULA" || true; }

n=$(count "$URL_RE")
[ "$n" = 1 ] || die "expected exactly 1 top-level KGet url line in $FORMULA, found $n"
n=$(count "$SHA_RE")
[ "$n" = 1 ] || die "expected exactly 1 top-level sha256 line in $FORMULA, found $n"
n=$(count "$VERSION_RE")
[ "$n" -le 1 ] || die "expected at most 1 top-level version line in $FORMULA, found $n"

CURRENT=$(grep -E "$URL_RE" "$FORMULA" | sed -E 's|.*/v([0-9.]+)\.tar\.gz".*|\1|')
if [ "$CURRENT" != "${TAG#v}" ]; then
    # e.g. "Re-run failed jobs" on an old release after a newer one is out
    NEWEST=$(printf '%s\n' "$CURRENT" "${TAG#v}" | sort -V | tail -n 1)
    [ "$NEWEST" = "${TAG#v}" ] || die "$FORMULA is at v${CURRENT}, newer than ${TAG}; not downgrading"
    if grep -qE '^  revision ' "$FORMULA"; then
        die "$FORMULA has a 'revision' line, which must be removed for a new version"
    fi
fi

TMP=$(mktemp)
trap 'rm -f "$TMP"' EXIT
sed -E \
    -e "s|${URL_RE}|  url \"${URL_PREFIX}${TAG}.tar.gz\"|" \
    -e "s|${SHA_RE}|  sha256 \"${SHA}\"|" \
    -e "s|${VERSION_RE}|  version \"${TAG#v}\"|" \
    "$FORMULA" > "$TMP"

grep -qF "  url \"${URL_PREFIX}${TAG}.tar.gz\"" "$TMP" || die "url was not updated"
grep -qF "  sha256 \"${SHA}\"" "$TMP" || die "sha256 was not updated"

if cmp -s "$TMP" "$FORMULA"; then
    echo "$FORMULA is already at ${TAG}"
else
    cat "$TMP" > "$FORMULA"
    echo "$FORMULA updated to ${TAG}"
fi
