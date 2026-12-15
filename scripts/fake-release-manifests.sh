#!/usr/bin/env bash
# CI helper: fills the package-manager manifests from stand-in release files,
# the way release.yml fills them from the real ones.
#
#   scripts/fake-release-manifests.sh <work dir> <out dir> [<dir with the CI .deb>]
#
# Every file is a small placeholder, except the .deb when a folder with the
# CI's kget_<version>_amd64.deb is given (the AUR test builds from it). The
# MSI ProductCode is a fixed test GUID. Version: the one in Cargo.toml.
set -euo pipefail

WORK=${1:?usage: $0 <work dir> <out dir> [<deb dir>]}
OUT=${2:?usage: $0 <work dir> <out dir> [<deb dir>]}
DEBS=${3:-}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)

mkdir -p "$WORK"
for f in "KGet-${VERSION}-windows-x64.msi" "kget-${VERSION}-windows-x64.exe" \
    "kget-${VERSION}-windows-x64-gui.exe" "kget_${VERSION}_amd64.deb"; do
    printf 'stand-in for %s\n' "$f" > "$WORK/$f"
done
if [ -n "$DEBS" ]; then
    cp "$DEBS/kget_${VERSION}_amd64.deb" "$WORK/"
fi
(cd "$WORK" && sha256sum -- * > "SHA256SUMS-${VERSION}.txt")
python3 -B "$ROOT/scripts/package-manifests.py" --version "$VERSION" \
    --sums "$WORK/SHA256SUMS-${VERSION}.txt" \
    --product-code '{00000000-0000-4000-8000-000000000001}' --out "$OUT"
