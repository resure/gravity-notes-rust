# Port status — end of day 1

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
