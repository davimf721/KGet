#!/usr/bin/env bash
# Checks the output of a release rehearsal (release.yml with dry_run): the
# files the release would publish, their checksums, the notes and, where the
# release has them, the package-manager manifests.
#
#   scripts/check-release-files.sh <version> <folder with dist/ and notes.md>
#
# Prints every file with its size, then each problem; exits 1 if there is any.
set -euo pipefail

V=${1:?usage: $0 <version> <rehearsal folder>}
DIR=${2:?usage: $0 <version> <rehearsal folder>}
HERE=$(cd "$(dirname "$0")" && pwd)
DIST="$DIR/dist"
NOTES="$DIR/notes.md"
PROBLEMS=0
problem() { echo "::error::$*"; PROBLEMS=$((PROBLEMS + 1)); }

echo "== Files the release ${V} would publish"
(cd "$DIST" && ls -l | awk 'NR > 1 { printf "%12s  %s\n", $5, $9 }')

echo "== Compared with scripts/release-files.sh"
bash "$HERE/release-files.sh" "$V" | LC_ALL=C sort > "$DIR/expected.txt"
(cd "$DIST" && find . -maxdepth 1 -type f | sed 's#^\./##' | LC_ALL=C sort) > "$DIR/actual.txt"
while read -r f; do problem "missing: $f"; done < <(LC_ALL=C comm -23 "$DIR/expected.txt" "$DIR/actual.txt")
while read -r f; do problem "not expected: $f"; done < <(LC_ALL=C comm -13 "$DIR/expected.txt" "$DIR/actual.txt")
if [ -n "$(find "$DIST" -mindepth 1 -type d)" ]; then problem "dist/ has subfolders"; fi
if [ "$PROBLEMS" = 0 ]; then echo "ok: the $(wc -l < "$DIR/actual.txt" | tr -d ' ') files match"; fi

echo "== SHA256SUMS-${V}.txt"
SUMS="$DIST/SHA256SUMS-${V}.txt"
if [ -f "$SUMS" ]; then
    awk '{ print $2 }' "$SUMS" | sed 's/^\*//' | LC_ALL=C sort > "$DIR/listed.txt"
    grep -vxF "SHA256SUMS-${V}.txt" "$DIR/actual.txt" > "$DIR/should-list.txt" || true
    if ! cmp -s "$DIR/listed.txt" "$DIR/should-list.txt"; then
        problem "SHA256SUMS does not list each published file exactly once:"
        diff "$DIR/should-list.txt" "$DIR/listed.txt" || true
    fi
    if (cd "$DIST" && sha256sum --quiet -c "SHA256SUMS-${V}.txt"); then
        echo "ok: every checksum matches"
    else
        problem "a checksum does not match"
    fi
fi

echo "== Release notes"
if [ ! -s "$NOTES" ]; then
    problem "notes.md is missing or empty"
else
    grep -q '^### ' "$NOTES" || problem "notes.md has no CHANGELOG section (### Added, ...)"
    grep -q '^## Install' "$NOTES" || problem "notes.md has no Install section"
    echo "ok: $(wc -l < "$NOTES" | tr -d ' ') lines; first lines:"
    head -15 "$NOTES" | sed 's/^/    /'
fi

ARCHIVE="$DIST/KGet-${V}-package-manifests.tar.gz"
# Only lines that publish manifests (1.9 on) list the archive.
if grep -qxF "KGet-${V}-package-manifests.tar.gz" "$DIR/expected.txt" && [ -f "$ARCHIVE" ]; then
    echo "== Package-manager manifests"
    tar -tzf "$ARCHIVE" | sed 's#^\./##' | grep -v '/$' | grep -v '^$' | LC_ALL=C sort > "$DIR/manifests.txt"
    printf '%s\n' "aur/.SRCINFO" "aur/PKGBUILD" "scoop/kget.json" \
        "winget/manifests/d/davimf721/KGet/${V}/davimf721.KGet.installer.yaml" \
        "winget/manifests/d/davimf721/KGet/${V}/davimf721.KGet.locale.en-US.yaml" \
        "winget/manifests/d/davimf721/KGet/${V}/davimf721.KGet.yaml" | LC_ALL=C sort > "$DIR/manifests-expected.txt"
    if cmp -s "$DIR/manifests.txt" "$DIR/manifests-expected.txt"; then
        echo "ok: $(wc -l < "$DIR/manifests.txt" | tr -d ' ') manifests"
    else
        problem "the manifests archive does not hold the expected files:"
        diff "$DIR/manifests-expected.txt" "$DIR/manifests.txt" || true
    fi
fi

if [ "$PROBLEMS" != 0 ]; then
    echo "$PROBLEMS problem(s)"
    exit 1
fi
echo "Rehearsal of ${V}: everything the release would publish is there and consistent"
