#!/bin/bash
#
# Build KGetMini for the iOS simulator, install it and check that it downloads
# a file: progress arrives, and the saved file is equal to the one served.
#
# Usage: mobile/ios/run-simulator.sh [--build-only]
#   CARGO_TARGET_DIR  Rust build directory (default: target)
#   KGET_SIM_SET      directory for the simulated devices (default: Xcode's)
#
# Needs Xcode with an iOS simulator runtime (xcodebuild -downloadPlatform iOS)
# and `rustup target add aarch64-apple-ios-sim`. Apple silicon only.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$ROOT"

TRIPLE=aarch64-apple-ios-sim
APP_ID=io.github.davimf721.kget.mini
DEVICE="KGet Mini"
MIN_IOS=17.0
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
case "$TARGET_DIR" in /*) ;; *) TARGET_DIR="$ROOT/$TARGET_DIR" ;; esac
WORK="$TARGET_DIR/ios-mini"
APP="$WORK/KGetMini.app"

echo "==> Building the engine"
"$ROOT/scripts/gen-bindings.sh" swift
IPHONEOS_DEPLOYMENT_TARGET=$MIN_IOS \
    cargo build -p kget-ffi --lib --release --target "$TRIPLE"

echo "==> Building the app"
rm -rf "$WORK"
mkdir -p "$APP"
cp "$HERE/Info.plist" "$APP/"
# What Xcode fills in for a real iPhone.
plutil -replace CFBundleIdentifier -string "$APP_ID" "$APP/Info.plist"
plutil -insert CFBundleSupportedPlatforms -json '["iPhoneSimulator"]' "$APP/Info.plist"
xcrun --sdk iphonesimulator swiftc -O -parse-as-library \
    -target "arm64-apple-ios$MIN_IOS-simulator" \
    -module-name KGetMini \
    -I bindings/swift \
    -Xcc -fmodule-map-file=bindings/swift/KgetFFIFFI.modulemap \
    bindings/swift/KgetFFI.swift "$HERE/KGetMini.swift" \
    "$TARGET_DIR/$TRIPLE/release/libkget_ffi.a" \
    -framework Security -framework SystemConfiguration -framework CoreFoundation -lz \
    -o "$APP/KGetMini"
codesign --force --sign - "$APP"
echo "$APP"
[ "${1:-}" = --build-only ] && exit 0

simctl() { xcrun simctl ${KGET_SIM_SET:+--set "$KGET_SIM_SET"} "$@"; }
[ -n "${KGET_SIM_SET:-}" ] && mkdir -p "$KGET_SIM_SET"

echo "==> Starting the simulator"
device_id() { simctl list devices available | sed -n "s/^ *$DEVICE (\([0-9A-F-]*\)).*/\1/p" | head -1; }
ID="$(device_id)"
if [ -z "$ID" ]; then
    # The first iPhone that the newest iOS runtime supports.
    read -r RUNTIME TYPE < <(simctl list runtimes --json | python3 -c '
import json, sys
found = [r for r in json.load(sys.stdin)["runtimes"] if r["isAvailable"] and r["platform"] == "iOS"]
if not found:
    sys.exit("No iOS simulator runtime: xcodebuild -downloadPlatform iOS")
best = max(found, key=lambda r: [int(n) for n in r["version"].split(".")])
phone = next(t for t in best["supportedDeviceTypes"] if t["productFamily"] == "iPhone")
print(best["identifier"], phone["identifier"])')
    ID="$(simctl create "$DEVICE" "$TYPE" "$RUNTIME")"
fi
SERVER=
cleanup() {
    [ -n "$SERVER" ] && kill "$SERVER" 2>/dev/null
    simctl shutdown "$ID" 2>/dev/null || true
}
trap cleanup EXIT
simctl bootstatus "$ID" -b >/dev/null

echo "==> Downloading in the app"
head -c 20000000 /dev/urandom > "$WORK/sample.bin"
python3 "$HERE/serve.py" "$WORK/sample.bin" 4000000 > "$WORK/port" &
SERVER=$!
for _ in $(seq 50); do [ -s "$WORK/port" ] && break; sleep 0.1; done
simctl uninstall "$ID" "$APP_ID" 2>/dev/null || true
simctl install "$ID" "$APP"
LOG="$WORK/app.log"
simctl launch --terminate-running-process --stdout="$LOG" --stderr="$WORK/app.err" \
    "$ID" "$APP_ID" -url "http://127.0.0.1:$(cat "$WORK/port")/sample.bin" -autostart YES
events() { # how many; 0 without a log
    local n
    n="$(grep -c '^KGET progress' "$LOG" 2>/dev/null)" || true
    echo "${n:-0}"
}
SHOT=
for _ in $(seq 120); do
    # Not at once: the first events arrive while the app is still opening.
    if [ -z "$SHOT" ] && [ "$(events)" -ge 6 ]; then
        simctl io "$ID" screenshot "$WORK/downloading.png" >/dev/null 2>&1 || true
        SHOT=1
    fi
    grep -q -E '^KGET (state completed|error)' "$LOG" 2>/dev/null && break
    sleep 0.5
done
simctl io "$ID" screenshot "$WORK/done.png" >/dev/null 2>&1 || true

FILE="$(simctl get_app_container "$ID" "$APP_ID" data)/Documents/sample.bin"
PROGRESS="$(events)"
if [ ! -s "$LOG" ]; then
    echo "FAIL: the simulator did not write the log of the app: $LOG" >&2
    echo "Build in another folder (CARGO_TARGET_DIR), not in /tmp." >&2
    exit 1
fi
if ! cmp "$WORK/sample.bin" "$FILE" || [ "$PROGRESS" -lt 3 ]; then
    echo "FAIL: $PROGRESS progress events; the app said:" >&2
    tail -5 "$LOG" "$WORK/app.err" >&2
    exit 1
fi
echo "OK: 20 MB downloaded in the app, $PROGRESS progress events, same contents"
echo "Screens: $WORK/downloading.png, $WORK/done.png"
