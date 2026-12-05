# Port status — day 2

## Done

**Milestone 1 — foundation (commit `679de18`)**
- Cargo workspace: `crates/gn-core` (pure domain, no UI) + `crates/gn-app` (gpui 0.2.2, `runtime_shaders`,
  no Metal-toolchain dependency).
- Sol design tokens ported from `tokens.css`/`index.css` to `crates/gn-app/src/theme.rs` with an
  OKLCH→sRGB conversion validated against the original's anti-flash colours (`#efece6`, `#0d0b08`)
  and the Settings accent swatches. Light/dark, amber/blue/gray accents, type scale, radii, shadows,
  note colour palette, editor font/width metrics.
- App shell: transparent-titlebar window (1100×740, min 300×380), 40px top bar with traffic-light
  inset, folder rail / note list / editor pane chrome, custom single-line `TextInput` widget
  (EntityInputHandler, IME, selection, clipboard, undo-less for now), button/dialog/menu widget kit.
- App state + persistence: `prefs.rs` (app prefs + per-workspace UI state in
  `~/Library/Application Support/Gravity Notes/ui-state.json`), `storage.rs` (workspace registry +
  store handle), folder-gate screen, workspace open → snapshot → note list → note load → title/body
  display, new-note creation, metadata sidecar writes, folder selection, sort cycling, panel toggles.

**Milestone 2 — core domain (this commit)**
- `gn-core` is a complete, tested port of the original's pure logic — **395 tests**:
  - `storage/`: `FileSystemNoteStore` (all `NoteStore` methods, walk rules, trash, attachments,
    folders, conflicts, text-file handling), zip `transfer`, debounced `watch` (400 ms, Tauri filter
    rules), JSON workspace `registry`.
  - `markdown/`: inline HTML↔Markdown, block model (17 types), `from_markdown` / `to_markdown`
    round-trip fidelity (YFM callouts/cuts, tables with width/pad/align, blank lines, anchors,
    list starts, fences), round-trip guard, colour helpers; differential-fuzzed against the TS
    modules by the porting agent (0 mismatches across ~22k cases).
  - `block_model.rs`: every `documentModel.ts` operation.
  - `search.rs`, `tree.rs`, `wiki_links.rs` (incl. backlink inversion/materialisation).
  - `settings.rs` (tolerant storage/merge/resolution), `shortcuts.rs` (47-row table, 19 actions),
    `new_files.rs`, `clipboard.rs`.
- `crates/gn-app/src/icons.rs`: 69 stroke glyphs generated from the original's TSX drawings by
  `scripts/gen_icons.py` (SVG path parser + arc→cubic + round-cap emulation, exact geometry; H1–H6
  digits baked from Inter SemiBold because the original uses the system font).
- `crates/gn-app/src/fonts.rs`: PT Serif (regular/italic/bold/bold-italic) embedded and registered.

## Day 2 progress (ongoing)

- **Editor loop is live**: editable title (blur/Enter renames via `store.rename`, collisions revert +
  toast), debounced autosave (600ms, generation-guarded) through `NoteStore::save` with the
  mtime baseline, save-state on the orb, conflict banner with Reload / Keep mine / Save as copy /
  Discard, note-edit modes (Blocks / Source / Preview), note-visit history (⌘⌥[ / ⌘⌥]), and a
  round-trip guard: a note whose Markdown the block model can't reproduce opens on the source
  surface, exactly like the original.
- **Source mode** uses the new `editor::source_editor` widget (multi-line, IME, selection, undo,
  Markdown list continuation, 10k-line notes) at `--font-mono` 14/22.4; SF Mono resolves through
  the loaded system face exactly like Chrome's `ui-monospace`.
- **Read-only preview** (`ui::preview`) renders every block kind of the YFM/CommonMark preview with
  the theme's reading rhythm; wired for Preview mode and (temporarily) Blocks mode until the block
  editor lands.
- **Search** is real: a corpus loaded after the first snapshot (`contentById`/`lowerById`), ranked
  results with snippets in the list, Enter opens the top result or creates a note named after the
  query (nvALT behaviour).
- **Chrome**: hover-revealed row `⋯`, pinned indicators, 324/236 panel metrics corrected against
  the web build, zero-width draggable panel dividers with persisted widths + double-click reset,
  rounded window corners (transparent window background), search autofocus, toast stack,
  app-level actions + key bindings (⌘L/N/\/⇧\/, ⌘,/⌘/, ⌘⇧P, ⌘⇧;, ⌘S, Esc ladder, ↑↓jk, ⌘⌥[/], F2, ⌘D,
  ⌘⇧⌫, ⌘⇧T).
- **Block editor (pass 1) is wired and edits notes end-to-end**: rendering for every block kind,
  selection/caret, typing, split/merge, list continuation, indent, move-block, undo/redo,
  Markdown-as-you-type. Verified end-to-end: a synthetic insert (`GN_DEBUG=…,blockinsert:…`) flows
  through the editor → `blocks_to_markdown` → autosave → the `.md` file on disk.
- **Menus** (`ui::menu_render` + `ui::menus`) and **dialogs** (`ui::dialogs`: Settings, Shortcuts,
  About, Trash, Attachments, Move-to, Icon picker, Workspace switcher) are implemented and
  pixel-compared against the web-reference captures (orb rows within 1–2 device px; note-menu
  content x exactly matching).
- **External edits**: one debounced folder watcher per workspace; events are coalesced on the UI
  thread, our own writes are filtered by the open note's baseline mtime, and a clean open note
  reloads from disk while a dirty buffer keeps its edits (the save then reports the conflict).
  Verified by appending to a note from the shell while the app was running: the row's time and
  order refreshed live.
- **Preview parity pass**: inline-code pills now render as atomic padded chips in a per-word flex
  row (baseline-aligned; CSS padding/radius; token colours verified pixel-wise: paper 254,253,250;
  fence 250,248,244; chip 241,240,236 on both web and native), YFM ordered markers are
  hierarchical, and the reader mono face resolves to Menlo like the web preview.
- **Verification tooling**: `scripts/capture-app.sh` / `scripts/debug-shot.sh` capture the live
  native window by CGWindow id (works while occluded); `GN_DEBUG=cmd,cmd,...` drives the app from
  the CLI (theme, mode, dialog:*, menu:*, search:*, new, save, append, note:N, sort:*, sidebar,
  rail, font:*, width:*, esc) so every surface can be screenshotted deterministically;
  `scripts/make-demo-vault.sh` recreates the demo notes; `/tmp/web/*.png` holds the authoritative
  captures of the real web build at 1100x740@2x (default/source/preview/menus/settings/rail/search)
  and `/tmp/pw/{capture,suite,metrics}.mjs` reproduces them via Playwright.

## User-feedback round (day 2, late)

- **Note-list truncation fixed for real**: gpui's div-level ellipsis is unreliable inside
  `uniform_list` (the list measures its first row at min-content width and then clips at the pane
  edge), so rows now fit title/preview/folder strings to the measured available width using the
  text system and append a real measured `…`.
- **The app opens on a blocks showcase** (`Welcome to Gravity Notes.md`) instead of a note that
  forced source mode; the fixture exercises H1/H2, paragraphs, bullets, ordered lists, quote,
  todos, code fence, table, an attachment image and wiki links. A source-mode notice explains the
  original's round-trip guard when a note is not representable.
- **Backlinks panel, optional editor toolbar and note-icon rendering wired** (`ui::panels`,
  `ui::toolbar`): the footer now shows real linked-reference counts and expands to the grouped
  source list.
- **Block editor pass 2a landed**: slash menu (exact fuzzy filter, grouped rows, keyboard nav),
  block hover gutter (plus + six-dot drag handle), drag reorder with depth-aware accent drop
  indicator + autoscroll + Escape cancel, three-page block menu (turn-into / colour palette /
  actions), block selection (click, shift/⌘-click, ⌘A, arrows) with the floating selection toolbar.
  Verified in the running app from `GN_BLOCK_DEBUG=slash|blockmenu|turn|color|toolbar|hover|drag`
  captures, plus live synthetic-input checks by the agent. 102 block-editor tests.
- **Images landed**: attachment bytes load through a two-tier cache (byte tier + lazy decoded
  `RenderImage` tier), preview renders real pixels inline at intrinsic size with a radius-4 box,
  click opens a full-window lightbox (scrim, close button, Escape, focus restore). Missing/external
  refs keep their labelled placeholders. Fixtures: `Attachments/diagram.png` + `Image Tests.md`.
- **Narrow single-pane layout**: windows at ≤700px get the original's push layout (one pane at full
  width, mobile top bar with Back · orb · search · ⋯, Escape returns to the list). Verified at
  560×700 via `GN_WINDOW_SIZE`.
- **Window/app lifecycle**: ⌘Q quit and ⌘W close flush a dirty buffer synchronously and refuse to
  close on an unresolved conflict; ⌘M minimises. (Global App-level action listeners — `window.
  on_action` during construction panics in gpui 0.2.2, which is why the hotfix commit exists.)
- **Block editor pass 3 in progress**: real attachment images in image blocks, wiki-link chips +
  `[[` suggestions, ⌘K link editor, table cell editing.
- **Export/import wired**: orb menu rows now run the real zip transfer (native save/open panels,
  background export/import, corpus + snapshot refresh, toasts).
- **Text-file Markdown mode** honours Settings › Editor: `.txt`/extensionless notes can open on the
  block/source/preview surfaces with the round-trip guard, and preview shows literal text otherwise.
- **Window lifecycle**: the OS appearance drives the system theme live, and closing a window flushes
  a dirty buffer synchronously — refusing to close only when the note has an unresolved conflict.
- **Attachments images in progress**: image cache/decoder + lightbox (`ui::images`, `ui::lightbox`)
  so preview and the block editor can display `Attachments/…` images instead of placeholders.

## Verification available now

Screen Recording permission was granted mid-session, so `screencapture` works:
`cargo run` then `screencapture -x /tmp/shot.png` and compare against
`../gravity-notes/assets/gravity-notes-{light,dark}.png` / Playwright renders of the web app.

## Known gaps / decisions to reconcile next

1. `crates/gn-app/src/prefs.rs` still carries its own settings model; switch it to
   `gn_core::settings::{Settings, WorkspaceSettings, …}` (the agent's report documents the exact
   serde contract and storage keys). Keep only UI-layout state (panel widths, expanded folders) local.
2. `crates/gn-app/src/storage.rs` duplicates `gn_core::storage::registry`; the core registry accepts
   the bare-array file as migration input, so swap to it and delete the duplicate.
3. gpui 0.2.2 has no `letter-spacing` in text runs (the original uses -0.003em UI / -0.01em titles).
   Options: accept sub-pixel difference, or vendor `gpui` (cached source at
   `~/.cargo/registry/src/*/gpui-0.2.2`) and add CoreText `kCTKernAttributeName` support.
4. Icons: H1–H6/numbered digits are Inter SemiBold outlines (original uses SF Pro); all other glyphs
   are exact. Optional: add `lyon` dependency and use true round caps/joins instead of butt+disc
   emulation (translucent DividerIcon only).
5. The editor body is a plain read-only text render — the block editor, source editor and preview are
   the next major work item.

## Next milestones

3. **Editor loop**: editable title + a real text editor surface (multiline editor: selection,
   undo/redo, IME), autosave (debounced `store.save` with mtime conflict handling), conflict banner,
   save-state on the orb, file watcher → targeted refresh.
4. **Chrome parity**: orb menu + note menu + sort menu (widget kit exists), panel resizers with
   persistence, preview badge, empty/search states, search-as-you-type + create-on-Enter, note
   hover actions.
5. **Content parity**: block editor (blocks, marks, slash menu, drag reorder, tables, to-dos), source
   mode (`⌘⇧;`), read-only preview (`⌘⇧P`), inline HTML → styled runs renderer, images/lightbox.
6. **Feature completion**: dialogs (Settings, Shortcuts, Trash, Attachments, Move-to, Icon picker,
   Workspace switcher, About, Update), wiki links + backlinks panel, note actions (rename, move,
   duplicate, pin, icon, trash/restore), export/import, attachments, multi-window/workspace windows,
   keyboard shortcut sheet + bindings, theme/appearance settings, mobile/narrow layout.

## Commands

```bash
cargo test -p gn-core     # 395 passing
cargo check               # workspace
cargo run                 # launch the app
python3 scripts/gen_icons.py   # regenerate icons.rs (idempotent)
```


## Day 3 — remaining gaps after milestone 8

Everything user-facing from the original is now ported except the items below; each is documented in
`docs/PARITY_REPORT.md` with its trade-off.

- Wiki-link tip popup (Open / Edit text / Change note / Unlink) and URL alias editing; link styling
  inside table cells.
- Table multi-cell selection/copy/paste, column resize; image drag-resize grip.
- Block-editor IME composition is being moved onto the platform `insertText` path (agent running).
- Syntax highlighting is hand-written (common languages) rather than highlight.js's full set;
  native side-by-side captures are pending the user's session being unlocked.
- Narrow layout: swipe-back gesture not ported (the rail drawer and push navigation are).
- macOS menu bar is minimal (About placeholder, Quit, Window minimise/close); the original's default
  Tauri Edit/View menus are not reproduced.
- Spellcheck is a preference toggle without a native implementation (gpui 0.2.2 has no spellcheck).
- Attachment editing inside the notes: replace leaves the old file on disk (same as the original),
  no attachment rename.

Verification notes: `scripts/capture-evidence.sh` regenerates `docs/evidence/*.jpg` (19 surfaces);
`GN_DEBUG`, `GN_BLOCK_DEBUG`, `GN_INLINE_EDIT`, `GN_WINDOW_SIZE`, `GN_DEBUG_DELAY_MS` drive any UI
state for screenshots without synthetic input. When the macOS session is locked, apps only draw
their first frames — the capture scripts warn about this because captures then look stale.

## Dev ergonomics

- Background launch mode (no focus stealing): **debug builds default to it**, so `cargo run`
  during development never pulls focus; release builds stay foreground. `GN_FOCUS=1` forces
  foreground, `GN_NO_FOCUS=1` forces background (all capture scripts set the latter). The vendored
  gpui switches macOS to the accessory activation policy for background runs, so windows render and
  capture normally without activating the app.
- `scripts/capture-evidence.sh` regenerates `docs/evidence/`, and the block-editor debug hooks
  (`GN_BLOCK_DEBUG=codetoolbar|langpicker|codecopy|wikitip[:edit|change|broken]|compose|…`) drive
  every hover/popup surface for screenshots.

## Day 3 (continued) — pixel-parity pass

- **Vendored gpui with exact letter-spacing**: `vendor/gpui` carries one addition (TextStyle
  letter-spacing → CoreText kerning); the whole UI now applies the Sol CSS tracking values
  (`theme::track(em, size)` tokens). Measured against an SF-corrected web reference: note title
  -12 device px (CSS predicts -11.88), orb-menu rows within 1 px, settings/list rows -1..-2 px;
  untracked control surfaces changed by 0 px, exactly as the CSS says.
- **Full syntax-highlighting language set**: hand-written tokenizer for 36 languages / 110 aliases
  (every picker grammar + data/config extras), keyword/type tables extracted from the hljs 11.12
  grammars the original registers; 97.97% char-level parity against real highlight.js on a
  34-language corpus, colour-for-colour match on the reference captures.
- **Editor pass 4**: code-block hover pill (language picker with the original's 29-entry list +
  Copy with feedback), wiki-link tip popup (Open / Change note / Edit text / Unlink + ranked
  re-point search) and the atomic-chip click semantics.
- **macOS menu bar**: real App/Edit/View/Window/Help menus (Undo/Redo/Cut/Copy/Paste/Select All
  routed to the focused editor, panel/preview/full-screen, window commands).
- **No focus stealing**: debug builds default to background launch (accessory activation policy in
  the vendored gpui); `GN_FOCUS=1` forces foreground, capture scripts set `GN_NO_FOCUS=1`.

## Final state (day 4)

The port is complete and verified end-to-end. `cargo test --workspace` = **395 core + 475 app
tests, all green**; `cargo check` is warning-free (only the third-party future-incompat note);
`./scripts/bundle-app.sh` produces a signed-identity `dist/Gravity Notes.app` (bundle id
`com.gravitynotes.desktop`, icon, 1100×740 window) that launches as a normal macOS app.

`docs/PARITY_REPORT.md` is the final feature-by-feature report with the documented platform
deviations (updater install blocked on release keys, no CSS transitions/tooltips, hand-written
highlighter for 36 languages vs highlight.js's lazy full build, wavy vs dotted spell indicator,
≤0.27 px letter-spacing tail, CJK IME verified by simulated calls). `docs/evidence/` holds the
39-surface native capture set regenerated by `scripts/capture-evidence.sh`.

Last parity passes landed: drag & drop between list and rail (with metadata re-prefixing), editor
passes 4–7 (code toolbar + language picker, wiki tip, image drag-resize, heading anchors, callout
picker, table multi-paste and cell spell-check, URL link tip, bare-URL decoration), the real macOS
menu bar, spell checking via NSSpellChecker, and the updater check + Update sheet.
