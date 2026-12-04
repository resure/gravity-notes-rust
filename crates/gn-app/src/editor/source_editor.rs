//! A multi-line plain-text editor for gpui 0.2.2.
//!
//! The Rust counterpart of the original app's `SourceSurface`/`SourceEditor` pair: the raw Markdown
//! surface (⌘⇧;, `--font-mono` 14/1.6, tab-size 2) and the plain-text note surface. It owns the
//! text, selection, IME marked text, undo/redo, mouse selection and scrolling; the caller only
//! decides typography, colours, geometry and what to do with edits (autosave).
//!
//! The design separates the parts that are worth testing from the parts that need a window:
//!
//! * [`TextBuffer`], [`Selection`], [`UndoStack`], the grapheme/word/line movement helpers,
//!   [`enter_continuation`] and [`indent_lines`] are pure and unit-tested below.
//! * `SourceEditor` (an entity) is the stateful shell: keyboard/mouse/clipboard/IME handlers that
//!   call the pure operations.
//! * `SourceEditorElement` is a custom [`Element`] that paints lazily shaped lines. Only the logical
//!   lines intersecting the viewport are shaped (per-line [`TextRun`] runs), so a 10k-line note
//!   costs a viewport of shaping per keystroke rather than the whole note.
//!
//! # Rendering contract
//!
//! The editor scrolls **inside itself**: it wants a bounded height (a `flex_1().min_h_0()` slot)
//! and paints its own scroll offset, caret and selection. Give it a parent that provides a definite
//! height; it falls back to [`SourceEditorOptions::min_height`] when the parent cannot.
//!
//! # Input
//!
//! Character input and IME go through [`EntityInputHandler`] (the platform text input context calls
//! `replace_text_in_range` here), exactly like the single-line [`crate::widgets::TextInput`]. The
//! control keys (arrows/delete/home/end/enter/tab and the ⌘-combinations) are handled both as raw
//! [`KeyDownEvent`]s — so the widget is usable with no keymap registration at all — and as named
//! [`actions`], attached with `.on_action` on the widget's own wrapper. If the app later registers
//! those actions in a keymap, gpui dispatches the action and skips the raw fallback (action
//! handlers stop propagation by default in the bubble phase), so a key is never handled twice.
//!
//! # Syntax highlighting
//!
//! The Markdown source surface is highlighted like the original's CodeMirror editor: every logical
//! line is tokenized by [`crate::ui::syntax::markdown_line_spans`] (headings, strong/emphasis/
//! strikethrough, inline code, links and wiki links, blockquotes, list markers, YFM callout
//! markers, fenced-code markers and the fenced code itself), and the resulting per-byte spans are
//! turned into shaped runs by [`SourceEditor::runs_for_line`]. Plain-text notes get no highlighting.
//!
//! Lines are tokenized lazily, only when they are shaped, and cached per line together with the
//! fenced-code state that decides their context; an edit drops the cache from the changed line
//! onward ([`MarkdownCache`]). A 10k-line note therefore tokenizes only the lines a viewport paints
//! (plus the lines between the cache head and the viewport after a jump), never the whole document
//! per keystroke. [`SourceEditor::set_spans`] remains for callers that want to decorate text
//! themselves; those spans are applied after the Markdown ones and win where they overlap.
//!
//! The palette comes from the editor's own [`SourceEditorTheme`] colours: the body ink says which
//! theme mode we are in, and the accent wash's RGB is the accent swatch, so
//! [`crate::ui::syntax::SourceSyntax::detect`] can rebuild the Sol tokens the original's
//! `markdownStyle` reads (`--text-1/2/3`, `--link`).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, FontStyle, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render,
    ScrollWheelEvent, SharedString, StrikethroughStyle, Style, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, actions, div, fill, font, point, prelude::*, px, relative,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::ui::syntax::{self, MarkdownSpan, SourceSyntax};

actions!(
    source_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectAll,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        InsertNewline,
        InsertTab,
        InsertBacktab,
    ]
);

/// The key context this widget registers while focused. A keymap may bind the actions above with
/// `Some(KEY_CONTEXT)`; nothing breaks when it does not (the raw key handlers cover the same keys).
pub const KEY_CONTEXT: &str = "SourceEditor";

/// The caret width in logical pixels — a hair wider than the CSS 1.5px border the original draws.
const CARET_WIDTH: f32 = 1.5;

/// How many measure/visible passes one frame may run while lazy line heights settle.
const MEASURE_PASSES: usize = 6;

// ────────────────────────────────────────────────────────────────────────────────────────────────
// Public configuration
// ────────────────────────────────────────────────────────────────────────────────────────────────

/// Colours for a [`SourceEditor`]. Kept as plain gpui colours so the widget has no dependency on
/// the app's theme module; the caller maps Sol tokens onto it (see the wiring report).
#[derive(Clone, Debug, PartialEq)]
pub struct SourceEditorTheme {
    /// Body text (`var(--text-1)`).
    pub text_color: Hsla,
    /// Text selection (`var(--accent-selection)` — the app's 35% accent wash).
    pub selection_color: Hsla,
    /// The caret (`var(--text-1)`).
    pub caret_color: Hsla,
    /// Optional surface behind the text; `None` lets the pane's paper show through (the original's
    /// `background: none`).
    pub background: Option<Hsla>,
}

impl Default for SourceEditorTheme {
    fn default() -> Self {
        Self {
            text_color: gpui::black(),
            selection_color: Hsla::from(gpui::rgba(0x3311ff30)),
            caret_color: gpui::black(),
            background: None,
        }
    }
}

/// Typography, layout and colours for a [`SourceEditor`].
///
/// Use [`SourceEditorOptions::source_markdown`] for the ⌘⇧; raw-Markdown surface and
/// [`SourceEditorOptions::plain_text`] for plain-text notes; both values are then freely adjustable.
#[derive(Clone, Debug)]
pub struct SourceEditorOptions {
    /// The font family, e.g. `"SF Mono"` (source) or the editor font (plain text).
    pub font_family: SharedString,
    /// Font size in pixels — 14 for source mode.
    pub font_size: f32,
    /// Line height in pixels — `14 * 1.6 = 22.4` for source mode (CSS `line-height: 1.6`).
    pub line_height: f32,
    /// Wrap long logical lines at the available width (CodeMirror's `EditorView.lineWrapping`).
    pub wrap: bool,
    /// Tab width in spaces. `Tab` inserts this many spaces; `tab-size: 2` in the original.
    pub tab_width: usize,
    /// Continue Markdown list/blockquote prefixes on `Enter` (the source surface does; plain-text
    /// notes do not).
    pub markdown_continuation: bool,
    /// Left/right inset, matching the pane's `--editor-gutter` (28px in the original).
    pub padding_x: f32,
    /// Top inset (`padding: 4px …` in `.block-editor-markup`).
    pub padding_top: f32,
    /// Bottom inset; keeps the last line from being pinned to the bottom edge while scrolling.
    pub padding_bottom: f32,
    /// A floor for the height the element requests when its parent's height is indefinite.
    pub min_height: f32,
    /// Colours.
    pub theme: SourceEditorTheme,
}

impl SourceEditorOptions {
    /// Raw-Markdown source mode: `--font-mono` 14px / 1.6 (`22.4px`), tab-size 2.
    pub fn source_markdown(font_family: impl Into<SharedString>) -> Self {
        Self {
            font_family: font_family.into(),
            font_size: 14.0,
            line_height: 22.4,
            wrap: true,
            tab_width: 2,
            markdown_continuation: true,
            padding_x: 16.0,
            padding_top: 4.0,
            padding_bottom: 120.0,
            min_height: 120.0,
            theme: SourceEditorTheme::default(),
        }
    }

    /// Plain-text notes: `--gn-editor-font` at its configured size and line-height multiplier.
    pub fn plain_text(
        font_family: impl Into<SharedString>,
        font_size: f32,
        line_height_multiplier: f32,
    ) -> Self {
        let line_height = (font_size * line_height_multiplier.max(1.0)).max(font_size);
        Self {
            font_family: font_family.into(),
            font_size,
            line_height,
            wrap: true,
            tab_width: 2,
            markdown_continuation: false,
            padding_x: 20.0,
            padding_top: 4.0,
            padding_bottom: 120.0,
            min_height: 120.0,
            theme: SourceEditorTheme::default(),
        }
    }
}

impl Default for SourceEditorOptions {
    fn default() -> Self {
        Self::source_markdown("SF Mono")
    }
}

/// One run of styled bytes, for a future syntax-highlighting pass.
///
/// Ranges are byte offsets into the buffer, exclusive at the end. Spans may overlap; later spans in
/// the list win for the bytes they both cover, which keeps "base colour then a bold sub-range"
/// simple to express.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceSpan {
    pub range: Range<usize>,
    /// `None` keeps the theme's text colour.
    pub color: Option<Hsla>,
    /// `None` keeps the regular weight.
    pub weight: Option<FontWeight>,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

impl SourceSpan {
    pub fn new(range: Range<usize>) -> Self {
        Self {
            range,
            color: None,
            weight: None,
            italic: false,
            underline: false,
            strikethrough: false,
        }
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
// Pure text model
// ────────────────────────────────────────────────────────────────────────────────────────────────

/// A `String` plus a table of logical-line start offsets. All offsets are UTF-8 byte offsets; the
/// newline itself belongs to neither line (a trailing `\n` yields an empty last line, like every
/// editor's line model).
#[derive(Clone, Debug, Default)]
pub struct TextBuffer {
    text: String,
    line_starts: Vec<usize>,
}

impl TextBuffer {
    pub fn new(text: impl Into<String>) -> Self {
        let mut buffer = Self {
            text: text.into(),
            line_starts: Vec::new(),
        };
        buffer.rebuild_line_starts();
        buffer
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Always at least one line, even for the empty buffer.
    pub fn line_count(&self) -> usize {
        self.line_starts.len().max(1)
    }

    /// Byte offset of the start of `line`. Out-of-range lines clamp to the buffer length.
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts
            .get(line)
            .copied()
            .unwrap_or_else(|| self.text.len())
    }

    /// Byte offset just past the line's content, excluding its trailing newline. Out-of-range lines
    /// clamp to the buffer length.
    pub fn line_end(&self, line: usize) -> usize {
        match self.line_starts.get(line + 1) {
            Some(next) => next.saturating_sub(1).min(self.text.len()),
            None => self.text.len(),
        }
    }

    pub fn line_range(&self, line: usize) -> Range<usize> {
        self.line_start(line)..self.line_end(line)
    }

    pub fn line_text(&self, line: usize) -> &str {
        let range = self.line_range(line);
        self.text.get(range).unwrap_or_default()
    }

    /// The logical line containing `offset`; offsets at a line start belong to that line, offsets at
    /// the very end of a trailing-newline buffer belong to the trailing empty line.
    pub fn line_of_offset(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        self.line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    /// Replace `range` with `new_text`, returning the new caret offset (just past the insertion).
    /// Degenerate ranges on user data are clamped, never panicking.
    pub fn replace(&mut self, range: Range<usize>, new_text: &str) -> usize {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end).max(start);
        self.text.replace_range(start..end, new_text);
        self.rebuild_line_starts();
        start + new_text.len()
    }

    /// The greatest char boundary at or before `offset` (`offset` itself when it is one).
    pub fn clamp_boundary(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while offset > 0 && !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn rebuild_line_starts(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        for (index, byte) in self.text.bytes().enumerate() {
            if byte == b'\n' {
                self.line_starts.push(index + 1);
            }
        }
    }
}

/// A selection with a fixed anchor and a movable focus (the caret). Byte offsets, always on char
/// boundaries; the queryable range is normalized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

impl Selection {
    pub fn collapsed(offset: usize) -> Self {
        Self {
            anchor: offset,
            focus: offset,
        }
    }

    pub fn new(anchor: usize, focus: usize) -> Self {
        Self { anchor, focus }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn reversed(&self) -> bool {
        self.focus < self.anchor
    }

    pub fn move_to(&mut self, offset: usize) {
        *self = Self::collapsed(offset);
    }

    pub fn select_to(&mut self, offset: usize) {
        self.focus = offset;
    }

    pub fn select_all(&mut self, len: usize) {
        self.anchor = 0;
        self.focus = len;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditKind {
    /// Character input / deletes: consecutive edits coalesce into one undo unit until something else
    /// happens (a caret move, a paste, an indent…).
    Typing,
    /// Paste, cut, indent, newline-continuation-clearing…
    Other,
}

#[derive(Clone, Debug)]
struct Snapshot {
    text: String,
    selection: Selection,
}

/// A snapshot-based undo/redo stack. `record` is called *before* an edit with the pre-edit state;
/// undo swaps the current state for the recorded one. Typing runs coalesce: the first keystroke of a
/// run records a snapshot and the following keystrokes reuse it, so one undo removes what the user
/// perceives as one typed chunk. `break_coalescing` is called for anything that ends a run.
#[derive(Clone, Debug, Default)]
pub struct UndoStack {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    coalescing: bool,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.coalescing = false;
    }

    /// Whether a snapshot is needed for an edit of this kind. `Typing` edits after the first of a run
    /// return `false`.
    pub fn should_record(&self, coalesce: bool) -> bool {
        !coalesce || !self.coalescing
    }

    /// Push the pre-edit state. Clears the redo branch, as every editor does.
    pub fn record(&mut self, text: String, selection: Selection, coalesce: bool) {
        self.undo.push(Snapshot { text, selection });
        self.redo.clear();
        self.coalescing = coalesce;
    }

    pub fn break_coalescing(&mut self) {
        self.coalescing = false;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Returns the state to restore, or `None` when there is nothing to undo.
    pub fn undo(
        &mut self,
        current_text: String,
        current_selection: Selection,
    ) -> Option<(String, Selection)> {
        let snapshot = self.undo.pop()?;
        self.redo.push(Snapshot {
            text: current_text,
            selection: current_selection,
        });
        self.coalescing = false;
        Some((snapshot.text, snapshot.selection))
    }

    /// Returns the state to restore, or `None` when there is nothing to redo.
    pub fn redo(
        &mut self,
        current_text: String,
        current_selection: Selection,
    ) -> Option<(String, Selection)> {
        let snapshot = self.redo.pop()?;
        self.undo.push(Snapshot {
            text: current_text,
            selection: current_selection,
        });
        self.coalescing = false;
        Some((snapshot.text, snapshot.selection))
    }
}

// ── Grapheme / word movement ─────────────────────────────────────────────────────────────────────

/// The grapheme boundary before `offset` (or 0).
pub fn previous_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    let mut previous = 0;
    for (index, _) in text.grapheme_indices(true) {
        if index >= offset {
            break;
        }
        previous = index;
    }
    previous
}

/// The grapheme boundary after `offset` (or the buffer length).
pub fn next_grapheme_boundary(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    for (index, grapheme) in text.grapheme_indices(true) {
        let end = index + grapheme.len();
        if end > offset {
            return end;
        }
    }
    text.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn grapheme_class(grapheme: &str) -> CharClass {
    let Some(ch) = grapheme.chars().next() else {
        return CharClass::Space;
    };
    if ch.is_whitespace() {
        CharClass::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Start of the word (or punctuation run) before `offset`; skips whitespace immediately before the
/// caret the way macOS text fields do (option-left lands at the start of the previous word).
pub fn previous_word_boundary(text: &str, offset: usize) -> usize {
    let mut index = offset.min(text.len());
    while index > 0 {
        let previous = previous_grapheme_boundary(text, index);
        if previous == index {
            break;
        }
        if grapheme_class(&text[previous..]) == CharClass::Space {
            index = previous;
        } else {
            break;
        }
    }
    if index == 0 {
        return 0;
    }
    let previous = previous_grapheme_boundary(text, index);
    let class = grapheme_class(&text[previous..]);
    loop {
        let previous = previous_grapheme_boundary(text, index);
        if previous == index || grapheme_class(&text[previous..]) != class {
            break;
        }
        index = previous;
    }
    index
}

/// The end of the word / punctuation run at `offset`; whitespace is skipped forward to the start of
/// the next word. This is the option-right behaviour: stops at word ends.
pub fn next_word_boundary(text: &str, offset: usize) -> usize {
    let len = text.len();
    let mut index = offset.min(len);
    if index >= len {
        return len;
    }
    let class = grapheme_class(&text[index..]);
    if class == CharClass::Space {
        while index < len && grapheme_class(&text[index..]) == CharClass::Space {
            index = next_grapheme_boundary(text, index);
        }
        return index;
    }
    while index < len && grapheme_class(&text[index..]) == class {
        index = next_grapheme_boundary(text, index);
    }
    index
}

/// The word (or punctuation / whitespace run) around `offset` — double-click selection.
pub fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let len = text.len();
    let offset = offset.min(len);
    let class = if offset < len {
        grapheme_class(&text[offset..])
    } else if offset > 0 {
        let previous = previous_grapheme_boundary(text, offset);
        grapheme_class(&text[previous..])
    } else {
        CharClass::Space
    };
    let mut start = offset;
    let mut end = offset;
    while start > 0 {
        let previous = previous_grapheme_boundary(text, start);
        if grapheme_class(&text[previous..]) != class {
            break;
        }
        start = previous;
    }
    while end < len && grapheme_class(&text[end..]) == class {
        end = next_grapheme_boundary(text, end);
    }
    if start == end && end < len {
        end = next_grapheme_boundary(text, end);
    }
    if start == end && start > 0 {
        start = previous_grapheme_boundary(text, start);
    }
    start..end
}

// ── UTF-16 conversion (the platform input protocol speaks UTF-16) ────────────────────────────────

pub fn offset_from_utf16(text: &str, offset_utf16: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_offset = 0;
    for ch in text.chars() {
        if utf16_offset >= offset_utf16 {
            break;
        }
        utf16_offset += ch.len_utf16();
        utf8_offset += ch.len_utf8();
    }
    utf8_offset
}

pub fn offset_to_utf16(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_offset = 0;
    for ch in text.chars() {
        if utf8_offset >= offset {
            break;
        }
        utf8_offset += ch.len_utf8();
        utf16_offset += ch.len_utf16();
    }
    utf16_offset
}

// ── Markdown Enter continuation ─────────────────────────────────────────────────────────────────

/// What `Enter` should insert after the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Continuation {
    /// Insert a newline followed by this prefix (list marker, blockquote prefix…).
    Prefix(String),
    /// The line is only an empty list item (e.g. `- `): drop it and leave an empty line.
    Clear,
}

/// The Markdown-list continuation CodeMirror's `markdownKeymap` gives the original source surface:
///
/// * `Enter` at the end of `- item` / `* item` / `+ item` starts the next item with the same bullet;
/// * ordered lists increment (`1. a` → `2. `, `3) a` → `4) `);
/// * `- [ ] task` / `- [x] task` continue with a fresh `- [ ] ` checkbox;
/// * blockquotes continue (`>` → `> `, `> > …` keeps its depth);
/// * indented list items keep their indentation;
/// * `Enter` on a bare marker (`- `) clears it instead of creating an endless list;
/// * anywhere else (and mid-line) the caller inserts a plain newline.
pub fn enter_continuation(text: &str, caret: usize) -> Option<Continuation> {
    let caret = caret.min(text.len());
    if !text.is_char_boundary(caret) {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[caret..]
        .find('\n')
        .map_or(text.len(), |index| caret + index);
    let line = &text[line_start..line_end];
    // Only continue at the end of the line (trailing spaces/tabs do not count).
    let caret_in_line = caret - line_start;
    let trimmed_len = line.trim_end_matches(|c: char| c == ' ' || c == '\t').len();
    if caret_in_line < trimmed_len {
        return None;
    }

    let bytes = line.as_bytes();
    let mut index = 0;
    // Blockquote markers: `> `, `> > `, at most three spaces of indent each.
    loop {
        let mut probe = index;
        while probe < bytes.len()
            && (bytes[probe] == b' ' || bytes[probe] == b'\t')
            && probe - index <= 3
        {
            probe += 1;
        }
        if probe < bytes.len() && bytes[probe] == b'>' {
            probe += 1;
            if probe < bytes.len() && (bytes[probe] == b' ' || bytes[probe] == b'\t') {
                probe += 1;
            }
            index = probe;
        } else {
            break;
        }
    }
    let mut quote = line[..index].to_string();
    let quote_end = index;
    // Indentation in front of the list marker.
    while index < bytes.len() && (bytes[index] == b' ' || bytes[index] == b'\t') {
        index += 1;
    }
    let indent = line[quote_end..index].to_string();
    let rest = &line[index..];

    let mut marker: Option<String> = None;
    let mut marker_end = index;
    if rest.len() >= 2 && matches!(rest.as_bytes()[0], b'-' | b'*' | b'+') {
        if rest.as_bytes()[1] == b' ' || rest.as_bytes()[1] == b'\t' {
            // Task list item: `- [ ] ` / `- [x] `.
            if rest.len() >= 5
                && rest.as_bytes()[2] == b'['
                && rest.as_bytes()[4] == b']'
                && (rest.as_bytes()[3] == b' '
                    || rest.as_bytes()[3] == b'x'
                    || rest.as_bytes()[3] == b'X')
            {
                let bullet = rest[0..1].to_string();
                let mut consumed = 5;
                if rest.len() > 5 && (rest.as_bytes()[5] == b' ' || rest.as_bytes()[5] == b'\t') {
                    consumed += 1;
                }
                marker = Some(format!("{bullet} [ ] "));
                marker_end = index + consumed;
            } else {
                marker = Some(rest[0..2].to_string());
                marker_end = index + 2;
            }
        }
    } else {
        // Ordered list: digits followed by `.` or `)` and a space.
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest.len() > digits + 1 {
            let delimiter = rest.as_bytes()[digits];
            if (delimiter == b'.' || delimiter == b')')
                && (rest.as_bytes()[digits + 1] == b' ' || rest.as_bytes()[digits + 1] == b'\t')
            {
                let number: u64 = rest[..digits].parse().unwrap_or(1);
                marker = Some(format!(
                    "{}{} ",
                    number.saturating_add(1),
                    delimiter as char
                ));
                marker_end = index + digits + 2;
            }
        }
    }

    let content_start = marker_end;
    let content_is_empty = line[content_start..]
        .chars()
        .all(|ch| ch == ' ' || ch == '\t');
    match marker {
        Some(_) if content_is_empty => Some(Continuation::Clear),
        Some(marker) => Some(Continuation::Prefix(format!("{quote}{indent}{marker}"))),
        None => {
            if quote.is_empty() {
                None
            } else {
                if !quote.ends_with(' ') && !quote.ends_with('\t') {
                    quote.push(' ');
                }
                Some(Continuation::Prefix(quote))
            }
        }
    }
}

// ── Tab / Shift-Tab indentation ─────────────────────────────────────────────────────────────────

fn line_start_before(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[..offset].rfind('\n').map_or(0, |index| index + 1)
}

fn line_end_after(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index)
}

/// Re-indent every logical line touched by `selection`. Returns
/// `(replace_range, replacement, new_selection)`; `None` when a dedent would change nothing.
///
/// `Tab` on a selection indents each line by `tab_width` spaces; `Shift-Tab` removes up to
/// `tab_width` leading spaces (or one leading tab) from each line.
pub fn indent_lines(
    text: &str,
    selection: Range<usize>,
    tab_width: usize,
    dedent: bool,
) -> Option<(Range<usize>, String, Range<usize>)> {
    if selection.start >= selection.end || text.is_empty() {
        return None;
    }
    let tab_width = tab_width.max(1);
    let first_start = line_start_before(text, selection.start);
    let mut last_start = line_start_before(text, selection.end);
    // A selection ending exactly at a line start does not touch that line.
    if last_start == selection.end && last_start > first_start {
        last_start = line_start_before(text, last_start.saturating_sub(1));
    }
    if last_start < first_start {
        last_start = first_start;
    }

    let mut replacement = String::new();
    // (line_start, line_end, delta, removed_prefix_len)
    let mut lines: Vec<(usize, usize, i64, usize)> = Vec::new();
    let mut line_start = first_start;
    loop {
        let line_end = line_end_after(text, line_start);
        let line = &text[line_start..line_end];
        let removed = if dedent {
            dedent_len(line, tab_width)
        } else {
            0
        };
        let delta = if dedent {
            -(removed as i64)
        } else {
            tab_width as i64
        };
        if !dedent {
            for _ in 0..tab_width {
                replacement.push(' ');
            }
        }
        replacement.push_str(&line[removed..]);
        lines.push((line_start, line_end, delta, removed));
        if line_start == last_start || line_end >= text.len() {
            break;
        }
        replacement.push('\n');
        line_start = line_end + 1;
        if line_start > last_start {
            break;
        }
    }
    if dedent && lines.iter().all(|(_, _, _, removed)| *removed == 0) {
        return None;
    }

    let replace_range = first_start..lines.last().map_or(first_start, |line| line.1);
    let map_offset = |offset: usize| -> usize {
        let mut shift: i64 = 0;
        for &(line_start, line_end, delta, removed) in &lines {
            if offset < line_start {
                break;
            }
            if offset <= line_end {
                if offset == line_start {
                    if dedent {
                        return (line_start as i64 + shift).max(0) as usize;
                    }
                    return offset;
                }
                if !dedent {
                    return (offset as i64 + shift + tab_width as i64) as usize;
                }
                if offset - line_start <= removed {
                    return (line_start as i64 + shift).max(0) as usize;
                }
                return (offset as i64 - removed as i64 + shift) as usize;
            }
            shift += delta;
        }
        (offset as i64 + shift).max(0) as usize
    };
    let new_selection = map_offset(selection.start)..map_offset(selection.end);
    Some((replace_range, replacement, new_selection))
}

fn dedent_len(line: &str, tab_width: usize) -> usize {
    let mut removed = 0;
    for ch in line.chars().take(tab_width) {
        if ch == ' ' {
            removed += 1;
        } else if ch == '\t' && removed == 0 {
            removed = 1;
            break;
        } else {
            break;
        }
    }
    removed
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
// Lazily shaped layout
// ────────────────────────────────────────────────────────────────────────────────────────────────

/// Everything the measured-line cache depends on besides the text.
#[derive(Clone, Debug)]
struct LayoutConfig {
    font_family: SharedString,
    font_size: f32,
    line_height: f32,
    wrap: bool,
    wrap_width: f32,
    padding_x: f32,
    padding_top: f32,
    padding_bottom: f32,
    /// Bumped by the entity for theme/span/marked-text changes, which do not change geometry but do
    /// change the shaped runs.
    revision: u64,
}

impl LayoutConfig {
    fn geometry_eq(&self, other: &Self) -> bool {
        self.font_size == other.font_size
            && self.line_height == other.line_height
            && self.wrap == other.wrap
            && self.wrap_width == other.wrap_width
            && self.padding_x == other.padding_x
            && self.padding_top == other.padding_top
            && self.padding_bottom == other.padding_bottom
            && self.font_family == other.font_family
    }
}

/// Per-editor layout cache. Measurements are keyed on the buffer revision; only lines that become
/// visible are shaped. Hidden lines are accounted for with a character-count estimate of their
/// wrapped height, which is what makes jumping into the middle of a 10k-line note cheap.
struct EditorLayout {
    config: Option<LayoutConfig>,
    text_rev: u64,
    line_count: usize,
    /// Shaped lines, indexed by logical line. `None` = not measured yet.
    measured: Vec<Option<WrappedLine>>,
    /// Lines whose shaping failed; they are painted as blanks rather than retried each frame.
    failed: Vec<bool>,
    /// Wrapped visual-line count for measured lines; 0 = unknown / estimate instead.
    wrap_counts: Vec<u32>,
    /// Byte length per logical line, for the estimate.
    line_lens: Vec<u32>,
    /// Top y (content coordinates, including padding) for each line; `line_count + 1` entries.
    prefix: Vec<f32>,
    total: f32,
    avg_char_width: f32,
    viewport: f32,
    bounds: Option<Bounds<Pixels>>,
    prefix_dirty: bool,
    scroll: f32,
    reveal: bool,
}

impl Default for EditorLayout {
    fn default() -> Self {
        Self {
            config: None,
            // `u64::MAX` forces the first `configure` call to initialise the line table even
            // though a fresh editor's `text_rev` is 0.
            text_rev: u64::MAX,
            line_count: 0,
            measured: Vec::new(),
            failed: Vec::new(),
            wrap_counts: Vec::new(),
            line_lens: Vec::new(),
            prefix: Vec::new(),
            total: 0.0,
            avg_char_width: 0.0,
            viewport: 0.0,
            bounds: None,
            prefix_dirty: true,
            scroll: 0.0,
            reveal: false,
        }
    }
}

impl EditorLayout {
    fn clear_measurements(&mut self) {
        for slot in &mut self.measured {
            *slot = None;
        }
        for failed in &mut self.failed {
            *failed = false;
        }
        for count in &mut self.wrap_counts {
            *count = 0;
        }
        self.prefix_dirty = true;
    }

    fn configure(
        &mut self,
        config: LayoutConfig,
        text_rev: u64,
        buffer: &TextBuffer,
        viewport: f32,
        window: &mut Window,
    ) {
        let geometry_changed = self
            .config
            .as_ref()
            .map_or(true, |old| !old.geometry_eq(&config));
        let revision_changed = self
            .config
            .as_ref()
            .map_or(true, |old| old.revision != config.revision);
        if geometry_changed {
            self.clear_measurements();
            self.avg_char_width =
                measure_average_char_width(&config.font_family, config.font_size, window);
        }
        if revision_changed {
            self.clear_measurements();
        }
        if self.text_rev != text_rev {
            self.text_rev = text_rev;
            self.line_count = buffer.line_count();
            self.line_lens.clear();
            self.line_lens.reserve(self.line_count);
            for line in 0..self.line_count {
                let start = buffer.line_start(line);
                let end = buffer.line_end(line);
                self.line_lens.push((end.saturating_sub(start)) as u32);
            }
            self.measured = std::mem::take(&mut self.measured);
            self.measured.clear();
            self.measured.resize_with(self.line_count, || None);
            self.failed.clear();
            self.failed.resize(self.line_count, false);
            self.wrap_counts.clear();
            self.wrap_counts.resize(self.line_count, 0);
            self.prefix.clear();
            self.prefix.resize(self.line_count + 1, 0.0);
            self.prefix_dirty = true;
        }
        self.config = Some(config);
        self.viewport = viewport.max(0.0);
        self.clamp_scroll();
    }

    fn ensure_prefix(&mut self) {
        if self.prefix_dirty {
            self.recompute_prefix();
        }
    }

    fn recompute_prefix(&mut self) {
        let Some(config) = self.config.as_ref() else {
            return;
        };
        let line_height = config.line_height.max(1.0);
        let chars_per_visual_line = if config.wrap {
            (config.wrap_width / self.avg_char_width.max(1.0)).max(1.0)
        } else {
            f32::MAX
        };
        if self.prefix.len() != self.line_count + 1 {
            self.prefix.resize(self.line_count + 1, 0.0);
        }
        let mut y = config.padding_top;
        self.prefix[0] = y;
        for line in 0..self.line_count {
            let wrapped = match self.wrap_counts.get(line).copied().unwrap_or(0) {
                0 => {
                    if config.wrap {
                        let chars = self.line_lens.get(line).copied().unwrap_or(0) as f32;
                        (chars / chars_per_visual_line).ceil().max(1.0)
                    } else {
                        1.0
                    }
                }
                count => count as f32,
            };
            y += line_height * wrapped;
            self.prefix[line + 1] = y;
        }
        self.total = y + config.padding_bottom;
        self.prefix_dirty = false;
    }

    fn max_scroll(&self) -> f32 {
        (self.total - self.viewport).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        self.ensure_prefix();
        let max = self.max_scroll();
        if !self.scroll.is_finite() {
            self.scroll = 0.0;
        }
        self.scroll = self.scroll.clamp(0.0, max);
    }

    fn scroll_by(&mut self, delta: f32) {
        self.ensure_prefix();
        self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
    }

    /// Logical lines at least partially in the viewport.
    fn visible_lines(&self) -> Range<usize> {
        if self.line_count == 0 || self.prefix.len() < self.line_count + 1 {
            return 0..0;
        }
        let top = self.scroll;
        let bottom = self.scroll + self.viewport;
        let first = self
            .prefix
            .partition_point(|&y| y <= top)
            .saturating_sub(1)
            .min(self.line_count.saturating_sub(1));
        let last = self
            .prefix
            .partition_point(|&y| y < bottom)
            .saturating_sub(1)
            .max(first)
            .min(self.line_count.saturating_sub(1));
        first..last + 1
    }

    fn line_for_content_y(&self, y: f32) -> usize {
        if self.line_count == 0 || self.prefix.is_empty() {
            return 0;
        }
        self.prefix
            .partition_point(|&top| top <= y)
            .saturating_sub(1)
            .min(self.line_count - 1)
    }

    fn line_top(&self, line: usize) -> f32 {
        self.prefix.get(line).copied().unwrap_or(0.0)
    }

    fn reveal_caret(&mut self, caret_top: f32, line_height: f32) {
        self.ensure_prefix();
        if caret_top < self.scroll {
            self.scroll = caret_top;
        } else if caret_top + line_height > self.scroll + self.viewport {
            self.scroll = caret_top + line_height - self.viewport;
        }
        self.clamp_scroll();
    }
}

fn measure_average_char_width(
    font_family: &SharedString,
    font_size: f32,
    window: &mut Window,
) -> f32 {
    const SAMPLE: &str = "mmmmmmmmmm";
    let font_size = font_size.max(1.0);
    let run = TextRun {
        len: SAMPLE.len(),
        font: font(font_family.clone()),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
        letter_spacing: None,
    };
    let width = window
        .text_system()
        .shape_text(
            SharedString::new_static(SAMPLE),
            px(font_size),
            &[run],
            None,
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(|line| f32::from(line.size(px(font_size)).width))
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(font_size * 0.6);
    width / SAMPLE.len() as f32
}

// ── Wrapped-line measurement helpers ────────────────────────────────────────────────────────────

/// Byte offsets where each visual line of a wrapped logical line starts (`[0, …wrap boundaries]`).
fn wrapped_segment_starts(line: &WrappedLine) -> Vec<usize> {
    let mut starts = Vec::with_capacity(line.wrap_boundaries().len() + 1);
    starts.push(0);
    for boundary in line.wrap_boundaries() {
        if let Some(run) = line.runs().get(boundary.run_ix) {
            if let Some(glyph) = run.glyphs.get(boundary.glyph_ix) {
                starts.push(glyph.index);
            }
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// `(visual line index, x)` for a byte offset inside one logical line.
fn offset_in_wrapped_line(line: &WrappedLine, starts: &[usize], offset: usize) -> (usize, f32) {
    let len = line.len();
    let offset = offset.min(len);
    if starts.is_empty() {
        return (0, 0.0);
    }
    // Prefer the start of the next visual line when the caret sits exactly on a wrap boundary.
    let segment = match starts.binary_search(&offset) {
        Ok(index) => index,
        Err(_) => starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1),
    };
    let segment = segment.min(starts.len() - 1);
    let base = f32::from(line.unwrapped_layout.x_for_index(starts[segment]));
    let x = f32::from(line.unwrapped_layout.x_for_index(offset)) - base;
    (segment, x)
}

/// `x` of `offset` relative to the start of visual line `segment`.
fn x_in_segment(line: &WrappedLine, starts: &[usize], segment: usize, offset: usize) -> f32 {
    let Some(&start) = starts.get(segment) else {
        return 0.0;
    };
    let base = f32::from(line.unwrapped_layout.x_for_index(start));
    f32::from(line.unwrapped_layout.x_for_index(offset.min(line.len()))) - base
}

/// Caret position inside one measured logical line: `(x, y)` relative to the line's top-left.
fn caret_position_in_line(line: &WrappedLine, line_height: f32, offset: usize) -> (f32, f32) {
    let starts = wrapped_segment_starts(line);
    let (segment, x) = offset_in_wrapped_line(line, &starts, offset);
    (x, line_height * segment as f32)
}

/// Content-coordinate `(x, y)` of a byte offset (`y` includes the top padding).
fn content_position(
    layout: &EditorLayout,
    buffer: &TextBuffer,
    line_height: f32,
    offset: usize,
) -> Option<(f32, f32)> {
    let offset = offset.min(buffer.len());
    let line = buffer.line_of_offset(offset);
    let measured = layout.measured.get(line)?.as_ref()?;
    let local = offset.saturating_sub(buffer.line_start(line));
    let (x, y_in_line) = caret_position_in_line(measured, line_height.max(1.0), local);
    Some((x, layout.line_top(line) + y_in_line))
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
/// Lines longer than this are not tokenized (they keep plain ink). A pathological note with one
/// enormous logical line must not make a single shape pass quadratic.
const MAX_HIGHLIGHT_LINE: usize = 20_000;

/// One tokenized logical line. `hash` is the line text's hash, checked on every cache hit, so a
/// buffer edit that bypassed [`SourceEditor::apply_raw_edit`]'s invalidation still re-tokenizes.
struct CachedLine {
    hash: u64,
    spans: Rc<Vec<MarkdownSpan>>,
    /// The fenced-code state at the end of this line, carried into the next.
    fence_after: Option<syntax::Fence>,
}

/// The source surface's lazy Markdown tokenization cache.
///
/// Lines are tokenized only when [`MarkdownCache::line_spans`] first walks past them; the walk
/// starts at the cache head, so a note opened at line 9000 tokenizes those 9000 lines once and
/// every later viewport is a cache hit. The editor truncates the cache at the first edited line
/// (any edit can change the fence state from there down), which keeps a keystroke O(visible lines).
#[derive(Default)]
struct MarkdownCache {
    lines: Vec<CachedLine>,
}

fn hash_line(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl MarkdownCache {
    fn clear(&mut self) {
        self.lines.clear();
    }

    /// Drop everything from `line` onward — the edited line and every fenced-code state derived
    /// from it.
    fn invalidate_from(&mut self, line: usize) {
        if self.lines.len() > line {
            self.lines.truncate(line);
        }
    }

    /// The spans for `line`, relative to the line's start, tokenizing the missing prefix first.
    fn line_spans(
        &mut self,
        buffer: &TextBuffer,
        line: usize,
        syntax: &SourceSyntax,
    ) -> Rc<Vec<MarkdownSpan>> {
        if line >= buffer.line_count() {
            return Rc::new(Vec::new());
        }
        if let Some(cached) = self.lines.get(line) {
            if cached.hash != hash_line(buffer.line_text(line)) {
                self.invalidate_from(line);
            }
        }
        while self.lines.len() <= line {
            let index = self.lines.len();
            let text = buffer.line_text(index);
            let hash = hash_line(text);
            let fence_before = self
                .lines
                .last()
                .and_then(|cached| cached.fence_after.clone());
            let mut state = syntax::MarkdownState {
                fence: fence_before,
            };
            let spans = if text.len() <= MAX_HIGHLIGHT_LINE {
                syntax::markdown_line_spans(text, &mut state, syntax)
            } else {
                Vec::new()
            };
            self.lines.push(CachedLine {
                hash,
                spans: Rc::new(spans),
                fence_after: state.fence,
            });
        }
        self.lines[line].spans.clone()
    }
}

/// The Markdown palette for these options, when this surface is the raw-Markdown view.
///
/// `source_markdown` enables `markdown_continuation`; `plain_text` does not, which is exactly the
/// split the original makes between the source surface's Markdown and plain-text mounts. The
/// palette is rebuilt from the editor's own colours so no extra wiring is needed in `app.rs`.
fn syntax_palette(options: &SourceEditorOptions) -> Option<SourceSyntax> {
    options
        .markdown_continuation
        .then(|| SourceSyntax::detect(options.theme.text_color, options.theme.selection_color))
}

// The editor entity
// ────────────────────────────────────────────────────────────────────────────────────────────────

type ChangeCallback = Box<dyn Fn(String, &mut Window, &mut App)>;

/// A focusable, multi-line, plain-text editor. Create it as an entity:
///
/// ```ignore
/// let editor = cx.new(|cx| {
///     SourceEditor::new(text, options, move |text, window, cx| { /* autosave */ }, cx)
/// });
/// ```
pub struct SourceEditor {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    selection: Selection,
    marked_range: Option<Range<usize>>,
    /// True between the first marked-text update of an IME composition and its commit.
    composition: bool,
    options: SourceEditorOptions,
    spans: Vec<SourceSpan>,
    /// The Markdown palette when this surface highlights Markdown (source mode); `None` for
    /// plain-text notes, which keep a single ink.
    syntax: Option<SourceSyntax>,
    /// Lazily tokenized Markdown line spans, keyed by logical line index and invalidated from the
    /// first edited line onward.
    markdown_cache: RefCell<MarkdownCache>,
    on_change: Option<ChangeCallback>,
    undo: UndoStack,
    layout: Rc<RefCell<EditorLayout>>,
    is_selecting: bool,
    /// Bumped on every buffer mutation; the layout drops its measurements when it changes.
    text_rev: u64,
    /// Bumped for colour/span/marked-text changes that alter the shaped runs.
    config_rev: u64,
    /// Preserved x while moving up/down through wrapped lines.
    desired_x: Option<f32>,
}

impl SourceEditor {
    pub fn new(
        text: impl Into<String>,
        options: SourceEditorOptions,
        on_change: impl Fn(String, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let syntax = syntax_palette(&options);
        Self {
            focus_handle: cx.focus_handle(),
            buffer: TextBuffer::new(text),
            selection: Selection::collapsed(0),
            marked_range: None,
            composition: false,
            options,
            spans: Vec::new(),
            syntax,
            markdown_cache: RefCell::new(MarkdownCache::default()),
            on_change: Some(Box::new(on_change)),
            undo: UndoStack::new(),
            layout: Rc::new(RefCell::new(EditorLayout::default())),
            is_selecting: false,
            text_rev: 0,
            config_rev: 0,
            desired_x: None,
        }
    }

    // ── Public state ──────────────────────────────────────────────────────────────────────────

    /// The current buffer text.
    pub fn text(&self) -> &str {
        self.buffer.as_str()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    pub fn options(&self) -> &SourceEditorOptions {
        &self.options
    }

    /// Replace the whole buffer (loading a note). Does not fire `on_change`, resets the caret to the
    /// start, clears undo history and the scroll offset.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.buffer = TextBuffer::new(text);
        self.markdown_cache.borrow_mut().clear();
        self.selection = Selection::collapsed(0);
        self.marked_range = None;
        self.composition = false;
        self.undo.clear();
        self.text_rev = self.text_rev.wrapping_add(1);
        self.config_rev = self.config_rev.wrapping_add(1);
        self.desired_x = None;
        let mut layout = self.layout.borrow_mut();
        layout.scroll = 0.0;
        layout.reveal = false;
        drop(layout);
        cx.notify();
    }

    /// Swap typography/geometry in place (e.g. the Settings › editor font changes).
    pub fn set_options(&mut self, options: SourceEditorOptions, cx: &mut Context<Self>) {
        self.syntax = syntax_palette(&options);
        self.markdown_cache.borrow_mut().clear();
        self.options = options;
        self.config_rev = self.config_rev.wrapping_add(1);
        cx.notify();
    }

    /// Update the colours without touching the text, selection or scroll position.
    pub fn set_theme(&mut self, theme: SourceEditorTheme, cx: &mut Context<Self>) {
        self.options.theme = theme;
        self.syntax = syntax_palette(&self.options);
        self.markdown_cache.borrow_mut().clear();
        self.config_rev = self.config_rev.wrapping_add(1);
        cx.notify();
    }

    pub fn theme(&self) -> &SourceEditorTheme {
        &self.options.theme
    }

    /// Provide syntax-highlighting spans (byte ranges) or clear them with an empty vector.
    pub fn set_spans(&mut self, spans: Vec<SourceSpan>, cx: &mut Context<Self>) {
        self.spans = spans;
        self.config_rev = self.config_rev.wrapping_add(1);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, _cx: &App) {
        self.layout.borrow_mut().reveal = true;
        self.focus_handle.focus(window);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// The pane hands `Backspace` to the title when the caret is alone on an empty first line (the
    /// original's `SourceHandle::atEmptyFirstLine`). Only true while focused.
    pub fn at_empty_first_line(&self, window: &Window) -> bool {
        self.is_focused(window)
            && self.selection.is_empty()
            && self.selection.focus == 0
            && self.buffer.line_end(0) == 0
    }

    pub fn selection_range(&self) -> Range<usize> {
        self.selection.range()
    }

    pub fn selection_reversed(&self) -> bool {
        self.selection.reversed()
    }

    pub fn caret_offset(&self) -> usize {
        self.buffer.clamp_boundary(self.selection.focus)
    }

    /// Collapse the selection to `offset` and scroll it into view.
    pub fn set_cursor(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.set_caret(offset, false, cx);
    }

    /// Select `range` and scroll its end into view.
    pub fn set_selection(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let start = self.buffer.clamp_boundary(range.start);
        let end = self.buffer.clamp_boundary(range.end).max(start);
        self.selection = Selection::new(start, end);
        self.desired_x = None;
        self.undo.break_coalescing();
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = Selection::new(0, self.buffer.len());
        self.desired_x = None;
        self.undo.break_coalescing();
        cx.notify();
    }

    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Current internal scroll offset, in pixels from the top of the content.
    pub fn scroll_offset(&self) -> f32 {
        self.layout.borrow().scroll
    }

    pub fn set_scroll_offset(&mut self, offset: f32, cx: &mut Context<Self>) {
        let mut layout = self.layout.borrow_mut();
        layout.ensure_prefix();
        layout.scroll = offset.max(0.0);
        layout.clamp_scroll();
        drop(layout);
        cx.notify();
    }

    /// Ask the next paint to scroll the caret into view (`focus` does this too).
    pub fn set_scroll_to_caret(&mut self, cx: &mut Context<Self>) {
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    // ── Editing primitives ───────────────────────────────────────────────────────────────────

    fn emit_change(&self, window: &mut Window, cx: &mut App) {
        if let Some(callback) = &self.on_change {
            callback(self.buffer.as_str().to_string(), window, cx);
        }
    }

    fn record_undo(&mut self, coalesce: bool) {
        if self.undo.should_record(coalesce) {
            self.undo
                .record(self.buffer.as_str().to_string(), self.selection, coalesce);
        }
    }

    /// Apply a replacement without undo/change bookkeeping; the caret lands after the inserted text.
    fn apply_raw_edit(&mut self, range: Range<usize>, new_text: &str) {
        let dirty_line = self.buffer.line_of_offset(range.start);
        self.markdown_cache.borrow_mut().invalidate_from(dirty_line);
        self.buffer.replace(range, new_text);
        self.text_rev = self.text_rev.wrapping_add(1);
        self.desired_x = None;
        self.layout.borrow_mut().reveal = true;
    }

    fn apply_edit(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.buffer.clamp_boundary(range.start);
        let end = self.buffer.clamp_boundary(range.end).max(start);
        if start == end && new_text.is_empty() {
            return;
        }
        self.record_undo(kind == EditKind::Typing);
        self.apply_raw_edit(start..end, new_text);
        self.selection = Selection::collapsed(start + new_text.len());
        self.marked_range = None;
        self.composition = false;
        self.emit_change(window, cx);
        cx.notify();
    }

    fn clamp_offset(&self, offset: usize) -> usize {
        self.buffer.clamp_boundary(offset)
    }

    /// Move the caret (collapsing the selection unless `extend`), scrolling it into view.
    fn set_caret(&mut self, offset: usize, extend: bool, cx: &mut Context<Self>) {
        let offset = self.clamp_offset(offset);
        if extend {
            self.selection.focus = offset;
        } else {
            self.selection = Selection::collapsed(offset);
        }
        self.desired_x = None;
        self.undo.break_coalescing();
        self.clear_marked();
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    fn clear_marked(&mut self) {
        if self.marked_range.take().is_some() {
            self.config_rev = self.config_rev.wrapping_add(1);
        }
        self.composition = false;
    }

    // ── Movement ───────────────────────────────────────────────────────────────────────────────

    fn move_horizontal(&mut self, direction: i32, extend: bool, cx: &mut Context<Self>) {
        let caret = self.caret_offset();
        if !extend && !self.selection.is_empty() {
            let range = self.selection.range();
            let target = if direction < 0 {
                range.start
            } else {
                range.end
            };
            self.set_caret(target, false, cx);
            return;
        }
        let text = self.buffer.as_str();
        let target = if direction < 0 {
            previous_grapheme_boundary(text, caret)
        } else {
            next_grapheme_boundary(text, caret)
        };
        self.set_caret(target, extend, cx);
    }

    fn move_word(&mut self, direction: i32, extend: bool, cx: &mut Context<Self>) {
        let caret = self.caret_offset();
        if !extend && !self.selection.is_empty() {
            let range = self.selection.range();
            let target = if direction < 0 {
                range.start
            } else {
                range.end
            };
            self.set_caret(target, false, cx);
            return;
        }
        let text = self.buffer.as_str();
        let target = if direction < 0 {
            previous_word_boundary(text, caret)
        } else {
            next_word_boundary(text, caret)
        };
        self.set_caret(target, extend, cx);
    }

    fn move_line_boundary(&mut self, start: bool, extend: bool, cx: &mut Context<Self>) {
        let caret = self.caret_offset();
        let line = self.buffer.line_of_offset(caret);
        let target = if start {
            self.buffer.line_start(line)
        } else {
            self.buffer.line_end(line)
        };
        self.set_caret(target, extend, cx);
    }

    fn move_document_boundary(&mut self, start: bool, extend: bool, cx: &mut Context<Self>) {
        let target = if start { 0 } else { self.buffer.len() };
        self.set_caret(target, extend, cx);
    }

    fn move_page(
        &mut self,
        direction: i32,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = {
            let layout = self.layout.borrow();
            let viewport = layout.viewport;
            let line_height = self.options.line_height.max(1.0);
            ((viewport / line_height) as i32 - 1).max(1)
        };
        self.move_vertical(direction * page, extend, window, cx);
    }

    /// Move the caret by visual lines (wrapped continuation lines included), preserving the desired
    /// x across consecutive vertical moves.
    fn move_vertical(
        &mut self,
        delta: i32,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delta == 0 {
            return;
        }
        let caret = self.caret_offset();
        let line_height = self.options.line_height.max(1.0);
        let line = self.buffer.line_of_offset(caret);
        self.ensure_measured(line, window);
        self.layout.borrow_mut().ensure_prefix();
        let current = {
            let layout = self.layout.borrow();
            content_position(&layout, &self.buffer, line_height, caret)
        };
        let Some((current_x, current_y)) = current else {
            return;
        };
        let goal_x = self.desired_x.unwrap_or(current_x);
        // Content y is only meaningful once prefix heights are up to date.
        {
            let mut layout = self.layout.borrow_mut();
            layout.ensure_prefix();
        }
        let mut target_y = current_y + line_height * delta as f32;
        let total = self.layout.borrow().total;
        let padding_top = self.options.padding_top;
        if target_y < padding_top {
            target_y = padding_top;
        }
        if target_y > total {
            target_y = (total - line_height).max(padding_top);
        }
        let mut target_line = self.layout.borrow().line_for_content_y(target_y);
        self.ensure_measured(target_line, window);
        {
            let mut layout = self.layout.borrow_mut();
            layout.ensure_prefix();
        }
        target_line = self.layout.borrow().line_for_content_y(target_y);

        let Some(measured) = self
            .layout
            .borrow()
            .measured
            .get(target_line)
            .and_then(|slot| slot.clone())
        else {
            return;
        };
        let line_top = self.layout.borrow().line_top(target_line);
        let starts = wrapped_segment_starts(&measured);
        let visual_lines = starts.len().max(1) as f32;
        let y_in_line = (target_y - line_top).clamp(0.0, (visual_lines - 1.0) * line_height);
        let x = goal_x.max(0.0);
        let index = match measured
            .closest_index_for_position(point(px(x), px(y_in_line)), px(line_height))
        {
            Ok(index) | Err(index) => index,
        };
        let offset = self.buffer.line_start(target_line) + index.min(measured.len());
        let offset = self.clamp_offset(offset);
        if extend {
            self.selection.focus = offset;
        } else {
            self.selection = Selection::collapsed(offset);
        }
        self.desired_x = Some(goal_x);
        self.undo.break_coalescing();
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    // ── Editing commands ──────────────────────────────────────────────────────────────────────

    fn delete_backward(&mut self, by_word: bool, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection.range();
        if !range.is_empty() {
            self.apply_edit(range, "", EditKind::Typing, window, cx);
            return;
        }
        let caret = self.caret_offset();
        let start = if by_word {
            previous_word_boundary(self.buffer.as_str(), caret)
        } else {
            previous_grapheme_boundary(self.buffer.as_str(), caret)
        };
        if start == caret {
            return;
        }
        self.apply_edit(start..caret, "", EditKind::Typing, window, cx);
    }

    fn delete_forward(&mut self, by_word: bool, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection.range();
        if !range.is_empty() {
            self.apply_edit(range, "", EditKind::Typing, window, cx);
            return;
        }
        let caret = self.caret_offset();
        let end = if by_word {
            next_word_boundary(self.buffer.as_str(), caret)
        } else {
            next_grapheme_boundary(self.buffer.as_str(), caret)
        };
        if end == caret {
            return;
        }
        self.apply_edit(caret..end, "", EditKind::Typing, window, cx);
    }

    /// `Enter`: replace the selection and, in Markdown source mode, continue list/blockquote
    /// prefixes. `continue_markup` is false for Shift-Enter (a plain newline).
    fn insert_newline(
        &mut self,
        continue_markup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.selection.range();
        if !selection.is_empty() {
            self.apply_edit(selection, "", EditKind::Typing, window, cx);
        }
        let caret = self.caret_offset();
        if continue_markup && self.options.markdown_continuation {
            match enter_continuation(self.buffer.as_str(), caret) {
                Some(Continuation::Prefix(prefix)) => {
                    self.apply_edit(
                        caret..caret,
                        &format!("\n{prefix}"),
                        EditKind::Typing,
                        window,
                        cx,
                    );
                    return;
                }
                Some(Continuation::Clear) => {
                    let line = self.buffer.line_of_offset(caret);
                    let line_start = self.buffer.line_start(line);
                    self.apply_edit(line_start..caret, "\n", EditKind::Typing, window, cx);
                    return;
                }
                None => {}
            }
        }
        self.apply_edit(caret..caret, "\n", EditKind::Typing, window, cx);
    }

    /// `Tab` / `Shift-Tab`: two spaces at the caret, or indent/dedent every selected line.
    fn insert_tab(&mut self, dedent: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tab_width = self.options.tab_width.max(1);
        let selection = self.selection.range();
        if selection.is_empty() {
            let caret = self.caret_offset();
            if !dedent {
                let spaces = " ".repeat(tab_width);
                self.apply_edit(caret..caret, &spaces, EditKind::Typing, window, cx);
                return;
            }
            let line = self.buffer.line_of_offset(caret);
            let line_start = self.buffer.line_start(line);
            let before = &self.buffer.as_str()[line_start..caret];
            if !before.chars().all(|ch| ch == ' ' || ch == '\t') {
                return;
            }
            let removable = if before.ends_with('\t') {
                1
            } else {
                before
                    .chars()
                    .rev()
                    .take_while(|ch| *ch == ' ')
                    .take(tab_width)
                    .count()
            };
            if removable == 0 {
                return;
            }
            self.apply_edit(caret - removable..caret, "", EditKind::Other, window, cx);
            return;
        }
        let Some((range, replacement, new_selection)) =
            indent_lines(self.buffer.as_str(), selection, tab_width, dedent)
        else {
            return;
        };
        self.apply_edit(range, &replacement, EditKind::Other, window, cx);
        self.selection = Selection::new(new_selection.start, new_selection.end);
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let range = self.selection.range();
        if range.is_empty() {
            return;
        }
        let text = self.buffer.as_str()[range].to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection.range();
        if range.is_empty() {
            return;
        }
        let text = self.buffer.as_str()[range.clone()].to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.apply_edit(range, "", EditKind::Other, window, cx);
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        // Normalize the platform's line endings; the note model is LF everywhere.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let range = self.selection.range();
        self.apply_edit(range, &text, EditKind::Other, window, cx);
    }

    // ── Command surface for the app's macOS Edit menu ──────────────────────────────────────
    // The key handlers are the primary path; the menu routes into the same internals.

    /// Copy the selection (the Edit menu / ⌘C equivalent).
    pub fn copy_command(&mut self, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    /// Cut the selection (the Edit menu / ⌘X equivalent).
    pub fn cut_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cut(window, cx);
    }

    /// Paste the clipboard at the caret (the Edit menu / ⌘V equivalent).
    pub fn paste_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.paste(window, cx);
    }

    pub fn undo_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.undo_action(window, cx);
    }

    pub fn redo_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.redo_action(window, cx);
    }

    fn undo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current_text = self.buffer.as_str().to_string();
        let current_selection = self.selection;
        let Some((text, selection)) = self.undo.undo(current_text, current_selection) else {
            return;
        };
        self.restore(text, selection, window, cx);
    }

    fn redo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current_text = self.buffer.as_str().to_string();
        let current_selection = self.selection;
        let Some((text, selection)) = self.undo.redo(current_text, current_selection) else {
            return;
        };
        self.restore(text, selection, window, cx);
    }

    fn restore(
        &mut self,
        text: String,
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer = TextBuffer::new(text);
        self.markdown_cache.borrow_mut().clear();
        let start = self.clamp_offset(selection.range().start);
        let end = self.clamp_offset(selection.range().end).max(start);
        self.selection = Selection::new(start, end);
        self.marked_range = None;
        self.composition = false;
        self.text_rev = self.text_rev.wrapping_add(1);
        self.desired_x = None;
        self.layout.borrow_mut().reveal = true;
        self.emit_change(window, cx);
        cx.notify();
    }

    // ── Layout preparation / painting ────────────────────────────────────────────────────────

    /// Shape `line` if it is not measured yet; returns whether new work was done.
    fn ensure_measured(&self, line: usize, window: &mut Window) -> bool {
        if line >= self.buffer.line_count() {
            return false;
        }
        let wrap_width = {
            let layout = self.layout.borrow();
            layout
                .config
                .as_ref()
                .map_or(0.0, |config| config.wrap_width)
        };
        {
            let layout = self.layout.borrow();
            let measured = layout.measured.get(line).map_or(false, Option::is_some);
            let failed = layout.failed.get(line).copied().unwrap_or(false);
            if measured || failed {
                return false;
            }
        }
        let shaped = self.shape_line(line, wrap_width, window);
        let mut layout = self.layout.borrow_mut();
        if line >= layout.measured.len() || layout.measured[line].is_some() {
            return false;
        }
        match shaped {
            Some(shaped) => {
                let wrapped = (shaped.wrap_boundaries().len() + 1) as u32;
                if let Some(count) = layout.wrap_counts.get_mut(line) {
                    *count = wrapped;
                }
                layout.measured[line] = Some(shaped);
                layout.prefix_dirty = true;
                true
            }
            None => {
                if let Some(failed) = layout.failed.get_mut(line) {
                    *failed = true;
                }
                false
            }
        }
    }

    fn shape_line(&self, line: usize, wrap_width: f32, window: &mut Window) -> Option<WrappedLine> {
        let text = self.buffer.line_text(line).to_string();
        let runs = self.runs_for_line(line);
        let wrap = if self.options.wrap && wrap_width > 1.0 {
            Some(px(wrap_width))
        } else {
            None
        };
        match window.text_system().shape_text(
            SharedString::from(text),
            px(self.options.font_size.max(1.0)),
            &runs,
            wrap,
            None,
        ) {
            Ok(lines) => lines.into_iter().next(),
            Err(_) => None,
        }
    }

    /// Per-byte-styled runs for one logical line. Always covers the whole line so every glyph gets a
    /// colour (gpui keeps the last decoration colour for glyphs past the provided runs).
    ///
    /// Markdown spans (from the line cache) are applied first and caller-provided [`SourceSpan`]s
    /// after them, so an explicit decoration wins where the two overlap — the contract
    /// [`SourceEditor::set_spans`] documents.
    fn runs_for_line(&self, line: usize) -> Vec<TextRun> {
        let line_range = self.buffer.line_range(line);
        let line_len = line_range.end.saturating_sub(line_range.start);

        let mut line_spans: Vec<SourceSpan> = Vec::new();
        if let Some(syntax) = &self.syntax {
            let spans = self
                .markdown_cache
                .borrow_mut()
                .line_spans(&self.buffer, line, syntax);
            for span in spans.iter() {
                let start = span.range.start.min(line_len);
                let end = span.range.end.min(line_len);
                if start < end {
                    line_spans.push(SourceSpan {
                        range: start..end,
                        color: span.color,
                        weight: span.weight,
                        italic: span.italic,
                        underline: false,
                        strikethrough: span.strikethrough,
                    });
                }
            }
        }
        for span in &self.spans {
            let start =
                span.range.start.max(line_range.start).min(line_range.end) - line_range.start;
            let end = span.range.end.max(line_range.start).min(line_range.end) - line_range.start;
            if start < end {
                let mut relative = span.clone();
                relative.range = start..end;
                line_spans.push(relative);
            }
        }
        let marked_range = self.marked_range.as_ref().map(|marked| {
            (
                marked.start.max(line_range.start).min(line_range.end) - line_range.start,
                marked.end.max(line_range.start).min(line_range.end) - line_range.start,
            )
        });

        let mut cuts: Vec<usize> = vec![0, line_len];
        for span in &line_spans {
            cuts.push(span.range.start);
            cuts.push(span.range.end);
        }
        if let Some((start, end)) = marked_range {
            if start < end {
                cuts.push(start);
                cuts.push(end);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();

        let mut runs = Vec::with_capacity(cuts.len().saturating_sub(1).max(1));
        for pair in cuts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            if end <= start {
                continue;
            }
            let mut run_font = font(self.options.font_family.clone());
            let mut color = self.options.theme.text_color;
            let mut underline = false;
            let mut strikethrough = false;
            for span in &line_spans {
                if span.range.start <= start && span.range.end >= end {
                    if let Some(span_color) = span.color {
                        color = span_color;
                    }
                    if let Some(weight) = span.weight {
                        run_font.weight = weight;
                    }
                    if span.italic {
                        run_font.style = FontStyle::Italic;
                    }
                    if span.underline {
                        underline = true;
                    }
                    if span.strikethrough {
                        strikethrough = true;
                    }
                }
            }
            if let Some((marked_start, marked_end)) = marked_range {
                if marked_start <= start && marked_end >= end {
                    underline = true;
                }
            }
            runs.push(TextRun {
                len: end - start,
                font: run_font,
                color,
                background_color: None,
                underline: underline.then_some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                strikethrough: strikethrough.then_some(StrikethroughStyle {
                    color: Some(color),
                    thickness: px(1.0),
                }),
                letter_spacing: None,
            });
        }
        runs
    }

    fn prepare_layout(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let padding_x = self.options.padding_x.max(0.0);
        let content_width = (f32::from(bounds.size.width) - padding_x * 2.0).max(4.0);
        let config = LayoutConfig {
            font_family: self.options.font_family.clone(),
            font_size: self.options.font_size,
            line_height: self.options.line_height,
            wrap: self.options.wrap,
            wrap_width: content_width,
            padding_x: self.options.padding_x,
            padding_top: self.options.padding_top,
            padding_bottom: self.options.padding_bottom,
            revision: self.config_rev,
        };
        {
            let mut layout = self.layout.borrow_mut();
            layout.configure(
                config,
                self.text_rev,
                &self.buffer,
                f32::from(bounds.size.height),
                window,
            );
            layout.bounds = Some(bounds);
        }

        // Remember which line the viewport is pinned to, so measuring new lines below it can never
        // move the content under the cursor.
        let (anchor_line, anchor_delta) = {
            let mut layout = self.layout.borrow_mut();
            layout.ensure_prefix();
            let anchor = layout.line_for_content_y(layout.scroll);
            (anchor, layout.scroll - layout.line_top(anchor))
        };
        for _ in 0..MEASURE_PASSES {
            let visible = self.layout.borrow().visible_lines();
            let mut changed = false;
            for line in visible {
                if self.ensure_measured(line, window) {
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        {
            let mut layout = self.layout.borrow_mut();
            layout.ensure_prefix();
            layout.scroll = layout.line_top(anchor_line) + anchor_delta;
            layout.clamp_scroll();
        }

        // After an edit / focus / explicit request, reveal the caret exactly.
        if self.layout.borrow().reveal {
            let caret = self.caret_offset();
            let line = self.buffer.line_of_offset(caret);
            self.ensure_measured(line, window);
            {
                let mut layout = self.layout.borrow_mut();
                layout.ensure_prefix();
            }
            let caret_position = content_position(
                &self.layout.borrow(),
                &self.buffer,
                self.options.line_height.max(1.0),
                caret,
            );
            if let Some((_x, y)) = caret_position {
                let line_height = self.options.line_height.max(1.0);
                self.layout.borrow_mut().reveal_caret(y, line_height);
            }
            self.layout.borrow_mut().reveal = false;
            // The scroll may have moved; make sure the new viewport is measured too.
            for _ in 0..MEASURE_PASSES {
                let visible = self.layout.borrow().visible_lines();
                let mut changed = false;
                for line in visible {
                    if self.ensure_measured(line, window) {
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        self.layout.borrow_mut().clamp_scroll();
    }

    fn paint_state(&self, bounds: Bounds<Pixels>, focused: bool) -> PrepaintState {
        let line_height = self.options.line_height.max(1.0);
        let padding_x = self.options.padding_x.max(0.0);
        let content_width = (f32::from(bounds.size.width) - padding_x * 2.0).max(4.0);
        let content_left = bounds.left() + px(padding_x);
        let layout = self.layout.borrow();
        let scroll = layout.scroll;
        let visible = layout.visible_lines();

        let mut lines = Vec::with_capacity(visible.len());
        for line in visible.clone() {
            let Some(Some(measured)) = layout.measured.get(line) else {
                continue;
            };
            if measured.len() == 0 && measured.wrap_boundaries().is_empty() {
                // Empty line: nothing to paint, but keep the (zero-height) loop cheap.
                continue;
            }
            let origin = point(
                content_left,
                bounds.top() + px(layout.line_top(line)) - px(scroll),
            );
            lines.push(PaintedLine {
                text: measured.clone(),
                origin,
            });
        }

        let mut selection_quads = Vec::new();
        let selection = self.selection.range();
        if !selection.is_empty() && !self.buffer.is_empty() {
            let start_line = self.buffer.line_of_offset(selection.start);
            let end_line = self.buffer.line_of_offset(selection.end);
            for line in visible.start.max(start_line)..visible.end.min(end_line + 1) {
                let Some(Some(measured)) = layout.measured.get(line) else {
                    continue;
                };
                let line_start = self.buffer.line_start(line);
                let line_end = self.buffer.line_end(line);
                let local_start = selection
                    .start
                    .saturating_sub(line_start)
                    .min(measured.len());
                let local_end = if selection.end > line_end {
                    measured.len()
                } else {
                    selection.end.saturating_sub(line_start).min(measured.len())
                };
                if local_end <= local_start {
                    continue;
                }
                let starts = wrapped_segment_starts(measured);
                let top = f32::from(bounds.top()) + layout.line_top(line) - scroll;
                for (segment, &segment_start) in starts.iter().enumerate() {
                    let segment_end = starts
                        .get(segment + 1)
                        .copied()
                        .unwrap_or_else(|| measured.len());
                    let from = local_start.max(segment_start);
                    let to = local_end.min(segment_end);
                    if to <= from {
                        continue;
                    }
                    let x1 = x_in_segment(measured, &starts, segment, from).max(0.0);
                    let x2 = x_in_segment(measured, &starts, segment, to).min(content_width);
                    if x2 <= x1 {
                        continue;
                    }
                    let y = top + line_height * segment as f32;
                    selection_quads.push(fill(
                        Bounds::new(
                            point(content_left + px(x1), px(y)),
                            size(px(x2 - x1), px(line_height)),
                        ),
                        self.options.theme.selection_color,
                    ));
                }
            }
        }

        let caret = if focused {
            self.caret_quad(bounds, &layout, line_height, padding_x, content_width)
        } else {
            None
        };

        PrepaintState {
            lines,
            selection: selection_quads,
            caret,
            line_height,
        }
    }

    fn caret_quad(
        &self,
        bounds: Bounds<Pixels>,
        layout: &EditorLayout,
        line_height: f32,
        padding_x: f32,
        content_width: f32,
    ) -> Option<PaintQuad> {
        let caret = self.caret_offset();
        let line = self.buffer.line_of_offset(caret);
        let measured = layout.measured.get(line)?.as_ref()?;
        let local = caret.saturating_sub(self.buffer.line_start(line));
        let starts = wrapped_segment_starts(measured);
        let (segment, mut x) = offset_in_wrapped_line(measured, &starts, local);
        // A caret sitting on a wrap boundary belongs at the start of the next visual line.
        if x > content_width && segment + 1 < starts.len() {
            x = 0.0;
        }
        let x = x.clamp(0.0, (content_width - CARET_WIDTH).max(0.0));
        let top = f32::from(bounds.top()) + layout.line_top(line) + line_height * segment as f32
            - layout.scroll
            + 1.0;
        Some(fill(
            Bounds::new(
                point(bounds.left() + px(padding_x + x), px(top)),
                size(px(CARET_WIDTH), px((line_height - 2.0).max(1.0))),
            ),
            self.options.theme.caret_color,
        ))
    }

    /// Content offset for a window point (click / drag / IME point queries).
    fn offset_for_window_point(&self, position: Point<Pixels>, window: &mut Window) -> usize {
        if self.buffer.is_empty() {
            return 0;
        }
        let Some(bounds) = self.layout.borrow().bounds else {
            return 0;
        };
        let padding_top = self.options.padding_top;
        let scroll = self.layout.borrow().scroll;
        let content_y = f32::from(position.y - bounds.top()) + scroll;
        let total = self.layout.borrow().total;
        if content_y <= padding_top {
            return 0;
        }
        if content_y >= total {
            return self.buffer.len();
        }
        for _ in 0..3 {
            let line = {
                let mut layout = self.layout.borrow_mut();
                layout.ensure_prefix();
                layout.line_for_content_y(content_y)
            };
            if !self.ensure_measured(line, window) {
                break;
            }
        }
        let mut layout = self.layout.borrow_mut();
        layout.ensure_prefix();
        let line = layout.line_for_content_y(content_y);
        let Some(measured) = layout.measured.get(line).and_then(|slot| slot.as_ref()) else {
            return self.buffer.line_start(line);
        };
        let line_height = self.options.line_height.max(1.0);
        let line_top = layout.line_top(line);
        let starts = wrapped_segment_starts(measured);
        let visual_lines = starts.len().max(1) as f32;
        let y_in_line = (content_y - line_top).clamp(0.0, (visual_lines - 1.0) * line_height);
        let x = (f32::from(position.x - bounds.left()) - self.options.padding_x).max(0.0);
        let index = match measured
            .closest_index_for_position(point(px(x), px(y_in_line)), px(line_height))
        {
            Ok(index) | Err(index) => index,
        };
        self.buffer.line_start(line) + index.min(measured.len())
    }

    fn offset_content_position(&self, offset: usize, window: &mut Window) -> Option<(f32, f32)> {
        let line = self.buffer.line_of_offset(offset);
        self.ensure_measured(line, window);
        {
            let mut layout = self.layout.borrow_mut();
            layout.ensure_prefix();
        }
        content_position(
            &self.layout.borrow(),
            &self.buffer,
            self.options.line_height.max(1.0),
            offset,
        )
    }

    // ── Mouse ────────────────────────────────────────────────────────────────────────────────

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        self.clear_marked();
        self.is_selecting = true;
        let offset = self.offset_for_window_point(event.position, window);
        if event.click_count >= 2 {
            let line = self.buffer.line_of_offset(offset);
            let range = if event.click_count >= 3 {
                let start = self.buffer.line_start(line);
                let mut end = self.buffer.line_end(line);
                if end < self.buffer.len()
                    && self.buffer.as_str().as_bytes().get(end) == Some(&b'\n')
                {
                    end += 1;
                }
                start..end
            } else {
                word_range_at(self.buffer.as_str(), offset)
            };
            if range.start < range.end {
                self.selection = Selection::new(range.start, range.end);
                self.desired_x = None;
                self.undo.break_coalescing();
                self.layout.borrow_mut().reveal = true;
                cx.notify();
            }
            return;
        }
        if event.modifiers.shift {
            let offset = self.clamp_offset(offset);
            self.selection.focus = offset;
            self.desired_x = None;
            self.undo.break_coalescing();
            self.layout.borrow_mut().reveal = true;
            cx.notify();
        } else {
            self.set_caret(offset, false, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_selecting {
            return;
        }
        let offset = self.clamp_offset(self.offset_for_window_point(event.position, window));
        self.selection.focus = offset;
        self.desired_x = None;
        self.undo.break_coalescing();
        self.layout.borrow_mut().reveal = true;
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = px(self.options.line_height.max(1.0));
        let delta = event.delta.pixel_delta(line_height * 3.0);
        let dy = f32::from(delta.y);
        if dy == 0.0 {
            return;
        }
        self.layout.borrow_mut().scroll_by(dy);
        cx.notify();
    }

    // ── Keyboard ─────────────────────────────────────────────────────────────────────────────

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    /// Raw fallback for the control keys. It only runs when no keymap binding dispatched an action
    /// first (gpui stops the event at the action listener), so the same key is never handled twice.
    /// Printable characters are deliberately left alone: the platform text input context routes them
    /// through [`EntityInputHandler::replace_text_in_range`], which is what keeps IME and dead keys
    /// working.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();
        let shift = modifiers.shift;
        if modifiers.platform || modifiers.control {
            let handled = match key {
                "a" if !modifiers.control => {
                    self.select_all(cx);
                    true
                }
                "c" => {
                    self.copy_selection(cx);
                    true
                }
                "v" => {
                    self.paste(window, cx);
                    true
                }
                "x" => {
                    self.cut(window, cx);
                    true
                }
                "z" => {
                    if shift {
                        self.redo_action(window, cx);
                    } else {
                        self.undo_action(window, cx);
                    }
                    true
                }
                "y" => {
                    self.redo_action(window, cx);
                    true
                }
                "left" => {
                    self.move_line_boundary(true, shift, cx);
                    true
                }
                "right" => {
                    self.move_line_boundary(false, shift, cx);
                    true
                }
                "up" | "home" => {
                    self.move_document_boundary(true, shift, cx);
                    true
                }
                "down" | "end" => {
                    self.move_document_boundary(false, shift, cx);
                    true
                }
                " " if modifiers.control => {
                    window.show_character_palette();
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        if modifiers.alt {
            let handled = match key {
                "left" => {
                    self.move_word(-1, shift, cx);
                    true
                }
                "right" => {
                    self.move_word(1, shift, cx);
                    true
                }
                "backspace" => {
                    self.delete_backward(true, window, cx);
                    true
                }
                "delete" => {
                    self.delete_forward(true, window, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
            }
            return;
        }
        let handled = match key {
            "backspace" => {
                self.delete_backward(false, window, cx);
                true
            }
            "delete" => {
                self.delete_forward(false, window, cx);
                true
            }
            "left" => {
                self.move_horizontal(-1, shift, cx);
                true
            }
            "right" => {
                self.move_horizontal(1, shift, cx);
                true
            }
            "up" => {
                self.move_vertical(-1, shift, window, cx);
                true
            }
            "down" => {
                self.move_vertical(1, shift, window, cx);
                true
            }
            "home" => {
                self.move_line_boundary(true, shift, cx);
                true
            }
            "end" => {
                self.move_line_boundary(false, shift, cx);
                true
            }
            "pageup" => {
                self.move_page(-1, shift, window, cx);
                true
            }
            "pagedown" => {
                self.move_page(1, shift, window, cx);
                true
            }
            "enter" => {
                self.insert_newline(!shift, window, cx);
                true
            }
            "tab" => {
                self.insert_tab(shift, window, cx);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    // ── Action handlers (same operations as the raw fallback; used when a keymap binds them) ──

    fn action_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_backward(false, window, cx)
    }

    fn action_delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_forward(false, window, cx)
    }

    fn action_left(&mut self, _: &Left, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(-1, false, cx)
    }

    fn action_right(&mut self, _: &Right, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(1, false, cx)
    }

    fn action_select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(-1, true, cx)
    }

    fn action_select_right(
        &mut self,
        _: &SelectRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_horizontal(1, true, cx)
    }

    fn action_word_left(&mut self, _: &WordLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_word(-1, false, cx)
    }

    fn action_word_right(&mut self, _: &WordRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_word(1, false, cx)
    }

    fn action_select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_word(-1, true, cx)
    }

    fn action_select_word_right(
        &mut self,
        _: &SelectWordRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_word(1, true, cx)
    }

    fn action_up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, false, window, cx)
    }

    fn action_down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, false, window, cx)
    }

    fn action_select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, true, window, cx)
    }

    fn action_select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, true, window, cx)
    }

    fn action_home(&mut self, _: &Home, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_line_boundary(true, false, cx)
    }

    fn action_end(&mut self, _: &End, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_line_boundary(false, false, cx)
    }

    fn action_select_home(&mut self, _: &SelectHome, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_line_boundary(true, true, cx)
    }

    fn action_select_end(&mut self, _: &SelectEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_line_boundary(false, true, cx)
    }

    fn action_page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_page(-1, false, window, cx)
    }

    fn action_page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_page(1, false, window, cx)
    }

    fn action_select_page_up(
        &mut self,
        _: &SelectPageUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_page(-1, true, window, cx)
    }

    fn action_select_page_down(
        &mut self,
        _: &SelectPageDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_page(1, true, window, cx)
    }

    fn action_document_start(
        &mut self,
        _: &DocumentStart,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document_boundary(true, false, cx)
    }

    fn action_document_end(
        &mut self,
        _: &DocumentEnd,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document_boundary(false, false, cx)
    }

    fn action_select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document_boundary(true, true, cx)
    }

    fn action_select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document_boundary(false, true, cx)
    }

    fn action_select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.select_all(cx)
    }

    fn action_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste(window, cx)
    }

    fn action_cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.cut(window, cx)
    }

    fn action_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx)
    }

    fn action_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.undo_action(window, cx)
    }

    fn action_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.redo_action(window, cx)
    }

    fn action_insert_newline(
        &mut self,
        _: &InsertNewline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert_newline(true, window, cx)
    }

    fn action_insert_tab(&mut self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_tab(false, window, cx)
    }

    fn action_insert_backtab(
        &mut self,
        _: &InsertBacktab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert_tab(true, window, cx)
    }
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
// IME / platform text input
// ────────────────────────────────────────────────────────────────────────────────────────────────

impl EntityInputHandler for SourceEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.buffer.as_str();
        let start = offset_from_utf16(text, range_utf16.start);
        let end = offset_from_utf16(text, range_utf16.end).max(start);
        let end = self.buffer.clamp_boundary(end);
        let start = self.buffer.clamp_boundary(start.min(end));
        actual_range.replace(offset_to_utf16(text, start)..offset_to_utf16(text, end));
        text.get(start..end).map(str::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selection.range();
        Some(UTF16Selection {
            range: offset_to_utf16(self.buffer.as_str(), range.start)
                ..offset_to_utf16(self.buffer.as_str(), range.end),
            reversed: self.selection.reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let text = self.buffer.as_str();
        self.marked_range
            .as_ref()
            .map(|range| offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.marked_range.take().is_some();
        self.composition = false;
        if changed {
            self.config_rev = self.config_rev.wrapping_add(1);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.buffer.as_str();
        let range_utf16 = range_utf16
            .or_else(|| {
                self.marked_range.as_ref().map(|range| {
                    offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
                })
            })
            .unwrap_or_else(|| {
                let selection = self.selection.range();
                offset_to_utf16(text, selection.start)..offset_to_utf16(text, selection.end)
            });
        let start = self
            .buffer
            .clamp_boundary(offset_from_utf16(text, range_utf16.start));
        let end = self
            .buffer
            .clamp_boundary(offset_from_utf16(text, range_utf16.end))
            .max(start);
        let finalizing_composition = self.composition;
        self.composition = false;
        if !finalizing_composition {
            self.record_undo(true);
        }
        let had_marked = self.marked_range.take().is_some();
        if had_marked {
            self.config_rev = self.config_rev.wrapping_add(1);
        }
        self.apply_raw_edit(start..end, new_text);
        self.selection = Selection::collapsed(
            self.buffer
                .clamp_boundary(start.saturating_add(new_text.len())),
        );
        self.emit_change(window, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.buffer.as_str();
        let range_utf16 = range_utf16
            .or_else(|| {
                self.marked_range.as_ref().map(|range| {
                    offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
                })
            })
            .unwrap_or_else(|| {
                let selection = self.selection.range();
                offset_to_utf16(text, selection.start)..offset_to_utf16(text, selection.end)
            });
        let start = self
            .buffer
            .clamp_boundary(offset_from_utf16(text, range_utf16.start));
        let end = self
            .buffer
            .clamp_boundary(offset_from_utf16(text, range_utf16.end))
            .max(start);
        if !self.composition {
            self.record_undo(false);
            self.composition = true;
        }
        self.apply_raw_edit(start..end, new_text);
        let inserted = start.saturating_add(new_text.len());
        self.marked_range = if new_text.is_empty() {
            None
        } else {
            Some(start..inserted)
        };
        let text = self.buffer.as_str();
        self.selection = match new_selected_range_utf16 {
            Some(range_utf16) => {
                let anchor = offset_from_utf16(text, range_utf16.start);
                let focus = offset_from_utf16(text, range_utf16.end);
                Selection::new(
                    self.buffer.clamp_boundary(start.saturating_add(anchor)),
                    self.buffer
                        .clamp_boundary(start.saturating_add(focus).min(inserted)),
                )
            }
            None => Selection::collapsed(self.buffer.clamp_boundary(inserted)),
        };
        self.config_rev = self.config_rev.wrapping_add(1);
        self.emit_change(window, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let text = self.buffer.as_str();
        let offset = self
            .buffer
            .clamp_boundary(offset_from_utf16(text, range_utf16.start));
        let (x, y) = self.offset_content_position(offset, window)?;
        let line_height = self.options.line_height.max(1.0);
        let scroll = self.layout.borrow().scroll;
        let origin = point(
            element_bounds.left() + px(self.options.padding_x.max(0.0) + x),
            element_bounds.top() + px(y - scroll),
        );
        Some(Bounds::new(origin, size(px(1.0), px(line_height))))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_for_window_point(point, window);
        Some(offset_to_utf16(self.buffer.as_str(), offset))
    }
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
// Element
// ────────────────────────────────────────────────────────────────────────────────────────────────

struct PaintedLine {
    text: WrappedLine,
    origin: Point<Pixels>,
}

struct PrepaintState {
    lines: Vec<PaintedLine>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    line_height: f32,
}

struct SourceEditorElement {
    editor: Entity<SourceEditor>,
}

impl IntoElement for SourceEditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SourceEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let min_height = self.editor.read(cx).options.min_height.max(1.0);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        style.min_size.height = px(min_height).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let focused = {
            let editor = self.editor.read(cx);
            editor.focus_handle.is_focused(window)
        };
        let editor = self.editor.read(cx);
        editor.prepare_layout(bounds, window);
        editor.paint_state(bounds, focused)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, background) = {
            let editor = self.editor.read(cx);
            (editor.focus_handle.clone(), editor.options.theme.background)
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        if let Some(background) = background {
            window.paint_quad(fill(bounds, background));
        }
        let line_height = px(prepaint.line_height);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            for line in &prepaint.lines {
                let _ =
                    line.text
                        .paint(line.origin, line_height, TextAlign::Left, None, window, cx);
            }
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });
    }
}

impl Render for SourceEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .flex()
            .flex_col()
            .size_full()
            .on_action(cx.listener(Self::action_backspace))
            .on_action(cx.listener(Self::action_delete))
            .on_action(cx.listener(Self::action_left))
            .on_action(cx.listener(Self::action_right))
            .on_action(cx.listener(Self::action_select_left))
            .on_action(cx.listener(Self::action_select_right))
            .on_action(cx.listener(Self::action_word_left))
            .on_action(cx.listener(Self::action_word_right))
            .on_action(cx.listener(Self::action_select_word_left))
            .on_action(cx.listener(Self::action_select_word_right))
            .on_action(cx.listener(Self::action_up))
            .on_action(cx.listener(Self::action_down))
            .on_action(cx.listener(Self::action_select_up))
            .on_action(cx.listener(Self::action_select_down))
            .on_action(cx.listener(Self::action_home))
            .on_action(cx.listener(Self::action_end))
            .on_action(cx.listener(Self::action_select_home))
            .on_action(cx.listener(Self::action_select_end))
            .on_action(cx.listener(Self::action_page_up))
            .on_action(cx.listener(Self::action_page_down))
            .on_action(cx.listener(Self::action_select_page_up))
            .on_action(cx.listener(Self::action_select_page_down))
            .on_action(cx.listener(Self::action_document_start))
            .on_action(cx.listener(Self::action_document_end))
            .on_action(cx.listener(Self::action_select_document_start))
            .on_action(cx.listener(Self::action_select_document_end))
            .on_action(cx.listener(Self::action_select_all))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::action_paste))
            .on_action(cx.listener(Self::action_cut))
            .on_action(cx.listener(Self::action_copy))
            .on_action(cx.listener(Self::action_undo))
            .on_action(cx.listener(Self::action_redo))
            .on_action(cx.listener(Self::action_insert_newline))
            .on_action(cx.listener(Self::action_insert_tab))
            .on_action(cx.listener(Self::action_insert_backtab))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(SourceEditorElement {
                editor: cx.entity(),
            })
    }
}

impl Focusable for SourceEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ────────────────────────────────────────────────────────────────────────────────────────────────
// Tests
// ────────────────────────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn source_options() -> SourceEditorOptions {
        SourceEditorOptions::default()
    }

    // ── TextBuffer ───────────────────────────────────────────────────────────────────────────

    #[test]
    fn empty_buffer_has_one_line() {
        let buffer = TextBuffer::new("");
        assert!(buffer.is_empty());
        assert_eq!(buffer.len(), 0);
        assert_eq!(buffer.line_count(), 1);
        assert_eq!(buffer.line_start(0), 0);
        assert_eq!(buffer.line_end(0), 0);
        assert_eq!(buffer.line_text(0), "");
        assert_eq!(buffer.line_of_offset(0), 0);
    }

    #[test]
    fn buffer_lines_are_split_on_newlines() {
        let buffer = TextBuffer::new("a\nbc\n\n");
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line_text(0), "a");
        assert_eq!(buffer.line_text(1), "bc");
        assert_eq!(buffer.line_text(2), "");
        assert_eq!(buffer.line_text(3), "");
        assert_eq!(buffer.line_range(1), 2..4);
        assert_eq!(buffer.line_range(2), 5..5);
        assert_eq!(buffer.line_range(3), 6..6);
    }

    #[test]
    fn line_of_offset_treats_a_newline_as_part_of_its_line() {
        let buffer = TextBuffer::new("a\nbc\nd");
        assert_eq!(buffer.line_of_offset(0), 0);
        assert_eq!(buffer.line_of_offset(1), 0);
        assert_eq!(buffer.line_of_offset(2), 1);
        assert_eq!(buffer.line_of_offset(4), 1);
        assert_eq!(buffer.line_of_offset(5), 2);
        assert_eq!(buffer.line_of_offset(6), 2);
        assert_eq!(buffer.line_of_offset(999), 2);
    }

    #[test]
    fn replace_inserts_and_returns_the_caret() {
        let mut buffer = TextBuffer::new("hello");
        let caret = buffer.replace(5..5, " world");
        assert_eq!(buffer.as_str(), "hello world");
        assert_eq!(caret, 11);
    }

    #[test]
    fn replace_can_join_lines() {
        let mut buffer = TextBuffer::new("a\nb\nc");
        buffer.replace(1..4, "");
        assert_eq!(buffer.as_str(), "ac");
        assert_eq!(buffer.line_count(), 1);
    }

    #[test]
    fn replace_clamps_degenerate_ranges() {
        let mut buffer = TextBuffer::new("abc");
        buffer.replace(2..99, "Z");
        assert_eq!(buffer.as_str(), "abZ");
        buffer.replace(4..2, "!");
        assert_eq!(buffer.as_str(), "abZ!");
        buffer.replace(3..3, "後");
        assert_eq!(buffer.as_str(), "abZ後!");
    }

    #[test]
    fn clamp_boundary_never_splits_a_char() {
        let buffer = TextBuffer::new("éx");
        assert_eq!(buffer.clamp_boundary(1), 0);
        assert_eq!(buffer.clamp_boundary(2), 2);
        assert_eq!(buffer.clamp_boundary(3), 3);
        assert_eq!(buffer.clamp_boundary(99), 3);
    }

    // ── Selection ────────────────────────────────────────────────────────────────────────────

    #[test]
    fn selection_range_is_normalized_and_reports_direction() {
        let selection = Selection::new(5, 2);
        assert_eq!(selection.range(), 2..5);
        assert!(selection.reversed());
        assert!(!selection.is_empty());
        assert!(!Selection::collapsed(3).reversed());
        assert!(Selection::collapsed(3).is_empty());
    }

    #[test]
    fn selection_select_to_extends_from_the_anchor() {
        let mut selection = Selection::collapsed(2);
        selection.select_to(6);
        assert_eq!(selection, Selection::new(2, 6));
        selection.select_to(0);
        assert_eq!(selection, Selection::new(2, 0));
        assert_eq!(selection.range(), 0..2);
        assert!(selection.reversed());
    }

    #[test]
    fn selection_select_all() {
        let mut selection = Selection::collapsed(4);
        selection.select_all(10);
        assert_eq!(selection.range(), 0..10);
    }

    // ── Undo / redo ─────────────────────────────────────────────────────────────────────────

    #[test]
    fn undo_redo_round_trip() {
        let mut undo = UndoStack::new();
        assert!(!undo.can_undo());
        undo.record("a".into(), Selection::collapsed(1), false);
        undo.record("ab".into(), Selection::collapsed(2), false);
        let (text, selection) = undo
            .undo("abc".into(), Selection::collapsed(3))
            .expect("undo");
        assert_eq!(text, "ab");
        assert_eq!(selection, Selection::collapsed(2));
        assert!(undo.can_redo());
        let (text, _) = undo
            .redo("ab".into(), Selection::collapsed(2))
            .expect("redo");
        assert_eq!(text, "abc");
        assert!(undo.can_undo());
    }

    #[test]
    fn typing_runs_coalesce_into_one_undo_unit() {
        let mut undo = UndoStack::new();
        assert!(undo.should_record(true));
        undo.record(String::new(), Selection::collapsed(0), true);
        // Every following keystroke of the run reuses the recorded snapshot.
        assert!(!undo.should_record(true));
        assert!(undo.should_record(false));
    }

    #[test]
    fn break_coalescing_starts_a_new_undo_unit() {
        let mut undo = UndoStack::new();
        undo.record(String::new(), Selection::collapsed(0), true);
        undo.break_coalescing();
        assert!(undo.should_record(true));
    }

    #[test]
    fn recording_clears_the_redo_branch() {
        let mut undo = UndoStack::new();
        undo.record("a".into(), Selection::collapsed(1), false);
        undo.undo("ab".into(), Selection::collapsed(2));
        assert!(undo.can_redo());
        undo.record("x".into(), Selection::collapsed(1), false);
        assert!(!undo.can_redo());
    }

    #[test]
    fn undo_on_an_empty_stack_is_a_no_op() {
        let mut undo = UndoStack::new();
        assert!(undo.undo(String::new(), Selection::collapsed(0)).is_none());
        assert!(undo.redo(String::new(), Selection::collapsed(0)).is_none());
        undo.clear();
        assert!(!undo.can_undo());
    }

    // ── Grapheme movement ───────────────────────────────────────────────────────────────────

    #[test]
    fn grapheme_boundaries_ascii() {
        assert_eq!(previous_grapheme_boundary("abc", 2), 1);
        assert_eq!(previous_grapheme_boundary("abc", 0), 0);
        assert_eq!(previous_grapheme_boundary("abc", 99), 2);
        assert_eq!(next_grapheme_boundary("abc", 1), 2);
        assert_eq!(next_grapheme_boundary("abc", 3), 3);
        assert_eq!(next_grapheme_boundary("abc", 99), 3);
    }

    #[test]
    fn grapheme_boundaries_keep_combining_marks_together() {
        // "é" as e + combining acute: one grapheme, three bytes.
        let text = "e\u{301}x";
        assert_eq!(next_grapheme_boundary(text, 0), 3);
        assert_eq!(previous_grapheme_boundary(text, 3), 0);
        let crab = "🦀a";
        assert_eq!(next_grapheme_boundary(crab, 0), 4);
        assert_eq!(previous_grapheme_boundary(crab, 4), 0);
    }

    // ── Word movement ───────────────────────────────────────────────────────────────────────

    #[test]
    fn previous_word_lands_on_word_starts() {
        assert_eq!(previous_word_boundary("foo bar", 7), 4);
        assert_eq!(previous_word_boundary("foo bar", 4), 0);
        assert_eq!(previous_word_boundary("foo   bar", 9), 6);
        assert_eq!(previous_word_boundary("", 0), 0);
        assert_eq!(previous_word_boundary("   ", 3), 0);
    }

    #[test]
    fn next_word_lands_on_word_ends() {
        assert_eq!(next_word_boundary("foo bar", 0), 3);
        assert_eq!(next_word_boundary("foo bar", 3), 4);
        assert_eq!(next_word_boundary("foo bar", 4), 7);
        assert_eq!(next_word_boundary("foo bar", 7), 7);
        assert_eq!(next_word_boundary("", 0), 0);
    }

    #[test]
    fn punctuation_forms_its_own_run() {
        let text = "foo.bar";
        assert_eq!(previous_word_boundary(text, 7), 4);
        assert_eq!(previous_word_boundary(text, 4), 3);
        assert_eq!(next_word_boundary(text, 0), 3);
        assert_eq!(next_word_boundary(text, 3), 4);
        assert_eq!(next_word_boundary(text, 4), 7);
    }

    #[test]
    fn word_range_at_selects_the_word_under_the_offset() {
        assert_eq!(word_range_at("foo bar", 5), 4..7);
        assert_eq!(word_range_at("foo bar", 1), 0..3);
        assert_eq!(word_range_at("foo bar", 7), 4..7);
        assert_eq!(word_range_at("  x ", 0), 0..2);
        assert_eq!(word_range_at("", 0), 0..0);
        assert_eq!(word_range_at("a", 0), 0..1);
    }

    // ── UTF-16 conversion ───────────────────────────────────────────────────────────────────

    #[test]
    fn utf16_offsets_round_trip_over_astral_characters() {
        let text = "a🦀é";
        assert_eq!(offset_to_utf16(text, 0), 0);
        assert_eq!(offset_to_utf16(text, 1), 1);
        assert_eq!(offset_to_utf16(text, 5), 3);
        assert_eq!(offset_to_utf16(text, 7), 4);
        assert_eq!(offset_from_utf16(text, 0), 0);
        assert_eq!(offset_from_utf16(text, 3), 5);
        assert_eq!(offset_from_utf16(text, 99), 7);
    }

    // ── Markdown Enter continuation ─────────────────────────────────────────────────────────

    #[test]
    fn plain_text_does_not_continue_anything() {
        assert_eq!(enter_continuation("hello world", 11), None);
        assert_eq!(enter_continuation("", 0), None);
        assert_eq!(enter_continuation("\n", 1), None);
    }

    #[test]
    fn bullet_lists_continue_with_the_same_marker() {
        for marker in ['-', '*', '+'] {
            let text = format!("{marker} item");
            let caret = text.len();
            assert_eq!(
                enter_continuation(&text, caret),
                Some(Continuation::Prefix(format!("{marker} ")))
            );
        }
    }

    #[test]
    fn ordered_lists_increment() {
        assert_eq!(
            enter_continuation("1. one", 6),
            Some(Continuation::Prefix("2. ".into()))
        );
        assert_eq!(
            enter_continuation("9) nine", 7),
            Some(Continuation::Prefix("10) ".into()))
        );
        assert_eq!(
            enter_continuation("12. twelve", 10),
            Some(Continuation::Prefix("13. ".into()))
        );
    }

    #[test]
    fn task_lists_continue_with_an_unchecked_box() {
        assert_eq!(
            enter_continuation("- [ ] todo", 10),
            Some(Continuation::Prefix("- [ ] ".into()))
        );
        assert_eq!(
            enter_continuation("- [x] done", 10),
            Some(Continuation::Prefix("- [ ] ".into()))
        );
        assert_eq!(
            enter_continuation("  * [X] done", 12),
            Some(Continuation::Prefix("  * [ ] ".into()))
        );
    }

    #[test]
    fn blockquotes_continue_and_keep_their_depth() {
        assert_eq!(
            enter_continuation("> quote", 7),
            Some(Continuation::Prefix("> ".into()))
        );
        assert_eq!(
            enter_continuation("> > nested", 10),
            Some(Continuation::Prefix("> > ".into()))
        );
        assert_eq!(
            enter_continuation("> ", 2),
            Some(Continuation::Prefix("> ".into()))
        );
        assert_eq!(
            enter_continuation(">> tight", 8),
            Some(Continuation::Prefix(">> ".into()))
        );
    }

    #[test]
    fn quotes_and_lists_combine() {
        assert_eq!(
            enter_continuation("> - item", 8),
            Some(Continuation::Prefix("> - ".into()))
        );
        assert_eq!(
            enter_continuation("> 1. item", 9),
            Some(Continuation::Prefix("> 2. ".into()))
        );
    }

    #[test]
    fn indented_lists_keep_their_indentation() {
        assert_eq!(
            enter_continuation("  - nested", 10),
            Some(Continuation::Prefix("  - ".into()))
        );
        assert_eq!(
            enter_continuation("\t- tabbed", 9),
            Some(Continuation::Prefix("\t- ".into()))
        );
    }

    #[test]
    fn empty_list_items_are_cleared_instead_of_repeated() {
        assert_eq!(enter_continuation("- ", 2), Some(Continuation::Clear));
        assert_eq!(enter_continuation("* ", 2), Some(Continuation::Clear));
        assert_eq!(enter_continuation("- [ ]", 5), Some(Continuation::Clear));
        assert_eq!(enter_continuation("2. ", 3), Some(Continuation::Clear));
    }

    #[test]
    fn continuation_only_happens_at_the_end_of_the_line() {
        assert_eq!(enter_continuation("- abc", 3), None);
        assert_eq!(enter_continuation("> abc", 2), None);
        // Trailing spaces still count as the end of the line.
        assert_eq!(
            enter_continuation("- item  ", 8),
            Some(Continuation::Prefix("- ".into()))
        );
    }

    #[test]
    fn continuation_uses_only_the_current_line() {
        assert_eq!(
            enter_continuation("intro\n- a", 9),
            Some(Continuation::Prefix("- ".into()))
        );
        assert_eq!(enter_continuation("a\nb", 1), None);
        assert_eq!(
            enter_continuation("  - two\n  - three", 18),
            Some(Continuation::Prefix("  - ".into()))
        );
    }

    #[test]
    fn marker_lookalikes_are_not_a_list() {
        assert_eq!(enter_continuation("-item", 5), None);
        assert_eq!(enter_continuation("1.no-space", 10), None);
        assert_eq!(enter_continuation("[ ] box", 7), None);
        assert_eq!(enter_continuation("a-b", 3), None);
    }

    // ── Tab / Shift-Tab ─────────────────────────────────────────────────────────────────────

    #[test]
    fn indent_a_single_line_selection() {
        let (range, replacement, selection) = indent_lines("a", 0..1, 2, false).expect("indented");
        assert_eq!(range, 0..1);
        assert_eq!(replacement, "  a");
        assert_eq!(selection, 0..3);
    }

    #[test]
    fn indent_every_selected_line() {
        let (range, replacement, selection) =
            indent_lines("a\nb", 0..3, 2, false).expect("indented");
        assert_eq!(range, 0..3);
        assert_eq!(replacement, "  a\n  b");
        assert_eq!(selection, 0..7);
    }

    #[test]
    fn indent_selection_ending_at_a_line_start_skips_that_line() {
        let (range, replacement, selection) =
            indent_lines("a\nb\nc", 0..2, 2, false).expect("indented");
        assert_eq!(range, 0..1);
        assert_eq!(replacement, "  a");
        assert_eq!(selection, 0..4);
    }

    #[test]
    fn indent_honours_the_configured_width() {
        let (_, replacement, _) = indent_lines("a\nb", 0..3, 4, false).expect("indented");
        assert_eq!(replacement, "    a\n    b");
    }

    #[test]
    fn dedent_removes_up_to_one_tab_of_indentation() {
        let (range, replacement, selection) =
            indent_lines("  a\n  b", 0..7, 2, true).expect("dedented");
        assert_eq!(range, 0..7);
        assert_eq!(replacement, "a\nb");
        assert_eq!(selection, 0..3);
    }

    #[test]
    fn dedent_stops_at_the_first_non_space() {
        // One leading space then a tab: the space run is what gets removed (up to the tab width).
        let (_, replacement, _) = indent_lines(" \tx\n\t y", 0..7, 2, true).expect("dedented");
        assert_eq!(replacement, "\tx\n y");
    }

    #[test]
    fn dedent_without_indentation_is_a_no_op() {
        assert!(indent_lines("abc\ndef", 0..7, 2, true).is_none());
        assert!(indent_lines("", 0..0, 2, true).is_none());
        assert!(indent_lines("abc", 1..1, 2, false).is_none());
    }

    // ── Options ─────────────────────────────────────────────────────────────────────────────

    #[test]
    fn source_options_match_the_editor_pane_css() {
        let options = SourceEditorOptions::source_markdown("SF Mono");
        assert_eq!(options.font_family, SharedString::from("SF Mono"));
        assert_eq!(options.font_size, 14.0);
        assert!((options.line_height - 22.4).abs() < 1e-4);
        assert_eq!(options.tab_width, 2);
        assert!(options.wrap);
        assert!(options.markdown_continuation);
    }

    #[test]
    fn plain_text_options_disable_markdown_continuation() {
        let options = SourceEditorOptions::plain_text("PT Serif", 16.0, 1.4);
        assert!(!options.markdown_continuation);
        assert!((options.line_height - 22.4).abs() < 1e-4);
        assert_eq!(options.font_size, 16.0);
        assert_eq!(source_options().tab_width, 2);
    }

    #[test]
    fn default_theme_leaves_the_paper_visible_and_selects_with_the_accent() {
        let theme = SourceEditorTheme::default();
        assert!(theme.background.is_none());
        assert!((theme.selection_color.a - 0x30 as f32 / 255.0).abs() < 1e-3);
        assert!(theme.text_color.a > 0.0);
    }

    // ── Layout bookkeeping (no window needed) ──────────────────────────────────────────────

    fn test_layout(
        line_count: usize,
        line_lens: &[u32],
        wrap_counts: &[u32],
        viewport: f32,
    ) -> EditorLayout {
        let mut layout = EditorLayout::default();
        layout.config = Some(LayoutConfig {
            font_family: SharedString::from("Test"),
            font_size: 10.0,
            line_height: 10.0,
            wrap: true,
            wrap_width: 100.0,
            padding_x: 0.0,
            padding_top: 4.0,
            padding_bottom: 6.0,
            revision: 0,
        });
        layout.text_rev = 1;
        layout.line_count = line_count;
        layout.measured.resize_with(line_count, || None);
        layout.failed.resize(line_count, false);
        layout.wrap_counts = wrap_counts.to_vec();
        layout.line_lens = line_lens.to_vec();
        layout.prefix.resize(line_count + 1, 0.0);
        layout.avg_char_width = 10.0;
        layout.viewport = viewport;
        layout.prefix_dirty = true;
        layout
    }

    #[test]
    fn prefix_heights_use_measured_wraps_and_byte_estimates() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 50.0);
        layout.ensure_prefix();
        // Measured: 10 + 20 + (25 bytes at ~10 chars/visual line -> 3 estimated visual lines = 30).
        assert_eq!(layout.prefix, vec![4.0, 14.0, 34.0, 64.0]);
        assert!((layout.total - 70.0).abs() < 1e-4);
        assert!((layout.max_scroll() - 20.0).abs() < 1e-4);
    }

    #[test]
    fn visible_lines_follow_the_scroll_offset() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 20.0);
        layout.ensure_prefix();
        layout.scroll = 0.0;
        assert_eq!(layout.visible_lines(), 0..2);
        layout.scroll = 14.0;
        assert_eq!(layout.visible_lines(), 1..2);
        layout.scroll = 100.0;
        assert_eq!(layout.visible_lines(), 2..3);
    }

    #[test]
    fn line_for_content_y_finds_the_line_under_a_point() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 20.0);
        layout.ensure_prefix();
        assert_eq!(layout.line_for_content_y(0.0), 0);
        assert_eq!(layout.line_for_content_y(4.0), 0);
        assert_eq!(layout.line_for_content_y(13.999), 0);
        assert_eq!(layout.line_for_content_y(14.0), 1);
        assert_eq!(layout.line_for_content_y(34.0), 2);
        assert_eq!(layout.line_for_content_y(999.0), 2);
    }

    #[test]
    fn scroll_is_clamped_to_the_content() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 50.0);
        layout.scroll = 999.0;
        layout.clamp_scroll();
        assert!((layout.scroll - 20.0).abs() < 1e-4);
        layout.scroll = -5.0;
        layout.clamp_scroll();
        assert_eq!(layout.scroll, 0.0);
    }

    #[test]
    fn reveal_caret_scrolls_just_enough_to_show_the_caret() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 20.0);
        layout.ensure_prefix();
        // Caret at the third line (top 34, height 10) while 0..20 is visible.
        layout.reveal_caret(34.0, 10.0);
        assert!((layout.scroll - 24.0).abs() < 1e-4);
        // A caret already in view does not move the viewport.
        layout.scroll = 14.0;
        layout.reveal_caret(20.0, 10.0);
        assert!((layout.scroll - 14.0).abs() < 1e-4);
    }

    #[test]
    fn scroll_by_moves_and_clamps_pixels() {
        let mut layout = test_layout(3, &[5, 5, 25], &[1, 2, 0], 20.0);
        layout.scroll_by(5.0);
        assert!((layout.scroll - 5.0).abs() < 1e-4);
        layout.scroll_by(-100.0);
        assert_eq!(layout.scroll, 0.0);
        layout.scroll_by(1000.0);
        assert!((layout.scroll - 50.0).abs() < 1e-4);
    }

    // ── Markdown syntax highlighting ────────────────────────────────────────────────────────

    #[test]
    fn source_palette_is_enabled_only_for_markdown_surfaces() {
        assert!(syntax_palette(&SourceEditorOptions::source_markdown("SF Mono")).is_some());
        assert!(syntax_palette(&SourceEditorOptions::plain_text("Helvetica", 15.0, 1.6)).is_none());
    }

    #[test]
    fn markdown_cache_tokenizes_lazily_and_carries_fence_state() {
        let syntax = SourceSyntax::from_theme(&crate::theme::Theme::default());
        let mut cache = MarkdownCache::default();
        let buffer = TextBuffer::new("# Heading\n\n```rust\nlet x: u32 = 7;\n```\nAfter");

        let heading = cache.line_spans(&buffer, 0, &syntax);
        assert_eq!(cache.lines.len(), 1, "only the requested line is tokenized");
        assert!(
            heading
                .iter()
                .any(|span| span.weight == Some(FontWeight::BOLD))
        );

        let code = cache.line_spans(&buffer, 3, &syntax);
        assert_eq!(cache.lines.len(), 4);
        assert!(
            code.iter().any(|span| span.color == Some(syntax.deletion)),
            "a Rust number is coloured in the fence: {code:?}"
        );
        assert_eq!(
            cache.lines[2]
                .fence_after
                .as_ref()
                .and_then(|fence| fence.language.as_deref()),
            Some("rust")
        );
        cache.line_spans(&buffer, 4, &syntax);
        assert_eq!(
            cache.lines[4].fence_after, None,
            "the closing line ends the fence"
        );
    }

    #[test]
    fn markdown_cache_invalidates_from_the_edited_line() {
        let syntax = SourceSyntax::from_theme(&crate::theme::Theme::default());
        let mut cache = MarkdownCache::default();
        let buffer = TextBuffer::new("# One\n# Two\n# Three");
        cache.line_spans(&buffer, 2, &syntax);
        assert_eq!(cache.lines.len(), 3);

        cache.invalidate_from(1);
        assert_eq!(cache.lines.len(), 1);
        cache.line_spans(&buffer, 0, &syntax);
        assert_eq!(cache.lines.len(), 1, "cached lines before the edit survive");
    }

    #[test]
    fn markdown_cache_hash_catches_an_out_of_band_edit() {
        let syntax = SourceSyntax::from_theme(&crate::theme::Theme::default());
        let mut cache = MarkdownCache::default();
        let mut buffer = TextBuffer::new("plain line");
        assert!(cache.line_spans(&buffer, 0, &syntax).is_empty());

        // Mutate the buffer without telling the cache (the hash check is the safety net).
        buffer.replace(0..5, "# Heading");
        let spans = cache.line_spans(&buffer, 0, &syntax);
        assert!(
            spans
                .iter()
                .any(|span| span.weight == Some(FontWeight::BOLD))
        );
    }
}
