#!/usr/bin/env bash
# Prints, one per line, every file a release of <version> publishes, as
# release.yml builds them. The rehearsal (release.yml with dry_run) checks the
# real files against this list, so a change to what the release publishes
# updates it here too.
#
#   scripts/release-files.sh 1.9.0
set -euo pipefail
V=${1:?usage: $0 <version>}

# Command-line builds: the bare executable and an archive.
for name in linux-x64 linux-x64-static linux-arm64 macos-arm64 macos-x64; do
    echo "kget-${V}-${name}"
    echo "kget-${V}-${name}.tar.gz"
done
echo "kget-${V}-windows-x64.exe"
echo "kget-${V}-windows-x64.zip"
# Desktop app (kget-gui)
echo "kget-${V}-linux-x64-gui"
echo "kget-${V}-linux-x64-gui.tar.gz"
echo "kget-${V}-windows-x64-gui.exe"
echo "kget-${V}-windows-x64-gui.zip"
# Installers and packages
echo "KGet-${V}-macOS-Native.dmg"
echo "KGet-${V}-windows-x64.msi"
echo "KGet-${V}-x86_64.AppImage"
echo "kget_${V}_amd64.deb"
# The same four without the version in the name, for the README's
# releases/latest/download/<name> links (see "Download KGet" in README.md)
echo "KGet-macOS.dmg"
echo "KGet-windows-x64.msi"
echo "KGet-x86_64.AppImage"
echo "kget_amd64.deb"
# Checksums and package-manager manifests
echo "SHA256SUMS-${V}.txt"
echo "KGet-${V}-package-manifests.tar.gz"
