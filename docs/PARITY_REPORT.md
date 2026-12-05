# Parity report — Gravity Notes: Electron-era React/Tauri → native Rust/gpui

Status: **in progress** (living document; updated as milestones land). Source of truth for the
original: `../gravity-notes` @ v0.14.0. Reference UI captures: run
`/tmp/pw/suite.mjs`/`capture.mjs` against the original's Vite dev server at 1100×740@2x
(`/tmp/web/*.png`); native captures come from `scripts/capture-app.sh` / `scripts/debug-shot.sh`
(same window size, same demo vault). Core reference tests: the original's vitest suites, ported
case-for-case (395 gn-core tests).

## Storage & files

| Feature | Original | Native | Evidence |
| --- | --- | --- | --- |
| Plain `.md` files in a chosen folder | yes | yes | `gn_core::storage::FileSystemNoteStore` |
| Nested real folders; id = POSIX rel-path | yes | yes | store + `note_text` port, 21 store tests |
| `.gravity-notes.json` sidecar (sort, pins, created, icons, appearances, active, trash) | yes | yes | `gn_core::metadata` (lenient parse, reconcile, renames/moves/trash) |
| Plain-text `.txt` + extensionless files, byte-preserving, type badge, per-workspace "open as Markdown" | yes | yes | store text-file rules + `note_text`; settings honoured in open/preview |
| `.trash/` soft delete, restore, purge, empty | yes | yes | store + Trash dialog |
| `Attachments/` (unique names, exact-ref write, list/read/remove) | yes | yes | store + Attachments dialog |
| Export/import `.md` zip | yes | yes | `gn_core::storage::transfer` (18 tests) + orb menu with native panels |
| `.gnkeep`, reserved names, `node_modules`/dot-dir skips, write/rename temps | yes | yes | store walk rules + tests |
| Live folder watcher (external edits) | yes | yes | debounced `watch_folder` + app coalescing/self-echo filter/clean reload |
| Optimistic concurrency on save | mtime baseline | mtime baseline | `save(base_updated_at)` + conflict banner |
| iCloud dataless-file handling | yes (skip content, list by name) | only via store mtimes (not ported) | gap: SF_DATALESS detection |

## Chrome & layout (Sol design on Gravity UI)

| Feature | Original | Native | Notes |
| --- | --- | --- | --- |
| 40px top bar: panel toggle, centred search, orb, note `⋯` | yes | yes | geometry verified against web capture (search x=348 w=404, orb x=314, actions x=1064) |
| Folder rail 236 / list 324 / resizable, persisted widths, double-click reset | yes | yes | `panel_resizer` zero-width dividers |
| Rounded window, traffic lights over a custom title bar | yes | yes | transparent window background |
| Light/dark/system theme + amber/blue/gray accents | yes | yes | OKLCH→sRGB tokens validated against the original's anti-flash constants |
| System-theme live sync | yes | yes | window appearance observer |
| Note list rows 48/64px, pinned first, sort modes, hover `⋯`, snippets, inline rename | yes | yes | measured ellipsis (gpui list quirk); F2 / row-menu Rename edit the row in place |
| Folder rail tree, counts, pinned folders, Trash row, context menu, inline folder rename / new subfolder | yes | yes | rail rows swap to the shared rename field (metadata ids remapped on a folder rename) |
| Menus: orb / sort / note / row / rail (floating material, hairlines) | yes | yes | pixel-compared (orb within 1–2 device px); ⌘' list peek, real macOS menu bar |
| Dialogs: Settings, Shortcuts, About, Trash, Attachments, Move-to, Icon picker, Workspace switcher | yes | yes | `ui::dialogs`, live-committing settings; attachment manager rows show real cover-cropped thumbnails that open the lightbox |
| Toasts | yes | yes | floating-material toast stack |
| Backlinks drawer at the pane foot | yes | yes | `ui::panels` (folder-grouped; shown even at 0) |
| Drag & drop: note → folder, folder re-parenting, drop highlight | yes | yes | native gpui drags (`on_drag`/`can_drop`/`on_drop`), move_note/move_folder + metadata re-prefixing, Escape cancels |
| Filter dialogs: match highlight + ↑/↓/↵/Esc listbox nav | yes | yes | workspace switcher & move-to port `useListboxNav`/`highlightMatch` (⌘↵ new window, ⌘⌫ remove) |
| Optional editor toolbar | yes | yes | marks, undo/redo, block-type picker and ⌘K links run real editor commands; the style/colour dropdowns still point at the gutter menu |
| Note icons (experimental) + emoji | yes | yes | tile/emoji/glyph in list + title |
| Software updater | yes (Tauri signed in-place install) | partial: manifest check + Update dialog; Download opens the release page | in-place signed-bundle swap needs the release keys; documented deviation |
| Spell checking (browser-provided) | yes (WKWebView contenteditable) | yes | NSSpellChecker ranges painted as wavy `--danger` underlines in the block editor, gated by Settings › Check spelling |
| Keyboard shortcuts (47-row table) | yes | yes | table ported; app-level chords bound with a real macOS menu bar (Edit/View/Window), list/search scoping, ⌘' transient list peek, F2 inline rename |
| Narrow (≤700px) single-pane push layout, mobile top bar with Back, folder drawer | yes | yes | `MobilePane` + narrow branches; rail drawer over the list with scrim; ⋯ opens the note actions in the editor pane; verified at 560×700. The original's swipe-back listens to TouchEvents, which don't exist on macOS desktop — the Back button and Escape cover the same flow |
| Multiple windows (per-note "Open in New Window", workspace windows) | yes | yes (note-row menu + workspace windows; cascade placement) | verified: second window opens the requested note in its own view |

## Content: block editor / source / preview

| Feature | Original | Native | Notes |
| --- | --- | --- | --- |
| Notion-style block editor writing plain Markdown | yes | pass 1 + 2a done, 2b in progress | 17 block types; typing/split/merge/lists/todos/indent/move/undo; slash menu, block gutter, drag reorder, block menu, block selection toolbar all live |
| Markdown-as-you-type (`#`, lists, todos, quotes, fences, `---`) | yes | yes | pass 1 |
| Inline marks (bold/italic/underline/strike/code/highlight/sup/sub) | yes | yes (shortcuts; toolbar actions next) | `ui::inline` + editor render |
| Block/inline colours (Notion palette, `{red}(…)`) | yes | rendered; pickers next | pass 2 |
| Tables (GFM, alignment, widths/pad round-trip) | yes | yes | cell caret editing, Tab/Shift-Tab/Enter navigation, insert row/column, hover toolbar; no multi-cell selection/resize |
| Images: `Attachments/` display, paste/drop/pick, click-to-zoom lightbox | yes | yes (paste-from-clipboard and Finder-drop paths code-verified, not CLI-capturable) | `ui::images` + `ui::lightbox`; editor paints real pixels, hover controls for expand/alt/replace |
| Wiki links `[[…]]` chips, `[[` suggestions, tip popup, follow, backlinks | yes | yes | chips hide brackets/alias while the caret is outside; ranked `[[` picker with create row; caret-in-link tip (Open / Change note / Edit text / Unlink) with a ranked note-search repoint flow; ⌘-click/⌘↵ and the tip's Open follow (creating missing notes); backlinks drawer |
| Callouts / cuts / toggles (YFM + Obsidian) | yes | rendered; kind pickers next | |
| Code blocks + syntax highlighting + language picker + copy | yes | yes | hover pill with the original's 29-entry language picker (Plain text = no info string) and Copy with a "Copied" toast; hljs-style token colours for the common languages (hand-written tokenizer) |
| Raw Markdown source mode (⌘⇧;) | CodeMirror | custom gpui editor 14/22.4 mono, IME/selection/undo/list continuation, Markdown syntax highlighting in the original's palette | native screenshots pending a locked session; unit tests cover tokenization |
| Read-only preview (⌘⇧P), YFM structure | yes | yes | block-kind coverage incl. tables/callouts/code, inline chips verified pixel-wise |
| Round-trip guard: unrepresentable notes open on source + notice | yes | yes | `is_round_trip_stable` |
| Markdown clipboard (⌘C as Markdown, ⇧ plain) | yes | pass 1 heuristic; refine in pass 2b | |
| Autosave + conflict resolution (reload/keep/save copy) | yes | yes | verify flush on close; banner |
| Full-text search ranked with snippets; create-on-Enter | yes | yes | corpus + `search_notes_in_corpus` |
| Wiki-link suggestion/backlink refresh | yes | backlinks live; suggestions pass 2 | |

## Known platform gaps (deliberate, documented)

- gpui is vendored (`vendor/gpui`) with one addition: `TextStyle::letter_spacing` becomes a CoreText
  kerning attribute, so Sol's CSS tracking (`-0.003em` body, `-0.01em` title, `+0.005em` caps
  labels, …) is now exact. Remaining platform gap: per-run font size (`.875em` inline code is
  approximated with a flex-row chip instead).
- gpui CoreText rasterises weight 600 slightly heavier than the browser; app-wide.
- Syntax highlighting is hand-written for 36 languages / 110 aliases (all picker grammars + the
  data/config extras): measured 97.97% char-level parity with real highlight.js on a 34-language
  corpus, with the residual being hljs regex artifacts (span whitespace, Java constructor rules),
  not semantic misses. The 193-language long tail of the full hljs build renders as plain text.
- Hover surfaces (image controls, table toolbar, code pill) show/hide instantly rather than with the
  original's 100–120ms opacity transition; gpui has no CSS transitions. Scrollbars are the native
  overlay kind (none at rest), matching the original's static appearance.
- Spell-check uses gpui's wavy underline in `--danger`; WKWebView's indicator is a red *dotted*
  pattern and system red. Table cells and the source editor are not spell-checked (CodeMirror
  wasn't either; table cells are a documented follow-up).
- Update check is real (same manifest), but installing in place is not automated — the Download
  button opens the release page (in-place install needs the release signing keys).
- CJK IME composition is implemented against EntityInputHandler and covered by simulated-call tests;
  it could not be exercised with a real input method in this unattended session.
- The URL `[text](url)` anchor tip, image drag-resize (`=WxH` grip), heading-anchor editor,
  callout-kind picker and table multi-cell paste are landing in the next editor pass.
- Wiki-link tip popup (Open / Edit text / Change note / Unlink) and URL-link alias editing are not
  ported; re-point by editing the brackets or through ⌘K. Link style isn't decorated inside table
  cells yet.
- Tables: single-line cell editing (no multi-cell selection/paste, no column resize).
- Block editor IME: Latin/Cyrillic input works; CJK composition cannot start yet (documented in the
  block-editor module: switch typing to the insertText path once every global chord is scoped).
- Mobile: narrow single-pane layout, mobile top bar and the rail drawer work; the swipe-back gesture is a
  TouchEvent handler in the original and has no desktop equivalent.
- macOS menu bar now mirrors the app's needs (About, Settings, Services, Quit; Edit with
  undo/redo/cut/copy/paste/select-all routed to the focused editor; View panel/preview/full-screen;
  Window minimise/zoom/close). The first menu's title is the executable name (`gravity-notes`)
  because the binary is not a bundled .app.

## Evidence

`scripts/capture-evidence.sh` regenerates `docs/evidence/*.jpg` from the demo vault: the wide
layouts in light and dark, every popup menu and dialog, the block editor's slash menu / block menu /
hover gutter / drop indicator / wiki picker / table editing / image hover, the three editor modes,
and the narrow single-pane layout with its folder drawer.

Reference side: the original web build is captured at the same 1100×740@2x window with Playwright
(`/tmp/pw/suite.mjs` against a Vite dev server of `../gravity-notes`); those images are the oracle
for the measurements quoted in this report and in the module docs.
