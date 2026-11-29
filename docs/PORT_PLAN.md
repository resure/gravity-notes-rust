# Gravity Notes → Rust/gpui port plan

Source of truth: **`../gravity-notes`** (TypeScript/React/Tauri, v0.14.0). Target: this
repository — a native macOS app built on **gpui 0.2.2** with no webview. The goal is **full
feature parity and pixel-perfect parity** with the original: same folder format, same metadata
sidecar, same Markdown block model, same Sol design values.

Port rule of thumb: **translate, don't reinvent.** For every TypeScript module there is a Rust
module with the same responsibilities, the same edge cases, and the original's vitest cases ported
to `#[cfg(test)]` tests. Comments that explain a subtle rule should be carried over (abbreviated).

## Repository layout

```
crates/gn-core/     pure domain logic — no gpui, no UI, no async runtime required
  src/types.rs        (done) shared types from src/storage/types.ts
  src/note_text.rs    (done) src/storage/noteText.ts
  src/metadata.rs     (done) src/storage/metadata.ts
  src/storage/        NoteStore trait (done) + fs_store / transfer / watch / registry
  src/block_model.rs  Block types + documentModel.ts operations
  src/markdown/       inline.rs, from_markdown.rs, to_markdown.rs, round_trip.rs, color.rs …
  src/search.rs       src/search.ts
  src/tree.rs         src/tree.ts
  src/wiki_links.rs   src/wikiLinks.ts
  src/settings.rs     src/hooks/useSettings.ts (pure parts) + appearance resolution
  src/shortcuts.rs    src/shortcuts.ts
crates/gn-app/      gpui UI (single binary)
  src/theme.rs        (done) Sol tokens: tokens.css + index.css
  src/ui/…            one module per component/CSS file
  src/app.rs          window state + wiring
```

## Milestones

1. ✅ Cargo workspace, Sol theme tokens, 40px top bar / rail / list / editor chrome.
2. Core domain logic (wave 1: store, markdown/block model, search/tree/wiki links, settings+shortcuts).
3. Data wiring: open folder → snapshot → note list / editor buffers / autosave / conflicts.
4. Chrome parity: top bar menus, folder rail, note list (virtualized), panel resizers, dialogs.
5. Content parity: block editor, source (Markdown) editor, read-only preview, images, tables.
6. Feature completion: search-as-you-type + create, wiki links/backlinks, trivia (trash, attachments,
   export/import, workspaces/windows, watcher, settings/theme persistence, shortcuts sheet).
7. Verification: unit tests for every ported module; layout/geometry checks; parity report.

## Shared contracts

These are the interfaces the UI is written against. Keep names stable; if a signature must change,
message the lead (`send_message` to `lead`) before changing it.

### gn-core::block_model (owner: core-markdown)

Mirror of `src/components/blockEditor/types.ts` + `documentModel.ts`:

```rust
pub const MAX_BLOCK_DEPTH: usize = 6;
pub enum BlockType { Text, Heading1, …, Image }          // all 18 values, serde=kebab-case
pub enum BlockColor { Default, Gray, …, RedBackground }   // all 19 values
pub struct ImageData { pub src: String, pub alt: Option<String>, pub width: Option<f64>, pub height: Option<f64> }
pub struct TableData { pub cells: Vec<Vec<String>>, pub header_row: Option<bool>, pub header_column: Option<bool>,
                       pub align: Option<Vec<Option<ColumnAlign>>>, pub widths: Option<Vec<usize>>, pub pad: Option<usize> }
pub struct Block { pub id: String, pub block_type: BlockType, pub html: String, … every field of types.ts }
pub fn uid() -> String;
pub fn new_block(block_type: BlockType, html: &str) -> Block;
pub fn is_editable_type(t: BlockType) -> bool;
// documentModel.ts, snake_case: block_range_ids, expand_block_ids, selection_roots, list_numbers,
// carry_list_starts, normalize_depths, duplicate_block_groups, move_block_subtrees,
// change_block_depth, set_table_cell, add_table_row_data, add_table_column_data,
// delete_table_row_data, delete_table_column_data, paste_table_grid, widest_row
```

**Block content is an inline-HTML string**, exactly like the original (`<strong>`, `<em>`, `<u>`,
`<s>`, `<code>`, `<a href>`, `<br>`, wiki-link chips…), not a structured run list. `markdown/`
converts that HTML ↔ Markdown. The UI parses it into styled spans for rendering.

### gn-core::markdown (owner: core-markdown)

```rust
pub fn markdown_to_blocks(markdown: &str) -> Vec<Block>;
pub fn blocks_to_markdown(blocks: &[Block]) -> String;
pub fn has_unsupported_markdown(markdown: &str) -> bool;
pub fn is_round_trip_stable(markdown: &str, blocks: &[Block]) -> bool;
pub fn inline_markdown_to_html(markdown: &str) -> String;
pub fn inline_html_to_markdown(html: &str) -> String;
pub fn inline_html_to_text(html: &str) -> String;
pub fn inline_html_to_code_text(html: &str) -> String;
pub fn decode_entities(text: &str) -> String;
pub fn escape_markdown_text(text: &str) -> String;
```

### gn-core::search (owner: core-search)

```rust
pub struct NoteScore { pub score: f64, pub … }
pub struct NoteSearchResult { … }            // mirrors src/search.ts
pub fn tokenize_query(query: &str) -> Vec<String>;
pub fn score_note_text(note: &Note, tokens: &[String], …) -> NoteScore;
pub fn build_snippet(text: &str, tokens: &[String]) -> String;
pub fn search_notes(notes: &[Note], query: &str) -> Vec<NoteSearchResult>;
```

### gn-core::tree (owner: core-search)

`FolderRow`, `MoveTargetRow`, `synthesize_folder_paths`, `build_folder_tree`,
`notes_in_folder`, `build_move_targets`, `FolderDisclosureMode` — mirror `src/tree.ts`.

### gn-core::wiki_links (owner: core-search)

`WikiLinkRef`, `extract_wiki_links`, `normalize_target`, `split_wiki_target`,
`wiki_link_target_for`, `copyable_wiki_link_target_for`, `resolve_wiki_link`,
`create_wiki_link_resolver`, `suggest_wiki_targets`, backlink types/functions — mirror
`src/wikiLinks.ts`.

### gn-core::storage (owner: core-store)

`NoteStore` trait + `StoreError` already exist in `src/storage/mod.rs`. Implement
`FileSystemNoteStore::new(root: PathBuf) -> StoreResult<Self>` against `src-tauri/src/lib.rs`
commands + `src/storage/tauriStore.ts` + `fileSystemStore.ts` semantics:

- recursive walk skipping dot dirs/dotfiles, `node_modules`, root `Attachments/`, write/rename
  temp suffixes; notes = `.md` (case-insensitive), plain text `.txt` and extensionless UTF-8 files;
  other files listed separately (full filename, non-editable).
- `.gravity-notes.json` read/write via `metadata.rs`; lenient parse.
- `.trash/` soft delete / list / restore / purge / empty; `.gnkeep` marker; reserved segment rules.
- `Attachments/` write (unique names), write-at, read, list, remove.
- conflict detection via mtime (ConflictError → `StoreError::Conflict`).
- folder create/move (recursive re-home) / remove (only housekeeping files).
- `heads`, `probe`, `snapshot`, `stat`, `reveal` (via `open -R`).
- watcher module `watch.rs`: one debounced notify stream, filter rules = `watch_rel_path` in
  `src-tauri/src/lib.rs` (visible notes, other regular files, existing dirs, vanished paths;
  drop dotfiles/dot dirs/node_modules/root Attachments/temps; >64 paths or watcher error or root
  event → empty vec meaning "refresh everything").
- `transfer.rs`: zip export/import from `src/storage/transfer.ts`, preserving folders, attachments,
  `.gnkeep` markers and file types. `zip` crate is already a dependency.

### gn-core::settings / shortcuts (owner: core-settings)

- `Settings`, `WorkspaceSettings`, `NoteAppearance`, `NewFileSettings`, defaults, tolerant JSON
  parse/merge, `effective_*` resolution helpers — mirror `src/hooks/useSettings.ts` +
  `src/newFiles.ts`. Persistence paths live in the app layer, not here.
- `SHORTCUTS` table (action id, keys pre-formatted for macOS `⌘⌥⇧` display, group, description),
  `shortcut_matches`, `normalize_chord`, `shortcut_chords`, `shortcut_hint`,
  `is_open_in_new_window_chord` — mirror `src/shortcuts.ts` (+ its tests).
- `workspace_registry.rs`: native registry (`~/Library/Application Support/Gravity Notes/workspaces.json`)
  with `workspace_id_for_path`, `folder_name_from_path`, load/touch/remove/last-active — mirror
  the pure parts of `src/storage/workspaceRegistry.ts`.

## Rules for all porting agents

1. **Own your files.** Only edit the files listed in your task. Never edit another agent's files,
   `Cargo.toml`, `lib.rs`, `types.rs`, `note_text.rs`, `metadata.rs`, `storage/mod.rs`, `theme.rs`
   or anything under `crates/gn-app/`. Need a change there? Message `lead`.
2. **Port the tests.** Every original test file for your modules has its cases translated into
   `#[cfg(test)] mod tests` (names may be shortened). Aim for the same coverage of edge cases.
3. `cargo test -p gn-core` must pass when you finish (and `cargo check` for warnings you introduce).
   Do not leave `todo!()` in public functions.
4. No panics on user data: malformed JSON, odd paths, absurd table cells must degrade gracefully
   (`Result`/`Option`/defaults), matching the original.
5. Keep public items documented with `///` where the behaviour is non-obvious; carry the original's
   rationale comments where they prevent a regression.
6. Commit nothing; the lead commits at milestones. Do not touch `git` state.
7. Report back: files created, tests passing count, deviations from the TS behaviour, and anything
   the UI layer must know.

## gpui crib sheet (wave 2, UI agents)

- Reference working code: `~/code/termolab` (gpui 0.2.1 app) and gpui's own examples in
  `~/.cargo/registry/src/*/gpui-0.2.2/examples/`.
- `impl Render for X { fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement }`.
- `div()` builders from `prelude::*`: `.flex() .flex_col() .flex_row() .items_center() .justify_center()
  .gap(px(6.)) .p/px/py/pl/pr(px(…)) .w/h(px(…)) .flex_1() .flex_none() .min_w_0() .overflow_hidden()
  .text_size(px(…)) .line_height(px(…)) .font_family(…) .font_weight(FontWeight::MEDIUM)
  .text_color(hsla) .bg(hsla) .border_1() .border_b_1() .border_color(hsla) .rounded(px(…))
  .rounded_full() .shadow(Vec<BoxShadow>) .cursor_pointer() .hover(|s| …) .when(cond, |s| …)
  .on_click(cx.listener(|this, event, window, cx| …)) .child(…)/.children(…)`.
- Text: `.whitespace_nowrap().overflow_hidden().text_ellipsis()` for truncated rows.
- Absolute positioning: `.absolute().left(px(…)).top(px(…))` inside a `.relative()` parent.
- Custom painting: `canvas(|bounds, _, _| {}, |bounds, (), window, _| window.paint_quad(fill(bounds, color)))`.
- Scroll: `uniform_list(id, count, cx.processor(...))` for virtualized rows; `.overflow_y_scroll()`
  / `scrollable` elements for ordinary scroll containers.
- Icons are `svg().path("icons/<name>.svg")` (AssetSource) tinted with `.text_color(...)`; the icon
  set is generated from the original's stroke glyphs (`src/icons/icons.tsx`,
  `src/components/blockEditor/icons.tsx`) by `scripts/gen_icons.py`.
