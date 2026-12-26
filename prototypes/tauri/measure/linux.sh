#!/usr/bin/env bash
# Start time, memory and idle CPU of a desktop app under Xvfb:
#   linux.sh <label> <binary> <window title> [screenshot.png]
# Start: from launch until the window is on screen (both apps show it only
# after their first frame). Memory: PSS (shared pages split between the
# processes that share them) of the app and its children, 8 s after start.
set -euo pipefail
LABEL=$1 BIN=$2 TITLE=$3 SHOT=${4:-}
RUNS=5
tree() { # pid and every descendant
  echo "$1"
  for c in $(pgrep -P "$1" || true); do tree "$c"; done
}
ticks() { for p in $(tree "$1"); do awk '{print $14 + $15}' "/proc/$p/stat" 2> /dev/null || true; done | awk '{s += $1} END {print s + 0}'; }
STARTS=()
for run in $(seq "$RUNS"); do
  KGET_CONFIG_DIR=$(mktemp -d); export KGET_CONFIG_DIR
  T0=$(date +%s%N)
  "$BIN" > /tmp/app.log 2>&1 &
  PID=$!
  for i in $(seq 1500); do
    xwininfo -name "$TITLE" 2> /dev/null | grep -q IsViewable && break
    kill -0 "$PID" 2> /dev/null || { echo "$LABEL ended early"; cat /tmp/app.log; exit 1; }
    [ "$i" = 1500 ] && { echo "$LABEL: no window"; cat /tmp/app.log; exit 1; }
    sleep 0.02
  done
  STARTS+=($((($(date +%s%N) - T0) / 1000000)))
  if [ "$run" = "$RUNS" ]; then
    sleep 8
    KB=0 N=0
    for p in $(tree "$PID"); do
      k=$(awk '/^Pss:/ {print $2}' "/proc/$p/smaps_rollup" 2> /dev/null || echo 0)
      echo "   $(cat "/proc/$p/comm" 2> /dev/null): ${k:-0} kB"
      KB=$((KB + ${k:-0})); N=$((N + 1))
    done
    A=$(ticks "$PID"); sleep 10; B=$(ticks "$PID")
    CPU=$(awk -v d=$((B - A)) -v hz="$(getconf CLK_TCK)" 'BEGIN {printf "%.1f", d / hz / 10 * 100}')
    [ -n "$SHOT" ] && import -window root "$SHOT"
  fi
  kill "$PID"; wait "$PID" 2> /dev/null || true
  sleep 1
done
echo "RESULT linux $LABEL: start ms ${STARTS[*]}; memory $((KB / 1024)) MB in $N processes; idle CPU $CPU% of one core"
