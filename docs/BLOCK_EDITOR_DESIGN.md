# Block editor design (gpui port)

Goal: a faithful port of `../gravity-notes/src/components/blockEditor/` — the Notion-style block
editor that writes the same plain Markdown. Build it as a self-contained gpui view in
`crates/gn-app/src/ui/block_editor/` with a narrow public API; the app wires it into
`ui/editor_pane.rs`.

## Data model

- The document is `Vec<gn_core::block_model::Block>` (flat, `depth` nesting), exactly the model
  `gn_core::markdown::{markdown_to_blocks, blocks_to_markdown}` round-trips. Do not invent a second
  model.
- Each block's `html` is the inline-HTML string described in `PORT_PLAN.md`. Parse it with
  `crate::ui::inline::InlineDoc::parse(&block.html)`; after every edit re-serialise with
  `doc.to_html()` (keep the empty string for empty paragraphs, matching the original).
- Keep a per-block cache `HashMap<usize /*block id*/, InlineDoc>` so typing doesn't re-parse the
  whole document. Invalidate on external `set_blocks`.
- Block ids are `gn_core::block_model::uid()` strings; keep them stable across edits (the block
  model's ops depend on ids).
- Block metadata (`checked`, `depth`, `collapsed`, `color`, `language`, `fence`, `callout_kind`,
  `callout_fold`, `yfm`, `list_start`, `heading_anchor`, `blank_before`, `table`, `image`) must be
  preserved untouched unless the operation changes it. Numbered-list display numbers come from
  `gn_core::block_model::list_numbers`.

## Selection and caret

```rust
struct Cursor { block: usize, offset: usize }      // offset = BYTE offset into the block's plain text
struct Selection { anchor: Cursor, focus: Cursor } // focus == caret; empty when anchor == focus
```
- Normalise to `(start, end)` when needed; support cross-block selection (the original paints a
  cross-block highlight).
- Movement is grapheme-aware (`unicode-segmentation`), word-wise with ⌥, line-wise with the shaped
  line layout, ⌘↑/↓ to document start/end, Home/End with bare/⌘ semantics.
- Focus handle + `EntityInputHandler` for IME: `text_for_range`, `selected_text_range`,
  `marked_text_range`, `unmark_text`, `replace_text_in_range`, `replace_and_mark_text_in_range`,
  `bounds_for_range`, `character_index_for_point`. Reuse the patterns in
  `crates/gn-app/src/widgets/text_input.rs`; marked text highlights with an underline.

## Layout and painting

Recommended composition, per block, inside one scrollable column:

1. Compute the block's plain text + runs: `inline::text_runs(doc, theme, family, size, color)`.
   Selection is painted by setting `background_color = theme.accent_selection` on the runs that
   overlap the selection (split runs at selection boundaries first) — this makes multi-line
   selection work through gpui's own layout.
2. Shape with `window.text_system().shape_text(text, font_size, &runs, Some(width))` where `width`
   is the content column width (pane width − gutters). This gives exact line breaks and height
   (`sum(line layout sizes)`), used for the caret and for hit testing.
3. Render the block with gpui's `StyledText`/`TextLayout` element (or a `div().child(...)` of styled
   runs) so layout is native; set an explicit height from step 2 so the scroll height is exact.
4. Paint the caret + the block-type chrome (drag handle, bullets, checkboxes, quotes bars, code
   background, table grid) as absolutely-positioned elements/quads inside a `relative()` block
   container. Selection across blocks comes from step 1; a separate cross-block highlight is not
   needed if every block's runs carry their overlap.
5. Headings H1–H3 use `theme.editor_font.size()`-scaled heading sizes from the original CSS
   (`blockEditor/editor.css`): H1 27/33, H2 20/27, H3 17/24, H4–H6 progressively smaller; body
   15/24 (sans), serif 16/1.4, mono 15/1.35. Lists get `--gn-editor-list-line-height` +
   `--gn-editor-list-gap` from `theme.editor_font`.
6. Code blocks render as a wash box (`theme.bg_selected`-ish, radius 4, padding 12×16, mono
   13/1.55) with the fence's language caption; tables render a simple GFM grid; images a rounded
   placeholder box with alt text (real image loading lands separately); toggles/callouts show a
   caret/left rule; dividers a 1px hairline with 24px margins.

## Keyboard map (macOS)

- Typing: characters from `key_char` on `.on_key_down`; Delete/Backspace (grapheme-aware, merges
  blocks at boundaries); Enter splits (or continues a list/todo/quote/callout; empty list item
  clears the type); Tab/Shift-Tab indent/outdent (`change_block_depth`, selection roots only);
  ⌘B/⌘I/⌘U/⌘⇧S/⌘⇧H toggle bold/italic/underline/strike/highlight/underline per the original
  (read `useShortcuts` + editor key handling in `Editor.tsx` for the exact chords);
  ⌘↑/↓ move block before/after (`move_block_subtrees`); ⌘⇧↑/↓ move the block itself;
  ⌘⌥1..6 set heading level; ⌘⇧7/8/9 todo/bulleted/numbered; ⌘⇧0 paragraph; ⌘⌫ delete block.
- Markdown-as-you-type (on the space/enter that completes the prefix, text blocks only):
  `# `→h1 … `###### `→h6, `> `→quote, `- ` / `* ` / `+ `→bulleted, `1. `→numbered with list_start,
  `[] ` / `[ ] `→todo, ` ``` `→code block (Enter opens fenced code), `--- `→divider,
  `[[` opens the wiki-link suggestion menu (menu can be a later pass — leave a hook).
- Copy/cut/paste: ⌘C writes the selection as Markdown (`blocks_to_markdown` on the selected block
  slice with inline conversion) — the original writes Markdown to the clipboard, not rendered text.
  Shift+⌘C writes plain text. Paste: plain text → blocks (empty-line separated, Markdown parsed);
  rich HTML paste is a later pass with a clear extension point.
- ⌘Z / ⌘⇧Z: snapshot-based undo/redo over `Vec<Block>` + selection (coalesce typing runs).

## Public API (wired by the lead)

```rust
pub struct BlockEditor { /* entity */ }

impl BlockEditor {
    pub fn new(
        blocks: Vec<Block>,
        options: BlockEditorOptions,           // theme-independent: font family/size/line-height,
                                               // text width, accent selection colour
        on_change: impl Fn(Vec<Block>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self;
    pub fn set_blocks(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>);
    pub fn blocks(&self) -> &[Block];
    pub fn set_options(&mut self, options: BlockEditorOptions, cx: &mut Context<Self>);
    pub fn focus(&self, window: &mut Window, cx: &mut App);
    pub fn is_focused(&self, window: &Window) -> bool;
    pub fn select_all(&mut self, cx: &mut Context<Self>);
    pub fn insert_plain_text(&mut self, text: &str, cx: &mut Context<Self>); // for paste tests
}
impl Render for BlockEditor { … }             // the scrollable document surface
impl Focusable for BlockEditor { … }
```

## Testing

- Pure-logic unit tests for: text insertion/deletion across runs and blocks, splitting/merging
  blocks, markdown shortcuts, list numbering, indent invariants, serialisation to `html`.
- A `insert_plain_text` hook lets the lead drive the editor from the debug harness and verify
  autosave end-to-end.

## Staging

1. **Pass 1 (this task):** document model + rendering of all block types (read-only) + selection /
   caret painting + focus/IME scaffolding + the text-editing core (typing, deletes, split/merge,
   Enter continuation, Tab indent, undo/redo) + Markdown-as-you-type for the simple prefixes.
2. **Pass 2 (later task):** slash menu, marks shortcuts, block drag/reorder, block selection,
   tables editing, image resize, wiki-link chips/suggestions, multiline paste with rich HTML.
