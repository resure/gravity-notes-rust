#!/bin/bash
# Launch the debug build with a GN_DEBUG script, wait for it to apply, capture the window.
# Usage: scripts/debug-shot.sh "<GN_DEBUG script>" [output.png] [wait-ms]
set -euo pipefail
SCRIPT="${1:-}"
OUT="${2:-/tmp/gn-debug.png}"
WAIT="${3:-2400}"
cd "$(dirname "$0")/.."
# Never steal focus from whatever the developer is doing.
export GN_NO_FOCUS=1
# Keep test runs away from the user's real app data: vaults + state live under target/.
if [ -z "${GN_DATA_DIR:-}" ]; then
  export GN_DATA_DIR="$(pwd)/target/capture-data"
fi
# First run (or after a clean): lay down the fixture vault the captures expect.
if [ ! -d "$GN_DATA_DIR/demo-vault" ]; then
  bash scripts/make-demo-vault.sh >/dev/null
fi
cargo build -q 2>/dev/null
pkill -x gravity-notes 2>/dev/null || true
sleep 0.5
GN_DEBUG="$SCRIPT" ./target/debug/gravity-notes > /tmp/gravity-notes-debug.log 2>&1 &
sleep 0.5
sleep "$(awk "BEGIN {print $WAIT/1000}")"
swiftc -O /tmp/winlist.swift -o /tmp/winlist 2>/dev/null || true
LINE=$(/tmp/winlist | head -1)
if [ -z "$LINE" ]; then echo "no window found" >&2; tail -20 /tmp/gravity-notes-debug.log >&2; exit 1; fi
ID=$(echo "$LINE" | sed -E 's/^id: ([0-9]+).*/\1/')
screencapture -x -o -l "$ID" /tmp/gn-debug-full.png
/Users/resure/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/python/bin/python3 - "$OUT" <<'PY'
import sys
from PIL import Image
img = Image.open('/tmp/gn-debug-full.png')
img.convert('RGB').save(sys.argv[1])
print(f"saved {sys.argv[1]} {img.size}")
PY
