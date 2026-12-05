#!/usr/bin/env bash
# Regenerate the parity evidence set under docs/evidence/.
#
# Every surface is driven through the debug harness (synthetic input is blocked in unattended
# sessions). Requires the demo vault and Screen Recording permission; warns when the screen is
# locked because apps then draw only their first frames.
set -euo pipefail
cd "$(dirname "$0")/.."
# Capture runs never take focus (GN_NO_FOCUS makes windows open unfocused).
export GN_NO_FOCUS=1
if [ -z "${GN_DATA_DIR:-}" ]; then
  export GN_DATA_DIR="$(pwd)/target/capture-data"
fi
ROOT="$PWD"
OUT="$ROOT/docs/evidence"
mkdir -p "$OUT"
TMP=$(mktemp -d)

./scripts/make-demo-vault.sh >/dev/null
cargo build -q

shoot() { # name, GN_DEBUG script, extra env (GN_BLOCK_DEBUG), width, height, wait
  local name="$1" script="$2" block_env="$3" w="$4" h="$5" wait="$6"
  pkill -x gravity-notes 2>/dev/null || true
  sleep 0.4
  GN_WINDOW_SIZE="${w}x${h}" GN_BLOCK_DEBUG="$block_env" GN_DEBUG_DELAY_MS="${GN_DEBUG_DELAY_MS:-2600}" \
    ./scripts/debug-shot.sh "$script" "$TMP/$name.png" "$wait" >/dev/null 2>&1 || true
  pkill -x gravity-notes 2>/dev/null || true
}

shoot 01-welcome-light  "theme:light"                    ""  1100 740 5000
shoot 02-welcome-dark   "theme:dark"                     ""  1100 740 5000
shoot 03-preview        "theme:light,openid:Image Tests.md,mode:preview" "" 1100 740 5000
shoot 04-source         "theme:light,mode:source"        ""  1100 740 5000
shoot 05-slash-menu     "theme:light"                    "slash"  1100 740 5000
shoot 06-block-menu     "theme:light"                    "blockmenu"  1100 740 5000
shoot 07-hover-gutter   "theme:light"                    "hover:3"  1100 740 5000
shoot 08-drag-indicator "theme:light"                    "drag:2-3"  1100 740 5000
shoot 09-wiki-picker    "theme:light"                    "wikimenu:Week"  1100 740 5000
shoot 10-table-edit     "theme:light"                    "table:2-1"  1100 740 5000
shoot 11-image-hover    "theme:light,openid:Image Tests.md" "image" 1100 740 5000
shoot 12-orb-menu       "theme:light,menu:orb"           ""  1100 740 5000
shoot 13-note-menu      "theme:light,menu:note"          ""  1100 740 5000
shoot 14-settings       "theme:light,dialog:settings"    ""  1100 740 5000
shoot 15-shortcuts      "theme:light,dialog:shortcuts"   ""  1100 740 5000
shoot 16-attachments    "theme:light,dialog:attachments" ""  1100 740 5000
shoot 17-narrow-list    "theme:light,mobile:list"        ""  560 700 5000
shoot 18-narrow-editor  "theme:light,mobile:editor"      ""  560 700 5000
shoot 19-narrow-drawer  "theme:light,mobile:list,drawer" ""  560 700 5000

# Compress to web-sized JPEGs so the evidence set stays small in the repo.
/Users/resure/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/python/bin/python3 - "$TMP" "$OUT" <<'PY'
import sys, pathlib
from PIL import Image
tmp, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
for png in sorted(tmp.glob("*.png")):
    img = Image.open(png).convert("RGB")
    scale = 1100 / img.width
    img = img.resize((1100, int(img.height * scale)), Image.LANCZOS)
    img.save(out / (png.stem + ".jpg"), quality=82, optimize=True)
    print("wrote", out / (png.stem + ".jpg"))
PY
rm -rf "$TMP"
