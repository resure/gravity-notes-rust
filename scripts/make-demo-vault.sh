#!/bin/bash
# (Re)create the demo vault used for visual checks: nine notes in folders, pins, sidecar metadata.
# Usage: scripts/make-demo-vault.sh   (scrubs any edits/trash an agent's test run made)
set -euo pipefail
APP_SUPPORT="${GN_DATA_DIR:-$HOME/Library/Application Support/Gravity Notes}"
VAULT="$APP_SUPPORT/demo-vault"
rm -rf "$VAULT"
mkdir -p "$VAULT"/{Work/Projects/Gravity\ Notes,Recipes,Learning,Travel/Japan\ 2025,Home,Ideas}
cd "$VAULT"
cat > "Learning/SQL Performance Notes.md" <<'EOF'
Notes to myself on why a query is slow and what actually fixes it. Mostly Postgres, but the ideas port.

# Read the plan first

Never guess — ask the planner. `EXPLAIN ANALYZE` runs the query and shows real timings and row counts.

```sql
EXPLAIN ANALYZE
SELECT * FROM orders WHERE customer_id = 42 AND status = 'shipped';
```

What I look for:

- `Seq Scan` on a big table where I expected an index → missing/unused index.
- Estimated rows wildly off from actual rows → stale stats; run `ANALYZE`.
- The most expensive node (deepest / highest `actual time`) is where to spend effort.

# Indexes

A B-tree index turns a full-table scan into a lookup. Index the columns you **filter, join, or sort** on.

```sql
CREATE INDEX idx_orders_customer ON orders (customer_id);

-- composite: leftmost-prefix rule — this serves WHERE customer_id = ?
-- and WHERE customer_id = ? AND status = ?, but NOT status alone.
CREATE INDEX idx_orders_cust_status ON orders (customer_id, status);
```
EOF
cat > "Work/Weekly Review.md" <<'EOF'
Week of 2025-06-16. Solid week overall. Shipped the storage refactor, caught up on reviews, and finally cleared the inbox. Next week: finish the settings migration and start the search ranking work.

Notes: [[Welcome to Gravity Notes]] and [[Recipes/Weeknight Ramen]].
EOF
cat > "Recipes/Weeknight Ramen.md" <<'EOF'
This is what I make when I want ramen but don't want to think.

- 2 packs instant noodles
- 1 egg, soft boiled
- 2 tbsp miso
- garlic, chili oil
- scallions

Boil water, cook noodles, mix miso in a bowl with a little broth, add noodles, top with egg and scallions.
EOF
cat > "Travel/Japan 2025/Tokyo Notes.md" <<'EOF'
Where to actually go once we're there. Mostly food and neighborhoods, not the checklist stuff.

- Tsukiji outer market, early morning
- Kanda for old bookshops
- Shimokitazawa in the afternoon
- Yakitori under the tracks in Yurakucho
EOF
cat > "Travel/Travel Hacks.md" <<'EOF'
Stuff I've learned the annoying way, so I stop learning it again.

- Pack a power strip, not three adapters.
- Screenshot the boarding pass; the app always wants signal at the gate.
- One small bag inside the big bag for dirty clothes.
EOF
cat > "Home/Grocery Staples.md" <<'EOF'
The default shopping list — the stuff I always want in the house.

Eggs, butter, milk, coffee, olive oil, garlic, onions, canned tomatoes, pasta, rice, soy sauce, miso, lemons, apples.
EOF
cat > "Work/Projects/Gravity Notes/Roadmap.md" <<'EOF'
Living roadmap for Gravity Notes. Priorities in order.

1. Storage: plain files, no lock-in.
2. The block editor: Markdown you never think about.
3. Search that feels instant.
4. Windows and workspaces that remember where you were.
EOF
cat > "Inbox.md" <<'EOF'
Dumping ground. Sort this out later.

- Try `EXPLAIN (FORMAT JSON)` for the dashboard query.
- Look into pg_stat_statements for the api-trending endpoint.
- The travel folder naming is inconsistent — fix next weekend.
- Read [[Welcome to Gravity Notes]] first.
EOF
cat > "Ideas/Blog Post Drafts.md" <<'EOF'
Where posts go to marinate. Most never leave.

- "Notes are just files" — the case for plain Markdown in 2025.
- "The database is a folder" — local-first without a sync daemon.
EOF
mkdir -p "$VAULT/Attachments"
echo 'iVBORw0KGgoAAAANSUhEUgAAAeAAAAEsCAIAAACUnPcNAAAFRUlEQVR4nO3dMU4bQRiAURP5GL4OBblEIqX1cWiR4BK48HVcUyHRpkBBFkmsZHfNfEbvVa52Ri6+/TWyd69enp9WAPR8Gb0BAP5MoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogar3gtQ631wteDeBCbbb7Ra5ztcgD+6UZYPFMzw20NAOcKdOzAv2uzktN9QAXbak2Tg/08Q6kGWDxSE78FYc6A5x2HOVpp8Fzf2ZndgY4UyGnBPrtVqDOAKe9dXLCEO2PKgBR/x1o4zPAxwzRJmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBohaj1r4cHs9amk+xma791XDHCZogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBogSaIAogQaIEmiAKIEGiBJogCiBBohaj1p4s92PWhrgIpigAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIGrYK69+fP82ammoubt/GL0FikzQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINELUetfDd/cOopQEuggkaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaKGPW5097gbtTQw383XG1/juZmgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBq2EtjvXES4DQTNECUQANECTRAlEADRAk0QJRAA0QJNECUQANECTRAlEADRAk0QJRAA0QJNECUQANEDXvc6O5xN2pp+BtPwSXFBA0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUcNeGuvtnACnmaABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBrgswR6s92/fjjcXp9hPwCfzeFXLd/6+Y9M0ABRUwJtiAY49/i8wATtoAPgTIWcGOjjW4FGA/zuuI0TxufVanX18vy0yPKTdwDwyRwWauOsQBufAU6bM7nODfQrpxwA78w/VFgm0K9kGmC13HnvkoEGYEH+qAIQJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAq6afbA59tIZ8yuAAAAAASUVORK5CYII=' | base64 -d > "$VAULT/Attachments/diagram.png"
cat > "Image Tests.md" <<'EOF'
Inline image below.

![Storage diagram](Attachments/diagram.png)

An external image and a missing one:

![Remote](https://example.com/photo.png)

![Missing](Attachments/nope.png)
EOF
touch "Image Tests.md"
cat > "Welcome to Gravity Notes.md" <<'EOF'
Welcome — this note shows the block editor writing plain Markdown.

# What this is

Notes are ordinary `.md` files in a folder you own. Everything here round-trips exactly: edit it,
reopen it, or open the same file in another tool.

## Blocks

- Headings, paragraphs, quotes and dividers
- Lists that nest with Tab, and to-dos you can tick
- Code, tables and images

> The app does little, on purpose. There is one box: type.

1. Type to search or create.
2. Press Enter to open the nearest note.
3. Press Esc to step back.

- [x] A finished task
- [ ] A task still to do

```rust
fn main() {
    println!("hello from a fenced code block");
}
```

| Tool | Faithful | Notes |
| --- | --- | --- |
| Block editor | yes | round-trips |
| Source mode | yes | ⌘⇧; |
| Preview | yes | ⌘⇧P |

![Storage diagram](Attachments/diagram.png)

See [[SQL Performance Notes]] for the search-corpus example, and [[Work/Weekly Review]].
EOF
cat > ".gravity-notes.json" <<'EOF'
{
  "version": 1,
  "sort": "updated",
  "pinned": ["Work/Weekly Review.md", "Recipes/Weeknight Ramen.md"],
  "created": {
    "Work/Weekly Review.md": 1750000000000,
    "Recipes/Weeknight Ramen.md": 1750100000000,
    "Learning/SQL Performance Notes.md": 1750200000000
  },
  "icons": {},
  "appearances": {},
  "active": "Welcome to Gravity Notes.md",
  "trashed": []
}
EOF
touch "Welcome to Gravity Notes.md"
touch "Image Tests.md"
t=202511301200
for f in "Learning/SQL Performance Notes.md" "Travel/Japan 2025/Tokyo Notes.md" "Travel/Travel Hacks.md" "Home/Grocery Staples.md" "Work/Projects/Gravity Notes/Roadmap.md" "Inbox.md" "Ideas/Blog Post Drafts.md"; do
  touch -t $t "$f"; t=$((t-45))
done
touch -t 202511300700 "Work/Weekly Review.md"
touch -t 202511300600 "Recipes/Weeknight Ramen.md"
# Registry + UI state (light theme, rail hidden) so the app restores this vault on launch.
mkdir -p "$APP_SUPPORT"
cat > "$APP_SUPPORT/workspaces.json" <<EOF
[{"id":"tauri:$VAULT","path":"$VAULT","label":"demo-vault","lastOpenedAt":1764500000000}]
EOF
cat > "$APP_SUPPORT/ui-state.json" <<EOF
{"prefs":{"theme":"light","accent":"amber","editorFont":"sans","textWidth":"normal","showToolbar":false,"showNoteIcons":false,"checkSpelling":false,"lastActiveWorkspace":"tauri:$VAULT"},"workspaces":{"tauri:$VAULT":{"railOpen":false,"sidebarCollapsed":false,"selectedFolder":null,"railWidth":236.0,"sidebarWidth":324.0,"expandedFolders":[],"editorFont":"default","textWidth":"default","accent":"amber","newFileFolder":"","textFileMode":"default"}}}
EOF
echo "demo vault ready at $VAULT"
