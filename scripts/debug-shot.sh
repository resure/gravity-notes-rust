#!/bin/bash
# Launch the debug build with a GN_DEBUG script, wait for it to apply, and capture the window.
# Usage: scripts/debug-shot.sh "<GN_DEBUG script>" [output.png] [wait-ms]
set -euo pipefail
SCRIPT="${1:-}"
OUT="${2:-/tmp/gn-debug.png}"
WAIT="${3:-2200}"
cd "$(dirname "$0")/.."
cargo build -q 2>/dev/null
pkill -f "target/debug/gravity-notes" 2>/dev/null || true
sleep 0.5
GN_DEBUG="$SCRIPT" ./target/debug/gravity-notes > /tmp/gravity-notes-debug.log 2>&1 &
sleep 0.5
# wait for the debug script to finish applying
sleep "$(awk "BEGIN {print $WAIT/1000}")"
screencapture -x /tmp/gn-debug-full.png
/Users/resure/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/python/bin/python3 - "$OUT" <<'PY'
import sys, subprocess, re
from PIL import Image
line = subprocess.check_output(['/tmp/winlist']).decode().strip().split('\n')[0]
m = re.search(r'X: ([\d.]+) Y: ([\d.]+) Width: ([\d.]+) Height: ([\d.]+)', line)
x, y, w, h = map(float, m.groups())
img = Image.open('/tmp/gn-debug-full.png')
scale = round(img.size[0] / 2560.0)
if scale < 1: scale = 1
img.crop((int(x*scale), int(y*scale), int((x+w)*scale), int((y+h)*scale))).save(sys.argv[1])
print(f"saved {sys.argv[1]}")
PY
