#!/usr/bin/env bash
# Builds the Linux packages: a .deb (kget + kget-gui) and an AppImage (kget-gui).
#
#   scripts/build-linux-packages.sh <version> <kget binary> <kget-gui binary> <out dir>
#
# Runs on Debian/Ubuntu x86_64 and needs dpkg-dev (which brings binutils for
# strip), curl, ca-certificates, file
# (appimagetool requires it) and desktop-file-utils (appimagetool validates the
# .desktop entry with it).
# CI and releases run it in an ubuntu:22.04 container, the same one that builds
# the binaries, so the packages need glibc 2.35 at most (Ubuntu 22.04, Debian 12).
# Writes kget_<version>_amd64.deb and KGet-<version>-x86_64.AppImage.
#
# The packages are put together by hand (dpkg-deb, appimagetool) instead of
# cargo-deb or linuxdeploy: the binaries come prebuilt from the release jobs,
# and the libraries they need at run time (X11, Wayland, xkbcommon, GL) are
# opened with dlopen and must come from the system, so there is nothing to
# bundle. See test-linux-packages.sh for the checks.
set -euo pipefail

die() { echo "error: $*" >&2; exit 1; }

[ $# -eq 4 ] || die "usage: $0 <version> <kget binary> <kget-gui binary> <out dir>"
VERSION=$1
KGET=$2
KGET_GUI=$3
OUT=$4
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like X.Y.Z, got '$VERSION'"
[ -f "$KGET" ] || die "$KGET not found"
[ -f "$KGET_GUI" ] || die "$KGET_GUI not found"

ROOT=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# Pinned AppImage tooling (versions and SHA-256 checked below).
APPIMAGETOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
APPIMAGETOOL_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# Libraries the GUI opens at run time (winit, glutin, xkbcommon-dl), which
# dpkg-shlibdeps cannot see because they are not linked.
GUI_RUNTIME_DEPS="libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxrandr2, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libwayland-egl1, libegl1, libgl1"

# Strips symbols from a staged copy (the inputs stay as they are) and prints
# the size before and after. Only the packages are stripped: cargo install and
# the loose release binaries are unchanged.
strip_staged() { # file...
    local f before after
    for f in "$@"; do
        before=$(stat -c %s "$f")
        strip --strip-unneeded "$f"
        after=$(stat -c %s "$f")
        echo "strip $(basename "$f"): $before -> $after bytes"
    done
}

fetch() { # url sha256 dest
    curl -fsSL --retry 3 -o "$3" "$1"
    echo "$2  $3" | sha256sum -c --quiet - || die "checksum mismatch for $1"
}

# ---------------------------------------------------------------- .deb
# Staged as debian/kget inside a minimal source tree, where dpkg-shlibdeps
# expects a package's files.
DEB_ROOT="$WORK/src/debian/kget"
install -Dm755 "$KGET" "$DEB_ROOT/usr/bin/kget"
install -Dm755 "$KGET_GUI" "$DEB_ROOT/usr/bin/kget-gui"
install -Dm644 "$ROOT/packaging/linux/kget.desktop" "$DEB_ROOT/usr/share/applications/kget.desktop"
install -Dm644 "$ROOT/packaging/linux/kget.png" "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/kget.png"
install -Dm644 "$ROOT/LICENSE" "$DEB_ROOT/usr/share/doc/kget/copyright"
strip_staged "$DEB_ROOT/usr/bin/kget" "$DEB_ROOT/usr/bin/kget-gui"

# Minimal Debian changelog (Debian policy wants one); the full history is
# CHANGELOG.md. The date is the commit's, so rebuilding gives the same file.
CHANGELOG_DATE=$(git -C "$ROOT" log -1 --format=%cD 2>/dev/null || date -R)
printf '%s\n\n  * %s\n\n -- %s  %s\n' \
    "kget ($VERSION) unstable; urgency=medium" \
    "Release $VERSION. Full notes: https://github.com/davimf721/KGet/blob/v$VERSION/CHANGELOG.md" \
    "KGet maintainers <64716204+davimf721@users.noreply.github.com>" \
    "$CHANGELOG_DATE" | gzip -9n > "$DEB_ROOT/usr/share/doc/kget/changelog.gz"
chmod 644 "$DEB_ROOT/usr/share/doc/kget/changelog.gz"

# Linked libraries (libc, libgcc_s, ...) with the minimum versions they need.
printf 'Source: kget\n\nPackage: kget\nArchitecture: any\n' > "$WORK/src/debian/control"
SHLIBS=$(cd "$WORK/src" && dpkg-shlibdeps -O debian/kget/usr/bin/kget debian/kget/usr/bin/kget-gui |
    sed -n 's/^shlibs:Depends=//p')
[ -n "$SHLIBS" ] || die "dpkg-shlibdeps found no dependencies"

mkdir -p "$DEB_ROOT/DEBIAN"
cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: kget
Version: $VERSION
Architecture: amd64
Maintainer: KGet maintainers <64716204+davimf721@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$DEB_ROOT" | cut -f1)
Depends: $SHLIBS, $GUI_RUNTIME_DEPS
Recommends: zenity, xdg-desktop-portal, xdg-utils
Suggests: yt-dlp, ffmpeg
Section: net
Priority: optional
Homepage: https://github.com/davimf721/KGet
Description: download manager for HTTP, FTP, SFTP, torrents, videos and AI models
 KGet downloads over HTTP/HTTPS (resumable, multi-connection), FTP, SFTP,
 WebDAV, Metalink, BitTorrent, video sites (through yt-dlp) and AI model hubs.
 This package has the kget command-line tool and the kget-gui desktop app,
 which also opens kget:// links.
EOF
# xz instead of dpkg's zstd default, so older dpkg versions can read it too.
dpkg-deb -Zxz --root-owner-group --build "$DEB_ROOT" "$OUT/kget_${VERSION}_amd64.deb"

# ---------------------------------------------------------------- AppImage
APPDIR="$WORK/KGet.AppDir"
install -Dm755 "$KGET_GUI" "$APPDIR/usr/bin/kget-gui"
strip_staged "$APPDIR/usr/bin/kget-gui"
install -Dm644 "$ROOT/packaging/linux/kget.desktop" "$APPDIR/kget.desktop"
install -Dm644 "$ROOT/packaging/linux/kget.desktop" "$APPDIR/usr/share/applications/kget.desktop"
install -Dm644 "$ROOT/packaging/linux/kget.png" "$APPDIR/kget.png"
install -Dm644 "$ROOT/packaging/linux/kget.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/kget.png"
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/kget-gui" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256" "$WORK/appimagetool"
fetch "$RUNTIME_URL" "$RUNTIME_SHA256" "$WORK/runtime"
chmod +x "$WORK/appimagetool"
# Containers have no FUSE: let appimagetool run from its extracted copy.
# On GitHub Actions appimagetool would read GITHUB_REPOSITORY, embed update
# information and write a .zsync file. KGet does not publish .zsync files
# (yet), so build without update information.
env -u GITHUB_REPOSITORY APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$WORK/appimagetool" \
    --runtime-file "$WORK/runtime" "$APPDIR" "$OUT/KGet-${VERSION}-x86_64.AppImage"
for z in "$OUT"/*.zsync; do
    [ -e "$z" ] || continue
    echo "warning: removing unexpected $z" >&2
    rm -f "$z"
done

ls -la "$OUT"
