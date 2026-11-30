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

pub mod decorate;
pub mod document;
pub mod host;
pub mod layout;
pub mod link;
pub mod menus;
pub mod overlay;
pub mod render;
pub mod styles;
pub mod table;
pub mod wiki;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, Hsla,
    IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, InspectorElementId, Point, Render, ScrollHandle, SharedString, Style, UTF16Selection,
    Window, actions, div, point, prelude::*,
    px, relative, size,
};

use gn_core::block_model::{Block, BlockColor, BlockType, DropEdge};

use self::document::{Cursor, EditorDocument, Mark, Selection};

use self::layout::{ChromeHit, DocLayout, ShapingCache};
pub use self::host::BlockEditorHost;
pub use self::render::{paint_document, ChromeState};
use self::menus::{BlockMenuPage, MenuAnchor};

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
    /// Quaternary ink (`--text-4`): the drag handle's dots, quiet captions.
    pub text_4: Hsla,
    /// Destructive ink (`--danger`): the block menu's delete row.
    pub danger: Hsla,
    /// The floating-card shadow (`--shadow-3`), used by the pass-2 menus and selection toolbar.
    pub shadow_3: Vec<BoxShadow>,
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
            text_4: gpui::hsla(30.0 / 360.0, 0.06, 0.74, 1.0),
            danger: gpui::hsla(5.0 / 360.0, 0.70, 0.50, 1.0),
            shadow_3: Vec::new(),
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
            text_4: theme.text_4,
            danger: theme.danger,
            shadow_3: theme.shadow_3.clone(),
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

    /// The block-selection wash: the accent at 14% over the paper
    /// (`.gn-block-editor { --n-selection-wash: color-mix(… 14%, var(--bg-paper)) }`). Painted
    /// opaque so adjacent washes and the gap strip between two selected blocks never seam.
    pub fn selection_wash(&self) -> Hsla {
        blend_over(self.accent, self.bg_paper, 0.14)
    }

    /// The drag-and-drop insertion bar (`--n-blue-drop: rgba(accent, 0.4)`).
    pub fn drop_indicator(&self) -> Hsla {
        Hsla {
            a: 0.4,
            ..self.accent
        }
    }
}

/// Alpha-composite `wash` (at `alpha`) over an opaque `base`; the same answer CSS `color-mix` gives
/// for a translucent colour over paper.
/// The floating card's shadow: the app's menu recipe (a 1px hairline ring plus `--shadow-3`).
pub(super) fn overlay_shadow(options: &BlockEditorOptions) -> Vec<BoxShadow> {
    let mut shadows = vec![BoxShadow {
        color: options.line,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
    }];
    shadows.extend(options.shadow_3.iter().cloned());
    shadows
}

fn blend_over(wash: Hsla, base: Hsla, alpha: f32) -> Hsla {
    let wash = wash.to_rgb();
    let base = base.to_rgb();
    let a = alpha.clamp(0.0, 1.0);
    let mix = |top: f32, bottom: f32| top * a + bottom * (1.0 - a);
    gpui::Rgba {
        r: mix(wash.r, base.r),
        g: mix(wash.g, base.g),
        b: mix(wash.b, base.b),
        a: 1.0,
    }
    .into()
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
// Pass-2 interaction state
// ---------------------------------------------------------------------------------------------

/// A block selection: the whole highlighted run plus the two ends the arrow keys extend from.
/// Blocks are addressed by id because indices move under an edit; the id set is recomputed from the
/// range whenever the range changes.
#[derive(Clone, Debug)]
struct BlockSelection {
    anchor: String,
    focus: String,
    ids: HashSet<String>,
}

impl BlockSelection {
    /// The selected blocks' indices, in document order.
    fn indices(&self, document: &EditorDocument) -> Vec<usize> {
        document
            .blocks()
            .iter()
            .enumerate()
            .filter(|(_, block)| self.ids.contains(&block.id))
            .map(|(index, _)| index)
            .collect()
    }

    /// The selected blocks the toolbar's actions target: every selected id, document order.
    fn target_ids(&self, document: &EditorDocument) -> Vec<String> {
        document
            .blocks()
            .iter()
            .filter(|block| self.ids.contains(&block.id))
            .map(|block| block.id.clone())
            .collect()
    }
}

/// The open slash menu (`SlashMenu.tsx`).
#[derive(Clone, Debug)]
struct SlashState {
    /// The block the trigger was typed in.
    block_id: String,
    /// Byte offset of the `/` in that block's text (or of the caret, for a plus-button menu).
    anchor: usize,
    /// 1 when the menu was opened by typing `/`, 0 when opened from the gutter plus button.
    slash_len: usize,
    query: String,
    active: usize,
}

impl SlashState {
    /// The block's current index, or `None` when the block has gone (undo, a merge).
    fn block_index(&self, document: &EditorDocument) -> Option<usize> {
        document.block_index(&self.block_id)
    }

}

/// The open block-actions menu (`BlockMenu.tsx`).
#[derive(Clone, Debug)]
struct BlockMenuState {
    /// The blocks every action in the menu applies to (a single block, or the block selection when
    /// the menu was opened from one of its handles/rows).
    target_ids: Vec<String>,
    page: BlockMenuPage,
    /// The control the menu hangs from, in document coordinates.
    anchor: MenuAnchor,
    /// The highlighted row (or swatch index on the colour page) for arrow-key navigation.
    active: usize,
}

/// A press on the gutter handle: a click without travel opens the block menu, travel starts a drag.
#[derive(Clone, Debug)]
struct HandlePress {
    block_id: String,
    /// The block-subtree roots that would move (the selection's roots when the pressed block is
    /// part of the block selection, otherwise just the block).
    roots: Vec<String>,
    start: Point<Pixels>,
    dragging: bool,
}

/// A block drag in flight.
#[derive(Clone, Debug)]
struct DragState {
    roots: Vec<String>,
    target: Option<menus::DropTarget>,
    /// The pointer's window position (needed when it leaves the editor surface).
    pointer: Point<Pixels>,
}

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
    /// The scroller that owns the viewport (menus are placed against it, and the drop gesture
    /// auto-scrolls it).
    scroll_handle: ScrollHandle,
    /// The width the document was last laid out at (menu placement needs the visible rectangle).
    viewport_width: Pixels,
    /// The block whose gutter furniture is showing (the pointer is in its left margin).
    hover_handle: Option<String>,
    /// A press on the gutter handle, before it becomes a drag or a click.
    handle_press: Option<HandlePress>,
    /// The drag in flight.
    drag: Option<DragState>,
    /// The block selection, when the editor is in block-selection mode (Escape / gutter click / ⌘A).
    block_selection: Option<BlockSelection>,
    /// The slash menu, when open.
    slash: Option<SlashState>,
    /// The block-actions menu, when open.
    block_menu: Option<BlockMenuState>,
    /// The selection toolbar's anchor from the last render, so its own menus can hang from it.
    toolbar_anchor: Option<MenuAnchor>,
    /// The open menu card's rectangle in the editor root's own coordinates (outside-click close).
    menu_rect_local: Option<(f32, f32, f32, f32)>,
    /// The debug harness's one-shot state request (`GN_BLOCK_DEBUG`), consumed after the first
    /// layout pass so a screenshot can show menus/gutters that need a pointer or a keystroke.
    #[cfg(debug_assertions)]
    debug_applied: bool,
    /// The workspace data: attachment store, note list for wiki links, host callbacks.
    host: BlockEditorHost,
    /// The app-wide keystroke interceptor that claims Escape/⌘D while this editor is focused.
    _keystroke_claims: Option<gpui::Subscription>,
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
        // Escape and ⌘D are unmatched-context app bindings, so they dispatch from the window root
        // before any element action listener could claim them (an element `on_action` runs in the
        // bubble phase, after the app's own listener). A keystroke interceptor is the one hook that
        // runs first; it yields to other surfaces by comparing the focus handle.
        let focus_handle = cx.focus_handle();
        let weak = cx.entity().downgrade();
        let keystroke_claims = cx.intercept_keystrokes(move |event, window, cx| {
            let keystroke = &event.keystroke;
            let escape = keystroke.key == "escape";
            let duplicate = (keystroke.modifiers.platform || keystroke.modifiers.control)
                && keystroke.key.eq_ignore_ascii_case("d");
            if !escape && !duplicate {
                return;
            }
            let editor_focused = weak
                .update(cx, |editor, _| editor.focus_handle.is_focused(window))
                .unwrap_or(false);
            if !editor_focused {
                return;
            }
            let handled = weak
                .update(cx, |editor, cx| {
                    editor.claim_app_chord(escape, duplicate, cx)
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        Self {
            _keystroke_claims: Some(keystroke_claims),
            document: EditorDocument::new(blocks),
            options,
            focus_handle,
            on_change: Some(Box::new(on_change)),
            shaping: ShapingCache::default(),
            layout: None,
            last_bounds: None,
            is_selecting: false,
            scroll_handle: ScrollHandle::new(),
            viewport_width: px(752.0),
            hover_handle: None,
            handle_press: None,
            drag: None,
            block_selection: None,
            slash: None,
            block_menu: None,
            toolbar_anchor: None,
            menu_rect_local: None,
            host: BlockEditorHost::default(),
            #[cfg(debug_assertions)]
            debug_applied: false,
        }
    }

    /// Replace the document from outside (a note switch). Clears undo history.
    pub fn set_blocks(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>) {
        self.document.set_blocks(blocks);
        self.shaping.clear();
        self.layout = None;
        self.slash = None;
        self.block_menu = None;
        self.block_selection = None;
        self.handle_press = None;
        self.drag = None;
        self.hover_handle = None;
        cx.notify();
    }

    /// The current document blocks (what the app should save).
    pub fn blocks(&self) -> &[Block] {
        self.document.blocks()
    }

    /// Replace the workspace data (store, note list, wiki-link callback). A no-op when the data is
    /// unchanged — `ensure_block_editor` calls this on every render.
    pub fn set_host(&mut self, host: BlockEditorHost, cx: &mut Context<Self>) {
        if self.host.same_data(&host) {
            self.host = host;
            return;
        }
        self.host = host;
        self.shaping.clear();
        self.layout = None;
        cx.notify();
    }

    /// The workspace data this editor holds (tests / the host's diffing).
    pub fn host(&self) -> &BlockEditorHost {
        &self.host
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
        if self.slash.is_some() {
            self.sync_slash_after_edit();
        }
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
    // Block selection (Escape / gutter click / ⌘A / shift-click)
    // -------------------------------------------------------------------------------------

    /// Whether the editor is in block-selection mode (no caret, whole blocks highlighted, the
    /// floating toolbar shown).
    fn has_block_selection(&self) -> bool {
        self.block_selection.is_some()
    }

    /// The selected blocks' indices in document order.
    fn block_selection_indices(&self) -> Vec<usize> {
        self.block_selection
            .as_ref()
            .map(|selection| selection.indices(&self.document))
            .unwrap_or_default()
    }

    /// The ids a block-level action applies to: the block selection when there is one, else the
    /// caret's block.
    fn block_action_ids(&self) -> Vec<String> {
        match &self.block_selection {
            Some(selection) => selection.target_ids(&self.document),
            None => self
                .document
                .block(self.caret().block)
                .map(|block| vec![block.id.clone()])
                .unwrap_or_default(),
        }
    }

    /// Drop the caret and the text selection — a block selection and a caret cannot both be live.
    fn clear_block_selection(&mut self) {
        self.block_selection = None;
    }

    /// Select one block (clicking the gutter, Escape while editing).
    fn select_block(&mut self, index: usize) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        let id = block.id.clone();
        self.document.set_cursor(Cursor::new(index, 0), false);
        let ids: HashSet<String> = [id.clone()].into_iter().collect();
        self.block_selection = Some(BlockSelection {
            anchor: id.clone(),
            focus: id,
            ids,
        });
        self.hover_handle = None;
        self.slash = None;
        self.block_menu = None;
    }

    /// Select the whole contiguous range between two blocks (`shift`-click / shift-arrow).
    fn select_block_range(&mut self, anchor: usize, focus: usize) {
        let (Some(anchor_block), Some(focus_block)) =
            (self.document.block(anchor), self.document.block(focus))
        else {
            return;
        };
        let anchor_id = anchor_block.id.clone();
        let focus_id = focus_block.id.clone();
        let ids = menus::range_ids(self.document.blocks(), &anchor_id, &focus_id);
        if ids.is_empty() {
            return;
        }
        self.document.set_cursor(Cursor::new(focus, 0), false);
        self.block_selection = Some(BlockSelection {
            anchor: anchor_id,
            focus: focus_id,
            ids,
        });
        self.hover_handle = None;
        self.slash = None;
        self.block_menu = None;
    }

    /// Begin (or reset) a block selection on the caret's block.
    fn enter_block_selection(&mut self) {
        let index = self.caret().block;
        self.select_block(index);
    }

    /// Extend the block selection to a block: with no selection yet, start one there.
    fn extend_block_selection(&mut self, index: usize) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        let focus_id = block.id.clone();
        let Some(selection) = &self.block_selection else {
            self.select_block(index);
            return;
        };
        let ids = menus::range_ids(self.document.blocks(), &selection.anchor, &focus_id);
        if ids.is_empty() {
            return;
        }
        self.document.set_cursor(Cursor::new(index, 0), false);
        if let Some(selection) = &mut self.block_selection {
            selection.focus = focus_id;
            selection.ids = ids;
        }
    }

    /// ⌘-click / ⌘-gutter-click: add or remove one block from the selection.
    fn toggle_block_selection(&mut self, index: usize) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        let id = block.id.clone();
        let Some(selection) = &mut self.block_selection else {
            self.select_block(index);
            return;
        };
        if selection.ids.remove(&id) {
            if selection.ids.is_empty() {
                self.block_selection = None;
                return;
            }
            if selection.anchor == id {
                selection.anchor = selection.focus.clone();
            }
            if selection.focus == id {
                selection.focus = selection.anchor.clone();
            }
        } else {
            selection.ids.insert(id);
            selection.focus = selection.focus.clone();
        }
        self.document.set_cursor(Cursor::new(index, 0), false);
    }

    /// ⌘A over a block selection: every block, from the first to the last.
    fn select_all_blocks(&mut self) {
        let Some(first) = self.document.blocks().first() else {
            return;
        };
        let Some(last) = self.document.blocks().last() else {
            return;
        };
        let anchor = first.id.clone();
        let focus = last.id.clone();
        let ids = menus::all_ids(self.document.blocks());
        self.block_selection = Some(BlockSelection {
            anchor,
            focus,
            ids,
        });
        self.document.set_cursor(Cursor::new(0, 0), false);
        self.block_menu = None;
        self.slash = None;
    }

    /// Select every block and show the toolbar (used by the debug harness for captures).
    fn select_blocks(&mut self, indices: &[usize]) {
        let Some(first) = indices.first().and_then(|index| self.document.block(*index)) else {
            return;
        };
        let Some(last) = indices.last().and_then(|index| self.document.block(*index)) else {
            return;
        };
        let anchor = first.id.clone();
        let focus = last.id.clone();
        let ids = menus::range_ids(self.document.blocks(), &anchor, &focus);
        self.document.set_cursor(Cursor::new(*indices.first().unwrap_or(&0), 0), false);
        self.block_selection = Some(BlockSelection {
            anchor,
            focus,
            ids,
        });
    }

    // -------------------------------------------------------------------------------------
    // Slash menu (Editor.tsx's slash section + applySlashItem)
    // -------------------------------------------------------------------------------------

    /// The slash menu's filtered rows; `with_image` mirrors the original's `onAttachFile` gate.
    fn slash_items(&self) -> Vec<menus::BlockMenuItem> {
        let with_image = true;
        match &self.slash {
            Some(slash) => menus::filter_menu_items(&slash.query, with_image),
            None => Vec::new(),
        }
    }

    /// Open the slash menu at the caret (`/` typed): `anchor` is the byte offset of the `/`.
    fn open_slash_at(&mut self, block: usize, anchor: usize, slash_len: usize) {
        let Some(block) = self.document.block(block) else {
            return;
        };
        let block_id = block.id.clone();
        self.slash = Some(SlashState {
            block_id,
            anchor,
            slash_len,
            query: String::new(),
            active: 0,
        });
        self.block_menu = None;
    }

    fn close_slash(&mut self) {
        self.slash = None;
    }

    /// Recompute the slash query from the live text after an edit; close the menu when the trigger
    /// or the caret went away (`onInput`'s sync rules).
    fn sync_slash_after_edit(&mut self) {
        let Some(slash) = self.slash.clone() else {
            return;
        };
        let Some(index) = slash.block_index(&self.document) else {
            self.slash = None;
            return;
        };
        let text = self.document.text_of(index);
        let caret = self.document.caret();
        if caret.block != index {
            self.slash = None;
            return;
        }
        let Some(query) = menus::slash_query(&text, slash.anchor, caret.offset, slash.slash_len)
        else {
            self.slash = None;
            return;
        };
        if query != slash.query {
            if menus::slash_closes_after_space(&query, true) {
                self.slash = None;
                return;
            }
            if let Some(slash) = &mut self.slash {
                slash.query = query;
                slash.active = 0;
            }
        }
    }

    /// Apply the highlighted slash row (`applySlashItem`), then close the menu.
    fn apply_slash_item(&mut self, item: menus::BlockMenuItem, cx: &mut Context<Self>) {
        let Some(state) = self.slash.take() else {
            return;
        };
        let Some(block) = state.block_index(&self.document) else {
            cx.notify();
            return;
        };
        let text_len = self.document.text_of(block).len();
        let start = (state.anchor).min(text_len);
        let end = (state.anchor + state.slash_len + state.query.len()).min(text_len);
        if block >= self.document.block_count() {
            cx.notify();
            return;
        }
        self.document
            .apply_slash_item(block, start..end, item.block_type);
        self.after_edit(cx);
    }

    /// Apply the active slash row with Enter/Tab/click.
    fn apply_active_slash_item(&mut self, cx: &mut Context<Self>) {
        let items = self.slash_items();
        let Some(slash) = &self.slash else {
            return;
        };
        let index = slash.active.min(items.len().saturating_sub(1));
        if let Some(item) = items.get(index) {
            self.apply_slash_item(*item, cx);
        } else {
            self.slash = None;
            cx.notify();
        }
    }

    /// The slash state to place the menu from, if any: (caret cursor, filtered rows).
    fn slash_menu_anchor(&self) -> Option<(Cursor, Vec<menus::BlockMenuItem>)> {
        let slash = self.slash.as_ref()?;
        let index = slash.block_index(&self.document)?;
        let text_len = self.document.text_of_cached(index).len();
        let offset = (slash.anchor + slash.slash_len + slash.query.len()).min(text_len);
        Some((Cursor::new(index, offset), self.slash_items()))
    }

    // -------------------------------------------------------------------------------------
    // Block menu (BlockMenu.tsx)
    // -------------------------------------------------------------------------------------

    /// Open the block-actions menu for a block (routed from a handle/plus click or right-click).
    fn open_block_menu(
        &mut self,
        block_id: &str,
        page: BlockMenuPage,
        anchor: MenuAnchor,
    ) {
        let target_ids = match &self.block_selection {
            Some(selection) if selection.ids.contains(block_id) => {
                selection.target_ids(&self.document)
            }
            _ => vec![block_id.to_string()],
        };
        if target_ids.is_empty() {
            return;
        }
        self.block_menu = Some(BlockMenuState {
            target_ids,
            page,
            anchor,
            active: 0,
        });
        self.slash = None;
    }

    fn close_block_menu(&mut self) {
        self.block_menu = None;
    }

    /// The ids a block-menu action applies to.
    fn block_menu_ids(&self) -> Vec<String> {
        self.block_menu
            .as_ref()
            .map(|menu| menu.target_ids.clone())
            .unwrap_or_default()
    }

    /// "Add block below": an empty line after the block's subtree, with the slash menu opened on it.
    fn add_block_below(&mut self, block_id: &str, cx: &mut Context<Self>) {
        let Some(index) = self.document.block_index(block_id) else {
            return;
        };
        let existing_empty = self
            .document
            .block(index)
            .is_some_and(|block| block.block_type == BlockType::Text && block.html.is_empty());
        if existing_empty {
            self.document.set_cursor(Cursor::new(index, 0), false);
            self.open_slash_at(index, 0, 0);
            self.after_edit(cx);
            return;
        }
        if let Some(inserted) = self.document.insert_block_after(index) {
            self.open_slash_at(inserted, 0, 0);
            self.after_edit(cx);
        }
    }

    /// Delete the block-menu targets (their subtrees go with them).
    fn delete_block_targets(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let removed: HashSet<String> = ids.iter().cloned().collect();
        let removed = self.document.delete_blocks(&removed);
        if removed.is_empty() {
            cx.notify();
            return;
        }
        self.block_selection = None;
        self.block_menu = None;
        self.after_edit(cx);
    }

    /// Duplicate the targets; with `select_copies` the copies become the block selection.
    fn duplicate_block_targets(
        &mut self,
        ids: &[String],
        select_copies: bool,
        cx: &mut Context<Self>,
    ) {
        let copies = self.document.duplicate_blocks(ids, select_copies);
        if copies.is_empty() {
            cx.notify();
            return;
        }
        if select_copies {
            if let (Some(first), Some(last)) = (copies.first(), copies.last()) {
                let ids = menus::range_ids(self.document.blocks(), first, last);
                self.block_selection = Some(BlockSelection {
                    anchor: first.clone(),
                    focus: last.clone(),
                    ids,
                });
            }
        }
        self.block_menu = None;
        self.after_edit(cx);
    }

    /// Turn the targets into a block kind.
    fn turn_block_targets_into(
        &mut self,
        ids: &[String],
        block_type: BlockType,
        cx: &mut Context<Self>,
    ) {
        self.block_menu = None;
        if self.document.set_block_type_at(ids, block_type) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Apply a colour to the targets.
    fn color_block_targets(
        &mut self,
        ids: &[String],
        color: BlockColor,
        cx: &mut Context<Self>,
    ) {
        self.block_menu = None;
        if self.document.set_block_colors(ids, color) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Move the targets one sibling position in `direction`.
    fn move_block_targets(&mut self, ids: &[String], direction: i32, cx: &mut Context<Self>) {
        self.block_menu = None;
        let roots = {
            let set: HashSet<String> = ids.iter().cloned().collect();
            menus::selection_roots(self.document.blocks(), &set)
        };
        if self.document.move_block_roots(&roots, direction) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    // -------------------------------------------------------------------------------------
    // Hover gutter + drag & drop
    // -------------------------------------------------------------------------------------

    /// The block whose gutter furniture should be painted: the hovered one, the selected one, the
    /// one whose menu is open, or none.
    fn handle_block(&self) -> Option<usize> {
        if let Some(pressed) = &self.handle_press {
            return self.document.block_index(&pressed.block_id);
        }
        if let Some(hovered) = &self.hover_handle {
            return self.document.block_index(hovered);
        }
        if let Some(menu) = &self.block_menu {
            return menu
                .target_ids
                .first()
                .and_then(|id| self.document.block_index(id));
        }
        self.block_selection
            .as_ref()
            .and_then(|selection| self.document.block_index(&selection.anchor))
    }

    /// Update the hovered gutter block from a pointer position.
    fn update_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(local) = self.local_point(position) else {
            if self.hover_handle.take().is_some() {
                cx.notify();
            }
            return;
        };
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let Some(block) = layout.block_at_point(local) else {
            return;
        };
        let slot = layout.handle_slot_rect(block);
        let hovered = if slot.contains(&local) {
            Some(block.index)
        } else {
            None
        };
        let next = hovered
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if next != self.hover_handle {
            self.hover_handle = next;
            cx.notify();
        }
    }

    /// Start a possible handle drag (a press that may turn into a move).
    fn start_handle_press(
        &mut self,
        block: usize,
        position: Point<Pixels>,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.document.block(block).map(|block| block.id.clone()) else {
            return;
        };
        if event.modifiers.shift {
            let anchor = self
                .block_selection
                .as_ref()
                .map(|selection| selection.anchor.clone())
                .unwrap_or_else(|| target.clone());
            if let Some(anchor_index) = self.document.block_index(&anchor) {
                self.select_block_range(anchor_index, block);
            } else {
                self.select_block(block);
            }
            cx.notify();
            return;
        }
        if event.modifiers.platform || event.modifiers.control {
            self.toggle_block_selection(block);
            cx.notify();
            return;
        }
        // Dragging the handle of a block inside the block selection drags the whole selection.
        let roots = match &self.block_selection {
            Some(selection) if selection.ids.contains(&target) => {
                menus::selection_roots(self.document.blocks(), &selection.ids)
            }
            _ => vec![target.clone()],
        };
        if self.block_selection.is_none() {
            self.select_block(block);
        }
        self.handle_press = Some(HandlePress {
            block_id: target,
            roots,
            start: position,
            dragging: false,
        });
        self.hover_handle = self.document.block(block).map(|block| block.id.clone());
        cx.notify();
    }

    /// Update a handle press with pointer travel: past the drag slop it becomes a block drag.
    fn update_handle_press(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(press) = &self.handle_press else {
            return;
        };
        if press.dragging {
            return;
        }
        let dx = f32::from(position.x - press.start.x);
        let dy = f32::from(position.y - press.start.y);
        if dx.hypot(dy) < gn_core::block_model::DRAG_SLOP {
            return;
        }
        let roots = press.roots.clone();
        let block_id = press.block_id.clone();
        if let Some(press) = &mut self.handle_press {
            press.dragging = true;
        }
        self.drag = Some(DragState {
            roots,
            target: None,
            pointer: position,
        });
        self.hover_handle = None;
        self.update_drop_target(position);
        if let Some(index) = self.document.block_index(&block_id) {
            if self.block_selection.is_none() {
                self.select_block(index);
            }
        }
        cx.notify();
    }

    /// The document-coordinate position of a window position.
    fn document_point(&self, position: Point<Pixels>) -> Option<Point<Pixels>> {
        self.local_point(position)
    }

    /// Recompute the drop target from the pointer position.
    fn update_drop_target(&mut self, position: Point<Pixels>) {
        self.drag.as_mut().map(|drag| drag.pointer = position);
        let target = self
            .document_point(position)
            .and_then(|local| self.layout.as_ref().map(|layout| layout.drop_target(local)))
            .flatten();
        if let Some(drag) = &mut self.drag {
            drag.target = target;
        }
    }

    /// Finish a handle press: a click opens the block menu at the handle, a drag moves the blocks.
    fn finish_handle_press(&mut self, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            self.commit_drag(cx);
            return;
        }
        let Some(press) = self.handle_press.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&press.block_id) else {
            cx.notify();
            return;
        };
        let Some(layout) = self.layout.clone() else {
            cx.notify();
            return;
        };
        let Some(block) = layout.block(index) else {
            cx.notify();
            return;
        };
        let rect = layout.handle_rect(block);
        let anchor = MenuAnchor {
            x: f32::from(rect.left()),
            top: f32::from(rect.top()),
            bottom: f32::from(rect.bottom()),
        };
        // A handle click selects the block (the original's onHandleClick), then opens its menu.
        self.select_block(index);
        self.open_block_menu(&press.block_id, BlockMenuPage::Main, anchor);
        cx.notify();
    }

    /// Commit the drag at its current target.
    fn commit_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.handle_press = None;
        let Some(target) = drag.target else {
            cx.notify();
            return;
        };
        let Some(target_block) = self.document.block(target.index) else {
            cx.notify();
            return;
        };
        let target_id = target_block.id.clone();
        if self.document.move_block_ids(&drag.roots, &target_id, target.edge) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Abandon the drag (Escape).
    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.handle_press = None;
        self.is_selecting = false;
        cx.notify();
    }

    /// If a typed character starts a slash-menu trigger, the block + byte offset it started at.
    /// The original opens the menu when `/` is typed at the start of a block or after whitespace,
    /// never in a code block.
    fn slash_trigger_for(&mut self, chars: &str) -> Option<(usize, usize)> {
        if chars != "/" || self.slash.is_some() || self.block_selection.is_some() {
            return None;
        }
        let caret = self.caret();
        let block = self.document.block(caret.block)?;
        if block.block_type == BlockType::Code {
            return None;
        }
        let text = self.document.text_of(caret.block);
        let before = &text[..caret.offset.min(text.len())];
        menus::slash_should_open(before).then_some((caret.block, caret.offset))
    }

    /// Close every floating menu.
    fn close_menus(&mut self) {
        self.slash = None;
        self.block_menu = None;
        self.toolbar_anchor = None;
        self.menu_rect_local = None;
    }

    /// Keys the open slash menu consumes: arrows move the highlight, Enter/Tab apply.
    fn on_slash_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "up" | "down" => {
                let count = self.slash_items().len();
                if let Some(slash) = &mut self.slash {
                    if count > 0 {
                        slash.active = if key == "up" {
                            (slash.active + count - 1) % count
                        } else {
                            (slash.active + 1) % count
                        };
                    }
                }
                cx.notify();
                true
            }
            "enter" | "tab" => {
                self.apply_active_slash_item(cx);
                true
            }
            "escape" => {
                self.close_slash();
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Keys the open block menu consumes: arrows walk the rows (or the colour grid) and Enter
    /// activates the highlighted one.
    fn on_block_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.block_menu.clone() else {
            return false;
        };
        let direction = match key {
            "up" => -1,
            "down" => 1,
            _ => 0,
        };
        if direction != 0 {
            let (current_type, current_color) = self.block_menu_context();
            let next = match menu.page {
                BlockMenuPage::Main | BlockMenuPage::Turn => {
                    let rows = menus::block_menu_rows(menu.page, current_type, current_color);
                    menus::next_block_menu_row(&rows, menu.active, direction)
                }
                BlockMenuPage::Color => menus::next_color_option(menu.active, direction),
            };
            if let Some(menu) = &mut self.block_menu {
                menu.active = next;
            }
            cx.notify();
            return true;
        }
        if key == "enter" || key == "tab" {
            match menu.page {
                BlockMenuPage::Color => {
                    let color = menus::COLOR_OPTIONS
                        .get(menu.active.min(menus::COLOR_OPTIONS.len() - 1))
                        .map(|option| option.color);
                    if let Some(color) = color {
                        let ids = self.block_menu_ids();
                        self.color_block_targets(&ids, color, cx);
                    }
                }
                BlockMenuPage::Main | BlockMenuPage::Turn => {
                    let (current_type, current_color) = self.block_menu_context();
                    let rows = menus::block_menu_rows(menu.page, current_type, current_color);
                    if let Some(menus::BlockMenuRow::Item { action, .. }) = rows.get(menu.active) {
                        let action = *action;
                        self.run_block_menu_action(action, cx);
                    }
                }
            }
            return true;
        }
        false
    }

    /// The chord set a block selection claims (the original's document-level listener). Returns
    /// whether the chord was handled.
    fn on_block_selection_chord(
        &mut self,
        key: &str,
        lower: &str,
        alt: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let ids = self.block_action_ids();
        // Block-type chords work on the selection, like the original's `blockTypeChord`.
        if shift && !alt {
            let block_type = match key {
                "1" => Some(BlockType::Heading1),
                "2" => Some(BlockType::Heading2),
                "3" => Some(BlockType::Heading3),
                "4" => Some(BlockType::Heading4),
                "5" => Some(BlockType::Heading5),
                "6" => Some(BlockType::Heading6),
                "7" | "&" => Some(BlockType::Todo),
                "8" | "*" => Some(BlockType::Bulleted),
                "9" | "(" => Some(BlockType::Numbered),
                "0" | ")" => Some(BlockType::Text),
                _ => None,
            };
            if let Some(block_type) = block_type {
                self.turn_block_targets_into(&ids, block_type, cx);
                return true;
            }
        }
        match lower {
            "a" if !shift => {
                self.select_all_blocks();
                cx.notify();
                true
            }
            "d" => {
                self.duplicate_block_targets(&ids, true, cx);
                true
            }
            "backspace" => {
                self.delete_block_targets(&ids, cx);
                true
            }
            "c" => {
                self.copy_block_selection(false, cx);
                true
            }
            "x" => {
                self.copy_block_selection(true, cx);
                true
            }
            "z" => {
                if shift {
                    self.document.redo();
                } else {
                    self.document.undo();
                }
                self.block_selection = None;
                self.after_edit(cx);
                true
            }
            "up" | "down" => {
                let direction = if lower == "up" { -1 } else { 1 };
                let roots = menus::selection_roots(self.document.blocks(), &ids.iter().cloned().collect());
                if self.document.move_block_roots(&roots, direction) {
                    self.after_edit(cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Put the selected blocks on the clipboard as Markdown (whole-block syntax preserved);
    /// `cut` also removes them.
    fn copy_block_selection(&mut self, cut: bool, cx: &mut Context<Self>) {
        let indices = self.block_selection_indices();
        if indices.is_empty() {
            return;
        }
        let selected: Vec<Block> = indices
            .iter()
            .filter_map(|index| self.document.block(*index).cloned())
            .collect();
        let markdown = gn_core::markdown::blocks_to_markdown(&selected);
        cx.write_to_clipboard(ClipboardItem::new_string(markdown));
        if cut {
            let ids: Vec<String> = selected.iter().map(|block| block.id.clone()).collect();
            self.delete_block_targets(&ids, cx);
        }
    }

    /// Keys a block selection claims: arrows walk/extend it, Enter returns to editing, Backspace
    /// deletes, Tab indents.
    fn on_block_selection_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        match key {
            "up" | "down" => {
                let direction = if key == "up" { -1 } else { 1 };
                let Some(selection) = self.block_selection.clone() else {
                    return true;
                };
                let Some(focus) = self.document.block_index(&selection.focus) else {
                    self.block_selection = None;
                    cx.notify();
                    return true;
                };
                let Some(next) = menus::next_visible_index(self.document.blocks(), focus, direction)
                else {
                    return true;
                };
                if shift {
                    self.extend_block_selection(next);
                } else {
                    self.select_block(next);
                }
                cx.notify();
                true
            }
            "enter" => {
                self.edit_selected_block(cx);
                true
            }
            "backspace" | "delete" => {
                let ids = self.block_action_ids();
                self.delete_block_targets(&ids, cx);
                true
            }
            "tab" | "backtab" => {
                let ids = self.block_action_ids();
                let direction = if key == "backtab" { -1 } else { 1 };
                if self.document.change_block_depths(&ids, direction) {
                    self.after_edit(cx);
                }
                true
            }
            // While blocks are selected the keyboard is not a text editor: typing nothing is the
            // honest answer (Enter/Escape/arrows above are the whole alphabet).
            "" => true,
            _ => !key.is_empty() && key.len() == 1 && !key.chars().all(char::is_control),
        }
    }

    /// Enter on a block selection: go back to editing, caret at the end of the focus block.
    fn edit_selected_block(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.block_selection.clone() else {
            return;
        };
        let focus = self
            .document
            .block_index(&selection.focus)
            .or_else(|| self.document.block_index(&selection.anchor));
        let Some(focus) = focus else {
            self.block_selection = None;
            cx.notify();
            return;
        };
        let target = if self
            .document
            .block(focus)
            .map(Block::is_editable)
            .unwrap_or(false)
        {
            focus
        } else {
            self.document
                .previous_editable_block(focus)
                .or_else(|| self.document.next_editable_block(focus))
                .unwrap_or(focus)
        };
        let len = self.document.text_of(target).len();
        self.block_selection = None;
        self.document.set_cursor(Cursor::new(target, len), false);
        cx.notify();
    }

    // -------------------------------------------------------------------------------------
    // Debug harness hook (debug builds only)
    // -------------------------------------------------------------------------------------

    /// Apply a one-shot UI state from `GN_BLOCK_DEBUG` after the first layout pass, so screenshots
    /// can show surfaces that otherwise need a pointer or a keystroke. Accepted values:
    /// `slash[:query]`, `blockmenu[:turn|:color]`, `toolbar[:start-end]`, `hover[:index]`,
    /// `drag[:root-target-edge]`. The normal UI paths remain the only way a user reaches these.
    #[cfg(debug_assertions)]
    fn apply_debug_request(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        use std::sync::OnceLock;
        static REQUEST: OnceLock<Option<String>> = OnceLock::new();
        if self.debug_applied {
            return;
        }
        let Some(request) = REQUEST
            .get_or_init(|| std::env::var("GN_BLOCK_DEBUG").ok())
            .clone()
        else {
            self.debug_applied = true;
            return;
        };
        let Some(layout) = self.layout.clone() else {
            // Wait for the first measured layout: menu anchors and selection bounds need it.
            return;
        };
        if self.document.block_count() == 0 {
            self.debug_applied = true;
            return;
        }
        self.debug_applied = true;
        let mut parts = request.splitn(2, ':');
        let command = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let argument = parts.next().unwrap_or("").trim().to_string();
        let last = self.document.block_count().saturating_sub(1);
        let clamp_index = |index: usize| index.min(last);
        let parse_range = |text: &str| -> Vec<usize> {
            if text.is_empty() {
                return vec![2.min(last), 3.min(last), 4.min(last)];
            }
            if let Some((start, end)) = text.split_once('-') {
                let start = start.parse::<usize>().unwrap_or(0).min(last);
                let end = end.parse::<usize>().unwrap_or(start).min(last);
                return (start..=end.max(start)).collect();
            }
            vec![clamp_index(text.parse::<usize>().unwrap_or(0))]
        };
        match command.as_str() {
            "slash" => {
                let index = 0;
                self.document.set_cursor(Cursor::new(index, 0), false);
                self.open_slash_at(index, 0, 0);
                if let Some(slash) = &mut self.slash {
                    slash.query = argument;
                }
            }
            "blockmenu" => {
                let index = clamp_index(argument.parse::<usize>().unwrap_or(2));
                let page = match argument {
                    _ if argument.contains("turn") => BlockMenuPage::Turn,
                    _ if argument.contains("color") => BlockMenuPage::Color,
                    _ => BlockMenuPage::Main,
                };
                let Some(block) = layout.block(index) else {
                    return;
                };
                let Some(id) = self.document.block(index).map(|block| block.id.clone()) else {
                    return;
                };
                let rect = layout.handle_rect(block);
                self.select_block(index);
                let anchor = MenuAnchor {
                    x: f32::from(rect.left()),
                    top: f32::from(rect.top()),
                    bottom: f32::from(rect.bottom()),
                };
                self.open_block_menu(&id, page, anchor);
            }
            "toolbar" | "select" => {
                let indices = parse_range(&argument);
                self.select_blocks(&indices);
            }
            "hover" => {
                let index = clamp_index(argument.parse::<usize>().unwrap_or(2));
                self.hover_handle = self.document.block(index).map(|block| block.id.clone());
            }
            "drag" => {
                let root = clamp_index(argument.parse::<usize>().unwrap_or(2));
                let target = clamp_index(root + 2);
                let Some(root_id) = self.document.block(root).map(|block| block.id.clone())
                else {
                    return;
                };
                self.select_block(root);
                let Some(root_block) = layout.block(root) else {
                    return;
                };
                let pointer = point(
                    root_block.left(&layout) + px(40.0),
                    root_block.top + root_block.height * 0.5,
                );
                self.drag = Some(DragState {
                    roots: vec![root_id],
                    target: Some(menus::DropTarget {
                        index: target,
                        edge: DropEdge::Before,
                    }),
                    pointer,
                });
            }
            _ => {}
        }
        cx.notify();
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
        self.viewport_width = width;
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
            // A block selection keeps the keyboard: the chords act on whole blocks (the original's
            // document-level listener), not on a caret there is none of.
            if self.block_selection.is_some()
                && self.on_block_selection_chord(&key, &lower, alt, shift, cx)
            {
                cx.stop_propagation();
                return;
            }
            let handled = self.handle_command_chord(&key, &lower, alt, shift, window, cx);
            if handled {
                cx.stop_propagation();
            }
            return;
        }

        // An open block menu walks its rows with the arrows and activates with Enter.
        if self.block_menu.is_some() && self.on_block_menu_key(&key, cx) {
            cx.stop_propagation();
            return;
        }
        // The slash menu owns the arrows and Enter/Tab while it is up; ordinary text still types
        // through it (and re-filters the list in `after_edit`).
        if self.slash.is_some() && self.on_slash_menu_key(&key, cx) {
            cx.stop_propagation();
            return;
        }
        if self.block_selection.is_some() && self.on_block_selection_key(&key, shift, cx) {
            cx.stop_propagation();
            return;
        }
        if self.slash.is_some() && matches!(key.as_str(), "left" | "right" | "home" | "end") {
            // Moving the caret away from the trigger ends the menu, as it does in the original.
            self.close_slash();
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
                if self.slash.is_none() && self.document.markdown_prefix_on_space() {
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
                        let trigger = self.slash_trigger_for(chars);
                        self.document.insert_text(chars);
                        if let Some((block, anchor)) = trigger {
                            self.open_slash_at(block, anchor, chars.len());
                        }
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

        // ---- the gutter furniture (drag handle + plus) ----
        if let Some(block) = layout.block_at_point(local) {
            let handle = layout.handle_rect(block);
            let plus = layout.plus_rect(block);
            if handle.contains(&local) && self.handle_is_visible(block.index) {
                self.start_handle_press(block.index, event.position, event, cx);
                return;
            }
            if plus.contains(&local) && self.handle_is_visible(block.index) {
                let Some(block_id) = self.document.block(block.index).map(|b| b.id.clone())
                else {
                    return;
                };
                let anchor = MenuAnchor {
                    x: f32::from(plus.left()),
                    top: f32::from(plus.top()),
                    bottom: f32::from(plus.bottom()),
                };
                self.select_block(block.index);
                self.open_block_menu(&block_id, BlockMenuPage::Turn, anchor);
                cx.notify();
                return;
            }
        }

        // ---- the interactive chrome inside a block ----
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

        // ---- the left gutter: select the block the way Escape/Notion's handle does ----
        if let Some(block) = layout.block_at_point(local) {
            let left = block.left(&layout);
            let slot_left = left - layout.gutter - px(styles::HANDLE_SLOT_EXTRA);
            if local.x < left && local.x >= slot_left {
                if event.modifiers.shift {
                    let anchor = self
                        .block_selection
                        .as_ref()
                        .map(|selection| selection.anchor.clone())
                        .or_else(|| {
                            self.document
                                .block(block.index)
                                .map(|block| block.id.clone())
                        });
                    if let Some(anchor) = anchor {
                        if let Some(anchor_index) = self.document.block_index(&anchor) {
                            self.select_block_range(anchor_index, block.index);
                        } else {
                            self.select_block(block.index);
                        }
                    }
                } else if event.modifiers.platform || event.modifiers.control {
                    if self.block_selection.is_none() {
                        self.select_block(block.index);
                    }
                    self.toggle_block_selection(block.index);
                } else {
                    self.select_block(block.index);
                }
                cx.notify();
                return;
            }
        }

        // A click in the text returns to caret mode.
        self.block_selection = None;
        self.close_menus();

        let mut cursor = layout.point_to_cursor(local);
        // Divider / image / table blocks have no caret of their own: treat a click on one as a
        // click on the nearest editable text, so the keyboard never ends up focused on a block that
        // swallows every keystroke.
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

    /// Right-click on a block: select it if it is not already part of the selection, and open the
    /// block actions menu at the pointer (`BlockMenu.tsx` reachable without the handle).
    fn on_right_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        let Some(local) = self.local_point(event.position) else {
            return;
        };
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let Some(block) = layout.block_at_point(local) else {
            return;
        };
        let Some(block_id) = self.document.block(block.index).map(|block| block.id.clone()) else {
            return;
        };
        let already_selected = self
            .block_selection
            .as_ref()
            .is_some_and(|selection| selection.ids.contains(&block_id));
        if !already_selected {
            self.select_block(block.index);
        }
        let anchor = MenuAnchor {
            x: f32::from(local.x),
            top: f32::from(local.y),
            bottom: f32::from(local.y),
        };
        self.open_block_menu(&block_id, BlockMenuPage::Main, anchor);
        cx.notify();
        cx.stop_propagation();
    }

    /// Whether a block's gutter furniture is showing (hovered, dragged, selected or menu-open).
    fn handle_is_visible(&self, index: usize) -> bool {
        let Some(block) = self.document.block(index) else {
            return false;
        };
        let id = &block.id;
        self.hover_handle.as_ref() == Some(id)
            || self.handle_press.as_ref().is_some_and(|press| &press.block_id == id)
            || self
                .block_menu
                .as_ref()
                .is_some_and(|menu| menu.target_ids.iter().any(|target| target == id))
            || self
                .block_selection
                .as_ref()
                .is_some_and(|selection| selection.ids.contains(id))
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_press.is_some() || self.drag.is_some() {
            self.handle_pointer_move(event.position, cx);
            return;
        }
        if self.is_selecting {
            if let Some(cursor) = self.cursor_at(event.position) {
                if self.document.selection().focus != cursor {
                    self.document.set_cursor(cursor, true);
                    cx.notify();
                }
            }
            return;
        }
        self.update_hover(event.position, cx);
    }

    /// One pointer position update for a handle press / block drag (fed by the element hovers and,
    /// when the pointer is outside the editor, by the window-level listener registered in paint).
    fn handle_pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.handle_press.as_ref().is_some_and(|press| !press.dragging) {
            self.update_handle_press(position, cx);
            if self.drag.is_none() {
                return;
            }
        }
        if self.drag.is_some() {
            self.update_drop_target(position);
            self.autoscroll_for_drag(position);
            cx.notify();
        }
    }

    /// Scroll the document while a drag sits near the viewport's top/bottom edge (`autoScroll.ts`).
    fn autoscroll_for_drag(&mut self, position: Point<Pixels>) {
        let bounds = self.scroll_handle.bounds();
        if f32::from(bounds.size.height) <= 1.0 {
            return;
        }
        let top = f32::from(bounds.top());
        let bottom = f32::from(bounds.bottom());
        let step = menus::autoscroll_step(f32::from(position.y), top, bottom);
        if step == 0.0 {
            return;
        }
        let offset = self.scroll_handle.offset();
        let max = self.scroll_handle.max_offset();
        let next = (offset.y + px(step)).clamp(-max.height, px(0.0));
        if next != offset.y {
            self.scroll_handle.set_offset(point(offset.x, next));
        }
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = false;
        if self.handle_press.is_some() || self.drag.is_some() {
            self.finish_handle_press(cx);
        }
    }

    /// Window-level pointer routing: a drag survives leaving the editor surface, and a press outside
    /// an open menu dismisses it (the original listens on `document` for both).
    fn on_window_pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.handle_press.is_some() || self.drag.is_some() {
            self.handle_pointer_move(position, cx);
        }
    }

    fn on_window_pointer_up(&mut self, cx: &mut Context<Self>) {
        if self.handle_press.is_some() || self.drag.is_some() {
            self.is_selecting = false;
            self.finish_handle_press(cx);
        }
    }

    /// A window-level mouse-down: dismiss an open menu when the press is outside its card.
    fn on_window_mouse_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.slash.is_none() && self.block_menu.is_none() {
            return;
        }
        let Some(rect) = self.menu_rect_local else {
            self.close_menus();
            cx.notify();
            return;
        };
        let origin = self.scroll_handle.bounds().origin;
        let local = point(position.x - origin.x, position.y - origin.y);
        let outside = f32::from(local.x) < rect.0
            || f32::from(local.x) > rect.2
            || f32::from(local.y) < rect.1
            || f32::from(local.y) > rect.3;
        if outside {
            self.close_menus();
            cx.notify();
        }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(debug_assertions)]
        self.apply_debug_request(window, cx);

        let element = DocumentElement {
            editor: cx.entity(),
        };
        // The editor owns its scrolling surface (the pane hands it the height left under the title,
        // like the source editor): the document element's measured height becomes the scroll range,
        // and the pass-2 menus hang off the scroll handle's offset.
        let mut root = div()
            .id("block-editor")
            .key_context("BlockEditor")
            .relative()
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_click))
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
            .child(
                div()
                    .id("block-editor-scroll")
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .child(element),
            );
        if let Some(overlay) = self.build_overlay(cx) {
            root = root.child(overlay);
        }
        root
    }
}

impl BlockEditor {
    /// Claim the two app-level chords while the editor owns the keyboard. Returns whether the
    /// keystroke was consumed; `false` lets the app's own binding run.
    ///
    /// Escape walks the original's dismissal ladder: close a menu, cancel a drag, clear the block
    /// selection, then select the caret's block. Clearing the selection is deliberately NOT
    /// consumed — a second Escape should step focus out of the editor, as the original's
    /// `onEscape` does, and the shell owns that step.
    fn claim_app_chord(&mut self, escape: bool, duplicate: bool, cx: &mut Context<Self>) -> bool {
        if duplicate {
            if self.block_selection.is_none() {
                return false;
            }
            let ids = self.block_action_ids();
            self.duplicate_block_targets(&ids, true, cx);
            return true;
        }
        if !escape {
            return false;
        }
        if self.slash.is_some() || self.block_menu.is_some() {
            self.close_menus();
            cx.notify();
            return true;
        }
        if self.drag.is_some() || self.handle_press.is_some() {
            self.cancel_drag(cx);
            return true;
        }
        if self.block_selection.is_some() {
            self.clear_block_selection();
            cx.notify();
            return false;
        }
        self.enter_block_selection();
        cx.notify();
        true
    }
}

// ---------------------------------------------------------------------------------------------
// The custom document element: measure → shape, prepaint → commit bounds, paint → quads + text
// ---------------------------------------------------------------------------------------------

struct DocumentElement {
    editor: Entity<BlockEditor>,
}

impl DocumentElement {
    /// Register the window-level mouse listeners the gestures need while they are live: a drag must
    /// keep tracking when the pointer leaves the editor (and end when it is released outside it),
    /// and a press anywhere in the window dismisses an open menu. `on_mouse_event` listeners live
    /// for one frame and are re-registered here, in paint, as the API requires.
    fn register_window_pointer_listeners(window: &mut Window, editor: &Entity<BlockEditor>) {
        let moving = editor.clone();
        window.on_mouse_event(
            move |event: &MouseMoveEvent, phase: gpui::DispatchPhase, _window, cx| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                let position = event.position;
                let _ = moving.update(cx, |this, cx| this.on_window_pointer_move(position, cx));
            },
        );
        let up = editor.clone();
        window.on_mouse_event(
            move |_event: &MouseUpEvent, phase: gpui::DispatchPhase, _window, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                let _ = up.update(cx, |this, cx| this.on_window_pointer_up(cx));
            },
        );
        let down = editor.clone();
        window.on_mouse_event(
            move |event: &MouseDownEvent, phase: gpui::DispatchPhase, _window, cx| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                let position = event.position;
                let _ = down.update(cx, |this, cx| this.on_window_mouse_down(position, cx));
            },
        );
    }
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
        let (focus_handle, options, caret, selected, dragging, handle_block, hovered, needs_pointer_tracking) = {
            let editor = self.editor.read(cx);
            let focused = editor.focus_handle.is_focused(window);
            let selected = editor.block_selection_indices();
            let dragging: Vec<usize> = editor
                .drag
                .as_ref()
                .map(|drag| {
                    let expanded = gn_core::block_model::expand_block_ids(
                        editor.document.blocks(),
                        drag.roots.iter().cloned(),
                    );
                    editor
                        .document
                        .blocks()
                        .iter()
                        .enumerate()
                        .filter(|(_, block)| expanded.contains(&block.id))
                        .map(|(index, _)| index)
                        .collect()
                })
                .unwrap_or_default();
            let hovered = editor
                .hover_handle
                .as_ref()
                .and_then(|id| editor.document.block_index(id));
            let handle_block = editor.handle_block();
            let caret = (focused && editor.block_selection.is_none())
                .then_some(editor.document.caret());
            let needs_pointer_tracking = editor.slash.is_some()
                || editor.block_menu.is_some()
                || editor.drag.is_some()
                || editor.handle_press.is_some();
            (
                editor.focus_handle.clone(),
                editor.options.clone(),
                caret,
                selected,
                dragging,
                handle_block,
                hovered,
                needs_pointer_tracking,
            )
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        if needs_pointer_tracking {
            Self::register_window_pointer_listeners(window, &self.editor);
        }
        let chrome = ChromeState {
            caret,
            selected_blocks: &selected,
            handle_block,
            handle_hovered: hovered.is_some() && hovered == handle_block,
            dragging_blocks: &dragging,
            drop_target: self
                .editor
                .read(cx)
                .drag
                .as_ref()
                .and_then(|drag| drag.target),
        };
        paint_document(&layout, &options, &chrome, bounds.origin, window, cx);
    }
}
