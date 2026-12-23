#!/usr/bin/env bash
# Opens the desktop app and checks that it really starts: its window appears
# and it stays alive. Then checks that a second launch hands over to it (one
# app per user) and closes it. Also runs --version and --doctor.
#
#   xvfb-run -a scripts/gui-smoke-test.sh <kget-gui binary>
#
# Needs an X display (CI uses xvfb-run in the ubuntu:22.04 container, with
# Mesa for software OpenGL) and xwininfo (x11-utils). Uses a temporary
# KGET_CONFIG_DIR, so no real configuration or running KGet is touched.
set -euo pipefail

BIN=$(readlink -f "${1:?usage: $0 <kget-gui binary>}")
TITLE="KGet Downloader"
WAIT_WINDOW=60 # seconds; the first frame under software GL can be slow
STAY_ALIVE=5

WORK=$(mktemp -d)
export KGET_CONFIG_DIR="$WORK/config"
mkdir -p "$KGET_CONFIG_DIR"
PID=""
cleanup() {
    if [ -n "$PID" ] && kill -0 "$PID" 2> /dev/null; then
        kill "$PID" 2> /dev/null || true
        wait "$PID" 2> /dev/null || true
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT
fail() {
    echo "FAILED: $*"
    echo "--- kget-gui output"
    cat "$WORK/gui.log" 2> /dev/null || true
    exit 1
}

echo "== $BIN --version"
"$BIN" --version
echo "== $BIN --doctor"
"$BIN" --doctor

echo "== Start the app on $DISPLAY"
"$BIN" > "$WORK/gui.log" 2>&1 &
PID=$!
found=false
for _ in $(seq "$WAIT_WINDOW"); do
    kill -0 "$PID" 2> /dev/null || { wait "$PID" && code=0 || code=$?; fail "kget-gui exited with code $code before its window appeared"; }
    # grep -q would close the pipe early; under pipefail xwininfo could then
    # fail with SIGPIPE (141).
    if xwininfo -root -tree | grep -F "\"$TITLE\"" > /dev/null; then
        found=true
        break
    fi
    sleep 1
done
$found || fail "no window titled '$TITLE' after ${WAIT_WINDOW}s"
echo "ok: window '$TITLE' is open"
sleep "$STAY_ALIVE"
kill -0 "$PID" 2> /dev/null || fail "kget-gui exited within ${STAY_ALIVE}s of opening its window"
echo "ok: still running ${STAY_ALIVE}s later"

echo "== A second launch must hand over to the running app and exit"
if ! timeout 30 "$BIN" "https://example.com/smoke-test.iso" > "$WORK/second.log" 2>&1; then
    cat "$WORK/second.log"
    fail "the second launch did not exit cleanly within 30s"
fi
grep -q "already open" "$WORK/second.log" || { cat "$WORK/second.log"; fail "the second launch did not report the running app"; }
kill -0 "$PID" 2> /dev/null || fail "the first app exited after the second launch"
echo "ok: second launch handed over to the running app"

kill "$PID"
wait "$PID" 2> /dev/null || true
PID=""
echo "All desktop app checks passed"
