#!/bin/bash
# Launch the debug build, wait for the window, capture it exactly (logical bounds from CGWindowList),
# and save a PNG cropped to the window. Usage: scripts/capture-app.sh [output.png]
set -euo pipefail
OUT="${1:-/tmp/gn-window.png}"
cd "$(dirname "$0")/.."
cargo build -q 2>/dev/null
pkill -f "target/debug/gravity-notes" 2>/dev/null || true
sleep 0.5
./target/debug/gravity-notes > /tmp/gravity-notes.log 2>&1 &
sleep 3
swiftc -O /tmp/winlist.swift -o /tmp/winlist 2>/dev/null || true
BOUNDS=$(/tmp/winlist | head -1)
if [ -z "$BOUNDS" ]; then echo "no window found" >&2; cat /tmp/gravity-notes.log >&2; exit 1; fi
screencapture -x /tmp/gn-full.png
/Users/resure/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/python/bin/python3 - "$OUT" <<'PY'
import sys, subprocess, re
from PIL import Image
line = subprocess.check_output(['/tmp/winlist']).decode().strip().split('\n')[0]
m = re.search(r'X: ([\d.]+) Y: ([\d.]+) Width: ([\d.]+) Height: ([\d.]+)', line)
x, y, w, h = map(float, m.groups())
img = Image.open('/tmp/gn-full.png')
scale = round(img.size[0] / 2560.0)
if scale < 1: scale = 1
box = (int(x*scale), int(y*scale), int((x+w)*scale), int((y+h)*scale))
img.crop(box).save(sys.argv[1])
print(f"saved {sys.argv[1]} from {box} scale={scale}")
PY
