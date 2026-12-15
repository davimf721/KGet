#!/usr/bin/env bash
# Checks the packages from build-linux-packages.sh on a clean Debian/Ubuntu
# system: installs the .deb with apt (which also proves its dependencies
# resolve), checks files, the .desktop entry and the kget:// handler, runs both
# programs, removes the package, then extracts the AppImage and runs it.
# Changes the system: run it as root in a throwaway container (CI uses a fresh
# ubuntu:22.04).
#
#   scripts/test-linux-packages.sh <version> <dir with the .deb and .AppImage>
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: $0 <version> <packages dir>" >&2; exit 2; }
VERSION=$1
DIR=$(cd "$2" && pwd)
DEB="$DIR/kget_${VERSION}_amd64.deb"
APPIMAGE="$DIR/KGet-${VERSION}-x86_64.AppImage"
FAILURES=0

check() { # description, then the command to run
    local what=$1
    shift
    if "$@"; then echo "ok:     $what"; else echo "FAILED: $what"; FAILURES=$((FAILURES + 1)); fi
}
version_is() { # binary, expected "name version"
    local got
    got=$("$1" --version 2>&1) || true
    echo "  $1 --version: $got"
    [ "${got##* }" = "${2##* }" ]
}

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
# desktop-file-utils and xdg-utils stand in for a desktop: the first keeps
# mimeinfo.cache current through its dpkg trigger, the second has xdg-mime.
apt-get install -y -qq --no-install-recommends desktop-file-utils xdg-utils lintian file > /dev/null

echo "== lintian (informational: findings do not fail the test)"
lintian --no-tag-display-limit "$DEB" || true

echo "== Install $DEB"
apt-get install -y -qq --no-install-recommends "$DEB" > /dev/null
check "dpkg lists kget $VERSION" test "$(dpkg-query -W -f='${Version}' kget)" = "$VERSION"
for f in /usr/bin/kget /usr/bin/kget-gui /usr/share/applications/kget.desktop \
    /usr/share/icons/hicolor/256x256/apps/kget.png /usr/share/doc/kget/copyright \
    /usr/share/doc/kget/changelog.gz; do
    check "$f installed" test -e "$f"
done
check "kget --version" version_is /usr/bin/kget "kget $VERSION"
check "kget-gui --version" version_is /usr/bin/kget-gui "kget-gui $VERSION"
check "installed binaries are stripped" sh -c '! file /usr/bin/kget /usr/bin/kget-gui | grep -q "not stripped"'
check "desktop-file-validate kget.desktop" desktop-file-validate /usr/share/applications/kget.desktop
check "mimeinfo.cache maps kget:// to kget.desktop" \
    grep -qxF 'x-scheme-handler/kget=kget.desktop;' /usr/share/applications/mimeinfo.cache
# Informational: with no desktop session xdg-mime may not consult
# mimeinfo.cache; the check above is the one that counts.
HANDLER=$(xdg-mime query default x-scheme-handler/kget 2>&1 || true)
echo "  info: xdg-mime query default x-scheme-handler/kget: ${HANDLER:-<empty>}"
check "kget.desktop declares StartupWMClass=kget" \
    grep -qxF 'StartupWMClass=kget' /usr/share/applications/kget.desktop

echo "== Remove the package"
apt-get remove -y -qq kget > /dev/null
check "/usr/bin/kget-gui removed" test ! -e /usr/bin/kget-gui
check "kget.desktop removed" test ! -e /usr/share/applications/kget.desktop

echo "== AppImage $APPIMAGE"
WORK=$(mktemp -d)
cp "$APPIMAGE" "$WORK/KGet.AppImage"
chmod +x "$WORK/KGet.AppImage"
# No FUSE in containers, so extract it instead of mounting; the runtime does
# this itself.
(cd "$WORK" && ./KGet.AppImage --appimage-extract > /dev/null)
check "AppImage has AppRun, kget.desktop and kget.png" \
    test -x "$WORK/squashfs-root/AppRun" -a -f "$WORK/squashfs-root/kget.desktop" -a -f "$WORK/squashfs-root/kget.png"
check "AppImage kget.desktop is valid" desktop-file-validate "$WORK/squashfs-root/kget.desktop"
check "AppImage AppRun --version" version_is "$WORK/squashfs-root/AppRun" "kget-gui $VERSION"
rm -rf "$WORK"

if [ "$FAILURES" -gt 0 ]; then
    echo "$FAILURES check(s) failed"
    exit 1
fi
echo "All Linux package checks passed"
