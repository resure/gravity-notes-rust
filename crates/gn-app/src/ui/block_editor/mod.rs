//! The block editor — PASS 1 of the native port of `src/components/blockEditor/`.
//!
//! A Notion-style document surface in gpui: it renders every block kind with the original's
//! `editor.css` metrics, paints an inline-marked-up selection and a caret, and edits a flat
//! `Vec<gn_core::block_model::Block>` (a note's Markdown document) through
//! [`document::EditorDocument`].
//!
//! The module is deliberately split so the editing rules are testable without a window:
//!
//! * [`document`] — pure editing core (insert/delete/split/merge/indent/lists/undo). No gpui.
//! * [`layout`] — shaping cache, caret/selection geometry, block heights, hit testing.
//! * [`render`] — block chrome + inline runs + selection/caret painting.
//! * [`styles`] — the pixel facts from `editor.css`.
//!
//! ## Public API
//!
//! ```ignore
//! let editor = cx.new(|cx| BlockEditor::new(blocks, options, move |blocks, cx| { /* autosave */ }, cx));
//! ```
//!
//! The editor is a leaf view: drop it into the pane's scroll container (it does not scroll itself),
//! with no extra horizontal padding — [`BlockEditorOptions`] carries the text column width and the
//! gutter, and the editor centres its own column exactly like `.page` does in the original.
//!
//! PASS 1 covers: every block type painted read-only, inline styling for all marks, text editing
//! (typing, Backspace/Delete across blocks, Enter split + list continuation, Tab indent, ⌘⌫ delete
//! block, undo/redo), Markdown-as-you-type for the simple prefixes, focus/IME (EntityInputHandler),
//! mouse caret placement / drag selection / double-click word / to-do checkbox and toggle clicks.
//! Deferred to pass 2: the slash menu, block-selection toolbar, drag/reorder handle UI, table cell
//! editing, image resize/loading, wiki-link chips and `[[` picker, rich-HTML multiline paste, and
//! the ⌘K link flow (all listed in `docs/BLOCK_EDITOR_DESIGN.md` staging).

pub mod document;
pub mod layout;
pub mod render;
pub mod styles;

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, Hsla, IntoElement,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    InspectorElementId, Point, Render, SharedString, Style, UTF16Selection, Window, actions,
    div, prelude::*,
    px, relative, size,
};

use gn_core::block_model::{Block, BlockType};

use self::document::{Cursor, EditorDocument, Mark, Selection};

use self::layout::{ChromeHit, DocLayout, ShapingCache};
pub use self::render::paint_document;

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

/// Everything the editor needs from the app: typography, the text column, and the Sol colours the
/// surface paints with. Deliberately plain fields (no `&Theme` borrow) so the app passes resolved
/// values and the editor never depends on how the theme is stored.
///
/// The defaults are the light Sol values, so a standalone/scratch build and tests can construct it
/// with `BlockEditorOptions::default()`.
#[derive(Clone, Debug)]
pub struct BlockEditorOptions {
    /// The editor font (Sol's `--gn-editor-font`): sans, PT Serif, or mono.
    pub font_family: SharedString,
    /// Base reading size in px (`--gn-editor-font-size`: 15 sans/mono, 16 serif).
    pub font_size: f32,
    /// Body line-height multiplier (`--gn-editor-line-height`: 1.6 / 1.4 / 1.35).
    pub line_height: f32,
    /// List line-height multiplier (`--gn-editor-list-line-height`).
    pub list_line_height: f32,
    /// Gap between list items in px (`--gn-editor-list-gap`: 4 sans, 1 serif/mono).
    pub list_gap: f32,
    /// The whole text column cap, gutters included (`TextWidth::column()`: 752/632/952/None).
    pub text_width: Option<f32>,
    /// The column's own horizontal padding (`--editor-gutter`, 28px in the pane).
    pub gutter: f32,
    /// Body ink.
    pub text_1: Hsla,
    /// Secondary ink (quote rules, code fenced text, …).
    pub text_2: Hsla,
    /// Tertiary ink (placeholders, captions, table headers).
    pub text_3: Hsla,
    /// A quiet fill (code block wash, hover pills).
    pub bg_selected: Hsla,
    /// The text selection wash.
    pub accent_selection: Hsla,
    /// The interaction accent (checked to-do box, drop indicator).
    pub accent: Hsla,
    /// Link ink.
    pub link: Hsla,
    /// The nine note-colour inks, in `theme::NoteColor::ALL` order.
    pub note_colors: [Hsla; 9],
    /// The nine note-colour washes, in `theme::NoteColor::ALL` order.
    pub note_color_bgs: [Hsla; 9],
    /// Hairlines (table grid, divider, callout edge).
    pub line: Hsla,
    /// The callout fill (`--bg-panel`).
    pub bg_panel: Hsla,
    /// The table header fill (`--bg-hover`).
    pub bg_hover: Hsla,
    /// Floating-surface fill (`--bg-paper`; code toolbar, pass 2 menus).
    pub bg_paper: Hsla,
    /// Code / `<samp>` family (`--font-mono`, "SF Mono").
    pub mono_family: SharedString,
    /// Whether headings H1/H2 render at the regular weight (the serif editor font's rule).
    pub heading_serif_weight: bool,
}

impl Default for BlockEditorOptions {
    fn default() -> Self {
        // The light Sol defaults, spelled out so the module can stand alone (the app passes the
        // resolved theme values through `from_theme`).
        let text_1 = gpui::hsla(30.0 / 360.0, 0.13, 0.16, 1.0);
        let text_2 = gpui::hsla(30.0 / 360.0, 0.10, 0.36, 1.0);
        let text_3 = gpui::hsla(30.0 / 360.0, 0.06, 0.55, 1.0);
        let accent = gpui::hsla(35.0 / 360.0, 0.70, 0.55, 1.0);
        let line = gpui::hsla(30.0 / 360.0, 0.10, 0.30, 0.10);
        let paper = gpui::hsla(40.0 / 360.0, 0.20, 0.99, 1.0);
        let note_colors = [
            gpui::hsla(30.0 / 360.0, 0.02, 0.45, 1.0),
            gpui::hsla(20.0 / 360.0, 0.25, 0.45, 1.0),
            gpui::hsla(25.0 / 360.0, 0.65, 0.50, 1.0),
            gpui::hsla(40.0 / 360.0, 0.50, 0.50, 1.0),
            gpui::hsla(140.0 / 360.0, 0.20, 0.42, 1.0),
            gpui::hsla(210.0 / 360.0, 0.35, 0.46, 1.0),
            gpui::hsla(275.0 / 360.0, 0.25, 0.50, 1.0),
            gpui::hsla(330.0 / 360.0, 0.35, 0.50, 1.0),
            gpui::hsla(355.0 / 360.0, 0.50, 0.52, 1.0),
        ];
        let note_color_bgs = [
            gpui::hsla(30.0 / 360.0, 0.05, 0.94, 1.0),
            gpui::hsla(20.0 / 360.0, 0.20, 0.95, 1.0),
            gpui::hsla(25.0 / 360.0, 0.55, 0.94, 1.0),
            gpui::hsla(45.0 / 360.0, 0.55, 0.93, 1.0),
            gpui::hsla(140.0 / 360.0, 0.20, 0.94, 1.0),
            gpui::hsla(205.0 / 360.0, 0.35, 0.94, 1.0),
            gpui::hsla(275.0 / 360.0, 0.25, 0.95, 1.0),
            gpui::hsla(330.0 / 360.0, 0.30, 0.95, 1.0),
            gpui::hsla(355.0 / 360.0, 0.45, 0.95, 1.0),
        ];
        Self {
            font_family: SharedString::new_static(crate::theme::UI_FONT),
            font_size: 15.0,
            line_height: 1.6,
            list_line_height: 1.45,
            list_gap: 4.0,
            text_width: Some(752.0),
            gutter: 28.0,
            text_1,
            text_2,
            text_3,
            bg_selected: gpui::hsla(30.0 / 360.0, 0.10, 0.30, 0.065),
            accent_selection: gpui::hsla(35.0 / 360.0, 0.70, 0.55, 0.30),
            accent,
            link: gpui::hsla(30.0 / 360.0, 0.60, 0.42, 1.0),
            note_colors,
            note_color_bgs,
            line,
            bg_panel: gpui::hsla(40.0 / 360.0, 0.15, 0.96, 1.0),
            bg_hover: gpui::hsla(30.0 / 360.0, 0.08, 0.30, 0.05),
            bg_paper: paper,
            mono_family: SharedString::new_static(crate::theme::MONO_FONT),
            heading_serif_weight: false,
        }
    }
}

impl BlockEditorOptions {
    /// Build the editor options from the app theme + the resolved editor appearance. This is the
    /// one call the pane needs; the editor itself only ever sees the plain fields.
    pub fn from_theme(theme: &crate::theme::Theme) -> Self {
        let font = theme.editor_font;
        let serif = font == crate::theme::EditorFont::Serif;
        Self {
            font_family: font.family(),
            font_size: font.size(),
            line_height: font.line_height(),
            list_line_height: font.list_line_height(),
            list_gap: font.list_gap(),
            text_width: theme.text_width.column(),
            gutter: 28.0,
            text_1: theme.text_1,
            text_2: theme.text_2,
            text_3: theme.text_3,
            bg_selected: theme.bg_selected,
            accent_selection: theme.accent_selection,
            accent: theme.accent,
            link: theme.link,
            note_colors: theme.note_colors,
            note_color_bgs: theme.note_color_bgs,
            line: theme.line,
            bg_panel: theme.bg_panel,
            bg_hover: theme.bg_hover,
            bg_paper: theme.bg_paper,
            mono_family: SharedString::new_static(crate::theme::MONO_FONT),
            heading_serif_weight: serif,
        }
    }

    /// The `mark` highlight wash (`--accent-soft`, a 14% accent).
    pub fn accent_soft(&self) -> Hsla {
        Hsla {
            a: self.accent.a * 0.14,
            ..self.accent
        }
    }

    /// The width the whole column may occupy, given how much the parent offers.
    pub fn column_width(&self, available: Pixels) -> Pixels {
        match self.text_width {
            Some(cap) => available.min(px(cap)),
            None => available,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

actions!(
    block_editor,
    [
        Backspace,
        Delete,
        Enter,
        Tab,
        Backtab,
        SelectAll,
        Undo,
        Redo,
        Paste,
        Copy,
        Cut,
        ToggleBold,
        ToggleItalic,
        ToggleUnderline,
        ToggleStrike,
        ToggleCode,
        ToggleHighlight,
        MoveLineUp,
        MoveLineDown,
    ]
);

// ---------------------------------------------------------------------------------------------
// The editor entity
// ---------------------------------------------------------------------------------------------

type ChangeFn = Box<dyn Fn(Vec<Block>, &mut App)>;

/// A block editor over one note's blocks. See the module docs for the wiring contract.
pub struct BlockEditor {
    document: EditorDocument,
    options: BlockEditorOptions,
    focus_handle: FocusHandle,
    on_change: Option<ChangeFn>,
    shaping: ShapingCache,
    /// Geometry from the last layout pass, used for mouse hit testing between frames.
    layout: Option<Rc<DocLayout>>,
    /// The document element's bounds at the last paint, so mouse positions can be localised.
    last_bounds: Option<Bounds<Pixels>>,
    /// Dragging a selection with the mouse.
    is_selecting: bool,
}

// The public surface below is wired by the app (`editor_pane`/`app`); until that lands, the
// compiler sees it as unused. Tests exercise it through the scratch crate.
#[allow(dead_code)]
impl BlockEditor {
    /// Create the editor. `on_change` fires after every edit with the new blocks (the app debounces
    /// the actual save, like the original's `onChange(markdown)`).
    pub fn new(
        blocks: Vec<Block>,
        options: BlockEditorOptions,
        on_change: impl Fn(Vec<Block>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            document: EditorDocument::new(blocks),
            options,
            focus_handle: cx.focus_handle(),
            on_change: Some(Box::new(on_change)),
            shaping: ShapingCache::default(),
            layout: None,
            last_bounds: None,
            is_selecting: false,
        }
    }

    /// Replace the document from outside (a note switch). Clears undo history.
    pub fn set_blocks(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>) {
        self.document.set_blocks(blocks);
        self.shaping.clear();
        self.layout = None;
        cx.notify();
    }

    /// The current document blocks (what the app should save).
    pub fn blocks(&self) -> &[Block] {
        self.document.blocks()
    }

    /// Update typography/colours (theme or editor-font change).
    pub fn set_options(&mut self, options: BlockEditorOptions, cx: &mut Context<Self>) {
        self.options = options;
        self.shaping.clear();
        self.layout = None;
        cx.notify();
    }

    /// Focus the document surface.
    pub fn focus(&self, window: &mut Window, _cx: &mut App) {
        self.focus_handle.focus(window);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Select the whole note.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.document.select_all();
        cx.notify();
    }

    /// Insert pasted plain text at the caret (also the debug harness's editing hook).
    pub fn insert_plain_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.document.insert_plain_text(text);
        self.after_edit(cx);
    }

    /// The current selection (for tests / the host's status display).
    pub fn selection(&self) -> Selection {
        self.document.selection()
    }

    /// The document's blocks, mutable — exposed for the debug harness only.
    #[cfg(debug_assertions)]
    pub fn document_mut(&mut self) -> &mut EditorDocument {
        &mut self.document
    }

    fn after_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(on_change) = &self.on_change {
            let blocks = self.document.blocks().to_vec();
            on_change(blocks, cx);
        }
        cx.notify();
    }

    fn caret(&self) -> Cursor {
        self.document.caret()
    }

    // -------------------------------------------------------------------------------------
    // Geometry
    // -------------------------------------------------------------------------------------

    /// (Re)layout the document for a width. Called from the measuring closure of the element.
    fn measure_document(
        &mut self,
        width: Pixels,
        focused_block: Option<usize>,
        window: &mut Window,
    ) -> Rc<DocLayout> {
        let layout = layout::layout_document(
            &mut self.document,
            &self.options,
            width,
            focused_block,
            window,
            &mut self.shaping,
        );
        self.layout = Some(layout.clone());
        layout
    }

    fn local_point(&self, position: Point<Pixels>) -> Option<Point<Pixels>> {
        let bounds = self.last_bounds?;
        if position.x < bounds.left()
            || position.x > bounds.right()
            || position.y < bounds.top()
            || position.y > bounds.bottom()
        {
            return None;
        }
        Some(Point::new(
            position.x - bounds.left(),
            position.y - bounds.top(),
        ))
    }

    fn cursor_at(&self, position: Point<Pixels>) -> Option<Cursor> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        Some(layout.point_to_cursor(local))
    }

    /// Vertical caret movement: keep the x, find the caret one line up/down (crossing blocks, so a
    /// wrapped paragraph and the next list item behave like one text column).
    fn move_vertical(&mut self, direction: i32, extend: bool) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let Some(rect) = layout.caret_rect(self.caret()) else {
            return;
        };
        let x = rect.left();
        let y = if direction < 0 {
            rect.top() - px(2.0)
        } else {
            rect.bottom() + px(2.0)
        };
        let target = layout.point_to_cursor(gpui::point(x, y));
        self.document.set_cursor(target, extend);
    }

    // -------------------------------------------------------------------------------------
    // Keyboard
    // -------------------------------------------------------------------------------------

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // While an IME composition is open the platform owns the keys; let it commit through the
        // EntityInputHandler methods below.
        if self.document.marked().is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let cmd = keystroke.modifiers.platform || keystroke.modifiers.control;
        let alt = keystroke.modifiers.alt;
        let shift = keystroke.modifiers.shift;
        let key = keystroke.key.clone();
        let lower = key.to_ascii_lowercase();

        if cmd {
            let handled = self.handle_command_chord(&key, &lower, alt, shift, window, cx);
            if handled {
                cx.stop_propagation();
            }
            return;
        }

        // ⌥ is word movement (and ⌥-typing is left to the platform, so accents still work).
        if alt {
            match key.as_str() {
                "left" => self.document.move_word_left(shift),
                "right" => self.document.move_word_right(shift),
                "backspace" => self.document.backspace(),
                "delete" => self.document.delete_forward(),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        match key.as_str() {
            "enter" => {
                if shift {
                    // A soft break: Markdown has no spelling for one inside a paragraph, and a
                    // heading can never hold it, so only code blocks take the keystroke.
                    if self.document.block(self.caret().block).map(Block::is_editable).unwrap_or(false) {
                        let is_code = self
                            .document
                            .block(self.caret().block)
                            .map(|block| block.block_type == BlockType::Code)
                            .unwrap_or(false);
                        if is_code {
                            self.document.split_block();
                            self.after_edit(cx);
                        }
                    }
                } else if !self.document.markdown_prefix_on_enter() {
                    self.document.split_block();
                    self.after_edit(cx);
                } else {
                    self.after_edit(cx);
                }
            }
            "backspace" => {
                self.document.backspace();
                self.after_edit(cx);
            }
            "delete" => {
                self.document.delete_forward();
                self.after_edit(cx);
            }
            "tab" | "backtab" => {
                let direction = if shift || key == "backtab" { -1 } else { 1 };
                let caret = self.caret();
                let is_code = self
                    .document
                    .block(caret.block)
                    .map(|block| block.block_type == BlockType::Code)
                    .unwrap_or(false);
                if is_code {
                    // In a code block Tab is two spaces / outdent, as in any code editor.
                    if direction > 0 {
                        self.document.insert_text("  ");
                    } else {
                        let text = self.document.text_of(caret.block);
                        let line_start = text[..caret.offset].rfind('\n').map(|at| at + 1).unwrap_or(0);
                        let lead = text[line_start..]
                            .chars()
                            .take_while(|ch| *ch == ' ')
                            .count()
                            .min(2);
                        if lead > 0 {
                            self.document.set_selection(Selection {
                                anchor: Cursor::new(caret.block, line_start),
                                focus: Cursor::new(caret.block, line_start + lead),
                            });
                            self.document.backspace();
                        }
                    }
                } else {
                    self.document.indent_selection(direction);
                }
                self.after_edit(cx);
            }
            "space" => {
                if self.document.markdown_prefix_on_space() {
                    self.after_edit(cx);
                } else if let Some(chars) = keystroke.key_char.as_deref() {
                    self.document.insert_text(chars);
                    self.after_edit(cx);
                }
            }
            "left" => {
                self.document.move_left(shift);
                cx.notify();
            }
            "right" => {
                self.document.move_right(shift);
                cx.notify();
            }
            "up" => {
                self.move_vertical(-1, shift);
                cx.notify();
            }
            "down" => {
                self.move_vertical(1, shift);
                cx.notify();
            }
            "home" => {
                if cmd {
                    self.document.move_document_start(shift);
                } else {
                    self.document.move_home(shift);
                }
                cx.notify();
            }
            "end" => {
                if cmd {
                    self.document.move_document_end(shift);
                } else {
                    self.document.move_end(shift);
                }
                cx.notify();
            }
            _ => {
                if let Some(chars) = keystroke.key_char.as_deref() {
                    if !chars.is_empty() && !chars.chars().all(|ch| ch.is_control()) {
                        self.document.insert_text(chars);
                        self.after_edit(cx);
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }

    /// The cmd/ctrl chords the editor claims. Returns false for anything the app should handle.
    fn handle_command_chord(
        &mut self,
        key: &str,
        lower: &str,
        alt: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // ⌘⌥1..6 headings, ⌘⌥7 toggle, ⌘⌥8 code (Notion's chords, on the physical digit row).
        if alt && !shift {
            let block_type = match key {
                "1" => Some(BlockType::Heading1),
                "2" => Some(BlockType::Heading2),
                "3" => Some(BlockType::Heading3),
                "4" => Some(BlockType::Heading4),
                "5" => Some(BlockType::Heading5),
                "6" => Some(BlockType::Heading6),
                "7" => Some(BlockType::Toggle),
                "8" => Some(BlockType::Code),
                "0" => Some(BlockType::Text),
                _ => None,
            };
            if let Some(block_type) = block_type {
                self.document.set_block_type(block_type);
                self.after_edit(cx);
                return true;
            }
        }
        // ⌘⇧7/8/9 to-do/bulleted/numbered, ⌘⇧0 paragraph.
        if shift && !alt {
            let block_type = match key {
                "7" | "&" => Some(BlockType::Todo),
                "8" | "*" => Some(BlockType::Bulleted),
                "9" | "(" => Some(BlockType::Numbered),
                "0" | ")" => Some(BlockType::Text),
                _ => None,
            };
            if let Some(block_type) = block_type {
                self.document.set_block_type(block_type);
                self.after_edit(cx);
                return true;
            }
        }
        match lower {
            "z" => {
                if shift {
                    self.document.redo();
                } else {
                    self.document.undo();
                }
                self.after_edit(cx);
                true
            }
            "y" => {
                self.document.redo();
                self.after_edit(cx);
                true
            }
            "b" | "i" | "u" | "e" if !shift => {
                let mark = match lower {
                    "b" => Mark::Bold,
                    "i" => Mark::Italic,
                    "u" => Mark::Underline,
                    "e" => Mark::Code,
                    _ => return false,
                };
                self.document.toggle_mark(mark);
                self.after_edit(cx);
                true
            }
            "s" if shift => {
                self.document.toggle_mark(Mark::Strike);
                self.after_edit(cx);
                true
            }
            "h" if shift => {
                self.document.toggle_mark(Mark::Highlight);
                self.after_edit(cx);
                true
            }
            "a" if !shift => {
                self.document.select_all();
                cx.notify();
                true
            }
            "backspace" => {
                let block = self.caret().block;
                self.document.delete_block(block);
                self.after_edit(cx);
                true
            }
            "up" | "down" if shift => {
                self.document
                    .move_selection_blocks(if lower == "up" { -1 } else { 1 });
                self.after_edit(cx);
                true
            }
            "up" | "down" => {
                if lower == "up" {
                    self.document.move_document_start(false);
                } else {
                    self.document.move_document_end(false);
                }
                cx.notify();
                true
            }
            "c" if !shift => {
                self.copy_selection_markdown(cx);
                true
            }
            "c" if shift => {
                self.copy_selection_plain(cx);
                true
            }
            "x" if !shift => {
                self.copy_selection_markdown(cx);
                self.document.delete_selection();
                self.after_edit(cx);
                true
            }
            "v" => {
                self.paste_from_clipboard(window, cx);
                true
            }
            _ => false,
        }
    }

    fn copy_selection_markdown(&mut self, cx: &mut Context<Self>) {
        let text = self.selection_markdown();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_selection_plain(&mut self, cx: &mut Context<Self>) {
        let text = self.selection_plain_text();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// The selection as Markdown: inline marks become their Markdown spelling (`**bold**`), block
    /// syntax is preserved for whole blocks — the original copies Markdown, not rendered text.
    fn selection_markdown(&mut self) -> String {
        let (start, end) = self.document.selection().normalized();
        if start == end {
            return String::new();
        }
        if start.block == end.block {
            let html = self.selection_html(start.block, start.offset..end.offset);
            return gn_core::markdown::inline_html_to_markdown(&html);
        }
        let mut lines: Vec<String> = Vec::new();
        for index in start.block..=end.block {
            let text_len = self.document.text_of(index).len();
            let from = if index == start.block {
                start.offset.min(text_len)
            } else {
                0
            };
            let to = if index == end.block {
                end.offset.min(text_len)
            } else {
                text_len
            };
            if index > start.block && index < end.block {
                // A fully selected middle block keeps its block-level Markdown spelling.
                let block = self.document.block(index).cloned();
                if let Some(block) = block {
                    let slice = vec![block];
                    let markdown = gn_core::markdown::blocks_to_markdown(&slice);
                    lines.push(markdown.trim_end().to_string());
                    continue;
                }
            }
            let html = self.selection_html(index, from..to);
            lines.push(gn_core::markdown::inline_html_to_markdown(&html));
        }
        lines.join("\n")
    }

    fn selection_plain_text(&mut self) -> String {
        let (start, end) = self.document.selection().normalized();
        if start == end {
            return String::new();
        }
        self.document.text_between(start, end)
    }

    /// Serialise part of a block's inline html (for copy).
    fn selection_html(&mut self, index: usize, range: std::ops::Range<usize>) -> String {
        let doc = self.document.inline_doc(index);
        let mut out = String::new();
        let mut offset = 0usize;
        for run in &doc.runs {
            let start = offset;
            let end = offset + run.text.len();
            offset = end;
            let from = range.start.max(start).min(end);
            let to = range.end.max(start).min(end);
            if from >= to {
                continue;
            }
            let mut piece = crate::ui::inline::InlineDoc { runs: Vec::new() };
            piece.runs.push(crate::ui::inline::Run {
                text: run.text[from - start..to - start].to_string(),
                marks: run.marks.clone(),
            });
            out.push_str(&piece.to_html());
        }
        out
    }

    fn paste_from_clipboard(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        self.document.insert_plain_text(&text);
        self.after_edit(cx);
    }

    // -------------------------------------------------------------------------------------
    // Mouse
    // -------------------------------------------------------------------------------------

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        let Some(local) = self.local_point(event.position) else {
            return;
        };
        let Some(layout) = self.layout.clone() else {
            return;
        };
        if let Some(hit) = layout.chrome_at(local) {
            match hit {
                ChromeHit::Todo(index) => {
                    self.document.toggle_checked(index);
                    self.after_edit(cx);
                }
                ChromeHit::Toggle(index) => {
                    self.document.toggle_collapsed(index);
                    self.after_edit(cx);
                }
                ChromeHit::Divider(_) => {}
            }
            return;
        }
        let mut cursor = layout.point_to_cursor(local);
        // Divider / image / table blocks have no caret of their own in pass 1 (block selection is a
        // pass-2 gesture): treat a click on one as a click on the nearest editable text, so the
        // keyboard never ends up focused on a block that swallows every keystroke.
        if !self
            .document
            .block(cursor.block)
            .map(Block::is_editable)
            .unwrap_or(false)
        {
            let fallback = self
                .document
                .previous_editable_block(cursor.block)
                .map(|index| {
                    let len = self.document.text_of_cached(index).len();
                    Cursor::new(index, len)
                })
                .or_else(|| {
                    self.document
                        .next_editable_block(cursor.block)
                        .map(|index| Cursor::new(index, 0))
                });
            if let Some(fallback) = fallback {
                cursor = fallback;
            }
        }
        if event.click_count >= 3 {
            self.document.select_block_at(cursor.block);
        } else if event.click_count == 2 {
            self.document.select_word_at(cursor);
        } else if event.modifiers.shift {
            self.document.set_cursor(cursor, true);
        } else {
            self.document.set_cursor(cursor, false);
        }
        self.is_selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_selecting {
            return;
        }
        if let Some(cursor) = self.cursor_at(event.position) {
            if self.document.selection().focus != cursor {
                self.document.set_cursor(cursor, true);
                cx.notify();
            }
        }
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    // -------------------------------------------------------------------------------------
    // Action handlers (optional keymap bindings; the app may bind these later)
    // -------------------------------------------------------------------------------------

    fn action_backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.backspace();
        self.after_edit(cx);
    }

    fn action_delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.delete_forward();
        self.after_edit(cx);
    }

    fn action_enter(&mut self, _: &Enter, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.split_block();
        self.after_edit(cx);
    }

    fn action_tab(&mut self, _: &Tab, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.indent_selection(1);
        self.after_edit(cx);
    }

    fn action_backtab(&mut self, _: &Backtab, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.indent_selection(-1);
        self.after_edit(cx);
    }

    fn action_select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.select_all();
        cx.notify();
    }

    fn action_undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.undo();
        self.after_edit(cx);
    }

    fn action_redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.redo();
        self.after_edit(cx);
    }

    fn action_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_from_clipboard(window, cx);
    }

    fn action_copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection_markdown(cx);
    }

    fn action_cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection_markdown(cx);
        self.document.delete_selection();
        self.after_edit(cx);
    }

    fn action_move_line_up(&mut self, _: &MoveLineUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.move_selection_blocks(-1);
        self.after_edit(cx);
    }

    fn action_move_line_down(
        &mut self,
        _: &MoveLineDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.document.move_selection_blocks(1);
        self.after_edit(cx);
    }
}

impl Focusable for BlockEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// IME / text input
// ---------------------------------------------------------------------------------------------

impl BlockEditor {
}

impl EntityInputHandler for BlockEditor {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = self.document.cursor_from_global(range_utf16.start);
        let end = self.document.cursor_from_global(range_utf16.end);
        actual_range.replace(
            self.document.global_offset(start)..self.document.global_offset(end),
        );
        Some(self.document.text_between(start, end))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.document.selection();
        let (start, end) = selection.normalized();
        let range = self.document.global_offset(start)..self.document.global_offset(end);
        Some(UTF16Selection {
            range,
            reversed: selection.reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        let marked = self.document.marked()?;
        let start = Cursor::new(marked.block, marked.range.start);
        let end = Cursor::new(marked.block, marked.range.end);
        Some(self.document.global_offset(start)..self.document.global_offset(end))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.unmark();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(range) = range_utf16 {
            let start = self.document.cursor_from_global(range.start);
            let end = self.document.cursor_from_global(range.end);
            self.document.replace_text_range(start, end, text);
        } else if self.document.marked().is_some() {
            self.document.unmark_selection_replace(text);
        } else {
            self.document.insert_text(text);
        }
        self.after_edit(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = match range_utf16 {
            Some(range) => (
                self.document.cursor_from_global(range.start),
                self.document.cursor_from_global(range.end),
            ),
            None => match self.document.marked() {
                Some(marked) => (
                    Cursor::new(marked.block, marked.range.start),
                    Cursor::new(marked.block, marked.range.end),
                ),
                None => {
                    let selection = self.document.selection().normalized();
                    (selection.0, selection.1)
                }
            },
        };
        let selected = new_selected_range_utf16.map(|range| {
            document::utf16_to_utf8(new_text, range.start)..document::utf16_to_utf8(new_text, range.end)
        });
        self.document.replace_marked(start, end, new_text, selected);
        self.after_edit(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.clone()?;
        let cursor = self.document.cursor_from_global(range_utf16.start);
        let caret = layout.caret_rect(cursor)?;
        Some(Bounds::new(
            Point::new(
                element_bounds.left() + caret.left(),
                element_bounds.top() + caret.top(),
            ),
            size(caret.size.width.max(px(2.0)), caret.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.local_point(point)?;
        let layout = self.layout.as_ref()?;
        let cursor = layout.point_to_cursor(local);
        Some(self.document.global_offset(cursor))
    }
}

// ---------------------------------------------------------------------------------------------
// Render
// ---------------------------------------------------------------------------------------------

impl Render for BlockEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let element = DocumentElement {
            editor: cx.entity(),
        };
        // The editor owns its scrolling surface (the pane hands it the height left under the title,
        // like the source editor): the document element's measured height becomes the scroll range.
        // Scroll-into-view for the caret is a pass-2 item.
        div()
            .id("block-editor")
            .key_context("BlockEditor")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_action(cx.listener(Self::action_backspace))
            .on_action(cx.listener(Self::action_delete))
            .on_action(cx.listener(Self::action_enter))
            .on_action(cx.listener(Self::action_tab))
            .on_action(cx.listener(Self::action_backtab))
            .on_action(cx.listener(Self::action_select_all))
            .on_action(cx.listener(Self::action_undo))
            .on_action(cx.listener(Self::action_redo))
            .on_action(cx.listener(Self::action_paste))
            .on_action(cx.listener(Self::action_copy))
            .on_action(cx.listener(Self::action_cut))
            .on_action(cx.listener(Self::action_move_line_up))
            .on_action(cx.listener(Self::action_move_line_down))
            .child(element)
    }
}

// ---------------------------------------------------------------------------------------------
// The custom document element: measure → shape, prepaint → commit bounds, paint → quads + text
// ---------------------------------------------------------------------------------------------

struct DocumentElement {
    editor: Entity<BlockEditor>,
}

impl IntoElement for DocumentElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for DocumentElement {
    type RequestLayoutState = Rc<RefCell<Option<Rc<DocLayout>>>>;
    type PrepaintState = Option<Rc<DocLayout>>;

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
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let slot: Rc<RefCell<Option<Rc<DocLayout>>>> = Rc::new(RefCell::new(None));
        let editor = self.editor.clone();
        let measure_slot = slot.clone();
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let layout_id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known
                .width
                .or(match available.width {
                    gpui::AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                })
                .unwrap_or_else(|| px(700.0));
            let focused = editor.read(cx).focus_handle.is_focused(window);
            let layout = editor.update(cx, |editor, _| {
                let focused_block = if focused {
                    Some(editor.document.caret().block)
                } else {
                    None
                };
                editor.measure_document(width, focused_block, window)
            });
            *measure_slot.borrow_mut() = Some(layout.clone());
            size(width, layout.height)
        });
        (layout_id, slot)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.editor.update(cx, |editor, _| {
            editor.last_bounds = Some(bounds);
        });
        let slot = request_layout.borrow();
        if let Some(layout) = slot.as_ref() {
            return Some(layout.clone());
        }
        self.editor.read(cx).layout.clone()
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
        let Some(layout) = prepaint.take() else {
            return;
        };
        // The IME's window: tell the platform this whole surface is the text input.
        let (focus_handle, options, caret, focused) = {
            let editor = self.editor.read(cx);
            (
                editor.focus_handle.clone(),
                editor.options.clone(),
                editor.document.caret(),
                editor.focus_handle.is_focused(window),
            )
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        paint_document(
            &layout,
            &options,
            focused.then_some(caret),
            bounds.origin,
            window,
            cx,
        );
    }
}
