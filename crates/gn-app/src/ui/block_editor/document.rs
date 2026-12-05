//! The editing core: pure document operations over `Vec<gn_core::block_model::Block>`.
//!
//! This module is the Rust analogue of the original's `Editor.tsx` edit paths (`handleEnter`,
//! `handleBackspaceAtStart`, `handleDeleteAtEnd`, `onKeyDown`'s markdown shortcuts, the
//! `setBlocks` history wrapper) plus the bits of `caret.ts` that are about text, not DOM geometry.
//! It has **no gpui dependency at all** — the document, the selection and the undo stack are plain
//! data, so every rule here can be unit-tested without a window (see `#[cfg(test)]` below and the
//! scratch crate the module was developed against).
//!
//! The model is the original's: a flat `Vec<Block>` where nesting is carried by `depth`, and a
//! block's content is an inline-HTML string. Edits parse the touched block through
//! [`crate::ui::inline::InlineDoc`], change its plain text, and re-serialise — that is what keeps a
//! keystroke from rewriting markup it doesn't touch, and what makes `**bold**` survive an edit in
//! the middle of "bold".
//!
//! Invariants this module restores after every structural change (all from `documentModel.ts`):
//!
//! * `normalize_depths` — the first block is depth 0 and nothing is more than one level deeper than
//!   the block before it, so the screen always matches what Markdown can say.
//! * `carry_list_starts` — deleting or retyping the first item of a `5. 6. 7.` list keeps the
//!   numbers the reader saw (see `gn_core::block_model::carry_list_starts`).
//! * `settle_gaps` — a zero `blank_before` is cleared when a type change would make the file mean
//!   something else (a paragraph directly under a list item is that item's lazy continuation).

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;

use unicode_segmentation::UnicodeSegmentation;

use gn_core::block_model::{
    Block, BlockType, ListNumber, MAX_BLOCK_DEPTH_I32, carry_list_starts, change_block_depth,
    list_numbers, move_block_subtrees, new_block, normalize_depths, selection_roots,
};

use crate::ui::inline::InlineDoc;

/// Block types that reset to plain text when Enter is pressed on an empty item.
pub const RESETS_ON_EMPTY_ENTER: [BlockType; 6] = [
    BlockType::Bulleted,
    BlockType::Numbered,
    BlockType::Todo,
    BlockType::Toggle,
    BlockType::Quote,
    BlockType::Callout,
];

/// Block types whose Enter inserts a sibling of the same type (a list stays one list).
pub const LIST_TYPES: [BlockType; 3] = [BlockType::Bulleted, BlockType::Numbered, BlockType::Todo];

/// A caret position: a block index and a **byte** offset into that block's plain text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cursor {
    pub block: usize,
    pub offset: usize,
}

impl Cursor {
    pub fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// A document selection: `focus` is the moving end (where the caret is drawn).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    pub anchor: Cursor,
    pub focus: Cursor,
}

impl Selection {
    pub fn collapsed(at: Cursor) -> Self {
        Self {
            anchor: at,
            focus: at,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// The selection sorted into document order.
    pub fn normalized(&self) -> (Cursor, Cursor) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Whether the selection runs backwards (anchor after focus).
    pub fn reversed(&self) -> bool {
        self.focus < self.anchor
    }
}

/// One inline mark the editor can toggle (⌘B/⌘I/⌘U/⌘⇧S/⌘E).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Highlight,
}

/// Edits that may coalesce into a single undo step (a typing run, a backspace run).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    /// Anything structural (splits, merges, type changes): always its own undo step.
    Structural,
}

#[derive(Clone, Debug)]
struct CoalesceKey {
    kind: EditKind,
    block_id: String,
}

#[derive(Clone, Debug)]
struct Snapshot {
    blocks: Vec<Block>,
    selection: Selection,
}

/// The IME composition range inside one block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkedText {
    pub block: usize,
    pub range: Range<usize>,
}

/// Undo-stack cap, matching the original (`historyPast` keeps 100 entries; its typing coalescing
/// means that is far more than 100 keystrokes).
const HISTORY_LIMIT: usize = 200;

/// The document being edited: blocks, selection, inline cache and undo history.
pub struct EditorDocument {
    blocks: Vec<Block>,
    selection: Selection,
    /// Parsed inline html per block id, so typing does not re-parse the whole note and layout
    /// can borrow the parse cheaply (`Rc`).
    docs: HashMap<String, Rc<InlineDoc>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    coalesce: Option<CoalesceKey>,
    marked: Option<MarkedText>,
}

// The core is exercised by the tests below and wired into the UI as pass 1 lands; some accessors
// are only used by the layout/render layers or the app once the pane is wired.
#[allow(dead_code)]
impl EditorDocument {
    /// Wrap a document. An empty note still gets one block to type in (the original's
    /// `documentFromMarkdown` does the same).
    pub fn new(blocks: Vec<Block>) -> Self {
        let blocks = if blocks.is_empty() {
            vec![new_block(BlockType::Text, "")]
        } else {
            blocks
        };
        Self {
            blocks,
            selection: Selection::default(),
            docs: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            coalesce: None,
            marked: None,
        }
    }

    // ---------------------------------------------------------------------------------------
    // Access
    // ---------------------------------------------------------------------------------------

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn block(&self, index: usize) -> Option<&Block> {
        self.blocks.get(index)
    }

    /// The index of a block by id (ids are stable across edits; indices are not).
    pub fn block_index(&self, id: &str) -> Option<usize> {
        self.blocks.iter().position(|block| block.id == id)
    }

    /// A block by id.
    pub fn block_by_id(&self, id: &str) -> Option<&Block> {
        self.blocks.iter().find(|block| block.id == id)
    }

    /// The ids of a set of block indices (`None` for out-of-range indices).
    pub fn ids_at(&self, indices: &[usize]) -> Vec<String> {
        indices
            .iter()
            .filter_map(|index| self.blocks.get(*index))
            .map(|block| block.id.clone())
            .collect()
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn caret(&self) -> Cursor {
        self.selection.focus
    }

    pub fn marked(&self) -> Option<&MarkedText> {
        self.marked.as_ref()
    }

    /// Replace the document from the outside (a note switch). Clears history and the inline cache.
    pub fn set_blocks(&mut self, blocks: Vec<Block>) {
        let blocks = if blocks.is_empty() {
            vec![new_block(BlockType::Text, "")]
        } else {
            blocks
        };
        self.blocks = blocks;
        self.docs.clear();
        self.undo.clear();
        self.redo.clear();
        self.coalesce = None;
        self.marked = None;
        self.selection = Selection::default();
        let first = self.selection.focus.offset;
        self.selection = Selection::collapsed(Cursor::new(0, first));
    }

    /// The parsed inline document of a block, cached by block id (cheap to clone: an `Rc`).
    pub fn inline_doc(&mut self, index: usize) -> Rc<InlineDoc> {
        let Some(block) = self.blocks.get(index) else {
            return Rc::new(InlineDoc::default());
        };
        if let Some(doc) = self.docs.get(&block.id) {
            return doc.clone();
        }
        let doc = Rc::new(InlineDoc::parse(&block.html));
        self.docs.insert(block.id.clone(), doc.clone());
        doc
    }

    /// An owned copy of the inline document, for callers that mutate it.
    fn inline_doc_owned(&mut self, index: usize) -> InlineDoc {
        (*self.inline_doc(index)).clone()
    }

    /// The block's plain text.
    pub fn text_of(&mut self, index: usize) -> String {
        self.inline_doc(index).text()
    }

    pub fn text_len(&mut self, index: usize) -> usize {
        self.text_of(index).len()
    }

    /// The block's plain text without touching the cache mutably — parses on demand. Used by tests
    /// and by layout code that already holds a mutable borrow elsewhere.
    pub fn text_of_cached(&self, index: usize) -> String {
        let Some(block) = self.blocks.get(index) else {
            return String::new();
        };
        match self.docs.get(&block.id) {
            Some(doc) => doc.text(),
            None => InlineDoc::parse(&block.html).text(),
        }
    }

    pub fn html_of(&self, index: usize) -> Option<&str> {
        self.blocks.get(index).map(|block| block.html.as_str())
    }

    /// A copy of `range` of this document (marks preserved), used to join the two sides of a
    /// block merge without losing the markup either side carried.
    fn slice_doc(doc: &InlineDoc, range: Range<usize>) -> InlineDoc {
        let mut out = doc.clone();
        let length = out.text().len();
        let start = range.start.min(length);
        let end = range.end.min(length);
        if start > 0 {
            out.apply_edit(0, start, "");
        }
        let keep = end.saturating_sub(start);
        let current = out.text().len();
        if keep < current {
            out.apply_edit(keep, current, "");
        }
        out
    }

    /// Concatenate two inline documents, preserving both sides' marks. Re-parsing the serialised
    /// halves is the cheap, obviously-correct way to let `InlineDoc` coalesce adjacent runs.
    fn merge_docs(first: &InlineDoc, second: &InlineDoc) -> InlineDoc {
        if first.is_empty() {
            return second.clone();
        }
        if second.is_empty() {
            return first.clone();
        }
        InlineDoc::parse(&format!("{}{}", first.to_html(), second.to_html()))
    }

    /// The selection clipped to one block, in that block's byte offsets.
    pub fn selection_within(&self, index: usize) -> Option<Range<usize>> {
        let (start, end) = self.selection.normalized();
        if index < start.block || index > end.block {
            return None;
        }
        let from = if index == start.block {
            start.offset
        } else {
            0
        };
        let to = if index == end.block {
            end.offset
        } else {
            usize::MAX
        };
        if from >= to { None } else { Some(from..to) }
    }

    /// The IME marked range clipped to one block.
    pub fn marked_within(&self, index: usize) -> Option<Range<usize>> {
        let marked = self.marked.as_ref()?;
        (marked.block == index).then(|| marked.range.clone())
    }

    /// Indices of the blocks the reader can see: a collapsed toggle hides the contiguous, more
    /// deeply nested blocks under it (the original's `visibleBlockIds`).
    pub fn visible_indices(&self) -> Vec<usize> {
        let mut visible = Vec::with_capacity(self.blocks.len());
        let mut hidden_below: Option<i32> = None;
        for (index, block) in self.blocks.iter().enumerate() {
            let depth = block.depth_or_zero();
            if let Some(limit) = hidden_below {
                if depth > limit {
                    continue;
                }
                hidden_below = None;
            }
            visible.push(index);
            if block.block_type == BlockType::Toggle && block.collapsed == Some(true) {
                hidden_below = Some(depth);
            }
        }
        visible
    }

    fn is_visible(&self, index: usize) -> bool {
        self.visible_indices().binary_search(&index).is_ok()
    }

    /// Per-block numbered-list ordinals, exactly the numbers the Markdown writer would produce.
    pub fn list_numbers(&self) -> BTreeMap<String, ListNumber> {
        list_numbers(&self.blocks)
    }

    /// Each block's visual depth (already clamped by the model's invariant).
    pub fn depths(&self) -> Vec<i32> {
        self.blocks.iter().map(Block::depth_or_zero).collect()
    }

    // ---------------------------------------------------------------------------------------
    // Cursor / selection movement
    // ---------------------------------------------------------------------------------------

    fn clamp_cursor(&mut self, cursor: Cursor) -> Cursor {
        if self.blocks.is_empty() {
            return Cursor::default();
        }
        let block = cursor.block.min(self.blocks.len() - 1);
        let text = self.text_of(block);
        let mut offset = cursor.offset.min(text.len());
        // Byte offsets from outside (a test harness, a stale selection after an undo) may land inside
        // a multi-byte character; every slice in this module needs a char boundary.
        while offset > 0 && !text.is_char_boundary(offset) {
            offset -= 1;
        }
        Cursor::new(block, offset)
    }

    fn clamp_selection(&mut self, selection: Selection) -> Selection {
        let anchor = self.clamp_cursor(selection.anchor);
        let focus = self.clamp_cursor(selection.focus);
        Selection { anchor, focus }
    }

    /// Move the caret (or extend the selection). Navigation breaks the current typing run, so the
    /// next keystroke starts a fresh undo step (the original resets its typing group on any
    /// non-input change the same way).
    pub fn set_cursor(&mut self, cursor: Cursor, extend: bool) {
        let cursor = self.clamp_cursor(cursor);
        if extend {
            self.selection.focus = cursor;
        } else {
            self.selection = Selection::collapsed(cursor);
        }
        self.coalesce = None;
        self.marked = None;
    }

    pub fn set_selection(&mut self, selection: Selection) {
        self.selection = self.clamp_selection(selection);
        self.coalesce = None;
        self.marked = None;
    }

    /// Select the whole note's text.
    pub fn select_all(&mut self) {
        let last = self.blocks.len().saturating_sub(1);
        let last_len = self.text_of(last).len();
        self.selection = Selection {
            anchor: Cursor::new(0, 0),
            focus: Cursor::new(last, last_len),
        };
        self.coalesce = None;
    }

    /// Select the word (or run of whitespace) under a position — double-click.
    pub fn select_word_at(&mut self, cursor: Cursor) {
        let cursor = self.clamp_cursor(cursor);
        let text = self.text_of(cursor.block);
        let range = word_range(&text, cursor.offset);
        self.selection = Selection {
            anchor: Cursor::new(cursor.block, range.start),
            focus: Cursor::new(cursor.block, range.end),
        };
        self.coalesce = None;
    }

    /// Select the whole block's text (triple-click).
    pub fn select_block_at(&mut self, index: usize) {
        let index = index.min(self.blocks.len().saturating_sub(1));
        let len = self.text_of(index).len();
        self.selection = Selection {
            anchor: Cursor::new(index, 0),
            focus: Cursor::new(index, len),
        };
        self.coalesce = None;
    }

    /// ⌘A with nothing selected (the public `select_all`); kept as a separate name for clarity.
    pub fn select_all_text(&mut self) {
        self.select_all();
    }

    /// Move left by one grapheme, or across a block boundary at offset 0.
    pub fn move_left(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let (start, _) = self.selection.normalized();
            self.set_cursor(start, false);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        if caret.offset > 0 {
            let text = self.text_of(block);
            let offset = prev_grapheme_boundary(&text, caret.offset);
            self.set_cursor(Cursor::new(block, offset), extend);
            return;
        }
        if let Some(prev) = self.previous_editable_block(block) {
            let len = self.text_of(prev).len();
            self.set_cursor(Cursor::new(prev, len), extend);
        }
    }

    /// Move right by one grapheme, or across a block boundary at the end.
    pub fn move_right(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let (_, end) = self.selection.normalized();
            self.set_cursor(end, false);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        let len = self.text_of(block).len();
        if caret.offset < len {
            let text = self.text_of(block);
            let offset = next_grapheme_boundary(&text, caret.offset);
            self.set_cursor(Cursor::new(block, offset), extend);
            return;
        }
        if let Some(next) = self.next_editable_block(block) {
            self.set_cursor(Cursor::new(next, 0), extend);
        }
    }

    /// ⌥←: previous word boundary, crossing blocks at offset 0.
    pub fn move_word_left(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let (start, _) = self.selection.normalized();
            self.set_cursor(start, false);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        if caret.offset == 0 {
            if let Some(prev) = self.previous_editable_block(block) {
                let len = self.text_of(prev).len();
                self.set_cursor(Cursor::new(prev, len), extend);
            }
            return;
        }
        let text = self.text_of(block);
        let offset = prev_word_boundary(&text, caret.offset);
        self.set_cursor(Cursor::new(block, offset), extend);
    }

    /// ⌥→: next word boundary, crossing blocks at the end.
    pub fn move_word_right(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let (_, end) = self.selection.normalized();
            self.set_cursor(end, false);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        let len = self.text_of(block).len();
        if caret.offset >= len {
            if let Some(next) = self.next_editable_block(block) {
                self.set_cursor(Cursor::new(next, 0), extend);
            }
            return;
        }
        let text = self.text_of(block);
        let offset = next_word_boundary(&text, caret.offset);
        self.set_cursor(Cursor::new(block, offset), extend);
    }

    /// Home: start of the block. With `document`, start of the note (⌘↑).
    pub fn move_home(&mut self, extend: bool) {
        let block = self.clamp_cursor(self.selection.focus).block;
        self.set_cursor(Cursor::new(block, 0), extend);
    }

    /// End: end of the block. With `document`, end of the note (⌘↓).
    pub fn move_end(&mut self, extend: bool) {
        let block = self.clamp_cursor(self.selection.focus).block;
        let len = self.text_of(block).len();
        self.set_cursor(Cursor::new(block, len), extend);
    }

    /// ⌘↑ / ⌘↓: the first / last editable position of the note.
    pub fn move_document_start(&mut self, extend: bool) {
        let block = (0..self.blocks.len())
            .find(|index| self.blocks[*index].is_editable())
            .unwrap_or(0);
        self.set_cursor(Cursor::new(block, 0), extend);
    }

    pub fn move_document_end(&mut self, extend: bool) {
        let block = (0..self.blocks.len())
            .rev()
            .find(|index| self.blocks[*index].is_editable())
            .unwrap_or_else(|| self.blocks.len().saturating_sub(1));
        let len = self.text_of(block).len();
        self.set_cursor(Cursor::new(block, len), extend);
    }

    /// A visible, editable block before `index`, skipping dividers/tables/images and hidden blocks.
    pub fn previous_editable_block(&self, index: usize) -> Option<usize> {
        let visible = self.visible_indices();
        let position = visible.iter().position(|candidate| *candidate == index)?;
        visible[..position]
            .iter()
            .rev()
            .copied()
            .find(|candidate| self.blocks[*candidate].is_editable())
    }

    /// A visible, editable block after `index`.
    pub fn next_editable_block(&self, index: usize) -> Option<usize> {
        let visible = self.visible_indices();
        let position = visible.iter().position(|candidate| *candidate == index)?;
        visible[position + 1..]
            .iter()
            .copied()
            .find(|candidate| self.blocks[*candidate].is_editable())
    }

    /// The horizontal run of blocks a cross-block selection covers, in document order.
    pub fn selection_blocks(&self) -> Vec<usize> {
        let (start, end) = self.selection.normalized();
        (start.block..=end.block.min(self.blocks.len().saturating_sub(1))).collect()
    }

    // ---------------------------------------------------------------------------------------
    // History
    // ---------------------------------------------------------------------------------------

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Snapshot the pre-edit document. Coalesces consecutive edits of the same kind in the same
    /// block into one undo step, which is what makes ⌘Z after typing a word remove the word rather
    /// than one letter (the original's `typingGroup`, 900 ms window, without the timer: any cursor
    /// move or structural edit ends the run).
    fn record(&mut self, kind: EditKind) {
        let block_id = self
            .blocks
            .get(self.selection.focus.block)
            .map(|block| block.id.clone())
            .unwrap_or_default();
        if let Some(key) = &self.coalesce {
            if key.kind == kind && key.block_id == block_id {
                return;
            }
        }
        self.undo.push(Snapshot {
            blocks: self.blocks.clone(),
            selection: self.selection,
        });
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.coalesce = Some(CoalesceKey { kind, block_id });
    }

    /// Borrow the current blocks for a caller that needs the pre-edit state (list starts).
    fn snapshot_blocks(&self) -> Vec<Block> {
        self.blocks.clone()
    }

    /// Apply `carry_list_starts` against the pre-edit document and re-assert the depth invariant.
    fn commit_structural(&mut self, before: Vec<Block>) {
        let next = std::mem::take(&mut self.blocks);
        self.blocks = carry_list_starts(&before, normalize_depths(&next));
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(Snapshot {
            blocks: self.blocks.clone(),
            selection: self.selection,
        });
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(Snapshot {
            blocks: self.blocks.clone(),
            selection: self.selection,
        });
        self.restore(snapshot);
        true
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.blocks = snapshot.blocks;
        self.docs.clear();
        self.coalesce = None;
        self.marked = None;
        self.selection = self.clamp_selection(snapshot.selection);
    }

    // ---------------------------------------------------------------------------------------
    // Text edits
    // ---------------------------------------------------------------------------------------

    /// The dirty half of `record` + mutation: all text edits funnel through here so history,
    /// the inline cache and the selection stay consistent.
    fn set_inline(&mut self, index: usize, doc: InlineDoc) {
        if index >= self.blocks.len() {
            return;
        }
        let html = if doc.is_empty() {
            String::new()
        } else {
            doc.to_html()
        };
        let id = self.blocks[index].id.clone();
        self.blocks[index].html = html;
        self.docs.insert(id, Rc::new(doc));
    }

    fn replace_in_block(&mut self, index: usize, range: Range<usize>, text: &str) {
        let mut doc = self.inline_doc_owned(index);
        let len = doc.text().len();
        let start = range.start.min(len);
        let end = range.end.min(len);
        doc.apply_edit(start, end, text);
        self.set_inline(index, doc);
    }

    /// Type text at the selection (a single line — newlines are the caller's business).
    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if text.contains('\n') || text.contains('\r') {
            self.insert_plain_text(text);
            return;
        }
        let (start, end) = self.selection.normalized();
        let coalesce = if start == end {
            EditKind::Typing
        } else {
            EditKind::Structural
        };
        self.replace_range(start, end, text, coalesce);
    }

    /// Replace `[start, end)` with `text` (which must not contain a newline unless the block is a
    /// code block — callers pass already-flattened text for prose).
    fn replace_range(&mut self, start: Cursor, end: Cursor, text: &str, kind: EditKind) {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let start = self.clamp_cursor(start);
        let end = self.clamp_cursor(end);
        if start == end && text.is_empty() {
            return;
        }
        if !self.blocks[start.block].is_editable() {
            return;
        }
        self.record(kind);
        self.marked = None;

        if start.block == end.block {
            self.replace_in_block(start.block, start.offset..end.offset, text);
            self.selection =
                Selection::collapsed(Cursor::new(start.block, start.offset + text.len()));
            return;
        }

        // A selection across blocks: everything between the two ends goes, the ends are joined,
        // and the styles on both sides of the join survive (the original merges DOM nodes).
        let before = self.snapshot_blocks();
        let first_text = self.text_of(start.block);
        let last_doc = self.inline_doc_owned(end.block);
        let last_len = last_doc.text().len();
        let tail_start = end.offset.min(last_len);
        let head_len = start.offset.min(first_text.len());
        let mut doc = self.inline_doc_owned(start.block);
        doc.apply_edit(head_len, first_text.len().max(head_len), text);
        let tail_doc = Self::slice_doc(&last_doc, tail_start..usize::MAX);
        let doc = Self::merge_docs(&doc, &tail_doc);
        self.set_inline(start.block, doc);
        let removed: Vec<String> = self.blocks[start.block + 1..=end.block]
            .iter()
            .map(|block| block.id.clone())
            .collect();
        for id in removed {
            self.docs.remove(&id);
        }
        self.blocks.drain(start.block + 1..=end.block);
        self.commit_structural(before);
        self.selection = Selection::collapsed(Cursor::new(start.block, head_len + text.len()));
    }

    /// Delete the selection (or a grapheme range) without an edit kind of its own.
    pub fn delete_selection(&mut self) {
        let (start, end) = self.selection.normalized();
        if start == end {
            return;
        }
        self.replace_range(start, end, "", EditKind::Deleting);
    }

    /// Backspace: delete the selection, or the grapheme before the caret; at a block boundary merge
    /// with the previous block (turning a styled block back into text first, as Notion does).
    pub fn backspace(&mut self) {
        let (start, end) = self.selection.normalized();
        if start != end {
            self.replace_range(start, end, "", EditKind::Deleting);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        if !self.blocks[block].is_editable() {
            return;
        }
        if caret.offset > 0 {
            let text = self.text_of(block);
            let offset = prev_grapheme_boundary(&text, caret.offset);
            self.replace_range(Cursor::new(block, offset), caret, "", EditKind::Deleting);
            return;
        }
        self.backspace_at_block_start(block);
    }

    fn backspace_at_block_start(&mut self, block: usize) {
        // A styled block first turns back into plain text (the original is careful to keep the
        // words: contentEditable's browser behaviour, which this replaces, would have done nothing).
        if self.blocks[block].block_type != BlockType::Text {
            let before = self.snapshot_blocks();
            self.record(EditKind::Structural);
            let target = &mut self.blocks[block];
            target.block_type = BlockType::Text;
            target.checked = None;
            target.collapsed = None;
            self.selection = Selection::collapsed(Cursor::new(block, 0));
            self.marked = None;
            self.blocks = settle_gaps(std::mem::take(&mut self.blocks), block);
            self.commit_structural(before);
            return;
        }
        if block == 0 {
            return;
        }
        let previous = block - 1;
        let previous_type = self.blocks[previous].block_type;
        let current_empty = self.inline_doc(block).is_empty();

        if previous_type == BlockType::Divider {
            let before = self.snapshot_blocks();
            self.record(EditKind::Structural);
            self.blocks.drain(previous..=previous);
            self.commit_structural(before);
            self.selection =
                Selection::collapsed(Cursor::new(previous.min(self.blocks.len() - 1), 0));
            self.marked = None;
            return;
        }
        if previous_type == BlockType::Code {
            let len = self.text_of(previous).len();
            self.selection = Selection::collapsed(Cursor::new(previous, len));
            self.coalesce = None;
            self.marked = None;
            return;
        }
        // A merge target has to be BOTH editable and visible: merging into a table/image loses the
        // text (nothing ever serialises its `html`), and merging into a block hidden under a
        // collapsed toggle loses it where the reader cannot see it.
        if !self.blocks[previous].is_editable() || !self.is_visible(previous) {
            if current_empty {
                let before = self.snapshot_blocks();
                self.record(EditKind::Structural);
                self.blocks.remove(block);
                self.commit_structural(before);
                let target = self
                    .previous_editable_block(block.min(self.blocks.len().saturating_sub(1)))
                    .unwrap_or(0);
                let len = self.text_of(target).len();
                self.selection = Selection::collapsed(Cursor::new(target, len));
                self.marked = None;
            }
            return;
        }

        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let previous_text = self.text_of(previous);
        let join_at = previous_text.len();
        let previous_doc = self.inline_doc_owned(previous);
        let current_doc = self.inline_doc_owned(block);
        let merged = Self::merge_docs(&previous_doc, &current_doc);
        self.set_inline(previous, merged);
        let removed = self.blocks[block].id.clone();
        self.docs.remove(&removed);
        self.blocks.remove(block);
        self.commit_structural(before);
        self.selection = Selection::collapsed(Cursor::new(previous, join_at));
        self.marked = None;
    }

    /// Forward delete: delete the selection, or the grapheme after the caret; at a block's end pull
    /// the next block's text up into it.
    pub fn delete_forward(&mut self) {
        let (start, end) = self.selection.normalized();
        if start != end {
            self.replace_range(start, end, "", EditKind::Deleting);
            return;
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        if !self.blocks[block].is_editable() {
            return;
        }
        let text = self.text_of(block);
        if caret.offset < text.len() {
            let offset = next_grapheme_boundary(&text, caret.offset);
            self.replace_range(caret, Cursor::new(block, offset), "", EditKind::Deleting);
            return;
        }
        self.delete_at_block_end(block);
    }

    fn delete_at_block_end(&mut self, block: usize) {
        let Some(next) = self.next_visible_index(block) else {
            return;
        };
        let next_type = self.blocks[next].block_type;
        let current_empty = self.inline_doc(block).is_empty();
        // A collapsed toggle swallows its hidden children; deleting its summary would leave them
        // out in the open under the previous block (the original refuses for the same reason).
        let hides_children = self
            .next_visible_index(next)
            .is_some_and(|after| after > next + 1);
        if hides_children && next == block + 1 {
            if current_empty {
                let before = self.snapshot_blocks();
                self.record(EditKind::Structural);
                let removed = self.blocks[block].id.clone();
                self.docs.remove(&removed);
                self.blocks.remove(block);
                self.commit_structural(before);
                self.selection =
                    Selection::collapsed(Cursor::new(block.min(self.blocks.len() - 1), 0));
            }
            return;
        }
        if next_type == BlockType::Divider {
            let before = self.snapshot_blocks();
            self.record(EditKind::Structural);
            self.blocks.remove(next);
            self.commit_structural(before);
            self.marked = None;
            return;
        }
        if !self.blocks[next].is_editable()
            || next_type == BlockType::Code
            || self.blocks[block].block_type == BlockType::Code
        {
            return;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let current_text = self.text_of(block);
        let current_doc = self.inline_doc_owned(block);
        let next_doc = self.inline_doc_owned(next);
        let merged = Self::merge_docs(&current_doc, &next_doc);
        self.set_inline(block, merged);
        let removed = self.blocks[next].id.clone();
        self.docs.remove(&removed);
        self.blocks.remove(next);
        self.commit_structural(before);
        self.selection = Selection::collapsed(Cursor::new(block, current_text.len()));
        self.marked = None;
    }

    fn next_visible_index(&self, index: usize) -> Option<usize> {
        let visible = self.visible_indices();
        let position = visible.iter().position(|candidate| *candidate == index)?;
        visible.get(position + 1).copied()
    }

    /// Enter: split the block, continuing lists / toggles, resetting empty items, outdenting an
    /// empty nested block one level (the original's `handleEnter`).
    pub fn split_block(&mut self) {
        if !self.selection.is_empty() {
            self.delete_selection();
        }
        let caret = self.clamp_cursor(self.selection.focus);
        let block = caret.block;
        if !self.blocks[block].is_editable() {
            return;
        }
        let text = self.text_of(block);
        let offset = caret.offset.min(text.len());

        // A code block's Enter is a newline (plus the current line's indent, as any code editor).
        if self.blocks[block].block_type == BlockType::Code {
            let line_start = text[..offset].rfind('\n').map(|at| at + 1).unwrap_or(0);
            let indent: String = text[line_start..offset]
                .chars()
                .take_while(|ch| *ch == ' ' || *ch == '\t')
                .collect();
            let inserted = format!("\n{indent}");
            self.record(EditKind::Typing);
            let mut doc = self.inline_doc_owned(block);
            doc.apply_edit(offset, offset, &inserted);
            self.set_inline(block, doc);
            self.selection = Selection::collapsed(Cursor::new(block, offset + inserted.len()));
            self.marked = None;
            return;
        }

        let empty = self.inline_doc(block).is_empty();
        let depth = self.blocks[block].depth_or_zero();
        let block_type = self.blocks[block].block_type;
        let yfm_container = is_yfm_container(&self.blocks[block]);

        if empty && !yfm_container {
            // An empty nested block steps out a level first: out of the list it ends, out of the
            // toggle it closes.
            let following_depth = self
                .next_visible_index(block)
                .map(|next| self.blocks[next].depth_or_zero());
            if depth > 0 && following_depth.is_none_or(|next_depth| next_depth < depth) {
                self.change_depth(block, -1);
                self.selection = Selection::collapsed(Cursor::new(block, 0));
                self.marked = None;
                return;
            }
            // An empty list/quote/callout resets to plain text.
            if RESETS_ON_EMPTY_ENTER.contains(&block_type) {
                let before = self.snapshot_blocks();
                self.record(EditKind::Structural);
                let target = &mut self.blocks[block];
                target.block_type = BlockType::Text;
                target.html = String::new();
                target.checked = None;
                target.collapsed = None;
                self.blocks = settle_gaps(std::mem::take(&mut self.blocks), block);
                self.commit_structural(before);
                self.selection = Selection::collapsed(Cursor::new(block, 0));
                self.marked = None;
                return;
            }
        }

        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        self.marked = None;

        // Enter at the START of a non-empty block inserts an empty line above it — a list item gets
        // an empty item, so the list stays one list.
        if !empty && offset == 0 {
            let continuation = if LIST_TYPES.contains(&block_type) {
                block_type
            } else {
                BlockType::Text
            };
            let mut above = new_block(continuation, "");
            above.depth = Some(depth);
            above.list_start = self.blocks[block].list_start;
            let current = &mut self.blocks[block];
            current.list_start = None;
            self.blocks.insert(block, above);
            self.commit_structural(before);
            self.selection = Selection::collapsed(Cursor::new(block + 1, 0));
            return;
        }

        // Split the inline document at the caret; the marks at the boundary are inherited by the
        // text after it, which is what keeps a split in the middle of bold bold.
        let mut doc = self.inline_doc_owned(block);
        let mut after = doc.clone();
        let before_len = doc.text().len();
        doc.apply_edit(offset, before_len, "");
        after.apply_edit(0, offset, "");
        self.set_inline(block, doc);

        let continuation = if LIST_TYPES.contains(&block_type) {
            block_type
        } else {
            BlockType::Text
        };
        // A sibling inserted next to a toggle/YFM container would detach the container's body.
        let into_toggle =
            (block_type == BlockType::Toggle || yfm_container) && depth < MAX_BLOCK_DEPTH_I32;
        let mut created = new_block(continuation, "");
        self.set_inline_into(&mut created, after);
        created.depth = Some(if into_toggle { depth + 1 } else { depth });
        created.blank_before = None;
        if block_type == BlockType::Toggle {
            self.blocks[block].collapsed = Some(false);
        }
        self.blocks.insert(block + 1, created);
        self.commit_structural(before);
        self.selection = Selection::collapsed(Cursor::new(block + 1, 0));
    }

    /// Write an inline document into a block that is not in `self.blocks` yet.
    fn set_inline_into(&mut self, block: &mut Block, doc: InlineDoc) {
        block.html = if doc.is_empty() {
            String::new()
        } else {
            doc.to_html()
        };
        self.docs.insert(block.id.clone(), Rc::new(doc));
    }

    /// Tab / Shift-Tab. With a cross-block selection only the selection's roots move (each carries
    /// its descendants), matching the original's `changeSelectedDepth`.
    pub fn indent_selection(&mut self, direction: i32) {
        let blocks = self.selection_blocks();
        if blocks.len() > 1 {
            let selected: std::collections::HashSet<String> = blocks
                .iter()
                .map(|index| self.blocks[*index].id.clone())
                .collect();
            let roots = selection_roots(&self.blocks, &selected);
            let before = self.snapshot_blocks();
            let mut moved = self.blocks.clone();
            let mut changed = false;
            for root in roots {
                let next = change_block_depth(&moved, &root, direction);
                if next != moved {
                    changed = true;
                    moved = next;
                }
            }
            self.record(EditKind::Structural);
            if changed {
                self.blocks = normalize_depths(&moved);
                self.commit_structural(before);
            }
            return;
        }
        if blocks.is_empty() {
            return;
        }
        let index = blocks[0];
        self.change_depth(index, direction);
    }

    /// Indent/outdent one block and its subtree (`change_block_depth` + the original's side effects:
    /// drop the inherited `blank_before`, and open a collapsed toggle that would hide the block).
    fn change_depth(&mut self, index: usize, direction: i32) {
        let before = self.snapshot_blocks();
        let id = self.blocks[index].id.clone();
        let next = change_block_depth(&self.blocks, &id, direction);
        if next == self.blocks {
            return;
        }
        self.record(EditKind::Structural);
        self.blocks = next;
        if let Some(target) = self.blocks.iter_mut().find(|block| block.id == id) {
            target.blank_before = None;
        }
        if !self.is_visible(index) {
            self.reveal_toggle_ancestors(index);
        }
        self.commit_structural(before);
        let offset = self.caret().offset;
        self.selection = Selection::collapsed(Cursor::new(index, offset));
        self.marked = None;
    }

    fn reveal_toggle_ancestors(&mut self, index: usize) {
        let mut level = self
            .blocks
            .get(index)
            .map(Block::depth_or_zero)
            .unwrap_or(0);
        let mut opened: Vec<usize> = Vec::new();
        for at in (0..index).rev() {
            let depth = self.blocks[at].depth_or_zero();
            if depth >= level {
                continue;
            }
            level = depth;
            if self.blocks[at].block_type == BlockType::Toggle
                && self.blocks[at].collapsed == Some(true)
            {
                opened.push(at);
            }
        }
        for at in opened {
            self.blocks[at].collapsed = Some(false);
        }
    }

    // ---------------------------------------------------------------------------------------
    // Structural operations
    // ---------------------------------------------------------------------------------------

    /// ⌘⇧↑ / ⌘⇧↓: move the selected blocks (and their subtrees) among their siblings.
    pub fn move_selection_blocks(&mut self, direction: i32) {
        let blocks = self.selection_blocks();
        if blocks.is_empty() {
            return;
        }
        let first = blocks[0];
        let last = *blocks.last().unwrap_or(&first);
        let ids: Vec<String> = blocks
            .iter()
            .map(|index| self.blocks[*index].id.clone())
            .collect();
        // Move among SIBLINGS: targeting the nearest block regardless of depth would land the move
        // inside somebody else's subtree (the original's `isSibling`).
        let is_sibling =
            |at: usize, depth: i32| -> bool { self.blocks[at].depth_or_zero() <= depth };

        let (target, edge) = if direction < 0 {
            let depth = self.blocks[first].depth_or_zero();
            let Some(target) = (0..first).rev().find(|at| is_sibling(*at, depth)) else {
                return;
            };
            (target, gn_core::block_model::DropEdge::Before)
        } else {
            let depth = self.blocks[last].depth_or_zero();
            // Past the END of the last subtree first, or the target would be its own child.
            let mut after = last + 1;
            while after < self.blocks.len() && self.blocks[after].depth_or_zero() > depth {
                after += 1;
            }
            while after < self.blocks.len() && !is_sibling(after, depth) {
                after += 1;
            }
            if after >= self.blocks.len() {
                return;
            }
            (after, gn_core::block_model::DropEdge::After)
        };

        let target_id = self.blocks[target].id.clone();
        let before = self.snapshot_blocks();
        let moved = move_block_subtrees(&self.blocks, &ids, &target_id, edge);
        if moved == self.blocks {
            return;
        }
        // Keep the caret in the block it was in; its index moved with it.
        let focus_id = before.get(self.caret().block).map(|block| block.id.clone());
        let offset = self.caret().offset;
        self.record(EditKind::Structural);
        self.blocks = normalize_depths(&moved);
        self.commit_structural(before);
        if let Some(id) = focus_id {
            if let Some(index) = self.blocks.iter().position(|block| block.id == id) {
                self.selection = Selection::collapsed(Cursor::new(index, offset));
            }
        }
        self.marked = None;
    }

    /// Delete one block (⌘⌫). Keeps at least one block in the document.
    pub fn delete_block(&mut self, index: usize) {
        if index >= self.blocks.len() {
            return;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let focus_hint = self.previous_editable_block(index).or_else(|| {
            (index + 1..self.blocks.len()).find(|candidate| self.blocks[*candidate].is_editable())
        });
        self.blocks.remove(index);
        if self.blocks.is_empty() {
            self.blocks.push(new_block(BlockType::Text, ""));
        }
        self.commit_structural(before);
        let target = focus_hint.unwrap_or(index.min(self.blocks.len().saturating_sub(1)));
        let target = target.min(self.blocks.len() - 1);
        let len = self.text_of(target).len();
        self.selection = Selection::collapsed(Cursor::new(target, len));
        self.marked = None;
    }

    /// Turn the focused block (or every block of a selection) into `block_type` — the original's
    /// `turnInto`, including its content handoff for tables.
    pub fn set_block_type(&mut self, block_type: BlockType) {
        let indices = self.selection_blocks();
        let indices: Vec<usize> = indices
            .into_iter()
            .filter(|index| self.is_visible(*index))
            .collect();
        if indices.is_empty() {
            return;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        for index in indices {
            self.retype_block(index, block_type);
        }
        self.blocks = settle_gaps(std::mem::take(&mut self.blocks), self.caret().block);
        self.commit_structural(before);
        self.marked = None;
    }

    fn retype_block(&mut self, index: usize, block_type: BlockType) {
        let Some(block) = self.blocks.get_mut(index) else {
            return;
        };
        // The original's `retyped` builds the table from the block's OLD html, so read it first.
        let original_html = block.html.clone();
        let old_type = block.block_type;
        block.html = match block_type {
            BlockType::Divider | BlockType::Table => String::new(),
            _ if old_type == BlockType::Table => block
                .table
                .as_ref()
                .map(|table| {
                    table
                        .cells
                        .iter()
                        .flatten()
                        .filter(|cell| !cell.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("<br>")
                })
                .unwrap_or_default(),
            _ => flatten_heading_breaks(&original_html, block_type),
        };
        block.table = match block_type {
            BlockType::Table => Some(
                block
                    .table
                    .clone()
                    .unwrap_or_else(|| gn_core::block_model::new_table_data(&original_html)),
            ),
            _ => None,
        };
        block.block_type = block_type;
        block.checked = None;
        block.collapsed = None;
        if block_type != BlockType::Numbered {
            block.list_start = None;
        }
        let id = block.id.clone();
        self.docs.remove(&id);
    }

    /// Tick/untick a to-do (`⌘↵` or a click on its box).
    pub fn toggle_checked(&mut self, index: usize) {
        let Some(block) = self.blocks.get(index) else {
            return;
        };
        if block.block_type != BlockType::Todo {
            return;
        }
        let checked = block.checked.unwrap_or(false);
        self.record(EditKind::Structural);
        self.blocks[index].checked = Some(!checked);
        self.coalesce = None;
    }

    /// Collapse/expand a toggle.
    pub fn toggle_collapsed(&mut self, index: usize) {
        let Some(block) = self.blocks.get(index) else {
            return;
        };
        if block.block_type != BlockType::Toggle {
            return;
        }
        let collapsed = block.collapsed.unwrap_or(false);
        self.record(EditKind::Structural);
        self.blocks[index].collapsed = Some(!collapsed);
        self.coalesce = None;
    }

    /// Set a code block's fence language (`None` = a plain fence). The block's text is untouched —
    /// only the fence's info string changes — so this is a structural undo step and the Markdown
    /// writer emits it verbatim.
    pub fn set_block_language(&mut self, index: usize, language: Option<String>) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if block.block_type != BlockType::Code {
            return false;
        }
        if block.language == language {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks[index].language = language;
        self.coalesce = None;
        true
    }

    /// Set a block's Notion colour token (`None`/`Default` clears it). Used by the block menu,
    /// which is pass 2 — kept here because the renderer already understands `color`.
    pub fn set_block_color(
        &mut self,
        index: usize,
        color: Option<gn_core::block_model::BlockColor>,
    ) {
        if index >= self.blocks.len() {
            return;
        }
        self.record(EditKind::Structural);
        self.blocks[index].color =
            color.filter(|c| *c != gn_core::block_model::BlockColor::Default);
        self.coalesce = None;
    }

    /// Set a heading's `{#id}` suffix (`None` clears it) — the anchor editor's save. The suffix is
    /// stored verbatim, spelling included, because the Markdown writer gives it back unchanged.
    /// Non-headings cannot carry one, so the call is refused for them.
    pub fn set_block_heading_anchor(&mut self, index: usize, anchor: Option<String>) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if block.block_type.heading_level().is_none() {
            return false;
        }
        if block.heading_anchor == anchor {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks[index].heading_anchor = anchor;
        self.coalesce = None;
        true
    }

    /// Set a callout's kind — the `warning` in `> [!warning]`, or an Obsidian/YFM container's word.
    /// Only callouts carry one; the write emits the block's own callout spelling (Markdown `[!…]` or
    /// the YFM `{% note … %}` header it was read from).
    pub fn set_callout_kind(&mut self, index: usize, kind: Option<String>) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if block.block_type != BlockType::Callout {
            return false;
        }
        if block.callout_kind == kind {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks[index].callout_kind = kind;
        self.coalesce = None;
        true
    }

    // ---------------------------------------------------------------------------------------
    // Block-menu / slash-menu operations (pass 2)
    // ---------------------------------------------------------------------------------------

    /// Insert an empty text block after `index`'s whole subtree (`addBlockBelow`), returning the new
    /// index. The caller focuses it and opens the slash menu.
    pub fn insert_block_after(&mut self, index: usize) -> Option<usize> {
        if index >= self.blocks.len() {
            return None;
        }
        let depth = self.blocks[index].depth_or_zero();
        let mut at = index + 1;
        while at < self.blocks.len() && self.blocks[at].depth_or_zero() > depth {
            at += 1;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let mut block = new_block(BlockType::Text, "");
        block.depth = Some(depth);
        block.blank_before = None;
        self.blocks.insert(at, block);
        let inserted = at;
        self.commit_structural(before);
        self.selection = Selection::collapsed(Cursor::new(inserted, 0));
        self.marked = None;
        Some(inserted)
    }

    /// Apply a slash-menu row: delete the trigger + query (`range`) from the block and turn the
    /// block into `block_type`, following `applySlashItem` in the original.
    ///
    /// * a divider turns the emptied block into the rule and leaves a fresh paragraph below it (or,
    ///   with text after the caret, keeps that text and inserts the rule below);
    /// * a table starts from the text after the caret as its first cell;
    /// * an image becomes an empty image placeholder carrying that text as alt (file insertion is a
    ///   later pass — see `docs/BLOCK_EDITOR_STATUS`);
    /// * everything else keeps the text after the caret as the block's new content.
    ///
    /// Returns the cursor to place after the change.
    pub fn apply_slash_item(
        &mut self,
        block: usize,
        range: Range<usize>,
        block_type: BlockType,
    ) -> Option<Cursor> {
        if block >= self.blocks.len() {
            return None;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        self.marked = None;

        let doc = self.inline_doc_owned(block);
        let len = doc.text().len();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        // Delete the typed trigger + query; the words BEFORE it stay, exactly as the browser's
        // `deleteTextRange` left them (the original then re-reads the whole block as `rest`).
        let mut remaining = doc;
        remaining.apply_edit(start, end, "");
        let remaining_html = if remaining.is_empty() {
            String::new()
        } else {
            remaining.to_html()
        };
        let remaining_text = remaining.text();

        if block_type == BlockType::Divider {
            if remaining.is_empty() {
                // The emptied line becomes the rule; a paragraph takes the caret.
                let id = self.blocks[block].id.clone();
                self.docs.remove(&id);
                let depth = self.blocks[block].depth_or_zero();
                let mut divider = new_block(BlockType::Divider, "");
                divider.depth = Some(depth);
                divider.id = id;
                self.blocks[block] = divider;
                let mut next = new_block(BlockType::Text, "");
                next.depth = Some(depth);
                next.blank_before = None;
                self.blocks.insert(block + 1, next);
                self.commit_structural(before);
                self.selection = Selection::collapsed(Cursor::new(block + 1, 0));
                return Some(Cursor::new(block + 1, 0));
            }
            // Text around the trigger stays, and the rule + a paragraph follow it.
            self.set_inline(block, remaining);
            let depth = self.blocks[block].depth_or_zero();
            let mut divider = new_block(BlockType::Divider, "");
            divider.depth = Some(depth);
            divider.blank_before = None;
            let mut next = new_block(BlockType::Text, "");
            next.depth = Some(depth);
            next.blank_before = None;
            self.blocks.insert(block + 1, divider);
            self.blocks.insert(block + 2, next);
            self.commit_structural(before);
            self.selection = Selection::collapsed(Cursor::new(block + 2, 0));
            return Some(Cursor::new(block + 2, 0));
        }

        let target = &mut self.blocks[block];
        target.block_type = block_type;
        target.checked = None;
        target.collapsed = None;
        target.table = None;
        if block_type != BlockType::Numbered {
            target.list_start = None;
        }
        match block_type {
            BlockType::Table => {
                target.html = String::new();
                target.table = Some(gn_core::block_model::new_table_data(&remaining_html));
            }
            BlockType::Image => {
                target.html = String::new();
                target.image = Some(gn_core::block_model::ImageData {
                    src: String::new(),
                    alt: (!remaining_text.is_empty()).then_some(remaining_text.clone()),
                    width: None,
                    height: None,
                });
            }
            _ => {
                // Code keeps the remaining words literally; every other type keeps their markup.
                target.html = remaining_html.clone();
            }
        }
        let id = self.blocks[block].id.clone();
        self.docs.remove(&id);
        if block_type != BlockType::Code {
            // Code keeps literal text: the cached parse of the old inline markup is not valid there.
            let inline = if self.blocks[block].html.is_empty() {
                InlineDoc::default()
            } else {
                InlineDoc::parse(&self.blocks[block].html)
            };
            self.docs.insert(id, Rc::new(inline));
        }
        self.blocks = settle_gaps(std::mem::take(&mut self.blocks), block);
        self.commit_structural(before);
        let cursor = Cursor::new(block, 0);
        self.selection = Selection::collapsed(cursor);
        Some(cursor)
    }

    /// Turn specific blocks into `block_type` (the block menu / slash menu / selection toolbar),
    /// recording one undo step for the whole batch. Returns whether anything changed.
    pub fn set_block_type_at(&mut self, ids: &[String], block_type: BlockType) -> bool {
        let indices: Vec<usize> = ids
            .iter()
            .filter_map(|id| self.block_index(id))
            .filter(|index| self.is_visible(*index))
            .collect();
        if indices.is_empty() {
            return false;
        }
        let before = self.snapshot_blocks();
        let mut next = self.blocks.clone();
        for index in indices {
            self.retype_into(&mut next, index, block_type);
        }
        if next == self.blocks {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks = settle_gaps_each(next, ids);
        self.commit_structural(before);
        self.marked = None;
        true
    }

    /// The dirty half of `retype_block`, over a detached document (so a batch can be compared with
    /// the pre-edit blocks before anything is recorded).
    fn retype_into(&mut self, blocks: &mut [Block], index: usize, block_type: BlockType) {
        if index >= blocks.len() {
            return;
        }
        // Read the pre-edit content first: the new table's first cell is the block's OLD text.
        let original_html = blocks[index].html.clone();
        let old_type = blocks[index].block_type;
        blocks[index].html = match block_type {
            BlockType::Divider | BlockType::Table => String::new(),
            _ if old_type == BlockType::Table => blocks[index]
                .table
                .as_ref()
                .map(|table| {
                    table
                        .cells
                        .iter()
                        .flatten()
                        .filter(|cell| !cell.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("<br>")
                })
                .unwrap_or_default(),
            _ => flatten_heading_breaks(&original_html, block_type),
        };
        blocks[index].table = match block_type {
            BlockType::Table => Some(
                blocks[index]
                    .table
                    .clone()
                    .unwrap_or_else(|| gn_core::block_model::new_table_data(&original_html)),
            ),
            _ => None,
        };
        blocks[index].block_type = block_type;
        blocks[index].checked = None;
        blocks[index].collapsed = None;
        if block_type != BlockType::Numbered {
            blocks[index].list_start = None;
        }
        let id = blocks[index].id.clone();
        self.docs.remove(&id);
    }

    /// Set (or clear, with `BlockColor::Default`) a colour on specific blocks. Colour-less kinds
    /// (code, table, divider, image) are skipped — the original refuses them too.
    pub fn set_block_colors(
        &mut self,
        ids: &[String],
        color: gn_core::block_model::BlockColor,
    ) -> bool {
        if ids.is_empty() {
            return false;
        }
        let applied = crate::ui::block_editor::menus::applied_color(color);
        let mut changed = false;
        for id in ids {
            if let Some(index) = self.block_index(id) {
                if !crate::ui::block_editor::menus::can_carry_color(self.blocks[index].block_type) {
                    continue;
                }
                if self.blocks[index].color != applied {
                    changed = true;
                }
            }
        }
        if !changed {
            return false;
        }
        self.record(EditKind::Structural);
        for id in ids {
            if let Some(index) = self.block_index(id) {
                if crate::ui::block_editor::menus::can_carry_color(self.blocks[index].block_type) {
                    self.blocks[index].color = applied;
                }
            }
        }
        self.coalesce = None;
        true
    }

    /// Duplicate the selected blocks (and their subtrees) in place, minting fresh ids; returns the
    /// copy ids in document order (`duplicateBlocks`).
    pub fn duplicate_blocks(&mut self, ids: &[String], select_copies: bool) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        let before = self.snapshot_blocks();
        let groups = gn_core::block_model::duplicate_block_groups(
            &self.blocks,
            ids,
            gn_core::block_model::uid,
        );
        if groups.copies.is_empty() {
            return Vec::new();
        }
        self.record(EditKind::Structural);
        self.blocks = groups.blocks;
        let copy_ids: Vec<String> = groups.copies.iter().map(|block| block.id.clone()).collect();
        self.commit_structural(before);
        self.marked = None;
        if !select_copies {
            // Focus the last VISIBLE copy (a hidden child has nothing to focus); the caller may
            // override this with a block selection.
            let visible = self.visible_indices();
            if let Some(last) = self
                .blocks
                .iter()
                .enumerate()
                .rev()
                .find(|(index, block)| visible.contains(index) && copy_ids.contains(&block.id))
                .map(|(index, _)| index)
            {
                if self.blocks[last].is_editable() {
                    let len = self.text_of(last).len();
                    self.selection = Selection::collapsed(Cursor::new(last, len));
                }
            }
        }
        copy_ids
    }

    /// Delete blocks and their subtrees, keeping the document non-empty and the caret somewhere
    /// sensible (`removeBlocks`). Returns the ids that were removed.
    pub fn delete_blocks(&mut self, ids: &std::collections::HashSet<String>) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        let removed: std::collections::HashSet<String> =
            gn_core::block_model::expand_block_ids(&self.blocks, ids.iter().cloned());
        let first = self
            .blocks
            .iter()
            .position(|block| removed.contains(&block.id));
        let Some(first) = first else {
            return Vec::new();
        };
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let removed_ids: Vec<String> = removed.iter().cloned().collect();
        for id in &removed_ids {
            self.docs.remove(id);
        }
        self.blocks.retain(|block| !removed.contains(&block.id));
        if self.blocks.is_empty() {
            self.blocks.push(new_block(BlockType::Text, ""));
        }
        self.commit_structural(before);
        // The caret goes to the nearest editable block BEFORE the removed run (the original), else
        // the first editable block left.
        let target = (0..first)
            .rev()
            .find(|index| self.blocks.get(*index).is_some_and(Block::is_editable))
            .or_else(|| self.blocks.iter().position(Block::is_editable))
            .unwrap_or(0);
        let len = self.text_of(target).len();
        self.selection = Selection::collapsed(Cursor::new(target, len));
        self.marked = None;
        self.coalesce = None;
        removed_ids
    }

    /// Move a block selection's roots by one sibling position (`moveSelectedBlocks`); whole
    /// subtrees travel with their root. Returns whether anything moved.
    pub fn move_block_roots(&mut self, roots: &[String], direction: i32) -> bool {
        let Some(first) = roots.iter().filter_map(|id| self.block_index(id)).min() else {
            return false;
        };
        let Some(last) = roots.iter().filter_map(|id| self.block_index(id)).max() else {
            return false;
        };
        let visible = self.visible_indices();
        let is_visible = |index: usize| visible.binary_search(&index).is_ok();
        let first_depth = self.blocks[first].depth_or_zero();
        let last_depth = self.blocks[last].depth_or_zero();
        let (target_index, edge) = if direction < 0 {
            // The nearest VISIBLE sibling above (a block at a greater depth would be a descendant
            // of a previous root; one inside its subtree is not a sibling).
            let Some(target) = (0..first).rev().find(|index| {
                is_visible(*index) && self.blocks[*index].depth_or_zero() <= first_depth
            }) else {
                return false;
            };
            (target, gn_core::block_model::DropEdge::Before)
        } else {
            // Past the END of the last subtree first, or the target would be its own child.
            let mut after = last + 1;
            while after < self.blocks.len() && self.blocks[after].depth_or_zero() > last_depth {
                after += 1;
            }
            while after < self.blocks.len()
                && !(is_visible(after) && self.blocks[after].depth_or_zero() <= last_depth)
            {
                after += 1;
            }
            if after >= self.blocks.len() {
                return false;
            }
            (after, gn_core::block_model::DropEdge::After)
        };
        let target_id = self.blocks[target_index].id.clone();
        let before = self.snapshot_blocks();
        let focus_id = self
            .blocks
            .get(self.caret().block)
            .map(|block| block.id.clone());
        let focus_offset = self.caret().offset;
        let moved =
            gn_core::block_model::move_block_subtrees(&self.blocks, roots, &target_id, edge);
        if moved == self.blocks {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks = normalize_depths(&moved);
        self.commit_structural(before);
        if let Some(id) = focus_id {
            if let Some(index) = self.block_index(&id) {
                let offset = focus_offset.min(self.text_of(index).len());
                self.selection = Selection::collapsed(Cursor::new(index, offset));
            }
        }
        self.marked = None;
        true
    }

    /// Tab / Shift-Tab over a block selection: indent/outdent only the selection's roots (each
    /// carries its subtree), recording one undo step. Returns whether anything moved.
    pub fn change_block_depths(&mut self, ids: &[String], direction: i32) -> bool {
        if ids.is_empty() || direction == 0 {
            return false;
        }
        let set: std::collections::HashSet<String> = ids.iter().cloned().collect();
        let roots = selection_roots(&self.blocks, &set);
        if roots.is_empty() {
            return false;
        }
        let before = self.snapshot_blocks();
        let mut next = self.blocks.clone();
        let mut changed = false;
        for root in &roots {
            let updated = change_block_depth(&next, root, direction);
            if updated != next {
                changed = true;
                next = updated;
            }
        }
        if !changed {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks = normalize_depths(&next);
        for root in &roots {
            if let Some(index) = self.block_index(root) {
                self.blocks[index].blank_before = None;
                if !self.is_visible(index) {
                    self.reveal_toggle_ancestors(index);
                }
            }
        }
        self.commit_structural(before);
        let offset = self.caret().offset;
        if let Some(block) = roots.first().and_then(|root| self.block_index(root)) {
            let offset = offset.min(self.text_of(block).len());
            self.selection = Selection::collapsed(Cursor::new(block, offset));
        }
        self.marked = None;
        true
    }

    /// Move the given blocks to either side of `target_id` (a drag/drop commit). Returns whether
    /// anything moved.
    pub fn move_block_ids(
        &mut self,
        ids: &[String],
        target_id: &str,
        edge: gn_core::block_model::DropEdge,
    ) -> bool {
        if ids.is_empty() || !self.blocks.iter().any(|block| block.id == target_id) {
            return false;
        }
        let before = self.snapshot_blocks();
        let focus_id = self
            .blocks
            .get(self.caret().block)
            .map(|block| block.id.clone());
        let focus_offset = self.caret().offset;
        let moved = gn_core::block_model::move_block_subtrees(&self.blocks, ids, target_id, edge);
        if moved == self.blocks {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks = normalize_depths(&moved);
        self.commit_structural(before);
        if let Some(id) = focus_id {
            if let Some(index) = self.block_index(&id) {
                let offset = focus_offset.min(self.text_of(index).len());
                self.selection = Selection::collapsed(Cursor::new(index, offset));
            }
        }
        self.marked = None;
        true
    }

    // ---------------------------------------------------------------------------------------
    // Inline marks
    // ---------------------------------------------------------------------------------------

    /// Toggle one inline mark across the selection (⌘B/⌘I/⌘U/⌘⇧S/⌘E/⌘⇧H).
    ///
    /// The original refuses a selection that crosses blocks (formatting would only reach the first
    /// block's DOM) and only formats a non-empty range — a collapsed caret's "typing attributes"
    /// have no equivalent in the HTML-as-state model.
    pub fn toggle_mark(&mut self, mark: Mark) {
        let (start, end) = self.selection.normalized();
        if start.block != end.block || start == end {
            return;
        }
        let block = start.block;
        if !self.blocks[block].is_editable() || self.blocks[block].block_type == BlockType::Code {
            return;
        }
        let range = start.offset..end.offset;
        let mut doc = self.inline_doc_owned(block);
        let all_set = mark_all_set(&doc, range.clone(), mark);
        self.record(EditKind::Structural);
        doc.set_mark(range, |marks| match mark {
            Mark::Bold => marks.bold = !all_set,
            Mark::Italic => marks.italic = !all_set,
            Mark::Underline => marks.underline = !all_set,
            Mark::Strike => marks.strike = !all_set,
            Mark::Code => marks.code = !all_set,
            Mark::Highlight => marks.mark = !all_set,
        });
        self.set_inline(block, doc);
        self.coalesce = None;
        self.marked = None;
    }

    // ---------------------------------------------------------------------------------------
    // Markdown-as-you-type
    // ---------------------------------------------------------------------------------------

    /// The space that completes a Markdown prefix (`# ` → heading 1, `- ` → list, …).
    ///
    /// Returns true when the block was converted (and the space swallowed), false when the caller
    /// should insert a normal space.
    pub fn markdown_prefix_on_space(&mut self) -> bool {
        let caret = self.clamp_cursor(self.selection.focus);
        if !self.selection.is_empty() || caret.block >= self.blocks.len() {
            return false;
        }
        let block = caret.block;
        if self.blocks[block].block_type != BlockType::Text {
            return false;
        }
        let text = self.text_of(block);
        let prefix = &text[..caret.offset.min(text.len())];
        let Some(rule) = markdown_rule(prefix) else {
            return false;
        };
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        // Drop the typed prefix; the block keeps whatever followed it (there is nothing after the
        // caret in the common case, but a mid-line conversion should not eat the rest).
        let mut doc = self.inline_doc_owned(block);
        doc.apply_edit(0, prefix.len(), "");
        self.set_inline(block, doc);
        self.apply_prefix_rule(block, rule);
        self.blocks = settle_gaps(std::mem::take(&mut self.blocks), block);
        self.commit_structural(before);
        self.marked = None;
        true
    }

    /// Enter on a completed Markdown prefix: only `---` converts (a divider has no text to type
    /// into, so the caret needs the empty paragraph after it).
    pub fn markdown_prefix_on_enter(&mut self) -> bool {
        let caret = self.clamp_cursor(self.selection.focus);
        if !self.selection.is_empty() || caret.block >= self.blocks.len() {
            return false;
        }
        let block = caret.block;
        if self.blocks[block].block_type != BlockType::Text {
            return false;
        }
        let text = self.text_of(block);
        if text.trim_end() != "---" {
            return false;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        let mut doc = InlineDoc::default();
        doc.apply_edit(0, 0, "");
        self.set_inline(block, doc);
        self.apply_prefix_rule(
            block,
            PrefixRule {
                kind: PrefixKind::Divider,
            },
        );
        self.commit_structural(before);
        true
    }

    fn apply_prefix_rule(&mut self, block: usize, rule: PrefixRule) {
        match rule.kind {
            PrefixKind::Type {
                block_type,
                checked,
                list_start,
            } => {
                let target = &mut self.blocks[block];
                target.block_type = block_type;
                target.checked = checked;
                target.list_start = list_start;
                target.collapsed = None;
                let id = target.id.clone();
                self.docs.remove(&id);
                self.selection = Selection::collapsed(Cursor::new(block, 0));
            }
            PrefixKind::Divider => {
                // A divider has no text content: the caret goes to a fresh paragraph below it.
                let mut next = new_block(BlockType::Text, "");
                next.depth = self.blocks[block].depth;
                let mut divider = new_block(BlockType::Divider, "");
                divider.depth = self.blocks[block].depth;
                divider.id = self.blocks[block].id.clone();
                self.docs.remove(&divider.id);
                self.blocks[block] = divider;
                self.blocks.insert(block + 1, next);
                self.selection = Selection::collapsed(Cursor::new(block + 1, 0));
            }
            PrefixKind::Code => {
                let target = &mut self.blocks[block];
                target.block_type = BlockType::Code;
                target.checked = None;
                target.collapsed = None;
                target.html = String::new();
                let id = target.id.clone();
                self.docs.remove(&id);
                self.selection = Selection::collapsed(Cursor::new(block, 0));
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // IME / paste
    // ---------------------------------------------------------------------------------------

    /// Insert pasted plain text. Single-line text is typed at the caret (inline Markdown is NOT
    /// parsed here — that stays the paste layer's job in pass 2); multi-line text becomes one block
    /// per line, each line's inline Markdown converted to the editor's html vocabulary. The text
    /// after the selection rides on the last pasted line, as a paste should leave it.
    pub fn insert_plain_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return;
        }
        if !text.contains('\n') {
            self.insert_text(&text);
            return;
        }
        let (start, end) = self.selection.normalized();
        if !self.blocks[start.block].is_editable() {
            return;
        }
        // Code blocks are literal text: a paste is just its lines.
        if self.blocks[start.block].block_type == BlockType::Code {
            self.record(EditKind::Structural);
            self.replace_range(start, end, &text, EditKind::Structural);
            return;
        }
        self.record(EditKind::Structural);
        self.marked = None;
        let before = self.snapshot_blocks();

        let start_block = start.block;
        let end_block = end.block;
        let start_text = self.text_of(start_block);
        let start_offset = start.offset.min(start_text.len());
        let (end_offset, tail) = if end_block == start_block {
            let offset = end.offset.min(start_text.len());
            (offset, start_text[offset..].to_string())
        } else {
            let end_text = self.text_of(end_block);
            let offset = end.offset.min(end_text.len());
            (offset, end_text[offset..].to_string())
        };
        let _ = end_offset;

        let mut lines: Vec<&str> = text.split('\n').collect();
        let first_line = lines.remove(0);
        let last_line = lines.pop().unwrap_or("");
        let middle = lines; // one block each, in order

        // The caret's block keeps its head text plus the pasted first line (each pasted line is
        // inline Markdown, exactly as ⌘C writes it).
        let mut first_doc = self.inline_doc_owned(start_block);
        let text_len = start_text.len();
        first_doc.apply_edit(start_offset.min(text_len), text_len.max(start_offset), "");
        let first_line_html = gn_core::markdown::inline_markdown_to_html(first_line);
        let first_line_doc = InlineDoc::parse(&first_line_html);
        let first_doc = Self::merge_docs(&first_doc, &first_line_doc);
        self.set_inline(start_block, first_doc);
        if end_block != start_block {
            let removed: Vec<String> = self.blocks[start_block + 1..=end_block]
                .iter()
                .map(|block| block.id.clone())
                .collect();
            for id in removed {
                self.docs.remove(&id);
            }
            self.blocks.drain(start_block + 1..=end_block);
        }

        let depth = self.blocks[start_block].depth_or_zero();
        let mut insert_at = start_block + 1;
        for line in middle {
            // Each pasted line is inline Markdown, exactly as ⌘C writes it.
            let html = gn_core::markdown::inline_markdown_to_html(line);
            let doc = InlineDoc::parse(&html);
            let mut block = new_block(BlockType::Text, "");
            self.set_inline_into(&mut block, doc);
            block.depth = Some(depth);
            block.blank_before = None;
            self.blocks.insert(insert_at, block);
            insert_at += 1;
        }

        // The last pasted line carries the text that followed the selection.
        let last_line_html = gn_core::markdown::inline_markdown_to_html(last_line);
        let mut last_doc = InlineDoc::parse(&last_line_html);
        if !tail.is_empty() {
            let mut tail_doc = InlineDoc::parse("");
            tail_doc.apply_edit(0, 0, &tail);
            last_doc = Self::merge_docs(&last_doc, &tail_doc);
        }
        let mut last_block = new_block(BlockType::Text, "");
        self.set_inline_into(&mut last_block, last_doc);
        last_block.depth = Some(depth);
        last_block.blank_before = None;
        self.blocks.insert(insert_at, last_block);
        let cursor = Cursor::new(insert_at, last_line.len());

        self.commit_structural(before);
        self.selection = Selection::collapsed(cursor);
        self.marked = None;
    }

    // ---------------------------------------------------------------------------------------
    // IME / plain-text helper surface
    // ---------------------------------------------------------------------------------------

    /// Replace an explicit range with text (the IME's `insertText` with a replacement range). Newlines
    /// are flattened for prose; a code block keeps them because its text columns are literal.
    pub fn replace_text_range(&mut self, start: Cursor, end: Cursor, text: &str) {
        let start_block = start.block.min(self.blocks.len().saturating_sub(1));
        let is_code = self
            .blocks
            .get(start_block)
            .map(|block| block.block_type == BlockType::Code)
            .unwrap_or(false);
        let value = if is_code {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        if value.is_empty() && start == end {
            return;
        }
        if !self
            .blocks
            .get(start_block)
            .map(Block::is_editable)
            .unwrap_or(false)
        {
            return;
        }
        self.replace_range(start, end, &value, EditKind::Structural);
    }

    /// Replace the IME composition range (or, should there be none, the selection) with `text`.
    pub fn unmark_selection_replace(&mut self, text: &str) {
        let marked = self.marked.clone();
        self.marked = None;
        match marked {
            Some(marked) => {
                let start = Cursor::new(marked.block, marked.range.start);
                let end = Cursor::new(marked.block, marked.range.end);
                self.replace_text_range(start, end, text);
            }
            None => self.insert_text(text),
        }
        self.coalesce = None;
    }

    /// The plain text between two cursors in the virtual document (blocks joined by `\n`).
    pub fn text_between(&self, start: Cursor, end: Cursor) -> String {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut out = String::new();
        let first = start.block.min(self.blocks.len().saturating_sub(1));
        let last = end.block.min(self.blocks.len().saturating_sub(1));
        for index in first..=last {
            let text = self.text_of_cached(index);
            let length = text.len();
            let from = if index == start.block {
                start.offset.min(length)
            } else {
                0
            };
            let to = if index == end.block {
                end.offset.min(length)
            } else {
                length
            };
            if index > first {
                out.push('\n');
            }
            if from < to {
                out.push_str(&text[from..to]);
            }
        }
        out
    }

    /// The UTF-16 range of two cursors in the virtual document.
    pub fn global_utf16_range(&self, start: Cursor, end: Cursor) -> Range<usize> {
        self.global_offset(start)..self.global_offset(end)
    }

    // ---------------------------------------------------------------------------------------
    // IME marked text
    // ---------------------------------------------------------------------------------------

    /// Replace `[start, end)` with composition text and remember it as marked (underlined) until
    /// the input method commits.
    pub fn replace_marked(
        &mut self,
        start: Cursor,
        end: Cursor,
        text: &str,
        selected: Option<Range<usize>>,
    ) {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let start = self.clamp_cursor(start);
        let end = self.clamp_cursor(end);
        if self.marked.is_none() {
            // One undo step for the whole composition.
            self.record(EditKind::Structural);
        }
        self.marked = None;
        if self.blocks[start.block].is_editable() {
            self.replace_range(start, end, text, EditKind::Structural);
            let caret = self.caret();
            if text.is_empty() {
                self.marked = None;
            } else {
                self.marked = Some(MarkedText {
                    block: caret.block,
                    range: (caret.offset.saturating_sub(text.len()))..caret.offset,
                });
            }
            if let Some(selected) = selected {
                let base = caret.offset.saturating_sub(text.len());
                self.selection = Selection::collapsed(Cursor::new(
                    caret.block,
                    base + selected.start.min(text.len()),
                ));
            }
        }
    }

    /// The input method committed: the marked range becomes ordinary text.
    pub fn unmark(&mut self) {
        self.marked = None;
        self.coalesce = None;
    }

    /// The block's full plain text as one string (for the IME's virtual document).
    pub fn document_text(&self) -> String {
        let mut out = String::new();
        for (index, block) in self.blocks.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            match self.docs.get(&block.id) {
                Some(doc) => out.push_str(&doc.text()),
                None => out.push_str(&InlineDoc::parse(&block.html).text()),
            }
        }
        out
    }

    /// UTF-16 global offset of a cursor in the virtual document (blocks joined by `\n`).
    pub fn global_offset(&self, cursor: Cursor) -> usize {
        let mut offset = 0usize;
        for (index, block) in self.blocks.iter().enumerate() {
            if index == cursor.block {
                let text = match self.docs.get(&block.id) {
                    Some(doc) => doc.text(),
                    None => InlineDoc::parse(&block.html).text(),
                };
                let local = cursor.offset.min(text.len());
                return offset + text[..local].encode_utf16().count();
            }
            offset += 1; // the separator
            offset += match self.docs.get(&block.id) {
                Some(doc) => doc.text().encode_utf16().count(),
                None => InlineDoc::parse(&block.html).text().encode_utf16().count(),
            };
        }
        offset
    }

    /// The cursor at a UTF-16 global offset in the virtual document.
    pub fn cursor_from_global(&self, global: usize) -> Cursor {
        let mut offset = 0usize;
        for (index, block) in self.blocks.iter().enumerate() {
            let text = match self.docs.get(&block.id) {
                Some(doc) => doc.text(),
                None => InlineDoc::parse(&block.html).text(),
            };
            let len = text.encode_utf16().count();
            if global <= offset + len {
                let local16 = global.saturating_sub(offset);
                let local = utf16_to_utf8(&text, local16);
                return Cursor::new(index, local);
            }
            offset += len;
            if global == offset && index + 1 < self.blocks.len() {
                return Cursor::new(index, text.len());
            }
            offset += 1;
        }
        let last = self.blocks.len().saturating_sub(1);
        let len = match self.blocks.get(last) {
            Some(block) => match self.docs.get(&block.id) {
                Some(doc) => doc.text().len(),
                None => InlineDoc::parse(&block.html).text().len(),
            },
            None => 0,
        };
        Cursor::new(last, len)
    }
}

/// `oneLineIfHeading` — a heading is one line in Markdown, so a `<br>` inside one becomes a space.
fn flatten_heading_breaks(html: &str, block_type: BlockType) -> String {
    if block_type.heading_level().is_some() {
        html.replace("<br>", " ")
            .replace("<br/>", " ")
            .replace("<br />", " ")
    } else {
        html.to_string()
    }
}

/// The original's `isYfmContainer`: entering inside a `{% note %}`/`{% cut %}` block keeps the
/// container's body rather than detaching it.
fn is_yfm_container(block: &Block) -> bool {
    use gn_core::block_model::YfmKind;
    match &block.yfm {
        Some(yfm) => {
            (block.block_type == BlockType::Toggle && yfm.kind == YfmKind::Cut)
                || (block.block_type == BlockType::Callout && yfm.kind == YfmKind::Note)
        }
        None => false,
    }
}

/// The original's `settleGaps`: after a type change, a zero blank-line gap it or its successor
/// inherited can make the file mean something else (a paragraph written straight under a list item
/// is that item's lazy continuation, two paragraphs with no gap are one, and a numbered item not
/// starting at 1 cannot interrupt a paragraph). Those gaps go back to the serialiser's default.
/// `settle_gaps` for each block id in turn (a batch turn-into settles every block it touched).
fn settle_gaps_each(mut blocks: Vec<Block>, ids: &[String]) -> Vec<Block> {
    for id in ids {
        if let Some(index) = blocks.iter().position(|block| &block.id == id) {
            blocks = settle_gaps(blocks, index);
        }
    }
    blocks
}

pub fn settle_gaps(mut blocks: Vec<Block>, id: usize) -> Vec<Block> {
    if id >= blocks.len() {
        return blocks;
    }
    let risky = |previous: &Block, current: &Block| -> bool {
        current.blank_before == Some(0)
            && ((current.block_type == BlockType::Text
                && (LIST_TYPES.contains(&previous.block_type)
                    || previous.block_type == BlockType::Text))
                || (previous.block_type == BlockType::Text
                    && current.block_type == BlockType::Numbered))
    };
    for index in [id, id + 1] {
        if index < 1 || index >= blocks.len() {
            continue;
        }
        if risky(&blocks[index - 1], &blocks[index]) {
            blocks[index].blank_before = None;
        }
    }
    blocks
}

// ---------------------------------------------------------------------------------------------
// Pass 3: links (⌘K), images and table cells
// ---------------------------------------------------------------------------------------------

impl EditorDocument {
    // ----- links -------------------------------------------------------------------------

    /// The link the caret/selection is in, for the ⌘K card (pre-filled URL, "Remove link").
    pub fn link_target(&mut self) -> Option<super::link::LinkSpan> {
        let (start, end) = self.selection.normalized();
        if start.block >= self.blocks.len() || start.block != end.block {
            return None;
        }
        if !self.blocks[start.block].is_editable()
            || self.blocks[start.block].block_type == BlockType::Code
        {
            return None;
        }
        let doc = self.inline_doc(start.block);
        if start == end {
            super::link::link_at(&doc, start.offset)
        } else {
            super::link::link_for_selection(&doc, start.offset..end.offset)
        }
    }

    /// Wrap the selection in a `[text](url)` link (the ⌘K card's Enter on plain text). Refused for
    /// an empty selection, a cross-block selection, or a code block — the same cases the original
    /// only allowed a selection inside one block for.
    pub fn apply_link(&mut self, href: &str) -> bool {
        let (start, end) = self.selection.normalized();
        if start.block != end.block || start == end {
            return false;
        }
        let block = start.block;
        if block >= self.blocks.len()
            || !self.blocks[block].is_editable()
            || self.blocks[block].block_type == BlockType::Code
        {
            return false;
        }
        self.record(EditKind::Structural);
        let mut doc = self.inline_doc_owned(block);
        doc.set_mark(start.offset..end.offset, |marks| {
            marks.link = Some(crate::ui::inline::LinkKind::Url(href.to_string()))
        });
        self.set_inline(block, doc);
        self.coalesce = None;
        self.marked = None;
        true
    }

    /// Set (or clear, with `None`) the link on a byte range of one block — used to re-point an
    /// existing link from the ⌘K card and by "Remove link".
    pub fn set_link_range(
        &mut self,
        block: usize,
        range: Range<usize>,
        href: Option<&str>,
    ) -> bool {
        if block >= self.blocks.len()
            || !self.blocks[block].is_editable()
            || self.blocks[block].block_type == BlockType::Code
        {
            return false;
        }
        self.record(EditKind::Structural);
        let mut doc = self.inline_doc_owned(block);
        let href = href.map(str::to_string);
        doc.set_mark(range, |marks| {
            marks.link = href.clone().map(crate::ui::inline::LinkKind::Url);
        });
        self.set_inline(block, doc);
        self.coalesce = None;
        self.marked = None;
        true
    }

    // ----- tables ------------------------------------------------------------------------

    /// The table data of a table block.
    pub fn table_data(&self, index: usize) -> Option<&gn_core::block_model::TableData> {
        let block = self.blocks.get(index)?;
        (block.block_type == BlockType::Table).then_some(())?;
        block.table.as_ref()
    }

    /// Replace a table block's grid (toolbar actions: add/remove row/column, toggle headers).
    /// `typing` coalesces cell keystrokes into one undo step; structural toolbar actions get their
    /// own step.
    fn set_table_data(
        &mut self,
        index: usize,
        table: gn_core::block_model::TableData,
        typing: bool,
    ) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if block.block_type != BlockType::Table {
            return false;
        }
        self.record(if typing {
            EditKind::Typing
        } else {
            EditKind::Structural
        });
        self.blocks[index].table = Some(table);
        if typing {
            self.marked = None;
        } else {
            self.coalesce = None;
            self.marked = None;
        }
        true
    }

    /// Write one cell's inline HTML (typing coalesces into an undo run, like paragraph typing).
    pub fn set_table_cell_html(
        &mut self,
        index: usize,
        pos: super::table::CellPos,
        html: &str,
    ) -> bool {
        let Some(table) = self.table_data(index).cloned() else {
            return false;
        };
        let next = super::table::with_cell_html(&table, pos, html);
        self.set_table_data(index, next, true)
    }

    /// Fill a table from a pasted grid (`onTableCellPaste`): one structural undo step, whatever the
    /// grid's size — a pasted spreadsheet is one edit to the user, not one per cell.
    pub fn paste_table_grid(
        &mut self,
        index: usize,
        start_row: usize,
        start_column: usize,
        matrix: &[Vec<String>],
    ) -> bool {
        let Some(table) = self.table_data(index).cloned() else {
            return false;
        };
        let Some(next) = super::table::paste_grid(&table, start_row, start_column, matrix) else {
            return false;
        };
        self.set_table_data(index, next, false)
    }

    /// A typed character in a cell: parse → insert at the cell caret → serialise back.
    fn edit_table_cell_text(
        &mut self,
        index: usize,
        pos: super::table::CellPos,
        edit: impl FnOnce(&mut InlineDoc) -> usize,
    ) -> Option<usize> {
        let table = self.table_data(index)?.clone();
        let html = super::table::cell_html(&table, pos);
        let mut doc = InlineDoc::parse(html);
        let next_caret = edit(&mut doc);
        let next = super::table::with_cell_html(&table, pos, &doc.to_html());
        self.set_table_data(index, next, true);
        Some(next_caret)
    }

    /// Insert text at a cell's caret, returning the caret after the insert.
    pub fn insert_table_cell_text(
        &mut self,
        index: usize,
        pos: super::table::CellPos,
        caret: usize,
        text: &str,
    ) -> Option<usize> {
        self.edit_table_cell_text(index, pos, |doc| {
            let len = doc.text().len();
            let at = caret.min(len);
            doc.apply_edit(at, at, text);
            at + text.len()
        })
    }

    /// Delete the character before a cell's caret, returning the new caret.
    pub fn backspace_table_cell(
        &mut self,
        index: usize,
        pos: super::table::CellPos,
        caret: usize,
    ) -> Option<usize> {
        self.edit_table_cell_text(index, pos, |doc| {
            let text = doc.text();
            let at = caret.min(text.len());
            if at == 0 {
                return 0;
            }
            let previous = prev_grapheme_boundary(&text, at);
            let deleted = at - previous;
            doc.apply_edit(previous, at, "");
            at - deleted
        })
    }

    /// Delete the character after a cell's caret, returning the caret (unchanged unless at the end).
    pub fn delete_forward_table_cell(
        &mut self,
        index: usize,
        pos: super::table::CellPos,
        caret: usize,
    ) -> Option<usize> {
        self.edit_table_cell_text(index, pos, |doc| {
            let text = doc.text();
            let at = caret.min(text.len());
            if at >= text.len() {
                return at;
            }
            let next = next_grapheme_boundary(&text, at);
            doc.apply_edit(at, next, "");
            at
        })
    }

    /// Append a blank row to a table (the original's add-row button and Enter/Tab at the end).
    /// Returns the cell to focus.
    pub fn add_table_row(&mut self, index: usize) -> Option<super::table::CellPos> {
        let table = self.table_data(index)?.clone();
        let shape = super::table::shape(&table);
        let next = self.set_table_data(
            index,
            gn_core::block_model::add_table_row_data(&table),
            false,
        );
        next.then(|| super::table::CellPos {
            row: shape.rows,
            column: 0,
        })
    }

    /// Insert a blank row after `row` (⌘Enter).
    pub fn insert_table_row_below(
        &mut self,
        index: usize,
        row: usize,
    ) -> Option<super::table::CellPos> {
        let table = self.table_data(index)?.clone();
        let next = super::table::insert_row_at(&table, row);
        self.set_table_data(index, next, false)
            .then(|| super::table::CellPos {
                row: row + 1,
                column: 0,
            })
    }

    /// Append a blank column; returns the new column index (the last one).
    pub fn add_table_column(&mut self, index: usize) -> Option<usize> {
        let table = self.table_data(index)?.clone();
        let columns = super::table::shape(&table).columns;
        let next = gn_core::block_model::add_table_column_data(&table);
        self.set_table_data(index, next, false).then_some(columns)
    }

    /// Insert a blank column after `column` (⌘⇧Enter).
    pub fn insert_table_column_right(&mut self, index: usize, column: usize) -> Option<usize> {
        let table = self.table_data(index)?.clone();
        let next = super::table::insert_column_at(&table, column);
        self.set_table_data(index, next, false)
            .then_some(column + 1)
    }

    /// Remove a row (a table keeps at least one); returns the row to focus afterwards.
    pub fn delete_table_row(&mut self, index: usize, row: usize) -> Option<usize> {
        let table = self.table_data(index)?.clone();
        let shape = super::table::shape(&table);
        if shape.rows <= 1 {
            return None;
        }
        let next = gn_core::block_model::delete_table_row_data(&table, row);
        self.set_table_data(index, next, false)
            .then(|| row.min(shape.rows.saturating_sub(2)))
    }

    /// Remove a column (a table keeps at least one); returns the column to focus afterwards.
    pub fn delete_table_column(&mut self, index: usize, column: usize) -> Option<usize> {
        let table = self.table_data(index)?.clone();
        let shape = super::table::shape(&table);
        if shape.columns <= 1 {
            return None;
        }
        let next = gn_core::block_model::delete_table_column_data(&table, column);
        self.set_table_data(index, next, false)
            .then(|| column.min(shape.columns.saturating_sub(2)))
    }

    /// Toggle the header-row / header-column flags (`TableBlock.tsx`'s toolbar).
    pub fn toggle_table_header(&mut self, index: usize, row: bool) -> bool {
        let Some(table) = self.table_data(index).cloned() else {
            return false;
        };
        let next = if row {
            super::table::toggle_header_row(&table)
        } else {
            super::table::toggle_header_column(&table)
        };
        self.set_table_data(index, next, false)
    }

    // ----- images ------------------------------------------------------------------------

    /// Replace an image block's image data (alt edit, replace-source, resize). Structural: its own
    /// undo step.
    pub fn set_image(&mut self, index: usize, image: gn_core::block_model::ImageData) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if block.block_type != BlockType::Image {
            return false;
        }
        self.record(EditKind::Structural);
        self.blocks[index].image = Some(image);
        self.coalesce = None;
        self.marked = None;
        true
    }

    /// Replace an image block's inline HTML as well (an image's html is always empty; kept for
    /// symmetry with the other set_* helpers).
    pub fn clear_image(&mut self, index: usize) -> bool {
        self.set_image(index, gn_core::block_model::ImageData::default())
    }

    // ----- generic insertion (image files picked / pasted / dropped) -----------------------

    /// Insert blocks in document order after the block with `after` (or at the end for `None`),
    /// returning their ids. The anchor's depth is inherited by the inserted blocks.
    pub fn insert_blocks_after(
        &mut self,
        after: Option<&str>,
        mut blocks: Vec<Block>,
    ) -> Vec<String> {
        if blocks.is_empty() {
            return Vec::new();
        }
        self.record(EditKind::Structural);
        let ids: Vec<String> = blocks.iter().map(|block| block.id.clone()).collect();
        let at = after
            .and_then(|id| self.block_index(id))
            .map(|index| index + 1)
            .unwrap_or(self.blocks.len());
        if let Some(anchor) = at.checked_sub(1).and_then(|index| self.blocks.get(index)) {
            let depth = anchor.depth_or_zero();
            for block in &mut blocks {
                block.depth = Some(depth);
            }
        }
        self.blocks.splice(at..at, blocks);
        self.coalesce = None;
        self.marked = None;
        ids
    }

    /// Delete one block by id (the slash-menu image flow replaces the emptied `/image` line).
    pub fn delete_block_id(&mut self, id: &str) -> bool {
        let Some(index) = self.block_index(id) else {
            return false;
        };
        if self.blocks.len() <= 1 {
            return false;
        }
        let before = self.snapshot_blocks();
        self.record(EditKind::Structural);
        self.blocks.remove(index);
        self.commit_structural(before);
        self.coalesce = None;
        self.marked = None;
        self.selection = self.clamp_selection(self.selection);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Text utilities (grapheme / word aware, the same granularity the browser gave the original)
// ---------------------------------------------------------------------------------------------

/// The previous grapheme cluster boundary before `offset`.
pub fn prev_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text.grapheme_indices(true)
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

/// The next grapheme cluster boundary after `offset`.
pub fn next_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text.grapheme_indices(true)
        .find_map(|(index, _)| (index > offset).then_some(index))
        .unwrap_or(text.len())
}

/// The previous word boundary before `offset` (⌥←). Whitespace runs are stepped over rather than
/// stopped on, which is what the browser's word-wise movement did.
pub fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text.split_word_bound_indices()
        .filter(|(index, word)| *index < offset && !word.chars().all(char::is_whitespace))
        .map(|(index, _)| index)
        .last()
        .unwrap_or(0)
}

/// The next word boundary after `offset` (⌥→).
pub fn next_word_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text.split_word_bound_indices()
        .filter(|(index, word)| *index > offset && !word.chars().all(char::is_whitespace))
        .map(|(index, _)| index)
        .next()
        .unwrap_or(text.len())
}

/// The word (or whitespace run) around `offset` — the range a double-click selects.
pub fn word_range(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let segments: Vec<(usize, &str)> = text.split_word_bound_indices().collect();
    for (index, word) in &segments {
        let end = index + word.len();
        if offset >= *index && offset < end {
            return *index..end;
        }
    }
    if let Some((index, word)) = segments.last() {
        return *index..index + word.len();
    }
    0..0
}

/// UTF-16 offset → UTF-8 byte offset inside `text` (the input-handler protocol is UTF-16).
pub fn utf16_to_utf8(text: &str, utf16: usize) -> usize {
    let mut utf16_count = 0;
    for (index, ch) in text.char_indices() {
        if utf16_count >= utf16 {
            return index;
        }
        utf16_count += ch.len_utf16();
    }
    text.len()
}

// ---------------------------------------------------------------------------------------------
// Markdown-as-you-type rules (blockConfig.tsx's MARKDOWN_RULES, plus the fences/dividers)
// ---------------------------------------------------------------------------------------------

/// What kind of block a completed prefix turns the paragraph into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrefixKind {
    Type {
        block_type: BlockType,
        checked: Option<bool>,
        list_start: Option<i64>,
    },
    Divider,
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PrefixRule {
    kind: PrefixKind,
}

/// Match the text typed since the start of the block against the Markdown prefix table.
///
/// Order matters: `-` is bulleted but `---` is a divider, and `>` is a quote. Only text blocks
/// convert (the original applies the same rule: `block.type === 'text'`).
fn markdown_rule(prefix: &str) -> Option<PrefixRule> {
    let numbered = |text: &str| -> Option<i64> {
        let digits = text.strip_suffix('.').or_else(|| text.strip_suffix(')'))?;
        if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        digits.parse::<i64>().ok()
    };
    let rule = match prefix {
        "---" => PrefixRule {
            kind: PrefixKind::Divider,
        },
        "```" => PrefixRule {
            kind: PrefixKind::Code,
        },
        "#" => heading(1),
        "##" => heading(2),
        "###" => heading(3),
        "####" => heading(4),
        "#####" => heading(5),
        "######" => heading(6),
        "-" | "*" | "+" => PrefixRule {
            kind: PrefixKind::Type {
                block_type: BlockType::Bulleted,
                checked: None,
                list_start: None,
            },
        },
        "[]" | "[ ]" => PrefixRule {
            kind: PrefixKind::Type {
                block_type: BlockType::Todo,
                checked: Some(false),
                list_start: None,
            },
        },
        "[x]" | "[X]" => PrefixRule {
            kind: PrefixKind::Type {
                block_type: BlockType::Todo,
                checked: Some(true),
                list_start: None,
            },
        },
        ">" | "\"" | "\u{201c}" => PrefixRule {
            kind: PrefixKind::Type {
                block_type: BlockType::Quote,
                checked: None,
                list_start: None,
            },
        },
        other => {
            let list_start = numbered(other)?;
            PrefixRule {
                kind: PrefixKind::Type {
                    block_type: BlockType::Numbered,
                    checked: None,
                    list_start: Some(list_start),
                },
            }
        }
    };
    Some(rule)
}

fn heading(level: u8) -> PrefixRule {
    let block_type = match level {
        1 => BlockType::Heading1,
        2 => BlockType::Heading2,
        3 => BlockType::Heading3,
        4 => BlockType::Heading4,
        5 => BlockType::Heading5,
        _ => BlockType::Heading6,
    };
    PrefixRule {
        kind: PrefixKind::Type {
            block_type,
            checked: None,
            list_start: None,
        },
    }
}

/// Whether every run overlapping `range` carries `mark`.
fn mark_all_set(doc: &InlineDoc, range: Range<usize>, mark: Mark) -> bool {
    let mut offset = 0usize;
    let mut seen = false;
    for run in &doc.runs {
        let start = offset;
        let end = offset + run.text.len();
        offset = end;
        if end <= range.start || start >= range.end {
            continue;
        }
        seen = true;
        let set = match mark {
            Mark::Bold => run.marks.bold,
            Mark::Italic => run.marks.italic,
            Mark::Underline => run.marks.underline,
            Mark::Strike => run.marks.strike,
            Mark::Code => run.marks.code,
            Mark::Highlight => run.marks.mark,
        };
        if !set {
            return false;
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::block_editor::table;
    use gn_core::block_model::BlockColor;

    fn text(html: &str) -> Block {
        let mut block = new_block(BlockType::Text, html);
        block.id = format!("t{}", block.id);
        block
    }

    fn typed(block_type: BlockType, html: &str) -> Block {
        let mut block = new_block(block_type, html);
        block.id = format!("x{}-{}", block_type.as_str(), block.id);
        block
    }

    fn doc_from(blocks: Vec<Block>) -> EditorDocument {
        EditorDocument::new(blocks)
    }

    #[test]
    fn a_code_languages_edit_is_one_structural_undo_step_and_reaches_the_fence() {
        let mut code = new_block(BlockType::Code, "fn main() {}");
        code.id = "code1".to_string();
        let mut doc = doc_from(vec![code]);
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "```\nfn main() {}\n```"
        );

        // Picking a language writes only the fence's info string.
        assert!(doc.set_block_language(0, Some("rust".to_string())));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "```rust\nfn main() {}\n```"
        );
        assert_eq!(doc.text_of(0), "fn main() {}");
        // Re-picking the same token is a no-op (no stray undo entry).
        assert!(!doc.set_block_language(0, Some("rust".to_string())));
        // Plain text clears the info string again.
        assert!(doc.set_block_language(0, None));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "```\nfn main() {}\n```"
        );

        // Undo walks the language edits back, one pick at a time.
        assert!(doc.undo());
        assert_eq!(doc.blocks()[0].language.as_deref(), Some("rust"));
        assert!(doc.undo());
        assert_eq!(doc.blocks()[0].language, None);
        // Only code blocks carry a fence language.
        let mut text = new_block(BlockType::Text, "hi");
        text.id = "text1".to_string();
        let mut doc = doc_from(vec![text]);
        assert!(!doc.set_block_language(0, Some("rust".to_string())));
    }

    // ----- pass 3: links, tables, images ------------------------------------------------

    fn table_block() -> Block {
        let mut block = new_block(BlockType::Table, "");
        block.id = "table1".to_string();
        block.table = Some(gn_core::block_model::TableData {
            cells: vec![
                vec!["a".to_string(), "b".to_string()],
                vec!["c".to_string(), "d".to_string()],
            ],
            header_row: Some(false),
            header_column: Some(false),
            align: None,
            widths: None,
            pad: None,
        });
        block
    }

    fn cell(block: &Block, row: usize, column: usize) -> String {
        block
            .table
            .as_ref()
            .and_then(|table| table.cells.get(row))
            .and_then(|cells| cells.get(column))
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn link_card_wraps_the_selection_and_removes_it_again() {
        let mut doc = doc_from(vec![text("hello world")]);
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 0),
            focus: Cursor::new(0, 5),
        });
        assert!(doc.apply_link("https://example.com"));
        assert_eq!(
            doc.blocks()[0].html,
            "<a href=\"https://example.com\">hello</a> world"
        );
        let link = doc.link_target().expect("link under the caret");
        assert_eq!(link.href, "https://example.com");
        assert_eq!(link.range, 0..5);
        // Re-point it.
        assert!(doc.set_link_range(0, link.range, Some("https://other.example")));
        assert!(doc.blocks()[0].html.contains("https://other.example"));
        // Remove it; the text stays.
        assert!(doc.set_link_range(0, 0..5, None));
        assert_eq!(doc.text_of(0), "hello world");
        assert!(!doc.blocks()[0].html.contains("<a "));
    }

    #[test]
    fn wiki_links_stay_literal_text_in_the_markdown() {
        // The picker replaces `[[query` with `[[Target]]`; the file must keep that literal spelling
        // (that is what makes the note Obsidian-compatible), and the block model must not see a
        // second node type.
        let mut doc = doc_from(vec![text("see [[weekly")]);
        doc.replace_text_range(Cursor::new(0, 4), Cursor::new(0, 12), "[[Weekly Review]]");
        assert_eq!(doc.text_of(0), "see [[Weekly Review]]");
        let markdown = gn_core::markdown::blocks_to_markdown(doc.blocks());
        assert_eq!(markdown.trim_end(), "see [[Weekly Review]]");
        // …and it survives a Markdown round-trip unchanged.
        let blocks = gn_core::markdown::markdown_to_blocks(&markdown);
        let again = gn_core::markdown::blocks_to_markdown(&blocks);
        assert_eq!(again.trim_end(), "see [[Weekly Review]]");
    }

    #[test]
    fn links_are_refused_for_empty_or_cross_block_selections() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        doc.set_cursor(Cursor::new(0, 1), false);
        assert!(!doc.apply_link("https://example.com"));
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 1),
            focus: Cursor::new(1, 1),
        });
        assert!(!doc.apply_link("https://example.com"));
        assert!(!doc.blocks().iter().any(|block| block.html.contains("<a ")));
    }

    #[test]
    fn table_cell_typing_round_trips_through_table_data() {
        let mut doc = doc_from(vec![table_block()]);
        let at = table::CellPos { row: 0, column: 1 };
        assert_eq!(doc.insert_table_cell_text(0, at, 1, "x"), Some(2));
        assert_eq!(cell(&doc.blocks()[0], 0, 1), "bx");
        // Inserting at the end of the cell appends.
        assert_eq!(doc.insert_table_cell_text(0, at, 2, "!"), Some(3));
        assert_eq!(cell(&doc.blocks()[0], 0, 1), "bx!");
        assert_eq!(doc.backspace_table_cell(0, at, 3), Some(2));
        assert_eq!(cell(&doc.blocks()[0], 0, 1), "bx");
        assert_eq!(doc.delete_forward_table_cell(0, at, 0), Some(0));
        assert_eq!(cell(&doc.blocks()[0], 0, 1), "x");
        // Backspace at the start is a no-op.
        assert_eq!(doc.backspace_table_cell(0, at, 0), Some(0));
        assert_eq!(cell(&doc.blocks()[0], 0, 1), "x");
    }

    #[test]
    fn table_structural_actions_edit_the_grid_and_undo() {
        let mut doc = doc_from(vec![table_block()]);
        let restored = doc.add_table_row(0).expect("focus the new row");
        assert_eq!(restored, table::CellPos { row: 2, column: 0 });
        assert_eq!(doc.blocks()[0].table.as_ref().unwrap().cells.len(), 3);
        let inserted = doc
            .insert_table_row_below(0, 0)
            .expect("focus the inserted row");
        assert_eq!(inserted, table::CellPos { row: 1, column: 0 });
        assert_eq!(doc.blocks()[0].table.as_ref().unwrap().cells.len(), 4);
        assert_eq!(doc.add_table_column(0), Some(2));
        assert_eq!(cell(&doc.blocks()[0], 0, 2), "");
        let column = doc
            .insert_table_column_right(0, 0)
            .expect("focus the new column");
        assert_eq!(column, 1);
        assert_eq!(doc.blocks()[0].table.as_ref().unwrap().cells[0].len(), 4);
        assert!(doc.toggle_table_header(0, true));
        assert_eq!(
            doc.blocks()[0].table.as_ref().unwrap().header_row,
            Some(true)
        );
        // Undo unwinds the whole stack one structural step at a time.
        doc.undo();
        doc.undo();
        assert_eq!(doc.blocks()[0].table.as_ref().unwrap().cells[0].len(), 3);
    }

    #[test]
    fn deleting_the_last_row_or_column_is_refused() {
        let mut block = table_block();
        block.table.as_mut().unwrap().cells = vec![vec!["only".to_string()]];
        let mut doc = doc_from(vec![block]);
        assert_eq!(doc.delete_table_row(0, 0), None);
        assert_eq!(doc.delete_table_column(0, 0), None);
    }

    #[test]
    fn images_can_be_replaced_and_alt_edited() {
        let mut block = new_block(BlockType::Image, "");
        block.id = "img1".to_string();
        block.image = Some(gn_core::block_model::ImageData {
            src: "Attachments/old.png".into(),
            alt: Some("old".into()),
            width: None,
            height: None,
        });
        let mut doc = doc_from(vec![block]);
        let next = gn_core::block_model::ImageData {
            src: "Attachments/new.png".into(),
            alt: Some("A caption".into()),
            width: Some(320.0),
            height: None,
        };
        assert!(doc.set_image(0, next.clone()));
        assert_eq!(doc.blocks()[0].image.as_ref().unwrap().src, next.src);
        doc.undo();
        assert_eq!(
            doc.blocks()[0].image.as_ref().unwrap().src,
            "Attachments/old.png"
        );
        // A non-image block refuses image data.
        let mut text_doc = doc_from(vec![text("hi")]);
        assert!(!text_doc.set_image(0, next));
    }

    #[test]
    fn inserting_blocks_after_an_anchor_keeps_its_depth() {
        let mut nested = text("nested");
        nested.depth = Some(1);
        let mut doc = doc_from(vec![text("top"), nested]);
        let anchor = doc.blocks()[1].id.clone();
        let ids = doc.insert_blocks_after(
            Some(&anchor),
            vec![gn_core::block_model::new_block(BlockType::Image, "")],
        );
        assert_eq!(doc.block_count(), 3);
        assert_eq!(doc.blocks()[2].depth, Some(1));
        assert!(doc.delete_block_id(&ids[0]));
        assert_eq!(doc.block_count(), 2);
        // Appending with no anchor lands at the end.
        doc.insert_blocks_after(None, vec![text("last")]);
        assert_eq!(doc.block_count(), 3);
    }

    fn plain(doc: &mut EditorDocument, index: usize) -> String {
        doc.text_of(index)
    }

    fn caret_at(doc: &mut EditorDocument, block: usize, offset: usize) {
        doc.set_cursor(Cursor::new(block, offset), false);
    }

    fn blocks_html(doc: &EditorDocument) -> Vec<String> {
        doc.blocks()
            .iter()
            .map(|block| block.html.clone())
            .collect()
    }

    #[test]
    fn new_document_always_has_one_block() {
        let doc = doc_from(Vec::new());
        assert_eq!(doc.block_count(), 1);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
    }

    #[test]
    fn set_blocks_resets_history_and_selection() {
        let mut doc = doc_from(vec![text("hello")]);
        caret_at(&mut doc, 0, 5);
        doc.insert_text("!");
        assert!(doc.can_undo());
        doc.set_blocks(vec![text("other")]);
        assert!(!doc.can_undo());
        assert_eq!(doc.caret(), Cursor::new(0, 0));
        assert_eq!(plain(&mut doc, 0), "other");
    }

    #[test]
    fn typing_inserts_at_the_caret_and_advances_it() {
        let mut doc = doc_from(vec![text("hello")]);
        caret_at(&mut doc, 0, 5);
        doc.insert_text(" world");
        assert_eq!(plain(&mut doc, 0), "hello world");
        assert_eq!(doc.caret(), Cursor::new(0, 11));
        // Typing in the middle keeps the text after the caret.
        caret_at(&mut doc, 0, 5);
        doc.insert_text(",");
        assert_eq!(plain(&mut doc, 0), "hello, world");
    }

    #[test]
    fn typing_over_a_selection_replaces_it() {
        let mut doc = doc_from(vec![text("hello world")]);
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 6),
            focus: Cursor::new(0, 11),
        });
        doc.insert_text("there");
        assert_eq!(plain(&mut doc, 0), "hello there");
        assert_eq!(doc.caret(), Cursor::new(0, 11));
    }

    #[test]
    fn typing_over_a_cross_block_selection_merges_the_ends() {
        let mut doc = doc_from(vec![text("one"), text("two"), text("three")]);
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 1),
            focus: Cursor::new(2, 2),
        });
        doc.insert_text("X");
        assert_eq!(doc.block_count(), 1);
        assert_eq!(plain(&mut doc, 0), "oXree");
        assert_eq!(doc.caret(), Cursor::new(0, 2));
    }

    #[test]
    fn html_round_trips_through_edits_with_marks_intact() {
        let mut doc = doc_from(vec![text("ab<strong>cd</strong>ef")]);
        caret_at(&mut doc, 0, 2);
        doc.insert_text("XY");
        assert_eq!(doc.blocks()[0].html, "abXY<strong>cd</strong>ef");
        caret_at(&mut doc, 0, 6);
        doc.insert_text("Z");
        assert_eq!(doc.blocks()[0].html, "abXY<strong>cdZ</strong>ef");
    }

    #[test]
    fn empty_paragraphs_serialise_to_the_empty_string() {
        let mut doc = doc_from(vec![text("abc")]);
        doc.select_all();
        doc.backspace();
        assert_eq!(doc.blocks()[0].html, "");
        assert_eq!(plain(&mut doc, 0), "");
    }

    #[test]
    fn grapheme_aware_backspace_removes_a_whole_cluster() {
        let mut doc = doc_from(vec![text("a👨‍👩‍👧b")]);
        caret_at(&mut doc, 0, "a👨‍👩‍👧".len());
        doc.backspace();
        assert_eq!(plain(&mut doc, 0), "ab");
        assert_eq!(doc.caret(), Cursor::new(0, 1));
    }

    #[test]
    fn backspace_at_start_merges_into_the_previous_block() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 1, 0);
        doc.backspace();
        assert_eq!(doc.block_count(), 1);
        assert_eq!(plain(&mut doc, 0), "onetwo");
        assert_eq!(doc.caret(), Cursor::new(0, 3));
    }

    #[test]
    fn backspace_at_start_of_a_styled_block_turns_it_into_text() {
        let mut doc = doc_from(vec![text("one"), typed(BlockType::Heading2, "title")]);
        caret_at(&mut doc, 1, 0);
        doc.backspace();
        assert_eq!(doc.block_count(), 2);
        assert_eq!(doc.blocks()[1].block_type, BlockType::Text);
        assert_eq!(plain(&mut doc, 1), "title");
    }

    #[test]
    fn backspace_before_a_divider_deletes_the_divider() {
        let mut doc = doc_from(vec![
            text("one"),
            typed(BlockType::Divider, ""),
            text("two"),
        ]);
        caret_at(&mut doc, 2, 0);
        doc.backspace();
        assert_eq!(doc.block_count(), 2);
        assert_eq!(doc.blocks()[1].block_type, BlockType::Text);
        assert_eq!(plain(&mut doc, 1), "two");
    }

    #[test]
    fn forward_delete_merges_the_next_block() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 0, 3);
        doc.delete_forward();
        assert_eq!(doc.block_count(), 1);
        assert_eq!(plain(&mut doc, 0), "onetwo");
        assert_eq!(doc.caret(), Cursor::new(0, 3));
    }

    #[test]
    fn forward_delete_at_the_end_refuses_to_merge_into_a_code_block() {
        let mut doc = doc_from(vec![text("one"), typed(BlockType::Code, "let x = 1;")]);
        caret_at(&mut doc, 0, 3);
        doc.delete_forward();
        assert_eq!(doc.block_count(), 2);
        assert_eq!(plain(&mut doc, 0), "one");
    }

    #[test]
    fn enter_splits_at_the_caret_and_keeps_marks() {
        let mut doc = doc_from(vec![text("ab<strong>cd</strong>ef")]);
        caret_at(&mut doc, 0, 4);
        doc.split_block();
        assert_eq!(doc.blocks()[0].html, "ab<strong>cd</strong>");
        assert_eq!(doc.blocks()[1].html, "ef");
        assert_eq!(doc.caret(), Cursor::new(1, 0));
    }

    #[test]
    fn enter_at_the_start_inserts_an_empty_line_above() {
        let mut doc = doc_from(vec![text("hello")]);
        caret_at(&mut doc, 0, 0);
        doc.split_block();
        assert_eq!(doc.block_count(), 2);
        assert_eq!(plain(&mut doc, 0), "");
        assert_eq!(plain(&mut doc, 1), "hello");
        assert_eq!(doc.caret(), Cursor::new(1, 0));
    }

    #[test]
    fn enter_on_an_empty_list_item_resets_it_to_text() {
        let mut doc = doc_from(vec![typed(BlockType::Bulleted, "")]);
        caret_at(&mut doc, 0, 0);
        doc.split_block();
        assert_eq!(doc.block_count(), 1);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
    }

    #[test]
    fn enter_on_an_empty_nested_item_outdents_it() {
        let mut parent = typed(BlockType::Bulleted, "parent");
        parent.depth = Some(0);
        let mut child = typed(BlockType::Bulleted, "");
        child.depth = Some(1);
        let mut doc = doc_from(vec![parent, child]);
        caret_at(&mut doc, 1, 0);
        doc.split_block();
        assert_eq!(doc.blocks()[1].depth_or_zero(), 0);
        assert_eq!(doc.block_count(), 2);
    }

    #[test]
    fn enter_continues_a_list_and_leaves_todo_unchecked() {
        let mut doc = doc_from(vec![typed(BlockType::Bulleted, "one")]);
        caret_at(&mut doc, 0, 3);
        doc.split_block();
        assert_eq!(doc.blocks()[1].block_type, BlockType::Bulleted);
        assert_eq!(doc.blocks()[1].checked, None);

        let mut todo = typed(BlockType::Todo, "task");
        todo.checked = Some(true);
        let mut doc = doc_from(vec![todo]);
        caret_at(&mut doc, 0, 4);
        doc.split_block();
        assert_eq!(doc.blocks()[1].block_type, BlockType::Todo);
        assert_eq!(doc.blocks()[1].checked, None);
        // The original item keeps its checked state.
        assert_eq!(doc.blocks()[0].checked, Some(true));
    }

    #[test]
    fn enter_continues_numbered_lists_and_carries_list_starts() {
        let mut first = typed(BlockType::Numbered, "five");
        first.list_start = Some(5);
        let mut doc = doc_from(vec![first]);
        caret_at(&mut doc, 0, 4);
        doc.split_block();
        assert_eq!(doc.blocks()[1].block_type, BlockType::Numbered);
        let numbers = doc.list_numbers();
        let first_id = doc.blocks()[0].id.clone();
        let second_id = doc.blocks()[1].id.clone();
        assert_eq!(numbers[&first_id].ordinal, 5);
        assert_eq!(numbers[&second_id].ordinal, 6);
    }

    #[test]
    fn deleting_the_head_of_a_list_carries_its_start_number() {
        let mut first = typed(BlockType::Numbered, "five");
        first.list_start = Some(5);
        let mut second = typed(BlockType::Numbered, "six");
        second.depth = Some(0);
        let mut doc = doc_from(vec![first, second]);
        let second_id = doc.blocks()[1].id.clone();
        // Retype the head away, which is what the number was attached to.
        caret_at(&mut doc, 0, 0);
        doc.delete_block(0);
        let numbers = doc.list_numbers();
        assert_eq!(numbers[&second_id].ordinal, 6);
    }

    #[test]
    fn markdown_prefixes_convert_the_block() {
        for (prefix, expected) in [
            ("#", BlockType::Heading1),
            ("##", BlockType::Heading2),
            ("###", BlockType::Heading3),
            ("####", BlockType::Heading4),
            ("#####", BlockType::Heading5),
            ("######", BlockType::Heading6),
            ("-", BlockType::Bulleted),
            ("*", BlockType::Bulleted),
            ("+", BlockType::Bulleted),
            ("[]", BlockType::Todo),
            ("[x]", BlockType::Todo),
            (">", BlockType::Quote),
        ] {
            let mut doc = doc_from(vec![text(prefix)]);
            caret_at(&mut doc, 0, prefix.len());
            assert!(
                doc.markdown_prefix_on_space(),
                "prefix {prefix:?} should convert"
            );
            assert_eq!(doc.blocks()[0].block_type, expected, "prefix {prefix:?}");
            assert_eq!(doc.blocks()[0].html, "", "the prefix is eaten");
        }
    }

    #[test]
    fn markdown_numbered_prefix_records_its_start() {
        let mut doc = doc_from(vec![text("7.")]);
        caret_at(&mut doc, 0, 2);
        assert!(doc.markdown_prefix_on_space());
        assert_eq!(doc.blocks()[0].block_type, BlockType::Numbered);
        assert_eq!(doc.blocks()[0].list_start, Some(7));
    }

    #[test]
    fn markdown_dashes_become_a_divider_with_a_paragraph_after_it() {
        let mut doc = doc_from(vec![text("---")]);
        caret_at(&mut doc, 0, 3);
        assert!(doc.markdown_prefix_on_space());
        assert_eq!(doc.blocks()[0].block_type, BlockType::Divider);
        assert_eq!(doc.block_count(), 2);
        assert_eq!(doc.blocks()[1].block_type, BlockType::Text);
        assert_eq!(doc.caret(), Cursor::new(1, 0));
    }

    #[test]
    fn markdown_fence_becomes_a_code_block() {
        let mut doc = doc_from(vec![text("```")]);
        caret_at(&mut doc, 0, 3);
        assert!(doc.markdown_prefix_on_space());
        assert_eq!(doc.blocks()[0].block_type, BlockType::Code);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
    }

    #[test]
    fn markdown_prefix_only_applies_to_plain_text_blocks() {
        let mut doc = doc_from(vec![typed(BlockType::Quote, "#")]);
        caret_at(&mut doc, 0, 1);
        assert!(!doc.markdown_prefix_on_space());
        assert_eq!(doc.blocks()[0].block_type, BlockType::Quote);
    }

    #[test]
    fn markdown_prefix_does_not_eat_text_after_the_caret() {
        let mut doc = doc_from(vec![text("#hello")]);
        caret_at(&mut doc, 0, 1);
        assert!(doc.markdown_prefix_on_space());
        assert_eq!(doc.blocks()[0].block_type, BlockType::Heading1);
        assert_eq!(plain(&mut doc, 0), "hello");
    }

    #[test]
    fn tab_indents_a_block_and_its_children_and_shift_tab_restores() {
        let mut child = typed(BlockType::Bulleted, "child");
        child.depth = Some(1);
        let mut doc = doc_from(vec![
            text("intro"),
            typed(BlockType::Bulleted, "one"),
            child,
        ]);
        caret_at(&mut doc, 1, 3);
        doc.indent_selection(1);
        assert_eq!(doc.blocks()[1].depth_or_zero(), 1);
        assert_eq!(doc.blocks()[2].depth_or_zero(), 2);
        doc.indent_selection(-1);
        assert_eq!(doc.blocks()[1].depth_or_zero(), 0);
        assert_eq!(doc.blocks()[2].depth_or_zero(), 1);
    }

    #[test]
    fn tab_over_a_cross_block_selection_only_moves_roots() {
        let mut child = typed(BlockType::Bulleted, "child");
        child.depth = Some(1);
        let mut doc = doc_from(vec![
            text("intro"),
            typed(BlockType::Bulleted, "one"),
            child,
            typed(BlockType::Bulleted, "two"),
        ]);
        doc.set_selection(Selection {
            anchor: Cursor::new(1, 0),
            focus: Cursor::new(3, 3),
        });
        doc.indent_selection(1);
        // The child moved with its parent rather than being indented twice.
        assert_eq!(doc.blocks()[1].depth_or_zero(), 1);
        assert_eq!(doc.blocks()[2].depth_or_zero(), 2);
        assert_eq!(doc.blocks()[3].depth_or_zero(), 1);
    }

    #[test]
    fn indent_never_exceeds_the_depth_limit() {
        let blocks: Vec<Block> = (0..=MAX_BLOCK_DEPTH_I32)
            .map(|depth| {
                let mut block = typed(BlockType::Bulleted, "item");
                block.depth = Some(depth);
                block
            })
            .collect();
        assert_eq!(blocks.len(), 7);
        let mut doc = doc_from(blocks);
        caret_at(&mut doc, 6, 4);
        doc.indent_selection(1);
        // The block is already at the deepest level the Markdown writer supports.
        assert_eq!(doc.blocks()[6].depth_or_zero(), MAX_BLOCK_DEPTH_I32);
    }

    #[test]
    fn todo_toggle_and_collapse_toggle_flip_their_flags() {
        let mut doc = doc_from(vec![
            typed(BlockType::Todo, "task"),
            typed(BlockType::Toggle, "sum"),
        ]);
        doc.toggle_checked(0);
        assert_eq!(doc.blocks()[0].checked, Some(true));
        doc.toggle_collapsed(1);
        assert_eq!(doc.blocks()[1].collapsed, Some(true));
    }

    #[test]
    fn collapsed_toggles_hide_their_children() {
        let mut toggle = typed(BlockType::Toggle, "toggle");
        toggle.collapsed = Some(true);
        let mut child = text("child");
        child.depth = Some(1);
        let mut sibling = text("sibling");
        sibling.depth = Some(0);
        let doc = doc_from(vec![toggle, child, sibling]);
        assert_eq!(doc.visible_indices(), vec![0, 2]);
    }

    #[test]
    fn undo_restores_blocks_and_selection() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 1, 0);
        doc.insert_text("X");
        assert_eq!(plain(&mut doc, 1), "Xtwo");
        assert!(doc.undo());
        assert_eq!(plain(&mut doc, 1), "two");
        assert_eq!(doc.caret(), Cursor::new(1, 0));
        assert!(doc.redo());
        assert_eq!(plain(&mut doc, 1), "Xtwo");
    }

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        let mut doc = doc_from(vec![text("")]);
        caret_at(&mut doc, 0, 0);
        for ch in ["h", "e", "l", "l", "o"] {
            doc.insert_text(ch);
        }
        assert_eq!(plain(&mut doc, 0), "hello");
        assert!(doc.undo());
        assert_eq!(plain(&mut doc, 0), "");
        assert!(!doc.can_undo());
    }

    #[test]
    fn moving_the_caret_ends_the_typing_run() {
        let mut doc = doc_from(vec![text("")]);
        caret_at(&mut doc, 0, 0);
        doc.insert_text("ab");
        caret_at(&mut doc, 0, 2);
        doc.insert_text("cd");
        assert!(doc.undo());
        assert_eq!(plain(&mut doc, 0), "ab");
    }

    #[test]
    fn a_new_edit_clears_the_redo_stack() {
        let mut doc = doc_from(vec![text("one")]);
        caret_at(&mut doc, 0, 3);
        doc.insert_text("!");
        assert!(doc.undo());
        assert!(doc.can_redo());
        caret_at(&mut doc, 0, 0);
        doc.insert_text(">");
        assert!(!doc.can_redo());
    }

    #[test]
    fn backspace_coalesces_into_one_undo_step() {
        let mut doc = doc_from(vec![text("hello")]);
        caret_at(&mut doc, 0, 5);
        doc.backspace();
        doc.backspace();
        assert_eq!(plain(&mut doc, 0), "hel");
        assert!(doc.undo());
        assert_eq!(plain(&mut doc, 0), "hello");
    }

    #[test]
    fn moving_blocks_reorders_them_and_carries_subtrees() {
        let mut parent = text("parent");
        parent.depth = Some(0);
        let mut child = text("child");
        child.depth = Some(1);
        let other = text("other");
        let mut doc = doc_from(vec![parent, child, other]);
        caret_at(&mut doc, 2, 0);
        doc.move_selection_blocks(-1);
        assert_eq!(doc.blocks()[0].html, "other");
        assert_eq!(doc.blocks()[1].html, "parent");
        assert_eq!(doc.blocks()[2].html, "child");
        assert_eq!(doc.blocks()[2].depth_or_zero(), 1);
    }

    #[test]
    fn moving_blocks_stops_at_the_document_start_and_end() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 0, 0);
        doc.move_selection_blocks(-1);
        assert_eq!(blocks_html(&doc), vec!["one", "two"]);
        caret_at(&mut doc, 1, 0);
        doc.move_selection_blocks(1);
        assert_eq!(blocks_html(&doc), vec!["one", "two"]);
    }

    #[test]
    fn set_block_type_clears_flags_and_keeps_content() {
        let mut todo = typed(BlockType::Todo, "task");
        todo.checked = Some(true);
        let mut doc = doc_from(vec![todo]);
        caret_at(&mut doc, 0, 4);
        doc.set_block_type(BlockType::Heading3);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Heading3);
        assert_eq!(doc.blocks()[0].checked, None);
        assert_eq!(plain(&mut doc, 0), "task");
    }

    #[test]
    fn turning_a_table_into_text_keeps_its_cells() {
        let mut table = new_block(BlockType::Table, "first");
        table.id = "table-1".to_string();
        table.table = Some(gn_core::block_model::new_table_data("first"));
        let mut doc = doc_from(vec![table]);
        doc.set_block_type(BlockType::Text);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(plain(&mut doc, 0), "first");
        assert_eq!(doc.blocks()[0].table, None);
    }

    #[test]
    fn toggle_mark_applies_and_removes_across_a_range() {
        let mut doc = doc_from(vec![text("hello world")]);
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 6),
            focus: Cursor::new(0, 11),
        });
        doc.toggle_mark(Mark::Bold);
        assert_eq!(doc.blocks()[0].html, "hello <strong>world</strong>");
        doc.toggle_mark(Mark::Bold);
        assert_eq!(doc.blocks()[0].html, "hello world");
    }

    #[test]
    fn toggle_mark_refuses_a_cross_block_selection() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        doc.set_selection(Selection {
            anchor: Cursor::new(0, 1),
            focus: Cursor::new(1, 2),
        });
        doc.toggle_mark(Mark::Italic);
        assert_eq!(blocks_html(&doc), vec!["one", "two"]);
    }

    #[test]
    fn select_all_covers_the_whole_note() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        doc.select_all();
        assert_eq!(
            doc.selection(),
            Selection {
                anchor: Cursor::new(0, 0),
                focus: Cursor::new(1, 3),
            }
        );
    }

    #[test]
    fn double_click_word_range_picks_the_word() {
        let mut doc = doc_from(vec![text("hello brave world")]);
        doc.select_word_at(Cursor::new(0, 8));
        assert_eq!(
            doc.selection(),
            Selection {
                anchor: Cursor::new(0, 6),
                focus: Cursor::new(0, 11),
            }
        );
    }

    #[test]
    fn home_and_end_move_within_the_block() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 1, 2);
        doc.move_home(false);
        assert_eq!(doc.caret(), Cursor::new(1, 0));
        doc.move_end(false);
        assert_eq!(doc.caret(), Cursor::new(1, 3));
        doc.move_document_start(false);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
        doc.move_document_end(false);
        assert_eq!(doc.caret(), Cursor::new(1, 3));
    }

    #[test]
    fn arrows_cross_block_boundaries() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        caret_at(&mut doc, 0, 0);
        doc.move_left(false);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
        doc.move_right(false);
        assert_eq!(doc.caret(), Cursor::new(0, 1));
        caret_at(&mut doc, 0, 3);
        doc.move_right(false);
        assert_eq!(doc.caret(), Cursor::new(1, 0));
        doc.move_left(false);
        assert_eq!(doc.caret(), Cursor::new(0, 3));
    }

    #[test]
    fn word_movement_uses_word_boundaries() {
        let mut doc = doc_from(vec![text("hello brave world")]);
        caret_at(&mut doc, 0, 0);
        doc.move_word_right(false);
        assert_eq!(doc.caret(), Cursor::new(0, 6));
        doc.move_word_right(false);
        assert_eq!(doc.caret(), Cursor::new(0, 12));
        doc.move_word_left(false);
        assert_eq!(doc.caret(), Cursor::new(0, 6));
    }

    #[test]
    fn shift_arrow_extends_the_selection() {
        let mut doc = doc_from(vec![text("hello")]);
        caret_at(&mut doc, 0, 0);
        doc.move_right(true);
        doc.move_right(true);
        assert_eq!(
            doc.selection(),
            Selection {
                anchor: Cursor::new(0, 0),
                focus: Cursor::new(0, 2),
            }
        );
        // A plain arrow collapses to the moving end.
        doc.move_left(false);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
        assert!(doc.selection().is_empty());
    }

    #[test]
    fn paste_of_multiple_lines_creates_blocks() {
        let mut doc = doc_from(vec![text("XY")]);
        caret_at(&mut doc, 0, 1);
        doc.insert_plain_text("a\nb\nc");
        assert_eq!(doc.block_count(), 3);
        assert_eq!(plain(&mut doc, 0), "Xa");
        assert_eq!(plain(&mut doc, 1), "b");
        assert_eq!(plain(&mut doc, 2), "cY");
        assert_eq!(doc.caret(), Cursor::new(2, 1));
    }

    #[test]
    fn paste_of_plain_text_preserves_newlines_in_a_code_block() {
        let mut doc = doc_from(vec![typed(BlockType::Code, "")]);
        caret_at(&mut doc, 0, 0);
        doc.insert_plain_text("line one\nline two");
        assert_eq!(doc.block_count(), 1);
        assert_eq!(plain(&mut doc, 0), "line one\nline two");
    }

    #[test]
    fn paste_line_markdown_becomes_inline_html() {
        let mut doc = doc_from(vec![text("")]);
        caret_at(&mut doc, 0, 0);
        doc.insert_plain_text("**bold**\nplain");
        assert_eq!(doc.blocks()[0].html, "<strong>bold</strong>");
        assert_eq!(doc.blocks()[1].html, "plain");
    }

    #[test]
    fn ime_marked_text_is_replaced_and_committed() {
        let mut doc = doc_from(vec![text("ab")]);
        caret_at(&mut doc, 0, 2);
        doc.replace_marked(Cursor::new(0, 2), Cursor::new(0, 2), "にほ", None);
        assert_eq!(plain(&mut doc, 0), "abにほ");
        assert_eq!(
            doc.marked(),
            Some(&MarkedText {
                block: 0,
                range: 2..8,
            })
        );
        doc.replace_marked(Cursor::new(0, 2), Cursor::new(0, 8), "日本", None);
        assert_eq!(plain(&mut doc, 0), "ab日本");
        assert_eq!(doc.marked().unwrap().range, 2..8);
        doc.unmark();
        assert!(doc.marked().is_none());
        // The whole composition is one undo step.
        doc.undo();
        assert_eq!(plain(&mut doc, 0), "ab");
    }

    #[test]
    fn global_offsets_round_trip_through_the_virtual_document() {
        let mut doc = doc_from(vec![text("one"), text("two"), text("three")]);
        for (index, length) in [(0, 3), (1, 3), (2, 5)] {
            let text = doc.text_of(index);
            assert_eq!(text.len(), length);
            for offset in [0, length] {
                let cursor = Cursor::new(index, offset);
                let global = doc.global_offset(cursor);
                assert_eq!(doc.cursor_from_global(global), cursor);
            }
        }
        // The separators round-trip to the end of the previous block.
        let after_first = doc.global_offset(Cursor::new(0, 3)) + 1;
        assert_eq!(doc.cursor_from_global(after_first), Cursor::new(1, 0));
        assert_eq!(doc.document_text(), "one\ntwo\nthree");
    }

    #[test]
    fn word_range_covers_whitespace_runs() {
        assert_eq!(word_range("a  b", 1), 1..3);
        assert_eq!(word_range("a  b", 2), 1..3);
        assert_eq!(word_range("", 0), 0..0);
    }

    #[test]
    fn settle_gaps_clears_a_risky_zero_gap() {
        let list = typed(BlockType::Bulleted, "item");
        let mut started_as_list = text("was a list item");
        started_as_list.blank_before = Some(0);
        let mut numbered_after_para = typed(BlockType::Numbered, "2.");
        numbered_after_para.blank_before = Some(0);
        let mut blocks = settle_gaps(
            vec![list, started_as_list, text("gap"), numbered_after_para],
            1,
        );
        // A paragraph written tight under a list item would be that item's lazy continuation: that
        // gap is cleared. The numbered item's own gap is checked when its predecessor settles.
        assert_eq!(blocks[1].blank_before, None);
        assert_eq!(blocks[3].blank_before, Some(0));
        blocks = settle_gaps(blocks, 2);
        assert_eq!(blocks[3].blank_before, None);
    }

    #[test]
    fn block_colors_survive_edits() {
        let mut block = text("abc");
        block.color = Some(BlockColor::RedBackground);
        let mut doc = doc_from(vec![block]);
        caret_at(&mut doc, 0, 3);
        doc.insert_text("d");
        assert_eq!(doc.blocks()[0].color, Some(BlockColor::RedBackground));
    }

    #[test]
    fn move_subtrees_preserves_depths() {
        let mut a = text("a");
        a.depth = Some(0);
        let mut a1 = text("a1");
        a1.depth = Some(1);
        let mut b = text("b");
        b.depth = Some(0);
        let mut doc = doc_from(vec![a, a1, b]);
        caret_at(&mut doc, 0, 0);
        doc.move_selection_blocks(1);
        assert_eq!(doc.depths(), vec![0, 0, 1]);
    }

    #[test]
    fn delete_block_keeps_a_document() {
        let mut doc = doc_from(vec![text("only")]);
        caret_at(&mut doc, 0, 0);
        doc.delete_block(0);
        assert_eq!(doc.block_count(), 1);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(doc.blocks()[0].html, "");
    }

    #[test]
    fn undo_after_structural_edit_restores_ids_and_content() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        let ids: Vec<String> = doc.blocks().iter().map(|block| block.id.clone()).collect();
        caret_at(&mut doc, 1, 0);
        doc.backspace();
        assert_eq!(doc.block_count(), 1);
        doc.undo();
        assert_eq!(doc.block_count(), 2);
        assert_eq!(
            doc.blocks()
                .iter()
                .map(|block| block.id.clone())
                .collect::<Vec<_>>(),
            ids
        );
    }

    #[test]
    fn visible_and_previous_editable_helpers_skip_non_text_blocks() {
        let doc = doc_from(vec![
            text("one"),
            typed(BlockType::Divider, ""),
            text("two"),
        ]);
        assert_eq!(doc.previous_editable_block(2), Some(0));
        assert_eq!(doc.next_editable_block(0), Some(2));
    }

    // -------------------------------------------------------------------------------------
    // Pass-2 block-menu / slash-menu operations
    // -------------------------------------------------------------------------------------

    #[test]
    fn slash_item_deletes_the_typed_query_and_converts_the_block() {
        let mut doc = doc_from(vec![text("/h1 Title")]);
        // Typed `/h1` then a space: the menu applies heading 1 to everything after the trigger.
        doc.apply_slash_item(0, 0..4, BlockType::Heading1);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Heading1);
        assert_eq!(plain(&mut doc, 0), "Title");
        assert_eq!(doc.caret(), Cursor::new(0, 0));
        // One undo step puts the line and its text back.
        doc.undo();
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(plain(&mut doc, 0), "/h1 Title");
    }

    #[test]
    fn slash_divider_on_an_empty_remainder_leaves_a_paragraph_below() {
        let mut doc = doc_from(vec![text("/divider")]);
        doc.apply_slash_item(0, 0..8, BlockType::Divider);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Divider);
        assert_eq!(doc.block_count(), 2);
        assert_eq!(doc.blocks()[1].block_type, BlockType::Text);
        assert_eq!(doc.caret(), Cursor::new(1, 0));
    }

    #[test]
    fn slash_divider_keeps_text_after_the_caret() {
        let mut doc = doc_from(vec![text("/hr keep me")]);
        // `/hr` up to the space is the range; "keep me" stays in the block.
        doc.apply_slash_item(0, 0..4, BlockType::Divider);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(plain(&mut doc, 0), "keep me");
        assert_eq!(doc.blocks()[1].block_type, BlockType::Divider);
        assert_eq!(doc.blocks()[2].block_type, BlockType::Text);
        assert_eq!(doc.caret(), Cursor::new(2, 0));
    }

    #[test]
    fn slash_table_uses_the_remainder_as_its_first_cell() {
        let mut doc = doc_from(vec![text("/table cell A")]);
        doc.apply_slash_item(0, 0..7, BlockType::Table);
        let block = &doc.blocks()[0];
        assert_eq!(block.block_type, BlockType::Table);
        let table = block.table.as_ref().expect("table data");
        assert_eq!(table.cells[0][0], "cell A");
        assert_eq!(table.cells.len(), 2);
        assert_eq!(doc.caret(), Cursor::new(0, 0));
    }

    #[test]
    fn slash_code_keeps_the_remainder_literally() {
        let mut doc = doc_from(vec![text("/code")]);
        doc.apply_slash_item(0, 0..5, BlockType::Code);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Code);
        assert_eq!(plain(&mut doc, 0), "");
        assert_eq!(doc.caret(), Cursor::new(0, 0));
    }

    #[test]
    fn slash_image_becomes_a_placeholder_with_alt_text() {
        let mut doc = doc_from(vec![text("/image cat")]);
        doc.apply_slash_item(0, 0..7, BlockType::Image);
        let block = &doc.blocks()[0];
        assert_eq!(block.block_type, BlockType::Image);
        assert_eq!(
            block
                .image
                .as_ref()
                .and_then(|image| image.alt.clone())
                .as_deref(),
            Some("cat")
        );
        assert_eq!(block.html, "");
    }

    #[test]
    fn turn_into_specific_blocks_keeps_content_and_records_one_undo_step() {
        let mut doc = doc_from(vec![
            text("plain"),
            typed(BlockType::Todo, "task"),
            text("other"),
        ]);
        doc.toggle_checked(1);
        assert_eq!(doc.blocks()[1].checked, Some(true));
        let ids = doc.ids_at(&[0, 1]);
        assert!(doc.set_block_type_at(&ids, BlockType::Heading2));
        assert_eq!(doc.blocks()[0].block_type, BlockType::Heading2);
        assert_eq!(plain(&mut doc, 0), "plain");
        assert_eq!(doc.blocks()[1].block_type, BlockType::Heading2);
        assert_eq!(doc.blocks()[1].checked, None);
        assert_eq!(plain(&mut doc, 1), "task");
        // The unrelated block is untouched.
        assert_eq!(doc.blocks()[2].block_type, BlockType::Text);
        doc.undo();
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(doc.blocks()[1].block_type, BlockType::Todo);
        assert_eq!(doc.blocks()[1].checked, Some(true));
    }

    #[test]
    fn turn_into_a_table_takes_its_cells_from_the_text() {
        let mut doc = doc_from(vec![text("alpha beta")]);
        let ids = doc.ids_at(&[0]);
        assert!(doc.set_block_type_at(&ids, BlockType::Table));
        assert_eq!(doc.blocks()[0].block_type, BlockType::Table);
        assert_eq!(
            doc.blocks()[0].table.as_ref().unwrap().cells[0][0],
            "alpha beta"
        );
        // Turning it back into text returns the cells.
        assert!(doc.set_block_type_at(&ids, BlockType::Text));
        assert_eq!(plain(&mut doc, 0), "alpha beta");
    }

    #[test]
    fn block_colours_apply_to_text_blocks_and_skip_colour_less_ones() {
        let mut doc = doc_from(vec![
            typed(BlockType::Bulleted, "item"),
            typed(BlockType::Code, "let x = 1;"),
            text("para"),
        ]);
        let ids = doc.ids_at(&[0, 1, 2]);
        assert!(doc.set_block_colors(&ids, BlockColor::RedBackground));
        assert_eq!(doc.blocks()[0].color, Some(BlockColor::RedBackground));
        // A code block cannot carry a colour.
        assert_eq!(doc.blocks()[1].color, None);
        assert_eq!(doc.blocks()[2].color, Some(BlockColor::RedBackground));
        // Default clears it everywhere, and a second identical call is a no-op.
        assert!(doc.set_block_colors(&ids, BlockColor::Default));
        assert_eq!(doc.blocks()[0].color, None);
        assert!(!doc.set_block_colors(&ids, BlockColor::Default));
        doc.undo();
        assert_eq!(doc.blocks()[0].color, Some(BlockColor::RedBackground));
    }

    #[test]
    fn duplicate_blocks_copies_the_subtree_with_fresh_ids() {
        let mut parent = text("parent");
        parent.depth = Some(0);
        let mut child = text("child");
        child.depth = Some(1);
        let mut doc = doc_from(vec![parent, child, text("tail")]);
        let ids = doc.ids_at(&[0]);
        let copies = doc.duplicate_blocks(&ids, false);
        assert_eq!(copies.len(), 2, "the subtree travels with its root");
        assert_eq!(doc.block_count(), 5);
        assert_eq!(doc.blocks()[0].id, ids[0]);
        // The copies are inserted after the whole selected group, keeping its shape.
        assert_eq!(doc.blocks()[2].html, "parent");
        assert_eq!(doc.blocks()[2].depth_or_zero(), 0);
        assert_eq!(doc.blocks()[3].html, "child");
        assert_eq!(doc.blocks()[3].depth_or_zero(), 1);
        assert!(doc.blocks()[2].id != doc.blocks()[0].id);
        // The caret sits at the end of the last copy.
        assert_eq!(doc.caret(), Cursor::new(3, 5));
        doc.undo();
        assert_eq!(doc.block_count(), 3);
    }

    #[test]
    fn delete_blocks_removes_subtrees_and_keeps_a_document() {
        let mut parent = text("parent");
        parent.depth = Some(0);
        let mut child = text("child");
        child.depth = Some(1);
        let mut doc = doc_from(vec![text("before"), parent, child, text("after")]);
        let ids: std::collections::HashSet<String> = doc.ids_at(&[1]).into_iter().collect();
        let removed = doc.delete_blocks(&ids);
        assert_eq!(removed.len(), 2);
        assert_eq!(doc.block_count(), 2);
        assert_eq!(doc.blocks()[0].html, "before");
        assert_eq!(doc.blocks()[1].html, "after");
        // The caret is at the end of the surviving block before the deleted run.
        assert_eq!(doc.caret(), Cursor::new(0, 6));

        let all: std::collections::HashSet<String> =
            doc.blocks().iter().map(|block| block.id.clone()).collect();
        doc.delete_blocks(&all);
        assert_eq!(doc.block_count(), 1);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Text);
        assert_eq!(doc.blocks()[0].html, "");
    }

    #[test]
    fn insert_block_after_lands_past_the_subtree() {
        let mut parent = text("parent");
        parent.depth = Some(0);
        let mut child = text("child");
        child.depth = Some(1);
        let mut doc = doc_from(vec![parent, child, text("tail")]);
        let inserted = doc.insert_block_after(0).expect("inserted");
        assert_eq!(inserted, 2);
        assert_eq!(doc.block_count(), 4);
        assert_eq!(doc.blocks()[2].block_type, BlockType::Text);
        assert_eq!(doc.blocks()[2].html, "");
        assert_eq!(doc.blocks()[2].depth_or_zero(), 0);
        assert_eq!(doc.caret(), Cursor::new(2, 0));
    }

    #[test]
    fn moving_block_roots_moves_whole_subtrees_among_siblings() {
        let mut a = text("a");
        a.depth = Some(0);
        let mut a_child = text("a1");
        a_child.depth = Some(1);
        let mut b = text("b");
        b.depth = Some(0);
        let mut doc = doc_from(vec![a, a_child, b]);
        caret_at(&mut doc, 0, 0);
        let roots = vec![doc.blocks()[2].id.clone()];
        assert!(doc.move_block_roots(&roots, -1));
        assert_eq!(doc.blocks()[0].html, "b");
        assert_eq!(doc.blocks()[1].html, "a");
        assert_eq!(doc.blocks()[2].html, "a1");
        assert_eq!(doc.depths(), vec![0, 0, 1]);
        // Already at the top: a no-op, not a move into the neighbour's subtree.
        assert!(!doc.move_block_roots(&roots, -1));
        assert_eq!(doc.blocks()[0].html, "b");
    }

    #[test]
    fn moving_blocks_by_id_lands_the_subtree_at_the_target_edge() {
        let mut doc = doc_from(vec![text("a"), text("b"), text("c")]);
        let ids = doc.ids_at(&[0]);
        let target = doc.blocks()[2].id.clone();
        assert!(doc.move_block_ids(&ids, &target, gn_core::block_model::DropEdge::After));
        assert_eq!(blocks_html(&doc), vec!["b", "c", "a"]);
        // Dropping a block next to itself changes nothing.
        let ids = doc.ids_at(&[0]);
        let target = doc.blocks()[0].id.clone();
        assert!(!doc.move_block_ids(&ids, &target, gn_core::block_model::DropEdge::Before));
        doc.undo();
        assert_eq!(blocks_html(&doc), vec!["a", "b", "c"]);
    }

    #[test]
    fn block_menu_operations_record_undo_steps() {
        let mut doc = doc_from(vec![text("one"), text("two")]);
        let ids = doc.ids_at(&[0]);
        let copies = doc.duplicate_blocks(&ids, false);
        assert_eq!(copies.len(), 1);
        doc.undo();
        assert_eq!(doc.block_count(), 2);
        let ids: std::collections::HashSet<String> = doc.ids_at(&[1]).into_iter().collect();
        doc.delete_blocks(&ids);
        assert_eq!(doc.block_count(), 1);
        doc.undo();
        assert_eq!(doc.block_count(), 2);
    }

    // ----- heading anchors (AnchorEditor) --------------------------------------------------

    fn heading(level: BlockType, html: &str) -> Block {
        let mut block = typed(level, html);
        block.id = format!("h{}", block.id);
        block
    }

    #[test]
    fn a_heading_anchor_edit_is_one_undo_step_and_reaches_the_line() {
        let mut doc = doc_from(vec![heading(BlockType::Heading2, "Plan")]);
        assert!(doc.set_block_heading_anchor(0, Some(" {#plan}".to_string())));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "## Plan {#plan}"
        );
        // The spelling the editor handed over rides through verbatim (multiple ids, odd spacing).
        assert!(doc.set_block_heading_anchor(0, Some("  {#a}\t{#b}".to_string())));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "## Plan  {#a}\t{#b}"
        );
        // Re-saving the identical suffix is a no-op (no stray undo entry).
        assert!(!doc.set_block_heading_anchor(0, Some("  {#a}\t{#b}".to_string())));
        doc.undo();
        assert_eq!(doc.blocks()[0].heading_anchor.as_deref(), Some(" {#plan}"));
        // Clearing writes the bare heading.
        assert!(doc.set_block_heading_anchor(0, None));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "## Plan"
        );
    }

    #[test]
    fn only_headings_can_carry_an_anchor() {
        let mut doc = doc_from(vec![text("plain")]);
        assert!(!doc.set_block_heading_anchor(0, Some(" {#nope}".to_string())));
        assert_eq!(doc.blocks()[0].heading_anchor, None);
    }

    // ----- callout kinds (the callout picker) ---------------------------------------------

    #[test]
    fn a_callout_kind_edit_is_one_undo_step_and_reaches_the_marker() {
        let mut callout = typed(BlockType::Callout, "Careful!");
        callout.id = "callout1".to_string();
        let mut doc = doc_from(vec![callout]);
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "> [!note] Careful!"
        );
        assert!(doc.set_callout_kind(0, Some("warning".to_string())));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "> [!warning] Careful!"
        );
        // Re-picking the same kind is a no-op.
        assert!(!doc.set_callout_kind(0, Some("warning".to_string())));
        doc.undo();
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "> [!note] Careful!"
        );
        // Only callouts carry a kind.
        let mut doc = doc_from(vec![text("plain")]);
        assert!(!doc.set_callout_kind(0, Some("tip".to_string())));
    }

    #[test]
    fn a_yfm_containers_kind_edit_rewrites_its_own_header() {
        let blocks =
            gn_core::markdown::markdown_to_blocks("{% note info %}\nSaved.\n{% endnote %}");
        let mut doc = doc_from(blocks);
        assert_eq!(doc.blocks()[0].block_type, BlockType::Callout);
        assert!(doc.set_callout_kind(0, Some("warning".to_string())));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "{% note warning %}\nSaved.\n{% endnote %}"
        );
    }

    // ----- multi-cell paste ----------------------------------------------------------------

    fn paste_doc() -> EditorDocument {
        let mut table = new_block(BlockType::Table, "");
        table.id = "paste".to_string();
        table.table = Some(gn_core::block_model::TableData {
            cells: vec![
                vec!["a".to_string(), "b".to_string()],
                vec!["c".to_string(), "d".to_string()],
            ],
            header_row: Some(false),
            header_column: Some(false),
            align: Some(vec![Some(gn_core::block_model::ColumnAlign::Center), None]),
            widths: Some(vec![3, 4]),
            pad: Some(1),
        });
        doc_from(vec![table])
    }

    // ----- image resize persistence (` =Wx` YFM suffix) ------------------------------------

    #[test]
    fn a_resized_image_writes_the_yfm_width_suffix_as_one_undo_step() {
        let mut image = new_block(BlockType::Image, "");
        image.id = "img1".to_string();
        image.image = Some(gn_core::block_model::ImageData {
            src: "Attachments/cat.png".to_string(),
            alt: Some("cat".to_string()),
            width: None,
            height: None,
        });
        let mut doc = doc_from(vec![image]);
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "![cat](Attachments/cat.png)"
        );
        // The resize gesture commits the rounded width and clears the height (the ratio follows the
        // width; a stale height would letterbox the picture on reload).
        let current = doc.blocks()[0].image.clone().expect("image");
        let next = gn_core::block_model::ImageData {
            width: Some(600.0),
            height: None,
            ..current
        };
        assert!(doc.set_image(0, next));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "![cat](Attachments/cat.png =600x)"
        );
        // One undo step returns the unsized image.
        doc.undo();
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(doc.blocks()),
            "![cat](Attachments/cat.png)"
        );
        // Re-committing the width a second time is a fresh edit only if the caller asks for one —
        // the gesture itself checks before calling, so a returned-to width writes nothing.
    }

    #[test]
    fn a_pasted_grid_fills_the_table_as_one_undo_step() {
        let mut doc = paste_doc();
        let matrix = vec![
            vec!["1".to_string(), "2".to_string(), "3".to_string()],
            vec!["4".to_string()],
        ];
        assert!(doc.paste_table_grid(0, 1, 1, &matrix));
        let cells = &doc.blocks()[0].table.as_ref().expect("table").cells;
        assert_eq!(
            cells,
            &vec![
                vec![
                    "a".to_string(),
                    "b".to_string(),
                    "".to_string(),
                    "".to_string()
                ],
                vec![
                    "c".to_string(),
                    "1".to_string(),
                    "2".to_string(),
                    "3".to_string()
                ],
                vec![
                    "".to_string(),
                    "4".to_string(),
                    "".to_string(),
                    "".to_string()
                ],
            ]
        );
        // All of it returns in one undo step.
        doc.undo();
        let cells = &doc.blocks()[0].table.as_ref().expect("table").cells;
        assert_eq!(cells[1], vec!["c".to_string(), "d".to_string()]);
    }
}
