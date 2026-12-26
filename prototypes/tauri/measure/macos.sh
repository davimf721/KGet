#!/usr/bin/env bash
# Start time, memory and idle CPU on macOS, like linux.sh:
#   macos.sh <label> <binary>
# Memory: physical footprint of the app plus the WebKit processes that
# started with it (they are not its children on macOS).
set -euo pipefail
LABEL=$1 BIN=$2 RUNS=5
WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
cat > "$WORK/wait.swift" <<'SWIFT'
import CoreGraphics
import Foundation
let app = Process()
app.executableURL = URL(fileURLWithPath: CommandLine.arguments[1])
app.standardOutput = FileHandle.standardError
let start = Date()
try app.run()
while Date().timeIntervalSince(start) < 60 {
  let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
  if list.contains(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == app.processIdentifier
    && ($0[kCGWindowLayer as String] as? Int) == 0 }) {
    print(app.processIdentifier, Int(Date().timeIntervalSince(start) * 1000))
    exit(0)
  }
  usleep(5000)
}
app.terminate()
exit(1)
SWIFT
swiftc -O -o "$WORK/wait" "$WORK/wait.swift"
webkit() { pgrep -f 'com.apple.WebKit.(WebContent|Networking|GPU)' | sort || true; }
STARTS=()
for run in $(seq "$RUNS"); do
  export KGET_CONFIG_DIR="$WORK/config-$run"; mkdir -p "$KGET_CONFIG_DIR"
  webkit > "$WORK/before"
  read -r PID MS < <("$WORK/wait" "$BIN" 2> "$WORK/log")
  STARTS+=("$MS")
  if [ "$run" = "$RUNS" ]; then
    sleep 8
    IDS="$PID $(webkit | comm -13 "$WORK/before" - | tr '\n' ' ')"
    MB=0
    for p in $IDS; do
      m=$(footprint -p "$p" -f bytes 2> /dev/null | awk '/Footprint:/ {for (i = 1; i < NF; i++) if ($i == "Footprint:") print int($(i + 1) / 1048576)}' | head -1)
      echo "   $(ps -o comm= -p "$p" | sed 's|.*/||'): ${m:-?} MB"; MB=$((MB + ${m:-0}))
    done
    cpu() { ps -o cputime= -p "$(echo $IDS | tr ' ' ,)" | awk -F: '{s += $1 * 60 + $2} END {print s}'; }
    A=$(cpu); sleep 10; B=$(cpu)
  fi
  kill "$PID"; sleep 1
done
echo "RESULT macos $LABEL: start ms ${STARTS[*]}; memory $MB MB in $(echo $IDS | wc -w | tr -d ' ') processes; idle CPU $(echo "($B - $A) * 10" | bc)% of one core"
