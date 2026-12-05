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
# Extra fixture for the editor surfaces.
cat > "$GN_DATA_DIR/demo-vault/Evidence Note.md" <<'EOF'
# Evidence checklist  {#release}

A code block to hover:

```ts
export const answer: number = 42;
```

[Design notes](https://example.com/design) and a wiki link: [[Welcome to Gravity Notes]].

> [!warning] Heads up
> Watch the migration before shipping.

| Tool | Status |
| --- | --- |
| Editor | done |

![Storage diagram](Attachments/diagram.png)

Ths sentense has mispeled words.
EOF
# Pass-7 editor fixtures: bare-URL decoration and table-cell spell checking. Separate notes so a
# capture never inherits the other surface's hover/focus state.
cat > "$GN_DATA_DIR/demo-vault/Bare URL Decoration.md" <<'EOF'
# Bare URL decoration

Bare URLs are links without markup: see https://example.com/a. Then (at https://example.com) and
https://en.wikipedia.org/wiki/Foo_(bar), ok. A bold one **https://example.com/bold** still links.

Not decorated: `https://code.example/x` (code), [Design notes](https://example.com/design) (a real
link) and [[https://wiki.example]] (a note link).

Two in a row: https://a.example/x and https://b.example/y. A trailing slash https://c.example/ is
still a URL; a bare scheme https:// plus text stays text.
EOF
cat > "$GN_DATA_DIR/demo-vault/Table Spellcheck.md" <<'EOF'
# Table spell check

| Word | Meaning |
| --- | --- |
| quikc | a misspelled word |
| brownn | another misspelled word |
| speling | one more misspelled word |
EOF
cargo build -q

shoot() { # name, GN_DEBUG script, extra env (GN_BLOCK_DEBUG), width, height, wait
  local name="$1" script="$2" block_env="$3" w="$4" h="$5" wait="$6"
  pkill -x gravity-notes 2>/dev/null || true
  sleep 0.4
  GN_WINDOW_SIZE="${w}x${h}" GN_BLOCK_DEBUG="$block_env" GN_DEBUG_DELAY_MS="${GN_DEBUG_DELAY_MS:-4200}" \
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
# Pass-4/5 editor surfaces (need the fixture note the script creates below).
shoot 20-code-toolbar   "theme:light,openid:Evidence Note.md" "codetoolbar"  1100 900 5000
shoot 21-language-picker "theme:light,openid:Evidence Note.md" "langpicker"  1100 900 5000
shoot 22-wiki-tip       "theme:light,openid:Evidence Note.md" "wikitip"      1100 900 5000
shoot 23-image-resize   "theme:light,openid:Evidence Note.md" "imageresize"  1100 900 5000
shoot 24-anchor-editor  "theme:light,openid:Evidence Note.md" "anchormenu"   1100 900 5000
shoot 25-link-tip       "theme:light,openid:Evidence Note.md" "linktip"      1100 900 5000
shoot 26-table-paste    "theme:light,openid:Evidence Note.md" "tablepaste"   1100 900 5000
# Drag & drop + dialog listbox UX.
shoot 27-drag-note      "theme:light,rail,dragnote:Work" "" 1100 740 5000
shoot 28-drag-folder    "theme:light,rail,dragfolder:Recipes>Work" "" 1100 740 5000
shoot 29-move-to        "theme:light,dialog:moveto,moveto:Work" "" 1100 740 5000
shoot 30-workspaces     "theme:light,dialog:workspaces,workspaces:demo" "" 1100 740 5000
# Software update sheet (state injected; the real check needs network).
shoot 31-update         "theme:light,updatestate:available,dialog:update" "" 1000 760 5200
# Spell-check underlines on a scratch note.
shoot 32-spellcheck     "theme:light,spellcheck,openid:Evidence Note.md" "" 1100 900 5000
shoot 33-spellcheck-dark "theme:dark,openid:Evidence Note.md" "" 1100 900 5000
shoot 34-spellcheck-off "theme:light,spellcheck,spellcheck,openid:Evidence Note.md" "" 1100 900 5000
# Pass-7 editor leftovers: bare-URL decoration and table-cell spell checking.
# 38 toggles the preference on (it is off at this point in the sequence); 39 inherits it. The extra
# `spellcheck` command delays the `openid` by one script step, so these two wait a little longer for
# the note to open before the capture (5000 was racy on a cold data load).
shoot 36-url-decoration "theme:light,openid:Bare URL Decoration.md" "urls" 1100 900 5000
shoot 37-url-decoration-dark "theme:dark,openid:Bare URL Decoration.md" "urls" 1100 900 5000
shoot 38-table-spellcheck "theme:light,spellcheck,openid:Table Spellcheck.md" "cellspell" 1100 900 6000
shoot 39-table-spellcheck-dark "theme:dark,openid:Table Spellcheck.md" "cellspell" 1100 900 6000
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
