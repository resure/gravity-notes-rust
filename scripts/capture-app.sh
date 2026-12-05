#!/bin/bash
# Launch the debug build, wait for the window, capture THAT window (even if occluded) and save it.
# Usage: scripts/capture-app.sh [output.png]
set -euo pipefail
OUT="${1:-/tmp/gn-window.png}"
cd "$(dirname "$0")/.."
# Never steal focus from whatever the developer is doing.
export GN_NO_FOCUS=1
# Keep test runs away from the user's real app data: vaults + state live under target/.
if [ -z "${GN_DATA_DIR:-}" ]; then
  export GN_DATA_DIR="$(pwd)/target/capture-data"
fi
cargo build -q 2>/dev/null
pkill -x gravity-notes 2>/dev/null || true
sleep 0.5
./target/debug/gravity-notes > /tmp/gravity-notes.log 2>&1 &
sleep 3
swiftc -O /tmp/winlist.swift -o /tmp/winlist 2>/dev/null || true
LINE=$(/tmp/winlist | head -1)
if [ -z "$LINE" ]; then echo "no window found" >&2; cat /tmp/gravity-notes.log >&2; exit 1; fi
ID=$(echo "$LINE" | sed -E 's/^id: ([0-9]+).*/\1/')
screencapture -x -o -l "$ID" /tmp/gn-window-full.png
/Users/resure/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/python/bin/python3 - "$OUT" <<'PY'
import sys
from PIL import Image
img = Image.open('/tmp/gn-window-full.png')
# `screencapture -l` returns the window at 2x on Retina; the crop is already the window.
img.convert('RGB').save(sys.argv[1])
print(f"saved {sys.argv[1]} {img.size}")
PY
