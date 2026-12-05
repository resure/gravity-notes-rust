# Gravity Notes — native Rust/gpui port

A from-scratch native rewrite of the locally-first Markdown notes app
[`../gravity-notes`](../gravity-notes) (Tauri 2 + React/TypeScript). The webview is gone: the same
Sol design system, block editor, plain-file folder format and metadata sidecar are rendered and
edited by [gpui 0.2.2](https://crates.io/crates/gpui) on macOS.

## Run it

```sh
cargo run -p gravity-notes            # debug build (GN_DEBUG harness available)
cargo run -p gravity-notes --release  # release build
```

For a double-clickable app with the real macOS identity (Dock icon, "Gravity Notes" app name,
proper activation), build the bundle:

```sh
./scripts/bundle-app.sh          # release build → dist/Gravity Notes.app
open "dist/Gravity Notes.app"
```

First launch asks for a folder of `.md` files (or creates one). Notes, `.gravity-notes.json`,
`.trash/` and `Attachments/` are exactly the original's on-disk format, so a vault can be shared
between both apps without migration.

## Workspace layout

```
crates/gn-core   pure domain, no UI: folder store + watcher, metadata sidecar, Markdown <-> block
                 model, search ranking, folder tree, wiki links, settings, shortcut table,
                 zip export/import, clipboard conversion — 395 unit tests
vendor/gpui      gpui 0.2.2 with one addition: CSS `letter-spacing` support in the text shaper
                 (TextStyle.letter_spacing → TextRun → CoreText kerning); everything else is upstream
crates/gn-app    the gpui application: window/chrome, note list + rail, block editor, source
                 editor, preview, menus, dialogs, images/lightbox, themes/fonts, persistence
scripts/         demo-vault generator, window capture, debug-shot driver, icon pipeline
docs/            port plan, status log, block-editor design, parity report
```

## Features (parity with the original v0.14.0)

- Folder of plain `.md` files; nested real folders; `.txt`/extensionless files with the
  "open as Markdown" preference; `.trash/` soft delete + restore/purge; `Attachments/`; zip
  export/import; folder watcher for external edits; optimistic-concurrency saves with a conflict
  banner (reload / keep mine / save as copy).
- Notion-style block editor writing plain Markdown: 17 block types, slash menu, hover gutter with
  drag-reorder and block menus, block selection + toolbar, Markdown-as-you-type, marks, cell-level
  table editing, callouts/toggles/cuts, wiki-link chips with a `[[` picker and follow, ⌘K link
  card, real attachment images (paste/drop/pick, alt + replace), inline colours, undo/redo.
- Raw Markdown source mode (⌘⇧;) and a read-only preview (⌘⇧P) with the original's YFM rendering.
- Ranked full-text search with snippets and create-on-Enter; folder rail with pins; note-list
  sorting/pinning/hover actions; linked-references drawer; note icons.
- Light/dark/system themes, three Sol accents, per-note and per-workspace appearance overrides,
  editor fonts, text-width presets, optional editor toolbar.
- Popup menus, eight dialogs, toasts, resizable panels, narrow single-pane layout, multiple
  windows, native image loading with a zoom lightbox, and the original's keyboard table.
- Drag and drop between the note list and folder rail (move into folders, re-parent folders), a real
  macOS menu bar (Edit routes to the focused editor), spell checking via NSSpellChecker, syntax
  highlighting in 36 languages, an update check with the original's Update sheet, and IME support.
- A double-clickable `dist/Gravity Notes.app` bundle with the app icon and identity.

## Tests and verification

```sh
cargo test --workspace     # 395 core + 455 app tests
cargo check
```

**Debug builds launch in the background by default**: `cargo run` opens its window without taking
focus from your terminal/editor (`GN_FOCUS=1 cargo run` forces the normal foreground behaviour).
Release builds are normal foreground apps, and every capture script also sets `GN_NO_FOCUS=1`
explicitly. Mechanically the vendored gpui picks the macOS *accessory* activation policy for these
runs, so ordered-front windows render and stay capturable without activating the app.
Screenshot/behaviour verification without synthetic input events (macOS blocks them in unattended
sessions):

```sh
# Test runs use an isolated data directory (target/capture-data), never your real Gravity Notes data.
./scripts/make-demo-vault.sh                       # deterministic fixture vault
./scripts/capture-app.sh out.png                   # capture the live window
./scripts/debug-shot.sh "theme:dark,mode:preview" out.png 4000
GN_BLOCK_DEBUG=slash ./target/debug/gravity-notes  # block-editor surfaces (menus, drag, hover…)
```

`docs/PARITY_REPORT.md` tracks every feature against the original with evidence and the known
platform gaps (gpui has no letter-spacing/per-run font size/rich-text caret; those deviations are
documented there).

`docs/PARITY_REPORT.md` is the feature-by-feature parity report (with the documented platform
deviations), and `docs/evidence/` holds the 35-surface native capture set that
`scripts/capture-evidence.sh` regenerates.
