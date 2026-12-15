#!/usr/bin/env bash
# Prints, one per line, every file a release of <version> publishes, as
# release.yml builds them on the 1.8.x line. The rehearsal (release.yml with
# dry_run) checks the real files against this list, so a change to what the
# release publishes updates it here too.
#
#   scripts/release-files.sh 1.8.2
set -euo pipefail
V=${1:?usage: $0 <version>}

# Command-line builds: the bare executable and an archive.
for name in linux-x64 linux-x64-static linux-arm64 macos-arm64 macos-x64; do
    echo "kget-${V}-${name}"
    echo "kget-${V}-${name}.tar.gz"
done
echo "kget-${V}-windows-x64.exe"
echo "kget-${V}-windows-x64.zip"
# macOS app
echo "KGet-${V}-macOS-Native.dmg"
# Checksums
echo "SHA256SUMS-${V}.txt"
