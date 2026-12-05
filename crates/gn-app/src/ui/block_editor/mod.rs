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
//! PASS 2a added the slash menu, the hover gutter + drag/reorder, the block-actions menu and the
//! block selection toolbar.
//!
//! PASS 3 (this layer) adds the content-level interactions:
//!
//! * **images** — real `Attachments/…` pixels custom-painted through `ui::images`
//!   (`loaded_render_image` + `fit_bounds` + `Window::paint_image`), click-to-zoom through
//!   `ui::lightbox`, hover controls for expand / alt-text / replace, the slash menu's Image row
//!   opening the native file picker, pasted bitmaps and Finder-dropped files stored in
//!   `Attachments/` and inserted as image blocks;
//! * **wiki links** — `[[Target]]` renders as a chip (`decorate.rs` maps the source text to the
//!   shaped display text and back, hiding the brackets while the caret is elsewhere), broken
//!   targets are muted/underlined, a click (or ⌘-click / ⌘↵) follows the link through the host's
//!   `on_open_wiki` callback, and typing `[[` opens the ranked note picker (`wiki.rs`, rows +
//!   "Create …") which inserts the literal `[[target]]`;
//! * **the ⌘K link card** — wraps the selection in `[text](url)`, or edits/removes the link under
//!   the caret, with an "Open" row that hands external URLs to the browser (`link.rs`);
//! * **table basics** — clicking a cell paints a cell caret and routes typing there, Tab/Shift-Tab
//!   walk cells, Enter moves down (appending a row at the end), ⌘Enter / ⌘⇧Enter insert a row /
//!   column, and a hover toolbar (plus the add strips) adds/removes rows and columns and toggles
//!   the header flags (`table.rs` + `EditorDocument`'s table ops).
//!
//! PASS 4 (editor polish) closes the two remaining visible editor features from the original:
//!
//! * **code blocks** — the persistent language caption is gone; a fence now grows the original's
//!   hover/focus toolbar (`.code-toolbar`) at its top-right corner: the language label (opens the
//!   shared language picker — `languages.ts`' list/labels, filterable, tick on the current token,
//!   undo + on_change when applied) and Copy (writes the fence's raw text through
//!   `cx.write_to_clipboard` and shows the transient "Copied" toast, `.toast`). `code.rs` holds the
//!   pure list/filter/copy-text logic.
//! * **wiki-link tip** — when the caret sits inside/against a `[[link]]`, the floating `.wiki-tip`
//!   row appears under it (Open / Change note / Edit text / Unlink, the original's labels and DOM
//!   order). Open follows through the host (creating a missing note, i.e. the broken-link action);
//!   Change note opens the nested note search (ranked rows with folder crumbs, arrow/Enter/Esc/click,
//!   and the "Link to new note …" create row); Edit text edits the `[[Note|text]]` display text;
//!   Unlink replaces the whole link with the words it showed. Every mutation is one
//!   `EditorDocument` range replacement (undo + on_change), so the Markdown round-trip is unchanged
//!   (`tip.rs` holds the pure literals/rows/placement). A plain click on a chip now lands the caret
//!   against it (the original's atomic span) instead of following — following is ⌘-click / ⌘↵ or the
//!   tip's Open, as in the original.
//!
//! PASS 5 (editor polish) closes the remaining editor surfaces:
//!
//! * **image drag-resize** — a hovered image reveals the original's right-edge `.image-resize` grip
//!   (10px wide, 20% down, 60% tall, 3px past the frame, `ew-resize` cursor). Dragging it follows
//!   the pointer 1:1 once it passes the shared 4px slop, clamped to `[48px, the block's column]`,
//!   and the RELEASE commits one edit: the width in the block's `ImageData` (so the Markdown gains
//!   its YFM ` =600x` suffix) with no height (the ratio follows the width). A press that never
//!   passes the slop is a click: it writes nothing. The maths is [`image::resize_width`].
//! * **heading anchors** — an anchored heading's `{#id}` control is a clickable, hover-washed
//!   button, and the block menu gains the original's "Add anchor"/"Edit anchor" row for headings.
//!   Both open the small floating `#` + field card: Enter saves, Escape discards, a click elsewhere
//!   saves. [`anchor::anchor_suffix`] keeps `AnchorEditor.tsx`'s spelling rules — multiple ids,
//!   `{#id}` formatting, an unchanged set returns the line's own spelling, empty clears the suffix.
//! * **callout kind picker** — the callout's icon is a button; clicking it opens the `.picker-menu`
//!   card (the language picker's chrome) listing `CALLOUT_ITEMS` ([`callout`]), with a tick on the
//!   current kind and the original's smaller info/tip/warning/alert list for YFM containers.
//! * **table multi-paste** — a cell paste containing tabs/newlines fills the table from that cell
//!   ([`table::paste_matrix`] / [`table::paste_grid`]), growing rows and columns, escaped as inline
//!   HTML, as one structural undo step; a single line is typed at the cell's caret.
//! * **ordinary link tip** — a caret inside a `[text](url)` floats the original's `anchorTip` row
//!   under the link: the URL plus Open / Edit / Unlink (Open hands an external URL to the browser,
//!   Edit selects the link and opens the ⌘K card, Unlink strips the markup). ⌘/Ctrl-click opens the
//!   link, like a wiki chip.
//!
//! ## Text input (IME)
//!
//! Printable input does **not** go through `on_key_down`: the platform input context owns every
//! printable key, so macOS can run an input method on it. A typed character arrives as Cocoa's
//! `insertText:` → [`EntityInputHandler::replace_text_in_range`], composition text as
//! `setMarkedText:` → [`EntityInputHandler::replace_and_mark_text_in_range`] (rendered with the
//! 1px underline `layout::inline_runs` paints for marked ranges, like the source editor), and a
//! commit as `insertText:`/`unmarkText:`. The keyboard handler keeps only the editing keys (Enter,
//! Backspace/Delete, Tab, arrows, Home/End), the chords and the menu navigation; Markdown-as-you-type,
//! the slash trigger and the `[[` picker are driven from the insert funnel ([`type_platform_text`])
//! so they see exactly the text the platform delivered — including composed text, which never
//! triggers them (matching the original: no Markdown rewrite while composing). A focused table cell
//! routes the same platform calls into the cell and paints its own composition underline.
//!
//! ## Verification hooks
//!
//! `GN_BLOCK_DEBUG` drives one deterministic state after the first layout so screenshots can show
//! surfaces that otherwise need a pointer/keystroke (the normal UI paths remain the only way a user
//! reaches them): the pass-1/2 values (`slash[:query]`, `blockmenu[:turn|:color]`,
//! `toolbar[:start-end]`, `hover[:index]`, `drag[:root-target-edge]`) plus the pass-3 values
//! `wikimenu[:query]`, `image[:alt]`, `table[:row-column]`, `linkeditor`, and `compose[:text]` (an
//! IME composition in the caret's block: the marked range is what a CJK input method would leave
//! before committing; it cannot be produced by synthetic keystrokes). Pass 4 adds
//! `codetoolbar` (hover the first code block), `langpicker[:query]` (open its language picker),
//! `codecopy` (run Copy and keep the feedback toast up for the capture), `wikitip` (actions row for
//! the first wiki link), `wikitip:edit`, `wikitip:change[:query]` (its two fields) and
//! `wikitip:broken` (the first link whose target resolves to no note). Pass 5 adds
//! `imageresize[:width]` (the image's live resize preview at `width` px, default 70% of its own
//! width; `imageresize:<width>:commit` also releases the gesture so the ` =Wx` suffix and autosave
//! can be verified on disk), `anchormenu[:save]` (the first heading's `{#id}` editor; `:save` types
//! `intro` and commits), `calloutpicker[:kind]` (the first callout's kind picker; a kind name
//! applies it), `tablepaste[:row-column]` (a three-column TSV pasted into the first table) and
//! `linktip` (the first ordinary link's tip). Pass 7 adds `urls` (caret against the document's
//! first bare `http(s)://` URL, painted in the link ink) and `cellspell` (caret in the first
//! table's first non-empty cell; with `GN_DEBUG="spellcheck"` its underlines show inside the cell).
//! Pair it with `GN_DEBUG="theme:light,openid:<note id>"` to open the note first.
//!
//! PASS 6 adds native spell checking (Settings › Editor › "Check spelling", off by default exactly
//! like the original). The browser used to provide it for free — `EditorPane.tsx` put `spellCheck`
//! on the editor body and every block's `contentEditable` inherited it (code blocks opted out for
//! themselves, the title always did). [`crate::ui::spellcheck`] wraps `NSSpellChecker` with a
//! memoised, unicode-correct UTF-16→UTF-8 range conversion, and [`layout`] merges the misspelled
//! byte ranges into the same inline-run path as the marks/links: every prose block (Text, headings,
//! list/todo/toggle, quote, callout) paints gpui's wavy 1px underline in the editor's `--danger`
//! red, split at the word boundaries so caret geometry, wrapping and selection are untouched. Runs
//! that already carry a decoration keep it (marks, links and broken chips never stack a squiggle),
//! `[[wiki links]]` are excluded like the original's atomic chips, and the shaped-run cache key
//! includes the spell signature, so toggling the preference re-shapes the visible blocks at once.
//! Table cells are checked through the same run builder (the browser underlined them too, since
//! their `contenteditable` inherited the pane's `spellCheck`), with the same preference gate, cache
//! and shape-key fingerprint; the table path is separate only in that it shapes cells, not blocks.
//! Not ported: the Ignore/Learn context-menu actions and the source/plain-text editor's inherited
//! `spellcheck` (a separate surface).
//!
//! PASS 7 (the last editor parity details):
//!
//! * **bare URLs** — a plain `http(s)://…` URL in prose is painted in the link ink with a link's
//!   underline, and ⌘/Ctrl-click opens it (`url.rs`). The decoration is style-only: the run is cut
//!   for the paint pass and the document — so the Markdown on disk — is untouched. The scan is
//!   `urlDecorate.ts`'s exactly (explicit schemes, JS `\b`, the trailing-punctuation/bracket
//!   trimming rules, "something after `//`", opaque `<code>`/`<a>`/wiki chips, and the one-run-at-a-
//!   time walk that a tag boundary inside a URL blocks); a plain click stays an edit gesture and,
//!   unlike a real link, a bare URL has no tip row — it only opens.
//! * **table-cell spell checking** — see PASS 6: the same wavy `--danger` underlines now land inside
//!   table cells, and the cell shape key carries the same spell fingerprint the block keys do.
//!
//! Deferred still: rich-HTML multiline paste and composition *inside* table cells sharing the
//! block-level undo coalescing exactly. The code toolbar has no Tab route (the original's toolbar
//! is pointer/focus chrome too; its `:focus-within` clause only keeps a clicked-in browser button
//! visible), the hover surfaces draw without the CSS opacity fade — the port's image/table hover
//! controls have the same trade-off — and the resize drag clamps to the text column where the
//! original's `parentElement.clientWidth` can read as the image's current width.

pub mod anchor;
pub mod callout;
pub mod code;
pub mod decorate;
pub mod document;
pub mod host;
pub mod image;
pub mod layout;
pub mod link;
pub mod menus;
pub mod overlay;
pub mod render;
pub mod styles;
pub mod table;
pub mod tip;
pub mod url;
pub mod wiki;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, KeyDownEvent, Keystroke, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle,
    SharedString, Style, UTF16Selection, Window, actions, div, fill, point, prelude::*, px,
    relative, size,
};

use gn_core::block_model::{Block, BlockColor, BlockType, DropEdge};

use self::document::{Cursor, EditorDocument, Selection};
use self::table::{CellPos, TableShape};
use self::wiki::WikiSuggestItem;

use self::layout::{ChromeHit, DocLayout, ShapingCache, WikiLayout};

use crate::ui::images::ImageSize;
use crate::widgets::text_input::{InputStyle, TextInput};

pub use self::document::Mark;
pub use self::host::BlockEditorHost;
use self::menus::{BlockMenuPage, MenuAnchor};
pub use self::render::{ChromeState, paint_document};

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
    /// Settings › Editor › "Check spelling": underline misspellings while editing.
    pub check_spelling: bool,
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
            check_spelling: false,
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
            check_spelling: false,
        }
    }

    /// The `mark` highlight wash (`--accent-soft`, a 14% accent).
    pub fn accent_soft(&self) -> Hsla {
        Hsla {
            a: self.accent.a * 0.14,
            ..self.accent
        }
    }

    /// The wash behind a `[[wiki link]]` chip: the link ink at 9% over the paper, the same recipe
    /// as `mark`'s accent-soft (`color-mix` against `--bg-paper`).
    pub fn chip_wash(&self) -> Hsla {
        blend_over(self.link, self.bg_paper, 0.09)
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
// Platform text input (the insertText pipeline)
// ---------------------------------------------------------------------------------------------
//
// Printable input reaches this editor only through [`EntityInputHandler`]: macOS calls `insertText:`
// (`replace_text_in_range`) for a typed character, `setMarkedText:` (`replace_and_mark_text_in_range`)
// while an input method composes, and `unmarkText:` when a composition ends without a replacement.
// The keyboard path must not type characters of its own: the old handler inserted `key_char` and
// consumed the event, so the input context never saw the key, no composition could start, and any
// platform insert would have inserted the character twice. The functions below hold the non-gpui
// half of that pipeline, so the platform call sequence is unit-testable without a window.

/// Which owner a keystroke's character input has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyRoute {
    /// The platform text input context owns it: the character arrives through `insertText` →
    /// [`EntityInputHandler::replace_text_in_range`] (printable characters, space, dead keys, and
    /// every character an input method composes).
    PlatformText,
    /// The editor's own key handling owns it (editing keys, navigation, chords and the menu
    /// navigation those chords reach).
    Editor,
}

/// Whether [`BlockEditor::on_key_down`] must leave a keystroke to the platform text input.
///
/// Enter and Tab carry `"\n"`/`"\t"` in `key_char` but are editing keys, not text, so control
/// characters stay with the editor. Command/control/option/function combinations are classified
/// `Editor` as well: the handler uses them for chords and word movement, and the option-typing path
/// returns without consuming so those characters still reach the input context as modified text.
fn key_route(keystroke: &Keystroke) -> KeyRoute {
    let modifiers = keystroke.modifiers;
    if modifiers.platform || modifiers.control || modifiers.alt || modifiers.function {
        return KeyRoute::Editor;
    }
    match keystroke.key_char.as_deref() {
        Some(chars) if chars.chars().any(|ch| !ch.is_control()) => KeyRoute::PlatformText,
        _ => KeyRoute::Editor,
    }
}

/// What a plain, unmarked `insertText` did (including the Markdown-as-you-type and menu-trigger side
/// effects that used to run in the raw key path).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TypedText {
    /// The space completed a Markdown prefix: the block converted and the space was swallowed.
    converted: bool,
    /// A slash-menu trigger, anchored at the byte offset the typed `/` occupies.
    slash: Option<usize>,
    /// A `[[` picker trigger: the block index and the byte offset of the first `[`.
    wiki: Option<(usize, usize)>,
}

/// The document half of a plain `insertText` (a printable character or a space).
///
/// Markdown-as-you-type and the menu triggers are evaluated here rather than in the key handler so
/// they work identically for layout characters, dead keys and IME commits. Composed text never
/// reaches this function (it goes through [`ime_replace_marked`]), which is what keeps a
/// composition from rewriting Markdown before it is committed — the original guards its `input`
/// logic with `isComposing` for the same reason.
fn type_platform_text(
    document: &mut EditorDocument,
    text: &str,
    slash_open: bool,
    wiki_open: bool,
    block_selection: bool,
) -> TypedText {
    if text.is_empty() {
        return TypedText::default();
    }
    let caret = document.caret();
    // The space that completes `#` / `-` / `>` / `1.` … converts the block and is swallowed, exactly
    // as the raw-key path did before inserting the space.
    if text == " " && !slash_open && document.markdown_prefix_on_space() {
        return TypedText {
            converted: true,
            ..TypedText::default()
        };
    }
    // `/` opens the slash menu at a line start or after whitespace. Evaluated before the character
    // lands: the anchor is the byte the caret is about to occupy.
    let mut slash = None;
    if text == "/" && !slash_open && !block_selection {
        let block_type = document.block(caret.block).map(|block| block.block_type);
        if block_type.is_some_and(|block_type| block_type != BlockType::Code) {
            let plain = document.text_of(caret.block);
            let before = &plain[..caret.offset.min(plain.len())];
            if menus::slash_should_open(before) {
                slash = Some(caret.offset);
            }
        }
    }
    document.insert_text(text);
    // `[[` opens the note picker once the *second* bracket has landed (the original checks the
    // text in its `input` event); the old key path evaluated this before the insert and so never
    // fired. Only a single `[` can complete the trigger, and never inside a code block.
    let mut wiki = None;
    if text == "[" && !wiki_open && !slash_open && !block_selection {
        let after = document.caret();
        let block_type = document.block(after.block).map(|block| block.block_type);
        if block_type.is_some_and(|block_type| block_type != BlockType::Code) {
            let plain = document.text_of(after.block);
            if let Some(anchor) = wiki::trigger_anchor(&plain, after.offset, false) {
                wiki = Some((after.block, anchor));
            }
        }
    }
    TypedText {
        converted: false,
        slash,
        wiki,
    }
}

/// The explicit-replacement half of [`EntityInputHandler::replace_text_in_range`]: a replacement
/// range from the platform, or a composition being committed (a `insertText` with no range while a
/// marked range is open). Returns `false` for a plain insert — the caller runs
/// [`type_platform_text`] for it.
fn ime_replace_explicit(
    document: &mut EditorDocument,
    range_utf16: Option<std::ops::Range<usize>>,
    text: &str,
) -> bool {
    if let Some(range) = range_utf16 {
        let start = document.cursor_from_global(range.start);
        let end = document.cursor_from_global(range.end);
        document.replace_text_range(start, end, text);
        return true;
    }
    if document.marked().is_some() {
        document.unmark_selection_replace(text);
        return true;
    }
    false
}

/// The document half of [`EntityInputHandler::replace_and_mark_text_in_range`]: swap the composition
/// text in and remember it as a marked (underlined) range until the input method commits.
fn ime_replace_marked(
    document: &mut EditorDocument,
    range_utf16: Option<std::ops::Range<usize>>,
    new_text: &str,
    new_selected_range_utf16: Option<std::ops::Range<usize>>,
) {
    let (start, end) = match range_utf16 {
        Some(range) => (
            document.cursor_from_global(range.start),
            document.cursor_from_global(range.end),
        ),
        None => match document
            .marked()
            .map(|marked| (marked.block, marked.range.clone()))
        {
            Some((block, range)) => (
                Cursor::new(block, range.start),
                Cursor::new(block, range.end),
            ),
            None => {
                let selection = document.selection().normalized();
                (selection.0, selection.1)
            }
        },
    };
    let selected = new_selected_range_utf16.map(|range| {
        document::utf16_to_utf8(new_text, range.start)..document::utf16_to_utf8(new_text, range.end)
    });
    document.replace_marked(start, end, new_text, selected);
}

/// The document half of [`EntityInputHandler::unmark_text`]: the composition ended without a
/// replacement, so its text stays and stops being marked.
fn ime_unmark(document: &mut EditorDocument) {
    document.unmark();
}

/// UTF-8 byte offset → UTF-16 offset (the input-handler protocol counts UTF-16 units).
fn utf8_to_utf16(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].encode_utf16().count()
}

/// A table cell's plain text (its inline HTML flattened), shared by the cell-editing paths.
fn table_cell_plain_text(document: &EditorDocument, index: usize, pos: CellPos) -> String {
    document
        .table_data(index)
        .map(|data| crate::ui::inline::InlineDoc::parse(table::cell_html(data, pos)).text())
        .unwrap_or_default()
}

/// Replace text inside a focused table cell through the platform edit path. `mark` keeps the
/// inserted range as the cell's composition range (the marked text the cell caret underlines).
///
/// A composition start/commit forces an undo boundary (`set_cursor` drops the coalescing key), so
/// one composition is one undo step — the same edit-unit the block-level document path uses.
fn replace_table_cell_ime(
    document: &mut EditorDocument,
    state: &mut TableEditState,
    range_utf16: Option<std::ops::Range<usize>>,
    text: &str,
    mark: bool,
    selected_utf16: Option<std::ops::Range<usize>>,
) -> bool {
    let Some(index) = state.block_index(document) else {
        return false;
    };
    let cell_text = table_cell_plain_text(document, index, state.pos);
    let (start, end) = match range_utf16 {
        Some(range) => (
            document::utf16_to_utf8(&cell_text, range.start),
            document::utf16_to_utf8(&cell_text, range.end),
        ),
        None => match &state.marked {
            Some(marked) => (
                marked.start.min(cell_text.len()),
                marked.end.min(cell_text.len()),
            ),
            None => (
                state.cursor.min(cell_text.len()),
                state.cursor.min(cell_text.len()),
            ),
        },
    };
    let end = end.max(start);
    let composition_start = mark && state.marked.is_none();
    let composition_end = !mark && state.marked.is_some();
    if composition_start {
        document.set_cursor(Cursor::new(index, 0), false);
    }
    let Some(cell_html) = document
        .table_data(index)
        .map(|data| table::cell_html(data, state.pos).to_string())
    else {
        return false;
    };
    let mut cell = crate::ui::inline::InlineDoc::parse(&cell_html);
    cell.apply_edit(start, end, text);
    let next_text = cell.text();
    let caret = (start + text.len()).min(next_text.len());
    if !document.set_table_cell_html(index, state.pos, &cell.to_html()) {
        return false;
    }
    state.cursor = match selected_utf16 {
        Some(range) => (start + document::utf16_to_utf8(text, range.end)).min(next_text.len()),
        None => caret,
    };
    let marked_end = (start + text.len()).min(next_text.len());
    state.marked = (mark && marked_end > start).then_some(start..marked_end);
    if composition_end {
        document.set_cursor(Cursor::new(index, 0), false);
    }
    true
}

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

/// The open `[[` note picker (`WikiSuggestMenu.tsx`).
#[derive(Clone, Debug)]
struct WikiMenuState {
    /// The block the `[[` was typed in.
    block_id: String,
    /// Byte offset of the first `[` in that block's plain text.
    anchor: usize,
    query: String,
    active: usize,
}

impl WikiMenuState {
    fn block_index(&self, document: &EditorDocument) -> Option<usize> {
        document.block_index(&self.block_id)
    }
}

/// The open code-block language picker (`PickerMenu.tsx` via `Block.tsx`'s `onPickLanguage`). Anchored
/// to the toolbar button that opened it; typed characters filter the list.
#[derive(Clone, Debug)]
struct LanguagePickerState {
    /// The code block whose fence the pick applies to.
    block_id: String,
    /// The language button that opened the menu, in document coordinates.
    anchor: MenuAnchor,
    query: String,
    active: usize,
}

/// The `[[wiki link]]` the caret is in, and where to float its actions (`WikiLinkTip.tsx` state).
#[derive(Clone, Debug, PartialEq)]
struct LinkTipState {
    block_id: String,
    /// The whole `[[…]]` byte range in the block's plain text.
    start: usize,
    end: usize,
    /// The text between the brackets (alias and all) — what a re-validation compares.
    inner: String,
    /// The note reference (`|alias` / `#anchor` dropped), for Open and the broken check.
    target: String,
    /// The link's first line in document coordinates: left edge, top and bottom.
    x: f32,
    top: f32,
    bottom: f32,
    broken: bool,
}

/// The tip popup's own field, while one is open: Edit text, or Change note's search.
enum TipEditState {
    /// `[[Note|text]]`'s display text is being edited.
    Text {
        input: Entity<crate::widgets::text_input::TextInput>,
    },
    /// The note search above a ranked list; `index` is the highlighted row.
    Note {
        input: Entity<crate::widgets::text_input::TextInput>,
        index: usize,
    },
}

/// A transient toast at the editor's foot (`onCopyCode`'s "Copied" feedback).
#[derive(Clone, Debug)]
struct ToastState {
    message: String,
    /// Sequence number: a stale hide timer must never clear a newer toast.
    generation: u64,
}

/// Which field the tip opens: the display text, or the note search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TipEditKind {
    Text,
    Note,
}

/// The floating `{#id}` field for a heading's anchor (`AnchorEditor.tsx`).
struct AnchorEditState {
    block_id: String,
    /// The suffix the block had when the editor opened — `anchorSuffix`'s "unchanged spelling"
    /// reference.
    original: Option<String>,
    /// The control's rectangle in document coordinates: the card hangs under its bottom edge.
    anchor: tip::TipAnchor,
    input: Entity<crate::widgets::text_input::TextInput>,
}

/// The callout-kind picker (`PickerMenu.tsx`, opened from the callout's icon).
#[derive(Clone, Debug)]
struct CalloutPickerState {
    block_id: String,
    /// The icon button that opened it, in document coordinates.
    anchor: MenuAnchor,
    /// The highlighted row.
    active: usize,
}

/// An image resize gesture in flight (`AttachmentImage.onResizeDown`).
#[derive(Clone, Debug)]
struct ImageResizeState {
    block_id: String,
    /// Window x of the press; the drag is measured from here, not from the last move.
    start_x: f32,
    /// The image's laid-out width at the press.
    start_width: f32,
    /// The block's text column — the drag's upper clamp (`max` in the original).
    column_width: f32,
    /// The live width once the gesture has passed the shared slop; `None` while it is a click.
    width: Option<f32>,
}

/// The ordinary `[text](url)` link the caret is in, and where its actions float — the original's
/// `anchorTip`. A link is inline markup here, so this is the one way to see where it points.
#[derive(Clone, Debug, PartialEq)]
struct UrlTipState {
    block_id: String,
    /// The link text's byte range in the block's plain text.
    range: std::ops::Range<usize>,
    href: String,
    /// The link's first line in document coordinates: left edge, top and bottom.
    x: f32,
    top: f32,
    bottom: f32,
}

/// The image whose alt text is being edited: a floating field under the picture.
struct AltEditState {
    block_id: String,
    input: Entity<crate::widgets::text_input::TextInput>,
}

/// The ⌘K card: a URL field plus "Open" / "Remove link".
struct LinkEditorState {
    block_id: String,
    /// The link (or selection) range the card applies to, in that block's plain text.
    range: std::ops::Range<usize>,
    /// Whether `range` was an existing link (the field is pre-filled and "Remove link" is live).
    existing: bool,
    input: Entity<crate::widgets::text_input::TextInput>,
}

/// The table cell the caret is editing.
#[derive(Clone, Debug)]
struct TableEditState {
    block_id: String,
    pos: CellPos,
    /// Caret byte offset inside the cell's plain text.
    cursor: usize,
    /// The open IME composition range inside the cell's plain text (marked/underlined until the
    /// input method commits), in bytes. Mirrors [`EditorDocument::marked`] for the cell editor.
    marked: Option<std::ops::Range<usize>>,
}

impl TableEditState {
    fn block_index(&self, document: &EditorDocument) -> Option<usize> {
        document.block_index(&self.block_id)
    }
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
    /// The alt-text field's rectangle in the editor root's own coordinates.
    alt_rect_local: Option<(f32, f32, f32, f32)>,
    /// The ⌘K card's rectangle in the editor root's own coordinates.
    link_rect_local: Option<(f32, f32, f32, f32)>,
    /// The debug harness's one-shot state request (`GN_BLOCK_DEBUG`), consumed after the first
    /// layout pass so a screenshot can show menus/gutters that need a pointer or a keystroke.
    #[cfg(debug_assertions)]
    debug_applied: bool,
    /// The workspace data: attachment store, note list for wiki links, host callbacks.
    host: BlockEditorHost,
    /// Intrinsic sizes of decoded attachment images (refreshed during layout, so an image block
    /// reserves the right aspect ratio before pixels arrive).
    image_sizes: HashMap<String, ImageSize>,
    /// The image block under the pointer (reveals its hover controls).
    hover_image: Option<String>,
    /// The table block under the pointer (reveals its hover toolbar and add strips).
    hover_table: Option<String>,
    /// The code block under the pointer (reveals its language / Copy toolbar).
    hover_code: Option<String>,
    /// The code block's language picker, when open.
    language_picker: Option<LanguagePickerState>,
    /// The callout-kind picker, when open.
    callout_picker: Option<CalloutPickerState>,
    /// The `[[wiki link]]` tip: the link the caret is in, and where its actions float.
    link_tip: Option<LinkTipState>,
    /// The ordinary `[text](url)` link tip: the link the caret is in, and where it floats.
    url_tip: Option<UrlTipState>,
    /// The heading-anchor editor, when open.
    anchor_edit: Option<AnchorEditState>,
    /// The callout block whose icon is under the pointer (paints its hover fill).
    hover_callout: Option<String>,
    /// The heading whose `{#id}` control is under the pointer (paints its hover fill).
    hover_anchor: Option<String>,
    /// The image block whose resize grip is under the pointer (drives the resize cursor).
    hover_image_grip: Option<String>,
    /// The image resize gesture in flight.
    image_resize: Option<ImageResizeState>,
    /// The tip's edit field (display text / note search), while one is open.
    tip_edit: Option<TipEditState>,
    /// The tip popup's rectangle in the editor root's own coordinates (outside-click close).
    tip_rect_local: Option<(f32, f32, f32, f32)>,
    /// The ordinary link tip's popup rectangle in the editor root's own coordinates.
    url_tip_rect_local: Option<(f32, f32, f32, f32)>,
    /// The heading-anchor editor's card rectangle in the editor root's own coordinates.
    anchor_rect_local: Option<(f32, f32, f32, f32)>,
    /// A transient toast (Copy's "Copied"); `generation` invalidates stale hide timers.
    toast: Option<ToastState>,
    toast_generation: u64,
    /// The `[[` note picker, when open.
    wiki_menu: Option<WikiMenuState>,
    /// The image alt-text field, when open.
    alt_edit: Option<AltEditState>,
    /// The ⌘K link card, when open.
    link_editor: Option<LinkEditorState>,
    /// The table cell being edited (caret painting + key routing).
    table_edit: Option<TableEditState>,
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
                    editor.claim_app_chord(escape, duplicate, window, cx)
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
            alt_rect_local: None,
            link_rect_local: None,
            host: BlockEditorHost::default(),
            image_sizes: HashMap::new(),
            hover_image: None,
            hover_table: None,
            hover_code: None,
            language_picker: None,
            callout_picker: None,
            link_tip: None,
            url_tip: None,
            anchor_edit: None,
            hover_callout: None,
            hover_anchor: None,
            hover_image_grip: None,
            image_resize: None,
            tip_edit: None,
            tip_rect_local: None,
            url_tip_rect_local: None,
            anchor_rect_local: None,
            toast: None,
            toast_generation: 0,
            wiki_menu: None,
            alt_edit: None,
            link_editor: None,
            table_edit: None,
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
        self.wiki_menu = None;
        self.alt_edit = None;
        self.link_editor = None;
        self.table_edit = None;
        self.hover_image = None;
        self.hover_table = None;
        self.hover_code = None;
        self.language_picker = None;
        self.callout_picker = None;
        self.link_tip = None;
        self.url_tip = None;
        self.anchor_edit = None;
        self.hover_callout = None;
        self.hover_anchor = None;
        self.hover_image_grip = None;
        self.image_resize = None;
        self.tip_edit = None;
        self.tip_rect_local = None;
        self.url_tip_rect_local = None;
        self.anchor_rect_local = None;
        self.toast = None;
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
        if self.host.store_id() != host.store_id() {
            self.image_sizes.clear();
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
        if self.wiki_menu.is_some() {
            self.sync_wiki_after_edit();
        }
        // A floating surface anchored to a block that an edit removed (undo, a merge, a delete) must
        // not linger invisibly: its anchor is gone, and the state would keep swallowing keys.
        if self
            .language_picker
            .as_ref()
            .is_some_and(|picker| self.document.block_index(&picker.block_id).is_none())
        {
            self.language_picker = None;
        }
        if self
            .link_tip
            .as_ref()
            .is_some_and(|tip| self.document.block_index(&tip.block_id).is_none())
        {
            self.link_tip = None;
            self.tip_edit = None;
        }
        if self
            .url_tip
            .as_ref()
            .is_some_and(|tip| self.document.block_index(&tip.block_id).is_none())
        {
            self.url_tip = None;
        }
        if self
            .callout_picker
            .as_ref()
            .is_some_and(|picker| self.document.block_index(&picker.block_id).is_none())
        {
            self.callout_picker = None;
        }
        if self
            .anchor_edit
            .as_ref()
            .is_some_and(|state| self.document.block_index(&state.block_id).is_none())
        {
            self.anchor_edit = None;
        }
        if self
            .image_resize
            .as_ref()
            .is_some_and(|state| self.document.block_index(&state.block_id).is_none())
        {
            self.image_resize = None;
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
        self.block_selection = Some(BlockSelection { anchor, focus, ids });
        self.document.set_cursor(Cursor::new(0, 0), false);
        self.block_menu = None;
        self.slash = None;
    }

    /// Select every block and show the toolbar (used by the debug harness for captures).
    fn select_blocks(&mut self, indices: &[usize]) {
        let Some(first) = indices
            .first()
            .and_then(|index| self.document.block(*index))
        else {
            return;
        };
        let Some(last) = indices.last().and_then(|index| self.document.block(*index)) else {
            return;
        };
        let anchor = first.id.clone();
        let focus = last.id.clone();
        let ids = menus::range_ids(self.document.blocks(), &anchor, &focus);
        self.document
            .set_cursor(Cursor::new(*indices.first().unwrap_or(&0), 0), false);
        self.block_selection = Some(BlockSelection { anchor, focus, ids });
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
        // Image is the one row that opens the file picker: the original deletes the `/image` text
        // and inserts the picture(s) after it instead of turning the line into a placeholder.
        if item.block_type == BlockType::Image {
            self.apply_image_slash(block, start..end, cx);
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
    fn open_block_menu(&mut self, block_id: &str, page: BlockMenuPage, anchor: MenuAnchor) {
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

    /// The anchor context the block menu's rows need: `None` for a block that cannot carry an
    /// anchor, `Some("")` for an unanchored heading, `Some(" {#id}")` for an anchored one.
    fn block_menu_heading_anchor(&self) -> Option<String> {
        let ids = self.block_menu_ids();
        let block = ids.first().and_then(|id| self.document.block_by_id(id))?;
        if block.block_type.heading_level().is_none() {
            return None;
        }
        Some(block.heading_anchor.clone().unwrap_or_default())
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
    fn color_block_targets(&mut self, ids: &[String], color: BlockColor, cx: &mut Context<Self>) {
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
            let changed = self.hover_handle.take().is_some()
                | self.hover_image.take().is_some()
                | self.hover_table.take().is_some()
                | self.hover_code.take().is_some()
                | self.hover_callout.take().is_some()
                | self.hover_anchor.take().is_some()
                | self.hover_image_grip.take().is_some();
            if changed {
                cx.notify();
            }
            return;
        };
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let hovered_image = layout
            .image_at(local)
            .map(|block| block.index)
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if hovered_image != self.hover_image {
            self.hover_image = hovered_image;
            cx.notify();
        }
        // The image resize grip (only while the image itself is hovered: the grip is revealed by
        // `.image-frame:hover` in the original).
        let hovered_grip = if self.hover_image.is_some() {
            layout
                .image_resize_at(local)
                .map(|block| block.index)
                .and_then(|index| self.document.block(index))
                .map(|block| block.id.clone())
        } else {
            None
        };
        if hovered_grip != self.hover_image_grip {
            self.hover_image_grip = hovered_grip;
            cx.notify();
        }
        // The callout's icon is a button (`.callout-icon:hover`); the heading anchor control is one
        // too (`.heading-anchor:hover`).
        let hovered_callout = layout
            .callout_icon_at(local)
            .map(|block| block.index)
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if hovered_callout != self.hover_callout {
            self.hover_callout = hovered_callout;
            cx.notify();
        }
        let hovered_anchor = layout
            .heading_anchor_at(local)
            .map(|block| block.index)
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if hovered_anchor != self.hover_anchor {
            self.hover_anchor = hovered_anchor;
            cx.notify();
        }
        // The table hover target includes the toolbar above the grid and the two add strips, so the
        // controls do not vanish while the pointer travels from the table onto them.
        let hovered_table = layout
            .blocks
            .iter()
            .find(|block| {
                block.block_type == BlockType::Table
                    && layout.table_grid_rect(block).is_some_and(|grid| {
                        let envelope = Bounds::new(
                            point(grid.left() - px(20.0), grid.top() - px(48.0)),
                            size(grid.size.width + px(40.0), grid.size.height + px(96.0)),
                        );
                        envelope.contains(&local)
                    })
            })
            .map(|block| block.index)
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if hovered_table != self.hover_table {
            self.hover_table = hovered_table;
            cx.notify();
        }
        // The code toolbar shows over the whole fence box (`.code-wrap:hover`), not just its corner:
        // the pointer must be able to travel from the code onto the buttons without leaving.
        let hovered_code = layout
            .blocks
            .iter()
            .find(|block| {
                block.block_type == BlockType::Code
                    && local.y >= block.top
                    && local.y <= block.top + block.height
                    && local.x >= block.left(&layout)
                    && local.x <= layout.text_right()
            })
            .map(|block| block.index)
            .and_then(|index| self.document.block(index))
            .map(|block| block.id.clone());
        if hovered_code != self.hover_code {
            self.hover_code = hovered_code;
            cx.notify();
        }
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
        if self
            .document
            .move_block_ids(&drag.roots, &target_id, target.edge)
        {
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

    /// Close every floating menu.
    fn close_menus(&mut self) {
        self.slash = None;
        self.block_menu = None;
        self.wiki_menu = None;
        self.language_picker = None;
        self.callout_picker = None;
        self.link_tip = None;
        self.url_tip = None;
        self.anchor_edit = None;
        self.tip_edit = None;
        self.tip_rect_local = None;
        self.url_tip_rect_local = None;
        self.anchor_rect_local = None;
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

    /// Keys the open `[[` picker consumes: arrows move the highlight, Enter/Tab insert, Escape
    /// dismisses. Ordinary text types through and re-filters in `after_edit`.
    fn on_wiki_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "up" | "down" => {
                let count = self.wiki_items().len();
                if let Some(menu) = &mut self.wiki_menu {
                    if count > 0 {
                        menu.active = if key == "up" {
                            (menu.active + count - 1) % count
                        } else {
                            (menu.active + 1) % count
                        };
                    }
                }
                cx.notify();
                true
            }
            "enter" | "tab" => {
                self.apply_active_wiki_item(cx);
                true
            }
            "escape" => {
                self.close_wiki_menu();
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Keys the open block menu consumes: arrows walk the rows (or the colour grid) and Enter
    /// activates the highlighted one.
    fn on_block_menu_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
                    let rows = menus::block_menu_rows(
                        menu.page,
                        current_type,
                        current_color,
                        self.block_menu_heading_anchor().as_deref(),
                    );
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
                    let heading_anchor = self.block_menu_heading_anchor();
                    let rows = menus::block_menu_rows(
                        menu.page,
                        current_type,
                        current_color,
                        heading_anchor.as_deref(),
                    );
                    if let Some(menus::BlockMenuRow::Item { action, .. }) = rows.get(menu.active) {
                        let action = *action;
                        self.run_block_menu_action(action, window, cx);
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
                let roots =
                    menus::selection_roots(self.document.blocks(), &ids.iter().cloned().collect());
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
                let Some(next) =
                    menus::next_visible_index(self.document.blocks(), focus, direction)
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
    /// `drag[:root-target-edge]`, and the pass-3 states:
    /// `wikimenu[:query]` (the `[[` picker over the first wiki link),
    /// `wikifollow` (follow the first wiki link — opens/creates its note through the host),
    /// `image[:alt]` (hover the first image block, or open its alt field),
    /// `imageinsert` (insert the first image block's reference below the caret's block),
    /// `table[:row-column]` (caret in a cell of the first table),
    /// `linkeditor` (wrap a word of the first text block in a link and open the ⌘K card),
    /// `urls` (caret against the first bare `http(s)://` URL, whose run is painted in the link ink)
    /// and `cellspell` (caret in the first table's first non-empty cell; with
    /// `GN_DEBUG="spellcheck"` its underlines are visible in the cell).
    /// The normal UI paths remain the only way a user reaches these.
    #[cfg(debug_assertions)]
    fn apply_debug_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            // Menu anchors and selection bounds need the first measured layout; ask for one more
            // animation frame so the hook still applies in a headless/screenshot run (a static
            // document otherwise has no reason to render again after its first layout).
            window.request_animation_frame();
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
            "wikimenu" => {
                let found =
                    self.document
                        .blocks()
                        .iter()
                        .enumerate()
                        .find_map(|(index, _block)| {
                            let text = self.document.text_of_cached(index);
                            decorate::wiki_spans(&text)
                                .first()
                                .map(|span| (index, span.range.start, span.range.end))
                        });
                let Some((index, start, end)) = found else {
                    return;
                };
                self.document.set_cursor(
                    Cursor::new(index, (start + 2 + argument.len()).min(end)),
                    false,
                );
                self.open_wiki_menu(index, start);
                if let Some(menu) = &mut self.wiki_menu {
                    menu.query = argument;
                    menu.active = 0;
                }
            }
            "wikifollow" => {
                let found =
                    self.document
                        .blocks()
                        .iter()
                        .enumerate()
                        .find_map(|(index, _block)| {
                            let text = self.document.text_of_cached(index);
                            decorate::wiki_spans(&text)
                                .first()
                                .map(|span| (index, span.range.start))
                        });
                let Some((index, start)) = found else {
                    return;
                };
                self.document
                    .set_cursor(Cursor::new(index, start + 2), false);
                // Following opens another note, which updates the app entity currently rendering
                // this editor: defer it to the end of the effect cycle.
                let weak = cx.entity().downgrade();
                window.defer(cx, move |_window, cx| {
                    let _ = weak.update(cx, |editor, cx| {
                        editor.follow_wiki_link_at_caret(cx);
                    });
                });
            }
            "imageinsert" => {
                let reference = self
                    .document
                    .blocks()
                    .iter()
                    .find_map(|block| block.image.as_ref().map(|image| image.src.clone()))
                    .unwrap_or_else(|| "Attachments/diagram.png".to_string());
                let anchor = self
                    .document
                    .block(self.caret().block)
                    .map(|block| block.id.clone());
                let weak = cx.entity().downgrade();
                window.defer(cx, move |_window, cx| {
                    let _ = weak.update(cx, |editor, cx| {
                        editor.insert_images_after(anchor.as_deref(), None, vec![reference], cx);
                    });
                });
            }
            "image" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Image && block.image.is_some())
                            .then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let Some(id) = self.document.block(index).map(|block| block.id.clone()) else {
                    return;
                };
                if argument.eq_ignore_ascii_case("alt") {
                    self.begin_alt_edit(index, window, cx);
                } else {
                    self.hover_image = Some(id);
                }
            }
            "table" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Table).then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let shape =
                    self.document
                        .table_data(index)
                        .map(table::shape)
                        .unwrap_or(TableShape {
                            rows: 1,
                            columns: 1,
                        });
                let (row, column) = argument
                    .split_once('-')
                    .map(|(row, column)| {
                        (
                            row.parse::<usize>().unwrap_or(0),
                            column.parse::<usize>().unwrap_or(0),
                        )
                    })
                    .unwrap_or((0, 0));
                let pos = CellPos {
                    row: row.min(shape.rows.saturating_sub(1)),
                    column: column.min(shape.columns.saturating_sub(1)),
                };
                self.begin_table_edit(index, pos, 0, cx);
                self.hover_table = self.document.block(index).map(|block| block.id.clone());
            }
            "linkeditor" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Text
                            && !self.document.text_of_cached(index).trim().is_empty())
                        .then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let len = self.document.text_of_cached(index).len();
                let end = self
                    .document
                    .text_of_cached(index)
                    .char_indices()
                    .take(24)
                    .find_map(|(offset, ch)| {
                        (offset > 0 && !ch.is_alphanumeric()).then_some(offset)
                    })
                    .unwrap_or(len.min(16));
                self.document.set_selection(Selection {
                    anchor: Cursor::new(index, 0),
                    focus: Cursor::new(index, end.min(len)),
                });
                self.document.apply_link("https://example.com");
                self.open_link_editor(window, cx);
            }
            "urls" => {
                // Caret against the first bare `http(s)://` URL in the document: a screenshot then
                // shows the link ink and the plain caret (there is no markup and so no tip under it).
                let mut found = None;
                for index in 0..self.document.block_count() {
                    let (_, urls) = self.block_bare_urls(index);
                    if let Some(range) = urls.first() {
                        found = Some((index, range.start));
                        break;
                    }
                }
                let Some((index, offset)) = found else {
                    return;
                };
                self.document.set_cursor(Cursor::new(index, offset), false);
            }
            "cellspell" => {
                // Focus a table cell: the capture shows the spell-check squiggles inside the cell
                // together with the cell caret, whose geometry must not change (pass-6 parity).
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Table).then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let cells: Vec<(usize, usize, String)> = self
                    .document
                    .table_data(index)
                    .map(|table| {
                        table
                            .cells
                            .iter()
                            .enumerate()
                            .flat_map(|(row, row_cells)| {
                                row_cells.iter().enumerate().map(move |(column, cell)| {
                                    (
                                        row,
                                        column,
                                        crate::ui::inline::InlineDoc::parse(cell).text(),
                                    )
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                // Prefer a cell the system checker actually flags; spelling off (or a clean table)
                // falls back to the first non-empty one.
                let mut fallback = None;
                let mut pos = None;
                for (row, column, text) in &cells {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let cell = CellPos {
                        row: *row,
                        column: *column,
                    };
                    if fallback.is_none() {
                        fallback = Some(cell);
                    }
                    if self.options.check_spelling
                        && !crate::ui::spellcheck::misspelled_ranges(text).is_empty()
                    {
                        pos = Some(cell);
                        break;
                    }
                }
                let pos = pos.or(fallback).unwrap_or(CellPos { row: 0, column: 0 });
                self.begin_table_edit(index, pos, 0, cx);
                self.hover_table = self.document.block(index).map(|block| block.id.clone());
            }
            // The harness cannot inject synthetic keystrokes into an unattended macOS session, so
            // these replay the *real* platform text-input calls (`insertText`/`setMarkedText`, i.e.
            // the `EntityInputHandler` methods macOS invokes) from a deferred callback, after the
            // frame: the pipeline under test is the production one (typing, Markdown-as-you-type,
            // menus, `on_change`/autosave), only the trigger is synthetic.
            "type" => {
                let weak = cx.entity().downgrade();
                let text = argument.clone();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |editor, cx| {
                        let index = editor
                            .document
                            .blocks()
                            .iter()
                            .enumerate()
                            .find_map(|(index, block)| {
                                (block.block_type == BlockType::Text).then_some(index)
                            })
                            .unwrap_or(0);
                        let len = editor.document.text_of_cached(index).len();
                        editor.document.set_cursor(Cursor::new(index, len), false);
                        // One `insertText` call per character, exactly as macOS delivers them.
                        for ch in text.chars() {
                            editor.replace_text_in_range(None, &ch.to_string(), window, cx);
                        }
                    });
                });
            }
            // A composition (`setMarkedText`): the marked range stays underlined until a commit,
            // which is what the capture should show.
            "compose" => {
                let text = if argument.is_empty() {
                    "にほん".to_string()
                } else {
                    argument.clone()
                };
                let index = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Text
                            && !self.document.text_of_cached(index).trim().is_empty())
                        .then_some(index)
                    })
                    .unwrap_or(0);
                let len = self.document.text_of_cached(index).len();
                self.document.set_cursor(Cursor::new(index, len), false);
                let weak = cx.entity().downgrade();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |editor, cx| {
                        editor.replace_and_mark_text_in_range(None, &text, None, window, cx);
                    });
                });
            }
            "tablecompose" => {
                let text = if argument.is_empty() {
                    "にほん".to_string()
                } else {
                    argument.clone()
                };
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Table).then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let pos = CellPos { row: 0, column: 0 };
                let len = table_cell_plain_text(&self.document, index, pos).len();
                self.begin_table_edit(index, pos, len, cx);
                self.hover_table = self.document.block(index).map(|block| block.id.clone());
                let weak = cx.entity().downgrade();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |editor, cx| {
                        editor.replace_and_mark_text_in_range(None, &text, None, window, cx);
                    });
                });
            }
            // Pass 4 (editor polish): the code block's hover toolbar and picker, its Copy feedback,
            // and the wiki-link tip / its nested note search.
            "codetoolbar" => {
                let Some(index) = first_code_block(&self.document) else {
                    return;
                };
                self.hover_code = self.document.block(index).map(|block| block.id.clone());
            }
            "langpicker" => {
                let Some(index) = first_code_block(&self.document) else {
                    return;
                };
                let Some(block) = layout.block(index) else {
                    return;
                };
                // The picker's left clamp is all the anchor's x decides; anchor it on the toolbar's
                // right end, where the language button sits.
                let anchor = MenuAnchor {
                    x: f32::from(layout.text_right()) - 100.0,
                    top: f32::from(block.top + px(6.0)),
                    bottom: f32::from(block.top + px(30.0)),
                };
                self.open_language_picker(index, anchor, argument.clone(), cx);
            }
            "codecopy" => {
                let Some(index) = first_code_block(&self.document) else {
                    return;
                };
                self.copy_code_block(index, true, cx);
            }
            "wikitip" => {
                let mut requested = argument.as_str();
                let mut note_query = String::new();
                if let Some((verb, rest)) = argument.split_once(':') {
                    requested = verb;
                    note_query = rest.to_string();
                }
                let broken_only = requested.eq_ignore_ascii_case("broken");
                let found =
                    self.document
                        .blocks()
                        .iter()
                        .enumerate()
                        .find_map(|(index, _block)| {
                            let text = self.document.text_of_cached(index);
                            decorate::wiki_spans(&text).into_iter().find_map(|span| {
                                let broken = wiki::is_broken(
                                    &span.target,
                                    &self.host.notes,
                                    &self.host.note_id,
                                );
                                (!broken_only || broken).then_some((index, span))
                            })
                        });
                let Some((index, span)) = found else {
                    return;
                };
                self.document
                    .set_cursor(Cursor::new(index, span.range.start), false);
                self.focus_handle.focus(window);
                self.sync_link_tip(true);
                if requested.eq_ignore_ascii_case("edit") {
                    self.begin_tip_edit(TipEditKind::Text, window, cx);
                } else if requested.eq_ignore_ascii_case("change") {
                    self.begin_tip_edit(TipEditKind::Note, window, cx);
                    if !note_query.is_empty() {
                        if let Some(TipEditState::Note { input, index }) = &mut self.tip_edit {
                            let input = input.clone();
                            let index = index;
                            let _ = input.update(cx, |field, cx| {
                                field.set_text(note_query.clone(), cx);
                            });
                            *index = 0;
                        }
                    }
                }
            }
            // Pass 5 (editor polish): the image resize grip, the heading anchor editor, the
            // callout kind picker, a multi-cell table paste and the ordinary link tip.
            "imageresize" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Image && block.image.is_some())
                            .then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let Some(block_layout) = layout.block(index) else {
                    return;
                };
                let Some(image) = block_layout.image else {
                    return;
                };
                let Some(block_id) = self.document.block(index).map(|block| block.id.clone())
                else {
                    return;
                };
                let column = f32::from(block_layout.text_width);
                let start = f32::from(image.width);
                let mut resize_argument = argument.as_str();
                let commit = resize_argument.ends_with(":commit");
                if commit {
                    resize_argument = resize_argument.trim_end_matches(":commit");
                }
                let requested = resize_argument
                    .parse::<f32>()
                    .unwrap_or((start * 0.7).max(96.0));
                let width = image::resize_width_1to1(start, requested - start, column);
                self.hover_image = Some(block_id.clone());
                self.hover_image_grip = Some(block_id.clone());
                self.image_resize = Some(ImageResizeState {
                    block_id,
                    start_x: 0.0,
                    start_width: start,
                    column_width: column,
                    width: Some(width),
                });
                // The overlay is built from the previous frame's layout; one more frame lets the
                // grip and hover controls line up with the resized picture for the capture.
                window.request_animation_frame();
                if commit {
                    // End-to-end evidence: let the release commit the width (and autosave) through
                    // the production path, after this frame.
                    let weak = cx.entity().downgrade();
                    window.defer(cx, move |_window, cx| {
                        let _ = weak.update(cx, |editor, cx| editor.finish_image_resize(cx));
                    });
                }
            }
            "anchormenu" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        block.block_type.heading_level().is_some().then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                // An anchored heading is what the capture should show: the affordance and the
                // seeded field both follow the block's suffix.
                if self
                    .document
                    .block(index)
                    .is_some_and(|block| block.heading_anchor.is_none())
                {
                    self.document
                        .set_block_heading_anchor(index, Some(" {#section}".to_string()));
                }
                let Some(block_layout) = layout.block(index) else {
                    return;
                };
                let anchor = layout
                    .heading_anchor_rect(block_layout)
                    .or_else(|| {
                        let origin = block_layout.text_origin(&layout);
                        Some(Bounds::new(
                            point(origin.x, block_layout.top),
                            size(px(120.0), block_layout.height),
                        ))
                    })
                    .map(|rect| tip::TipAnchor {
                        x: f32::from(rect.left()),
                        top: f32::from(rect.top()),
                        bottom: f32::from(rect.bottom()),
                    });
                let Some(anchor) = anchor else {
                    return;
                };
                self.open_anchor_editor(index, anchor, window, cx);
                if argument.eq_ignore_ascii_case("save") {
                    // End-to-end evidence: type a changed id and commit it on Enter's path.
                    let weak = cx.entity().downgrade();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |editor, cx| {
                            if let Some(state) = &editor.anchor_edit {
                                let input = state.input.clone();
                                let _ = input.update(cx, |field, cx| {
                                    field.set_text("intro", cx);
                                });
                            }
                            editor.commit_anchor_edit(true, window, cx);
                        });
                    });
                }
            }
            "calloutpicker" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Callout).then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let Some(block_layout) = layout.block(index) else {
                    return;
                };
                let Some(rect) = layout.callout_icon_rect(block_layout) else {
                    return;
                };
                let anchor = MenuAnchor {
                    x: f32::from(rect.left()),
                    top: f32::from(rect.top()),
                    bottom: f32::from(rect.bottom()),
                };
                self.open_callout_picker(index, anchor, window, cx);
                if !argument.is_empty() {
                    // End-to-end evidence: apply the requested kind through the production path.
                    let weak = cx.entity().downgrade();
                    let kind = argument.clone();
                    window.defer(cx, move |_window, cx| {
                        let _ = weak.update(cx, |editor, cx| {
                            if let Some(value) = callout::picker_items(false)
                                .iter()
                                .chain(callout::picker_items(true).iter())
                                .find(|item| item.value.eq_ignore_ascii_case(&kind))
                                .map(|item| item.value)
                            {
                                editor.apply_callout_kind(value, cx);
                            }
                        });
                    });
                }
            }
            "tablepaste" => {
                let found = self
                    .document
                    .blocks()
                    .iter()
                    .enumerate()
                    .find_map(|(index, block)| {
                        (block.block_type == BlockType::Table).then_some(index)
                    });
                let Some(index) = found else {
                    return;
                };
                let (row, column) = argument
                    .split_once('-')
                    .map(|(row, column)| {
                        (
                            row.parse::<usize>().unwrap_or(0),
                            column.parse::<usize>().unwrap_or(0),
                        )
                    })
                    .unwrap_or((0, 0));
                self.begin_table_edit(index, CellPos { row, column }, 0, cx);
                self.hover_table = self.document.block(index).map(|block| block.id.clone());
                let text = "Alpha\tBeta\tGamma\n1\t2\t3".to_string();
                self.paste_into_table_cell(&text, cx);
            }
            "linktip" => {
                let mut found = None;
                for index in 0..self.document.block_count() {
                    let doc = self.document.inline_doc(index);
                    if let Some(span) = link::link_spans(&doc).first() {
                        found = Some((index, span.range.start));
                        break;
                    }
                }
                let Some((index, start)) = found else {
                    return;
                };
                self.document.set_cursor(Cursor::new(index, start), false);
                self.focus_handle.focus(window);
                self.sync_url_tip(true);
            }
            "drag" => {
                let root = clamp_index(argument.parse::<usize>().unwrap_or(2));
                let target = clamp_index(root + 2);
                let Some(root_id) = self.document.block(root).map(|block| block.id.clone()) else {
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
        focused: Option<Cursor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<DocLayout> {
        // Reserve each image block's real aspect ratio as soon as its bytes have decoded; the
        // images module repaints when a decode lands, so the first frames may still be placeholders.
        if let Some(store) = self.host.store.clone() {
            for block in self.document.blocks() {
                if block.block_type != BlockType::Image {
                    continue;
                }
                let Some(image) = block.image.as_ref() else {
                    continue;
                };
                if self.image_sizes.contains_key(&image.src)
                    || !crate::ui::images::is_attachment_ref(&image.src)
                {
                    continue;
                }
                if let Some((_, Some(size))) =
                    crate::ui::images::loaded_render_image(cx, &store, &image.src)
                {
                    self.image_sizes.insert(image.src.clone(), size);
                }
            }
        }
        let wiki = WikiLayout {
            notes: &self.host.notes,
            note_id: &self.host.note_id,
        };
        // A resize drag previews its live width through the layout, not the document: the gesture
        // commits as a single edit when the pointer is released.
        let image_resize = self.image_resize.as_ref().and_then(|state| {
            let index = self.document.block_index(&state.block_id)?;
            Some((index, state.width?))
        });
        let layout = layout::layout_document(
            &mut self.document,
            &self.options,
            width,
            focused,
            &self.image_sizes,
            &wiki,
            window,
            &mut self.shaping,
            image_resize,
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
        let keystroke = &event.keystroke;
        // While an IME composition is open the platform owns every key: Enter commits a candidate,
        // Tab/arrows walk the candidate window (the original's `isComposing` guards). A focused
        // table cell keeps its composition range on the cell, so check that too.
        let composing = self.document.marked().is_some()
            || self
                .table_edit
                .as_ref()
                .is_some_and(|state| state.marked.is_some());
        // Printable characters belong to the platform text input context, which turns the key event
        // into `insertText`/`setMarkedText` → [`EntityInputHandler`]. Consuming the event here to
        // type the character ourselves would keep the input method from ever seeing the key (so CJK
        // composition could not start) and would type the character twice if it did.
        if composing || key_route(keystroke) == KeyRoute::PlatformText {
            return;
        }
        let cmd = keystroke.modifiers.platform || keystroke.modifiers.control;
        let alt = keystroke.modifiers.alt;
        let shift = keystroke.modifiers.shift;
        let key = keystroke.key.clone();
        let lower = key.to_ascii_lowercase();

        // The ⌘K card's field owns the keyboard while it is open (Enter/Escape go through its own
        // callbacks); nothing here should also see the keystroke.
        if self.link_editor.is_some() {
            return;
        }

        // The wiki tip's own field owns the keyboard: arrows walk the note-search rows here, and no
        // editor chord may edit the note under the popup. Enter/Escape arrive as the field's own
        // `TextInput` actions before this listener runs.
        if self.tip_edit.is_some() {
            if !cmd {
                self.on_tip_note_key(&lower, cx);
            }
            cx.stop_propagation();
            return;
        }

        // The anchor editor's field owns the keyboard: Enter/Escape run its TextInput actions
        // first (bubbling from the focused field), and no editor chord may edit the note under it.
        if self.anchor_edit.is_some() {
            cx.stop_propagation();
            return;
        }

        // The code block's language picker is modal for the editor's own keys: arrows/Enter walk and
        // apply rows, Escape dismisses, Backspace edits the filter. Printable characters reach the
        // filter through the platform insert funnel below.
        if self.language_picker.is_some() {
            if self.on_language_picker_key(&key, cx) {
                cx.stop_propagation();
                return;
            }
            cx.stop_propagation();
            return;
        }

        // The callout-kind picker is modal the same way: arrows/Enter/Escape, everything else
        // discarded (it has no filter box).
        if self.callout_picker.is_some() {
            if !cmd {
                self.on_callout_picker_key(&lower, cx);
            }
            cx.stop_propagation();
            return;
        }

        if cmd {
            // ⌘Enter / ⌘⇧Enter insert a table row/column relative to the focused cell.
            if self.table_edit.is_some() && self.on_table_key(&key, shift, cmd, cx) {
                cx.stop_propagation();
                return;
            }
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

        // A table cell being edited owns the keys (typing, Tab/Shift-Tab, Enter, arrows).
        if self.table_edit.is_some() && self.on_table_key(&key, shift, cmd, cx) {
            cx.stop_propagation();
            return;
        }
        // The `[[` picker: arrows walk the rows, Enter/Tab insert, Escape dismisses.
        if self.wiki_menu.is_some() && self.on_wiki_menu_key(&key, cx) {
            cx.stop_propagation();
            return;
        }
        // An open block menu walks its rows with the arrows and activates with Enter.
        if self.block_menu.is_some() && self.on_block_menu_key(&key, window, cx) {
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
        if self.wiki_menu.is_some() && matches!(key.as_str(), "left" | "right" | "home" | "end") {
            self.sync_wiki_after_edit();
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
                    if self
                        .document
                        .block(self.caret().block)
                        .map(Block::is_editable)
                        .unwrap_or(false)
                    {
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
                        let line_start = text[..caret.offset]
                            .rfind('\n')
                            .map(|at| at + 1)
                            .unwrap_or(0);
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
                // Only non-printing keys the editor has no use for reach here (Page Up/Down,
                // function keys, …). Leave them to the app/platform instead of swallowing them;
                // printable characters were already returned to the platform input context above.
                return;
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
        // ⌘K: the link card (wraps the selection, or edits the link under the caret).
        if lower == "k" && !shift && !alt {
            return self.open_link_editor(window, cx);
        }
        // ⌘↵ on a `[[wiki link]]` follows it, like ⌘-click.
        if key == "enter" && !shift && !alt {
            if self.follow_wiki_link_at_caret(cx) {
                return true;
            }
            return false;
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
                self.cut_selection_markdown(cx);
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
        let text = selection_markdown(&mut self.document);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_selection_plain(&mut self, cx: &mut Context<Self>) {
        let text = selection_plain_text(&self.document);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// ⌘X / the Edit menu's Cut: copy the selection as Markdown, then remove it. One implementation
    /// for both, so what lands on the clipboard and what leaves the note can never disagree.
    fn cut_selection_markdown(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(markdown) = cut_selection(&mut self.document) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(markdown));
        self.after_edit(cx);
        true
    }

    fn paste_from_clipboard(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // A copied bitmap (a screenshot, an image copied from a browser) becomes an attachment and
        // an image block; plain text takes the normal paste path.
        if self.paste_clipboard_image(cx) {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        // A focused cell takes the paste: one line is typed at its caret, a tab/newline grid fills
        // the table from that cell (`onTableCellPaste`).
        if self.table_edit.is_some() {
            self.paste_into_table_cell(&text, cx);
            return;
        }
        self.document.insert_plain_text(&text);
        self.after_edit(cx);
    }

    // -------------------------------------------------------------------------------------
    // Mouse
    // -------------------------------------------------------------------------------------

    fn on_mouse_down(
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

        // ---- the gutter furniture (drag handle + plus) ----
        if let Some(block) = layout.block_at_point(local) {
            let handle = layout.handle_rect(block);
            let plus = layout.plus_rect(block);
            if handle.contains(&local) && self.handle_is_visible(block.index) {
                self.start_handle_press(block.index, event.position, event, cx);
                return;
            }
            if plus.contains(&local) && self.handle_is_visible(block.index) {
                let Some(block_id) = self.document.block(block.index).map(|b| b.id.clone()) else {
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

        // ---- the image resize grip: a drag resizes, a click below the slop does nothing ----
        if let Some((index, width, column_width)) = self.image_resize_handle_at(event.position) {
            self.start_image_resize(index, event.position, width, column_width, cx);
            return;
        }

        // ---- images: click-to-zoom (the hover controls are overlay buttons) ----
        if let Some(index) = self.image_at_point(event.position) {
            self.close_menus();
            self.open_image_lightbox(index, window, cx);
            return;
        }

        // ---- table cells: put the caret inside the clicked cell ----
        if let Some(hit) = layout.table_cell_at(local) {
            let valid = self
                .document
                .table_data(hit.block)
                .map(|table| {
                    let shape = table::shape(table);
                    hit.pos.row < shape.rows && hit.pos.column < shape.columns
                })
                .unwrap_or(false);
            if valid {
                let offset = layout
                    .block(hit.block)
                    .map(|block| layout.table_cell_offset(block, hit.pos, local))
                    .unwrap_or(0);
                self.begin_table_edit(hit.block, hit.pos, offset, cx);
                self.is_selecting = false;
                return;
            }
        }
        self.table_edit = None;

        // ---- the heading's `{#id}` control opens the anchor editor under it ----
        if let Some((index, rect)) = self.heading_anchor_at_point(event.position) {
            let anchor = tip::TipAnchor {
                x: f32::from(rect.left()),
                top: f32::from(rect.top()),
                bottom: f32::from(rect.bottom()),
            };
            self.open_anchor_editor(index, anchor, window, cx);
            return;
        }

        // ---- the callout's icon opens the kind picker under it ----
        if let Some((index, rect)) = self.callout_icon_at_point(event.position) {
            let anchor = MenuAnchor {
                x: f32::from(rect.left()),
                top: f32::from(rect.top()),
                bottom: f32::from(rect.bottom()),
            };
            self.open_callout_picker(index, anchor, window, cx);
            return;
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
        // A ⌘/Ctrl-click on an ordinary `[text](url)` opens it in the browser — the same mod-click
        // contract as a wiki chip (the original's `openHref`). A plain click just places the caret,
        // which is what lets the link tip open under it. A bare `http(s)://` URL opens the same way
        // (the original's `.url-link` branch in `onRootClick`); its own text is the href, and a plain
        // click stays an edit gesture because there is no markup — and so no tip — under it.
        if event.click_count == 1
            && !event.modifiers.shift
            && (event.modifiers.platform || event.modifiers.control)
        {
            if let Some(url) = self.url_link_at(cursor.block, cursor.offset) {
                if link::is_external_url(&url.href) {
                    self.document.set_cursor(cursor, false);
                    cx.open_url(&url.href);
                    cx.notify();
                    return;
                }
            }
            if let Some(href) = self.bare_url_at(cursor.block, cursor.offset) {
                self.document.set_cursor(cursor, false);
                cx.open_url(&href);
                cx.notify();
                return;
            }
        }
        // A click on a `[[wiki link]]` chip: ⌘/Ctrl-click follows it, a plain click lands the caret
        // against the chip (an atomic span in the original) and lets the link tip open under it.
        if event.click_count == 1 && !event.modifiers.shift {
            if let Some(link) = layout.wiki_link_at(cursor.block, cursor.offset).cloned() {
                if event.modifiers.platform || event.modifiers.control {
                    if let Some(callback) = self.host.on_open_wiki.clone() {
                        self.document.set_cursor(cursor, false);
                        callback(&link.target, cx);
                        cx.notify();
                        return;
                    }
                } else if cursor.offset > link.range.start && cursor.offset < link.range.end {
                    // The chip is atomic: the caret lands on its nearer edge, and the tip shows
                    // because the caret is touching the link (wikiLinkTouching's rule).
                    let middle = (link.range.start + link.range.end) / 2;
                    let edge = if cursor.offset <= middle {
                        link.range.start
                    } else {
                        link.range.end
                    };
                    self.document
                        .set_cursor(Cursor::new(cursor.block, edge), false);
                    self.is_selecting = false;
                    cx.notify();
                    return;
                }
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
        let Some(block_id) = self
            .document
            .block(block.index)
            .map(|block| block.id.clone())
        else {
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
            || self
                .handle_press
                .as_ref()
                .is_some_and(|press| &press.block_id == id)
            || self
                .block_menu
                .as_ref()
                .is_some_and(|menu| menu.target_ids.iter().any(|target| target == id))
            || self
                .block_selection
                .as_ref()
                .is_some_and(|selection| selection.ids.contains(id))
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.image_resize.is_some() {
            self.update_image_resize(event.position, cx);
            return;
        }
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
        if self
            .handle_press
            .as_ref()
            .is_some_and(|press| !press.dragging)
        {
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
        if self.image_resize.is_some() {
            self.finish_image_resize(cx);
            return;
        }
        if self.handle_press.is_some() || self.drag.is_some() {
            self.finish_handle_press(cx);
        }
    }

    /// Window-level pointer routing: a drag survives leaving the editor surface, and a press outside
    /// an open menu dismisses it (the original listens on `document` for both).
    fn on_window_pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.image_resize.is_some() {
            self.update_image_resize(position, cx);
            return;
        }
        if self.handle_press.is_some() || self.drag.is_some() {
            self.handle_pointer_move(position, cx);
        }
    }

    fn on_window_pointer_up(&mut self, cx: &mut Context<Self>) {
        if self.image_resize.is_some() {
            self.is_selecting = false;
            self.finish_image_resize(cx);
            return;
        }
        if self.handle_press.is_some() || self.drag.is_some() {
            self.is_selecting = false;
            self.finish_handle_press(cx);
        }
    }

    /// A window-level mouse-down: dismiss an open menu/card when the press is outside it.
    fn on_window_mouse_down(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = self.scroll_handle.bounds().origin;
        let local = point(position.x - origin.x, position.y - origin.y);
        let outside = |rect: Option<(f32, f32, f32, f32)>| -> bool {
            match rect {
                Some(rect) => {
                    f32::from(local.x) < rect.0
                        || f32::from(local.x) > rect.2
                        || f32::from(local.y) < rect.1
                        || f32::from(local.y) > rect.3
                }
                None => true,
            }
        };
        if self.slash.is_some() || self.block_menu.is_some() || self.wiki_menu.is_some() {
            if outside(self.menu_rect_local) {
                self.close_menus();
                self.close_wiki_menu();
                cx.notify();
            }
        }
        // The language picker is anchored to a code block's button and closes on anything that means
        // the reader has moved on (`useAnchoredOverlay`).
        if self.language_picker.is_some() && outside(self.menu_rect_local) {
            self.language_picker = None;
            self.focus_handle.focus(window);
            cx.notify();
        }
        // The callout-kind picker is anchored to its icon and closes on anything that means the
        // reader has moved on (`useAnchoredOverlay`).
        if self.callout_picker.is_some() && outside(self.menu_rect_local) {
            self.callout_picker = None;
            self.focus_handle.focus(window);
            cx.notify();
        }
        // The anchor editor saves on click-away (`onClose` → `save(false)`); Escape is the one path
        // that discards the draft.
        if self.anchor_edit.is_some() && outside(self.anchor_rect_local) {
            self.commit_anchor_edit(false, window, cx);
        }
        // The wiki tip is a light touch: a press anywhere else dismisses it (the original hides it
        // when the caret leaves the link; a click does that without waiting for the next frame).
        if self.link_tip.is_some() && outside(self.tip_rect_local) {
            self.close_link_tip();
            cx.notify();
        }
        // The ordinary link tip dismisses the same way.
        if self.url_tip.is_some() && outside(self.url_tip_rect_local) {
            self.close_url_tip();
            cx.notify();
        }
        if self.alt_edit.is_some() && outside(self.alt_rect_local) {
            self.commit_alt_edit(window, cx);
        }
        if self.link_editor.is_some() && outside(self.link_rect_local) {
            self.link_editor = None;
            self.focus_handle.focus(window);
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

    fn action_move_line_up(
        &mut self,
        _: &MoveLineUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

// ---------------------------------------------------------------------------------------------
// Clipboard text helpers (pure: the copy/cut/plain-text half of ⌘C/⌘X)
// ---------------------------------------------------------------------------------------------

/// The selection as Markdown: inline marks become their Markdown spelling (`**bold**`), block syntax
/// is preserved for whole blocks — the original copies Markdown, not rendered text.
fn selection_markdown(document: &mut EditorDocument) -> String {
    let (start, end) = document.selection().normalized();
    if start == end {
        return String::new();
    }
    if start.block == end.block {
        let html = selection_html(document, start.block, start.offset..end.offset);
        return gn_core::markdown::inline_html_to_markdown(&html);
    }
    let mut lines: Vec<String> = Vec::new();
    for index in start.block..=end.block {
        let text_len = document.text_of(index).len();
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
            if let Some(block) = document.block(index).cloned() {
                let slice = vec![block];
                let markdown = gn_core::markdown::blocks_to_markdown(&slice);
                lines.push(markdown.trim_end().to_string());
                continue;
            }
        }
        let html = selection_html(document, index, from..to);
        lines.push(gn_core::markdown::inline_html_to_markdown(&html));
    }
    lines.join("\n")
}

/// The selection as plain text (⇧⌘C).
fn selection_plain_text(document: &EditorDocument) -> String {
    let (start, end) = document.selection().normalized();
    if start == end {
        return String::new();
    }
    document.text_between(start, end)
}

/// Serialise part of a block's inline html (for copy).
fn selection_html(
    document: &mut EditorDocument,
    index: usize,
    range: std::ops::Range<usize>,
) -> String {
    let doc = document.inline_doc(index);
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

/// What ⌘X / Cut removes: the selection's Markdown, then the selection itself. `None` for an empty
/// selection (nothing is put on the clipboard and nothing is removed).
fn cut_selection(document: &mut EditorDocument) -> Option<String> {
    let markdown = selection_markdown(document);
    if markdown.is_empty() {
        return None;
    }
    document.delete_selection();
    Some(markdown)
}

/// The first code block in the document — the debug harness's anchor for the toolbar/picker states.
#[cfg(debug_assertions)]
fn first_code_block(document: &EditorDocument) -> Option<usize> {
    document
        .blocks()
        .iter()
        .position(|block| block.block_type == BlockType::Code)
}

// ---------------------------------------------------------------------------------------------
// PASS 3: images, wiki links, the ⌘K link card and table cells
// ---------------------------------------------------------------------------------------------

/// What a file picker is for: insert an image after a block, or replace an existing image's source.
enum ImagePick {
    Insert {
        /// Insert after this block id (or the caret's block / document end when `None`).
        anchor: Option<String>,
        /// A `/image` trigger block to remove once the picture has been stored (the original
        /// replaces the empty `/image` line rather than leaving a blank row above the picture).
        remove_anchor: Option<String>,
    },
    Replace {
        block_id: String,
    },
}

#[allow(dead_code)]
impl BlockEditor {
    // =========================================================================================
    // Shared
    // =========================================================================================

    fn block_index_at_point(&self, position: Point<Pixels>) -> Option<usize> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        layout.block_at_point(local).map(|block| block.index)
    }

    /// The current block id and index, when the caret is inside a live block.
    fn caret_block(&self) -> Option<(usize, String)> {
        let index = self.caret().block;
        let block = self.document.block(index)?;
        Some((index, block.id.clone()))
    }

    // =========================================================================================
    // Images
    // =========================================================================================

    /// The image block under a window position, if any.
    fn image_at_point(&self, position: Point<Pixels>) -> Option<usize> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        layout.image_at(local).map(|block| block.index)
    }

    /// The ordinary `[text](url)` link whose text contains `offset` in `block`, if any.
    fn url_link_at(&mut self, block: usize, offset: usize) -> Option<link::LinkSpan> {
        if block >= self.document.block_count() {
            return None;
        }
        let doc = self.document.inline_doc(block);
        link::link_at(&doc, offset)
    }

    /// A block's plain text and the bare `http(s)://` URLs the painter inks like links in it.
    ///
    /// The ranges come from the same scan `layout` runs (`url::doc_urls`, with the block's
    /// `[[wiki links]]` opaque), so what looks like a link is exactly what a ⌘-click opens. Code
    /// blocks are excluded exactly like the painter excludes them — the original skips a fence for
    /// `decorateUrls`, so a URL there is code and does not open.
    fn block_bare_urls(&mut self, block: usize) -> (String, Vec<std::ops::Range<usize>>) {
        let decorates = self
            .document
            .block(block)
            .is_some_and(|block| url::block_type_decorates(block.block_type));
        if !decorates {
            return (String::new(), Vec::new());
        }
        let doc = self.document.inline_doc(block);
        let text = doc.text();
        let wiki: Vec<std::ops::Range<usize>> = decorate::wiki_spans(&text)
            .iter()
            .map(|span| span.range.clone())
            .collect();
        (text.clone(), url::doc_urls(&doc, &wiki))
    }

    /// The bare `http(s)://` URL containing `offset` in `block`, if any: what ⌘-click opens.
    ///
    /// The edges are inclusive like [`link::link_at`]: a click on the first or last URL character
    /// resolves to a caret offset inside the span, and the original's `closest('.url-link')` counts a
    /// click on the wrapper's edge as the link too.
    fn bare_url_at(&mut self, block: usize, offset: usize) -> Option<String> {
        let (text, urls) = self.block_bare_urls(block);
        url::url_at(&urls, offset)
            .filter(|range| range.end <= text.len())
            .map(|range| text[range].to_string())
    }

    /// Click-to-zoom: open the shared lightbox on an image block's attachment.
    fn open_image_lightbox(
        &mut self,
        block_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(block_index) else {
            return;
        };
        let Some(store) = self.host.store.clone() else {
            return;
        };
        let Some(image) = block.image.clone() else {
            return;
        };
        if !crate::ui::images::is_attachment_ref(&image.src) {
            return;
        }
        let alt = image.alt.clone().unwrap_or_default();
        // The first click may only START the decode; the images module asks the surface to repaint
        // when it lands, so a second click opens the overlay.
        if !crate::ui::lightbox::open_attachment(cx, window, &store, &image.src, &alt) {
            let _ = crate::ui::images::loaded_render_image(cx, &store, &image.src);
        }
    }

    /// Open the floating alt-text field under an image.
    fn begin_alt_edit(&mut self, block_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.document.block(block_index).cloned() else {
            return;
        };
        let Some(image) = block.image.clone() else {
            return;
        };
        let style = self.text_input_style(13.0, 18.0);
        let editor = cx.entity();
        let submit_editor = editor.clone();
        let escape_editor = editor.clone();
        let blur_editor = editor.clone();
        let input = cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Describe this image (alt text)\u{2026}")
                .on_submit(move |window, cx| {
                    let _ =
                        submit_editor.update(cx, |editor, cx| editor.commit_alt_edit(window, cx));
                })
                .on_escape(move |_window, cx| {
                    let _ = escape_editor.update(cx, |editor, cx| {
                        editor.alt_edit = None;
                        cx.notify();
                    });
                })
                .on_blur(move |window, cx| {
                    let _ = blur_editor.update(cx, |editor, cx| editor.commit_alt_edit(window, cx));
                })
        });
        // The original seeds the field with the caption only (a file-name alt is not a caption).
        let seeded = image::caption_for(&image).unwrap_or_default();
        let _ = input.update(cx, |input, cx| input.set_text(seeded, cx));
        self.alt_edit = Some(AltEditState {
            block_id: block.id,
            input: input.clone(),
        });
        let _ = input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Commit the alt field (Enter / blur), then close it and give the editor its keyboard back.
    fn commit_alt_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.alt_edit.take() else {
            return;
        };
        let value = state.input.read(cx).content().trim().to_string();
        if let Some(index) = self.document.block_index(&state.block_id) {
            if let Some(image) = self
                .document
                .block(index)
                .and_then(|block| block.image.clone())
            {
                let alt = match value.is_empty() {
                    true => None,
                    false => Some(value),
                };
                if alt != image.alt {
                    let mut next = image;
                    next.alt = alt;
                    if self.document.set_image(index, next) {
                        self.after_edit(cx);
                    }
                }
            }
        }
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// Replace an image block's source with a freshly stored attachment; the old bytes stay on disk
    /// (the attachments manager owns deletion), matching how replacing a file never deletes it.
    fn replace_image_source(&mut self, block_id: &str, reference: &str, cx: &mut Context<Self>) {
        let Some(index) = self.document.block_index(block_id) else {
            return;
        };
        let Some(image) = self
            .document
            .block(index)
            .and_then(|block| block.image.clone())
        else {
            return;
        };
        let next = image::replaced_image(&image, reference);
        if self.document.set_image(index, next) {
            self.after_edit(cx);
        }
        if let Some(store) = self.host.store.clone() {
            crate::ui::images::invalidate(cx, &store, &image.src);
            crate::ui::images::prefetch_render_images(cx, &store, &[reference.to_string()]);
        }
    }

    fn text_input_style(&self, font_size: f32, line_height: f32) -> InputStyle {
        InputStyle {
            font_family: crate::theme::UI_FONT.into(),
            font_weight: gpui::FontWeight::NORMAL,
            font_size,
            line_height,
            text_color: self.options.text_1,
            placeholder_color: self.options.text_4,
            selection_color: self.options.accent_selection,
            caret_color: self.options.text_1,
            // The block editor's floating fields (`image-alt-input`, `tb-link-input`,
            // `wiki-tip-input`, picker filter) declare no letter-spacing in editor.css.
            letter_spacing: None,
        }
    }

    /// Show the native file picker and store whatever images were chosen in `Attachments/`.
    fn start_image_picker(&mut self, purpose: ImagePick, cx: &mut Context<Self>) {
        let Some(store) = self.host.store.clone() else {
            return;
        };
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose an image".into()),
        });
        let this = cx.entity().downgrade();
        cx.spawn(
            async move |_weak: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let paths = match receiver.await {
                    Ok(Ok(Some(paths))) => paths,
                    _ => return,
                };
                let store = store.clone();
                let stored = cx
                    .background_executor()
                    .spawn(async move {
                        let mut out: Vec<String> = Vec::new();
                        for path in paths {
                            if !image::is_image_path(&path) {
                                continue;
                            }
                            let Ok(bytes) = std::fs::read(&path) else {
                                continue;
                            };
                            let data = gn_core::types::AttachmentData {
                                name: image::attachment_name(&path),
                                bytes,
                            };
                            if let Ok(reference) = store.write_attachment(data) {
                                out.push(reference);
                            }
                        }
                        out
                    })
                    .await;
                if stored.is_empty() {
                    return;
                }
                let _ = this.update(cx, |editor, cx| match purpose {
                    ImagePick::Insert {
                        anchor,
                        remove_anchor,
                    } => editor.insert_images_after(
                        anchor.as_deref(),
                        remove_anchor.as_deref(),
                        stored,
                        cx,
                    ),
                    ImagePick::Replace { block_id } => {
                        if let Some(reference) = stored.first() {
                            editor.replace_image_source(&block_id, reference, cx);
                        }
                    }
                });
            },
        )
        .detach();
    }

    /// Insert image blocks for stored attachment refs after `anchor`, prefetch their pixels, and
    /// make the first one the block selection so the user sees what arrived.
    fn insert_images_after(
        &mut self,
        anchor: Option<&str>,
        remove_anchor: Option<&str>,
        references: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if references.is_empty() {
            return;
        }
        let depth = anchor
            .and_then(|id| self.document.block_by_id(id))
            .map(|block| block.depth_or_zero())
            .unwrap_or(0);
        let blocks: Vec<Block> = references
            .iter()
            .map(|reference| image::image_block(reference, None, depth))
            .collect();
        let ids = self.document.insert_blocks_after(anchor, blocks);
        if let Some(remove_anchor) = remove_anchor {
            self.document.delete_block_id(remove_anchor);
        }
        if let Some(store) = self.host.store.clone() {
            crate::ui::images::prefetch_render_images(cx, &store, &references);
        }
        // Keep the caret in text: after the inserted pictures when the `/image` trigger line was
        // replaced and the block after it is editable, otherwise in the edited block (the original
        // leaves the caret where it was).
        let after = ids
            .last()
            .and_then(|id| self.document.block_index(id))
            .map(|index| index + 1);
        let fallback = after
            .and_then(|index| {
                self.document
                    .block(index)
                    .map(|block| (index, block.is_editable()))
            })
            .filter(|(_, editable)| *editable)
            .map(|(index, _)| index)
            .or_else(|| {
                ids.last()
                    .and_then(|id| self.document.block_index(id))
                    .and_then(|index| self.document.next_editable_block(index))
            });
        if let Some(index) = fallback {
            let len = self.document.text_of(index).len();
            self.document.set_cursor(Cursor::new(index, len), false);
        }
        self.after_edit(cx);
    }

    /// Paste an image copied to the clipboard (a bitmap, e.g. a screenshot): store it as an
    /// attachment and insert an image block after the caret's block.
    fn paste_clipboard_image(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(store) = self.host.store.clone() else {
            return false;
        };
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let image = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) if !image.bytes.is_empty() => Some(image.clone()),
            _ => None,
        });
        let Some(image) = image else {
            return false;
        };
        let extension = match image.format {
            gpui::ImageFormat::Png => "png",
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            gpui::ImageFormat::Svg => "svg",
            gpui::ImageFormat::Bmp => "bmp",
            gpui::ImageFormat::Tiff => "tiff",
        };
        let data = gn_core::types::AttachmentData {
            name: format!("pasted-image-{}.{extension}", crate::storage::now_ms()),
            bytes: image.bytes,
        };
        let anchor = self.caret_block().map(|(_, id)| id);
        let this = cx.entity().downgrade();
        cx.spawn(
            async move |_weak: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let stored = cx
                    .background_executor()
                    .spawn(async move { store.write_attachment(data).ok() })
                    .await;
                let Some(reference) = stored else {
                    return;
                };
                let _ = this.update(cx, |editor, cx| {
                    editor.insert_images_after(anchor.as_deref(), None, vec![reference], cx);
                });
            },
        )
        .detach();
        true
    }

    /// Files dropped from Finder/the OS: store the images and insert them after the block under the
    /// pointer (or the caret's block when the pointer is over a gap).
    fn drop_external_images(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.host.store.clone() else {
            return;
        };
        let images: Vec<std::path::PathBuf> = paths
            .into_iter()
            .filter(|path| image::is_image_path(path))
            .collect();
        if images.is_empty() {
            return;
        }
        let anchor = self
            .block_index_at_point(position)
            .or_else(|| Some(self.caret().block))
            .and_then(|index| self.document.block(index).map(|block| block.id.clone()));
        let this = cx.entity().downgrade();
        cx.spawn(
            async move |_weak: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let store = store.clone();
                let stored = cx
                    .background_executor()
                    .spawn(async move {
                        let mut out: Vec<String> = Vec::new();
                        for path in images {
                            let Ok(bytes) = std::fs::read(&path) else {
                                continue;
                            };
                            let data = gn_core::types::AttachmentData {
                                name: image::attachment_name(&path),
                                bytes,
                            };
                            if let Ok(reference) = store.write_attachment(data) {
                                out.push(reference);
                            }
                        }
                        out
                    })
                    .await;
                if stored.is_empty() {
                    return;
                }
                let _ = this.update(cx, |editor, cx| {
                    editor.insert_images_after(anchor.as_deref(), None, stored, cx)
                });
            },
        )
        .detach();
    }

    /// The slash menu's Image row: delete the `/image` query text and open the picker; the empty
    /// trigger block is replaced by the first picture (the original's post-pick cleanup).
    fn apply_image_slash(
        &mut self,
        block: usize,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(block_data) = self.document.block(block).cloned() else {
            return;
        };
        let text_len = self.document.text_of(block).len();
        let start = range.start.min(text_len);
        let end = range.end.min(text_len);
        self.document
            .replace_text_range(Cursor::new(block, start), Cursor::new(block, end), "");
        let remaining = self.document.text_of(block);
        let empty_trigger = remaining.trim().is_empty().then(|| block_data.id.clone());
        self.after_edit(cx);
        self.start_image_picker(
            ImagePick::Insert {
                anchor: Some(block_data.id.clone()),
                remove_anchor: empty_trigger,
            },
            cx,
        );
    }

    // =========================================================================================
    // Wiki links: chips, the `[[` picker, following
    // =========================================================================================

    /// The picker's filtered rows (`wikiItemsFor`).
    fn wiki_items(&self) -> Vec<WikiSuggestItem> {
        match &self.wiki_menu {
            Some(menu) => wiki::suggest_items(&menu.query, &self.host.notes, &self.host.note_id),
            None => Vec::new(),
        }
    }

    /// Open the `[[` picker at a trigger anchor (the byte offset of the first `[`).
    fn open_wiki_menu(&mut self, block: usize, anchor: usize) {
        let Some(block) = self.document.block(block) else {
            return;
        };
        let block_id = block.id.clone();
        self.wiki_menu = Some(WikiMenuState {
            block_id,
            anchor,
            query: String::new(),
            active: 0,
        });
        self.slash = None;
        self.block_menu = None;
    }

    fn close_wiki_menu(&mut self) {
        self.wiki_menu = None;
    }

    /// Keep the picker in step with what has been typed since `[[`, or dismiss it
    /// (`syncWikiMenu`): a bracket/newline in the query, a caret back before the trigger, or a
    /// missing trigger all close it.
    fn sync_wiki_after_edit(&mut self) {
        let Some(menu) = self.wiki_menu.clone() else {
            return;
        };
        let Some(index) = menu.block_index(&self.document) else {
            self.wiki_menu = None;
            return;
        };
        let text = self.document.text_of(index);
        let caret = self.document.caret();
        if caret.block != index {
            self.wiki_menu = None;
            return;
        }
        let Some(query) = wiki::live_query(&text, menu.anchor, caret.offset) else {
            self.wiki_menu = None;
            return;
        };
        if query != menu.query {
            if let Some(state) = &mut self.wiki_menu {
                state.query = query;
                state.active = 0;
            }
        }
    }

    /// Apply the highlighted `[[` row: replace exactly `[[` + query with `[[target]]`.
    fn apply_wiki_item(&mut self, item: WikiSuggestItem, cx: &mut Context<Self>) {
        let Some(state) = self.wiki_menu.take() else {
            return;
        };
        let Some(index) = state.block_index(&self.document) else {
            cx.notify();
            return;
        };
        let target = wiki::insert_target(&item, &self.host.notes);
        if target.is_empty() {
            cx.notify();
            return;
        }
        let text = self.document.text_of(index);
        let start = state.anchor.min(text.len());
        let end = (state.anchor + 2 + state.query.len()).min(text.len());
        if text.get(start..start + 2) != Some("[[") {
            cx.notify();
            return;
        }
        let literal = wiki::link_text(&target);
        self.document.replace_text_range(
            Cursor::new(index, start),
            Cursor::new(index, end),
            &literal,
        );
        let caret_at = start + literal.len();
        self.document
            .set_cursor(Cursor::new(index, caret_at), false);
        self.after_edit(cx);
    }

    fn apply_active_wiki_item(&mut self, cx: &mut Context<Self>) {
        let items = self.wiki_items();
        let active = self.wiki_menu.as_ref().map(|menu| menu.active).unwrap_or(0);
        if let Some(item) = items
            .get(active.min(items.len().saturating_sub(1)))
            .cloned()
        {
            self.apply_wiki_item(item, cx);
        } else {
            self.wiki_menu = None;
            cx.notify();
        }
    }

    /// Follow a `[[link]]` at a byte offset (⌘-click / plain click on a chip / ⌘↵).
    fn follow_wiki_link_at(&mut self, block: usize, offset: usize, cx: &mut Context<Self>) -> bool {
        let Some(block_data) = self.document.block(block) else {
            return false;
        };
        if block_data.block_type == BlockType::Code {
            return false;
        }
        let text = self.document.text_of(block);
        let Some(target) = wiki::link_target_at(&text, offset) else {
            return false;
        };
        let Some(callback) = self.host.on_open_wiki.clone() else {
            return false;
        };
        callback(&target, cx);
        true
    }

    /// ⌘↵ on a `[[link]]` under the caret follows it — the keyboard twin of ⌘-click.
    fn follow_wiki_link_at_caret(&mut self, cx: &mut Context<Self>) -> bool {
        let caret = self.caret();
        self.follow_wiki_link_at(caret.block, caret.offset, cx)
    }

    // =========================================================================================
    // Code blocks: hover toolbar, language picker, Copy
    // =========================================================================================

    /// The code block under the pointer, whose toolbar is showing.
    fn hovered_code_index(&self) -> Option<usize> {
        self.hover_code
            .as_ref()
            .and_then(|id| self.document.block_index(id))
    }

    /// Copy a code block's raw text (`onCopyCode` → `inlineHtmlToCodeText(block.html)`) and give the
    /// original's feedback: a transient "Copied" toast. `persistent` is the debug harness's capture
    /// variant — a real copy lets the toast fade after 2.2s.
    fn copy_code_block(&mut self, index: usize, persistent: bool, cx: &mut Context<Self>) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        if block.block_type != BlockType::Code {
            return;
        }
        let text = code::copy_text(block);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(code::COPIED_MESSAGE, persistent, cx);
    }

    /// Show the transient toast (`onCopyCode`'s feedback). `persistent` leaves it up for the debug
    /// harness's captures; a real one hides itself after 2.2s (the original's toast timer).
    fn show_toast(&mut self, message: impl Into<String>, persistent: bool, cx: &mut Context<Self>) {
        if !persistent {
            self.toast_generation = self.toast_generation.wrapping_add(1);
        }
        let generation = self.toast_generation;
        self.toast = Some(ToastState {
            message: message.into(),
            generation,
        });
        if !persistent {
            let this = cx.entity().downgrade();
            cx.spawn(
                async move |_weak: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_millis(2200));
                    timer.await;
                    let _ = this.update(cx, |editor, cx| {
                        if editor
                            .toast
                            .as_ref()
                            .is_some_and(|toast| toast.generation == generation)
                        {
                            editor.toast = None;
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        cx.notify();
    }

    /// The language picker's filtered rows (`PickerMenu`'s filterable list).
    fn language_picker_items(&self) -> Vec<&'static code::LanguageOption> {
        match &self.language_picker {
            Some(picker) => code::filter_languages(&picker.query),
            None => Vec::new(),
        }
    }

    /// Open the language picker for a code block, anchored to the button that asked
    /// (`onPickLanguage`).
    fn open_language_picker(
        &mut self,
        index: usize,
        anchor: MenuAnchor,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        if block.block_type != BlockType::Code {
            return;
        }
        self.language_picker = Some(LanguagePickerState {
            block_id: block.id.clone(),
            anchor,
            query,
            active: 0,
        });
        self.hover_code = Some(block.id.clone());
        self.slash = None;
        self.block_menu = None;
        self.wiki_menu = None;
        cx.notify();
    }

    fn close_language_picker(&mut self, cx: &mut Context<Self>) {
        if self.language_picker.take().is_some() {
            cx.notify();
        }
    }

    /// Apply a picked language to the picker's block: `None` for Plain text (empty info string).
    fn apply_language(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        let Some(picker) = self.language_picker.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&picker.block_id) else {
            cx.notify();
            return;
        };
        self.hover_code = Some(picker.block_id);
        if self.document.set_block_language(index, value) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Keys the open language picker consumes: arrows walk the filtered rows, Enter/Tab apply,
    /// Escape dismisses, Backspace edits the filter. Ordinary text is redirected into the filter
    /// from the platform insert funnel ([`Self::insert_into_language_filter`]).
    fn on_language_picker_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let count = self.language_picker_items().len();
        match key {
            "up" | "down" => {
                if let Some(picker) = &mut self.language_picker {
                    if count > 0 {
                        picker.active = if key == "up" {
                            (picker.active + count - 1) % count
                        } else {
                            (picker.active + 1) % count
                        };
                    }
                }
                cx.notify();
                true
            }
            "enter" | "tab" => {
                let items = self.language_picker_items();
                let index = self
                    .language_picker
                    .as_ref()
                    .map(|picker| picker.active)
                    .unwrap_or(0);
                if let Some(option) = items.get(index.min(items.len().saturating_sub(1))) {
                    let value = code::language_value(option);
                    self.apply_language(value, cx);
                } else {
                    self.close_language_picker(cx);
                }
                true
            }
            "escape" => {
                self.close_language_picker(cx);
                true
            }
            "backspace" => {
                if let Some(picker) = &mut self.language_picker {
                    picker.query.pop();
                    picker.active = 0;
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// A printable character typed while the picker is up filters its list (the original's filter
    /// field has focus, so typing goes there rather than into the code).
    fn insert_into_language_filter(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(picker) = &mut self.language_picker else {
            return false;
        };
        picker.query.push_str(text);
        picker.active = 0;
        cx.notify();
        true
    }

    // =========================================================================================
    // Heading anchors + callout kind (the block-level controls the original hangs an editor or a
    // picker off) and the image resize gesture
    // =========================================================================================

    /// The heading whose `{#id}` control is under a window position, with the control's rect.
    fn heading_anchor_at_point(&self, position: Point<Pixels>) -> Option<(usize, Bounds<Pixels>)> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        let block = layout.heading_anchor_at(local)?;
        let rect = layout.heading_anchor_rect(block)?;
        Some((block.index, rect))
    }

    /// The callout whose icon is under a window position, with the button's rect.
    fn callout_icon_at_point(&self, position: Point<Pixels>) -> Option<(usize, Bounds<Pixels>)> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        let block = layout.callout_icon_at(local)?;
        let rect = layout.callout_icon_rect(block)?;
        Some((block.index, rect))
    }

    /// Open the `{#id}` editor for a heading (`onEditAnchor`), hanging the card under `anchor`.
    fn open_anchor_editor(
        &mut self,
        index: usize,
        anchor: tip::TipAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        if block.block_type.heading_level().is_none() {
            return;
        }
        let block_id = block.id.clone();
        let original = block.heading_anchor.clone();
        let style = self.text_input_style(14.0, 18.0);
        let editor = cx.entity();
        let submit_editor = editor.clone();
        let escape_editor = editor.clone();
        let blur_editor = editor.clone();
        let input = cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("anchor-id")
                .on_submit(move |window, cx| {
                    let _ = submit_editor
                        .update(cx, |editor, cx| editor.commit_anchor_edit(true, window, cx));
                    cx.stop_propagation();
                })
                .on_escape(move |window, cx| {
                    let _ = escape_editor
                        .update(cx, |editor, cx| editor.cancel_anchor_edit(window, cx));
                    cx.stop_propagation();
                })
                .on_blur(move |window, cx| {
                    let _ = blur_editor.update(cx, |editor, cx| {
                        editor.commit_anchor_edit(false, window, cx)
                    });
                })
        });
        let seed = anchor::editor_seed(original.as_deref());
        let _ = input.update(cx, |field, cx| {
            field.set_text(seed, cx);
            // The original selects the field's contents on placement; a `requestAnimationFrame` is
            // not needed here because the port focuses the real field directly.
            field.select_all(cx);
            field.focus(window, cx);
        });
        self.close_menus();
        self.anchor_edit = Some(AnchorEditState {
            block_id,
            original,
            anchor,
            input,
        });
        self.anchor_rect_local = None;
        cx.notify();
    }

    /// Save the anchor field (`Enter`, a click elsewhere, or a blur) and close the card. The typed
    /// text goes through [`anchor::anchor_suffix`], so an unchanged set keeps the line's spelling.
    fn commit_anchor_edit(
        &mut self,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.anchor_edit.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&state.block_id) else {
            cx.notify();
            return;
        };
        let value = state.input.read(cx).content().to_string();
        let next = anchor::anchor_suffix(&value, state.original.as_deref());
        let changed = self.document.set_block_heading_anchor(index, next);
        if from_keyboard {
            // `fromKeyboard`'s focus request: Enter hands the keyboard back at the heading's end.
            let len = self.document.text_of_cached(index).len();
            self.document.set_cursor(Cursor::new(index, len), false);
            self.focus_handle.focus(window);
        }
        // A click-away commit deliberately keeps whatever focus the click moved (`fromKeyboard`
        // false): it must not pull the keyboard back into the editor.
        if changed {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Escape / the card's own close: drop the draft and keep the heading exactly as it was.
    fn cancel_anchor_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.anchor_edit.take() else {
            return;
        };
        let index = self.document.block_index(&state.block_id);
        if let Some(index) = index {
            let len = self.document.text_of_cached(index).len();
            self.document.set_cursor(Cursor::new(index, len), false);
        }
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// The rows the open callout picker shows (`CALLOUT_ITEMS`, or a YFM container's smaller set).
    fn callout_picker_items(&self) -> Vec<callout::PickerItem> {
        let Some(picker) = &self.callout_picker else {
            return Vec::new();
        };
        let yfm_note = self
            .document
            .block_by_id(&picker.block_id)
            .and_then(|block| block.yfm.as_ref())
            .is_some_and(|yfm| yfm.kind == gn_core::block_model::YfmKind::Note);
        callout::picker_items(yfm_note)
    }

    /// Open the callout-kind picker, anchored to the icon that asked (`onPickCalloutKind`).
    fn open_callout_picker(
        &mut self,
        index: usize,
        anchor: MenuAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        if block.block_type != BlockType::Callout {
            return;
        }
        let yfm_note = block
            .yfm
            .as_ref()
            .is_some_and(|yfm| yfm.kind == gn_core::block_model::YfmKind::Note);
        let items = callout::picker_items(yfm_note);
        let current = callout::current_index(&items, block.callout_kind.as_deref());
        self.callout_picker = Some(CalloutPickerState {
            block_id: block.id.clone(),
            anchor,
            active: current,
        });
        self.hover_callout = Some(block.id.clone());
        // One floating surface at a time: the callout icon must not sit under a link tip that was
        // already open when the pointer came here.
        self.close_menus();
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn close_callout_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.callout_picker.take().is_some() {
            self.focus_handle.focus(window);
            cx.notify();
        }
    }

    /// Keys the open callout picker consumes: arrows walk the rows, Enter/Tab applies, Escape
    /// dismisses. It has no filter box, so every other key is swallowed (the picker owns the
    /// interaction; typing must not land in the note underneath).
    fn on_callout_picker_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let count = self.callout_picker_items().len();
        match key {
            "up" | "down" => {
                if let Some(picker) = &mut self.callout_picker {
                    if count > 0 {
                        picker.active = if key == "up" {
                            (picker.active + count - 1) % count
                        } else {
                            (picker.active + 1) % count
                        };
                    }
                }
                cx.notify();
                true
            }
            "enter" | "tab" => {
                let items = self.callout_picker_items();
                let active = self
                    .callout_picker
                    .as_ref()
                    .map(|picker| picker.active)
                    .unwrap_or(0);
                if let Some(item) = items.get(active.min(items.len().saturating_sub(1))) {
                    self.apply_callout_kind(item.value, cx);
                } else {
                    self.callout_picker = None;
                    cx.notify();
                }
                true
            }
            "escape" => {
                self.callout_picker = None;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Apply a picked callout kind to the picker's block (one structural undo step).
    fn apply_callout_kind(&mut self, value: &'static str, cx: &mut Context<Self>) {
        let Some(picker) = self.callout_picker.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&picker.block_id) else {
            cx.notify();
            return;
        };
        self.hover_callout = Some(picker.block_id);
        if self
            .document
            .set_callout_kind(index, Some(value.to_string()))
        {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    // ----- image drag-resize (`AttachmentImage.onResizeDown`) ------------------------------

    /// The resize grip under a window position: (block index, laid-out width, column cap).
    fn image_resize_handle_at(&self, position: Point<Pixels>) -> Option<(usize, f32, f32)> {
        let local = self.local_point(position)?;
        let layout = self.layout.as_ref()?;
        let block = layout.image_resize_at(local)?;
        let image = block.image?;
        Some((
            block.index,
            f32::from(image.width),
            f32::from(block.text_width),
        ))
    }

    /// Begin the resize gesture on the grip. The image's width is previewed by the layout, not
    /// written, so the whole gesture is one document edit.
    fn start_image_resize(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        width: f32,
        column_width: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        let block_id = block.id.clone();
        self.close_menus();
        self.block_selection = None;
        self.is_selecting = false;
        self.hover_image = Some(block_id.clone());
        self.hover_image_grip = Some(block_id.clone());
        self.image_resize = Some(ImageResizeState {
            block_id,
            start_x: f32::from(position.x),
            start_width: width,
            column_width,
            width: None,
        });
        cx.notify();
    }

    /// Track the pointer during a resize: past the shared slop the image follows it 1:1, clamped to
    /// `[MIN_WIDTH, column]`.
    fn update_image_resize(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(state) = &mut self.image_resize else {
            return;
        };
        let delta = f32::from(position.x) - state.start_x;
        // Once the drag has started it stays started even if the pointer travels back through the
        // slop (the original's `moved` flag gates only the first move).
        let width = match state.width {
            None => image::resize_width(state.start_width, delta, state.column_width),
            Some(_) => Some(image::resize_width_1to1(
                state.start_width,
                delta,
                state.column_width,
            )),
        };
        let Some(width) = width else {
            return;
        };
        if state.width != Some(width) {
            state.width = Some(width);
            cx.notify();
        }
    }

    /// End the gesture: a click below the slop writes nothing; a drag commits one width.
    fn finish_image_resize(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.image_resize.take() else {
            return;
        };
        self.hover_image_grip = None;
        let Some(width) = state.width else {
            cx.notify();
            return;
        };
        let Some(index) = self.document.block_index(&state.block_id) else {
            cx.notify();
            return;
        };
        let Some(image) = self
            .document
            .block(index)
            .and_then(|block| block.image.clone())
        else {
            cx.notify();
            return;
        };
        let committed = Some(image::committed_width(width));
        // A drag that returns to the image's own width is not an edit — it must not leave an undo
        // step (or a `=Wx` suffix) behind.
        if image.width == committed && image.height.is_none() {
            cx.notify();
            return;
        }
        let mut next = image;
        next.width = committed;
        // The ratio follows the width; a stale height would letterbox the picture on reload.
        next.height = None;
        if self.document.set_image(index, next) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    /// Abandon a resize (Escape): the document was never touched, so there is nothing to undo.
    fn cancel_image_resize(&mut self, cx: &mut Context<Self>) {
        if self.image_resize.take().is_some() {
            self.hover_image_grip = None;
            cx.notify();
        }
    }

    // =========================================================================================
    // Wiki-link tip (WikiLinkTip.tsx + the tip logic in Editor.tsx)
    // =========================================================================================

    /// The block text and spans the caret's link is in, if the caret sits inside/against one.
    fn link_tip_candidate(&mut self) -> Option<(usize, String, decorate::WikiLinkSpan)> {
        // One floating surface at a time: while a menu, the ⌘K card or a block selection owns the
        // interaction there is no caret in the note to hang a tip from.
        if self.block_selection.is_some()
            || self.table_edit.is_some()
            || self.slash.is_some()
            || self.wiki_menu.is_some()
            || self.block_menu.is_some()
            || self.link_editor.is_some()
            || self.alt_edit.is_some()
            || self.drag.is_some()
            || self.language_picker.is_some()
            || self.callout_picker.is_some()
            || self.anchor_edit.is_some()
            || self.image_resize.is_some()
        {
            return None;
        }
        let selection = self.document.selection();
        let (start, end) = selection.normalized();
        // The original requires a collapsed caret: a selection inside a link is text editing, not a
        // link action.
        if start != end {
            return None;
        }
        let index = start.block;
        let block = self.document.block(index)?;
        if !block.is_editable() || block.block_type == BlockType::Code {
            return None;
        }
        let text = self.document.text_of(index);
        let span = decorate::wiki_spans(&text)
            .into_iter()
            .find(|span| start.offset >= span.range.start && start.offset <= span.range.end)?;
        Some((index, text, span))
    }

    /// The tip's state from the live caret: the link's range and its first line's rectangle in
    /// document coordinates (the original measures the chip's `getBoundingClientRect`).
    fn compute_link_tip(&mut self) -> Option<LinkTipState> {
        let (index, _text, span) = self.link_tip_candidate()?;
        let block = self.document.block(index)?;
        let layout = self.layout.as_ref()?;
        let block_layout = layout.block(index)?;
        let shaped = block_layout.text.as_ref()?;
        let origin = block_layout.text_origin(layout);
        let point = shaped.caret_point(span.range.start);
        let x = origin.x + point.x;
        let top = origin.y + point.y;
        let bottom = top + shaped.line_height;
        let broken = wiki::is_broken(&span.target, &self.host.notes, &self.host.note_id);
        Some(LinkTipState {
            block_id: block.id.clone(),
            start: span.range.start,
            end: span.range.end,
            inner: span.inner,
            target: span.target,
            x: f32::from(x),
            top: f32::from(top),
            bottom: f32::from(bottom),
            broken,
        })
    }

    /// Keep the tip in step with the caret (`selectionchange`'s job in the original): shown when the
    /// caret sits inside/against a `[[link]]` and no field is open, hidden otherwise. Returns whether
    /// the state changed, so the caller can ask for one more frame (the anchor is measured from the
    /// previous frame's layout, and a fresh layout may place it slightly differently).
    fn sync_link_tip(&mut self, focused: bool) -> bool {
        // The popup's own field owns the keyboard: the tip must not move or close under it.
        if self.tip_edit.is_some() {
            return false;
        }
        // The original's tip follows the selection inside a focused contenteditable; a blurred
        // editor has no live caret to hang it from.
        let next = focused.then(|| self.compute_link_tip()).flatten();
        if next == self.link_tip {
            return false;
        }
        self.link_tip = next;
        true
    }

    fn close_link_tip(&mut self) -> bool {
        let had = self.link_tip.is_some() || self.tip_edit.is_some();
        self.link_tip = None;
        self.tip_edit = None;
        self.tip_rect_local = None;
        had
    }

    /// Escape from the actions row: close the tip, keep the caret where it is (the task's Esc
    /// contract; a second Escape steps the editor's own dismissal ladder).
    fn escape_link_tip(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tip_edit.is_some() {
            // The field's own Escape action runs first; this is the fallback for the row below it.
            self.tip_edit = None;
            cx.notify();
            return true;
        }
        if self.link_tip.is_some() {
            self.close_link_tip();
            cx.notify();
            return true;
        }
        false
    }

    /// "Open": follow the link through the host (which creates the note when it does not exist —
    /// the broken-link case is the same action, as in the original).
    fn open_link_tip(&mut self, cx: &mut Context<Self>) {
        let Some(tip) = self.link_tip.take() else {
            return;
        };
        self.tip_edit = None;
        if let Some(callback) = self.host.on_open_wiki.clone() {
            callback(&tip.target, cx);
        }
        cx.notify();
    }

    /// Open the tip's own field: the display-text editor or the note search, seeded like the
    /// original and given the keyboard.
    fn begin_tip_edit(&mut self, kind: TipEditKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tip) = self.link_tip.clone() else {
            return;
        };
        let style = self.text_input_style(13.0, 18.0);
        let placeholder = match kind {
            TipEditKind::Text => tip::note_name(&tip.inner),
            TipEditKind::Note => String::new(),
        };
        let seed = match kind {
            TipEditKind::Text => tip::edit_text_seed(&tip.inner),
            TipEditKind::Note => tip::note_name(&tip.inner),
        };
        let is_note = kind == TipEditKind::Note;
        let editor = cx.entity();
        let submit_editor = editor.clone();
        let escape_editor = editor.clone();
        let blur_editor = editor.clone();
        let change_editor = editor.clone();
        let input = cx.new(|cx| {
            let mut field = TextInput::new(style, cx).placeholder(placeholder);
            if is_note {
                field = field.on_change(move |text, cx| {
                    let _ =
                        change_editor.update(cx, |editor, cx| editor.on_tip_note_query(text, cx));
                });
            }
            field
                .on_submit(move |window, cx| {
                    let _ = submit_editor.update(cx, |editor, cx| match kind {
                        TipEditKind::Text => editor.commit_tip_text(window, cx),
                        TipEditKind::Note => editor.commit_tip_note(window, cx),
                    });
                    cx.stop_propagation();
                })
                .on_escape(move |window, cx| {
                    let _ =
                        escape_editor.update(cx, |editor, cx| editor.cancel_tip_edit(window, cx));
                    cx.stop_propagation();
                })
                .on_blur(move |_window, cx| {
                    let _ = blur_editor.update(cx, |editor, cx| editor.on_tip_field_blur(cx));
                })
        });
        let _ = input.update(cx, |field, cx| {
            field.set_text(seed, cx);
            if is_note {
                // Change note opens with the name selected so typing replaces it at once.
                field.select_all(cx);
            }
            field.focus(window, cx);
        });
        self.tip_edit = Some(match kind {
            TipEditKind::Text => TipEditState::Text { input },
            TipEditKind::Note => TipEditState::Note { input, index: 0 },
        });
        cx.notify();
    }

    /// The note-search rows for the field's live query (the same ranking as the `[[` picker).
    fn tip_note_rows(&self, cx: &App) -> Vec<WikiSuggestItem> {
        let Some(TipEditState::Note { input, .. }) = &self.tip_edit else {
            return Vec::new();
        };
        let query = input.read(cx).content().to_string();
        tip::note_search_rows(&query, &self.host.notes, &self.host.note_id)
    }

    /// A keystroke while the note search has focus: arrows walk the highlighted row.
    fn on_tip_note_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let count = self.tip_note_rows(cx).len();
        match key {
            "up" | "down" => {
                if let Some(TipEditState::Note { index, .. }) = &mut self.tip_edit {
                    if count > 0 {
                        *index = if key == "up" {
                            (*index + count - 1) % count
                        } else {
                            (*index + 1) % count
                        };
                    }
                }
                cx.notify();
                true
            }
            "enter" => {
                // Normally the TextInput's Submit action commits first; this is the fallback.
                let rows = self.tip_note_rows(cx);
                let active = match &self.tip_edit {
                    Some(TipEditState::Note { index, .. }) => *index,
                    _ => 0,
                };
                if let Some(item) = rows.get(active.min(rows.len().saturating_sub(1))).cloned() {
                    self.pick_tip_note(item, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Key-down listener for the tip popup itself (bubbles from the field).
    fn on_tip_field_key(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        if self.tip_edit.is_some() && self.on_tip_note_key(&key, cx) {
            cx.stop_propagation();
        }
    }

    /// The note-search field changed: re-rank and highlight the first row (the original resets its
    /// index on every keystroke).
    fn on_tip_note_query(&mut self, _text: &str, cx: &mut Context<Self>) {
        if let Some(TipEditState::Note { index, .. }) = &mut self.tip_edit {
            *index = 0;
        }
        cx.notify();
    }

    /// The field lost focus (a click elsewhere): close it, as the original's `onBlur`.
    fn on_tip_field_blur(&mut self, cx: &mut Context<Self>) {
        if self.tip_edit.take().is_some() {
            cx.notify();
        }
    }

    /// Escape/close the field without changing the link, giving the keyboard back to the note with
    /// the caret on the link's trailing edge (`returnToLink`).
    fn cancel_tip_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tip_edit = None;
        if let Some(tip) = self.link_tip.clone() {
            self.return_to_link(&tip, window);
        }
        cx.notify();
    }

    fn commit_tip_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(TipEditState::Text { input }) = self.tip_edit.take() else {
            return;
        };
        let Some(tip) = self.link_tip.clone() else {
            return;
        };
        let value = input.read(cx).content().to_string();
        let literal = tip::edit_text_literal(&tip.inner, &value);
        self.replace_wiki_link(&literal, cx);
        self.focus_handle.focus(window);
    }

    fn commit_tip_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.tip_note_rows(cx);
        let active = match &self.tip_edit {
            Some(TipEditState::Note { index, .. }) => *index,
            _ => 0,
        };
        let Some(item) = rows.get(active.min(rows.len().saturating_sub(1))).cloned() else {
            return;
        };
        self.pick_tip_note(item, cx);
        self.focus_handle.focus(window);
    }

    /// A picked note-search row: re-point the link keeping its display text (`repointLink`).
    fn pick_tip_note(&mut self, item: WikiSuggestItem, cx: &mut Context<Self>) {
        let Some(tip) = self.link_tip.clone() else {
            return;
        };
        let target = tip::picked_target(&item, &self.host.notes);
        let literal = tip::repoint_literal(&tip.inner, &target);
        self.tip_edit = None;
        self.replace_wiki_link(&literal, cx);
    }

    /// Replace the tip's whole `[[…]]` run with `replacement`, leaving the caret after it. The
    /// replacement is re-validated against the live text so a popup left open while the block
    /// changed under it can never splice stale offsets (`replaceWikiLink`).
    fn replace_wiki_link(&mut self, replacement: &str, cx: &mut Context<Self>) {
        let Some(tip) = self.link_tip.take() else {
            self.tip_edit = None;
            return;
        };
        self.tip_edit = None;
        let Some(index) = self.document.block_index(&tip.block_id) else {
            cx.notify();
            return;
        };
        let text = self.document.text_of(index);
        let Some(range) = tip::live_span(&text, tip.start, &tip.inner) else {
            cx.notify();
            return;
        };
        self.document.replace_text_range(
            Cursor::new(index, range.start),
            Cursor::new(index, range.end),
            replacement,
        );
        let caret = (range.start + replacement.len()).min(self.document.text_of(index).len());
        self.document.set_cursor(Cursor::new(index, caret), false);
        self.after_edit(cx);
    }

    /// Give the keyboard back to the note with the caret just after the link (`returnToLink`).
    fn return_to_link(&mut self, tip: &LinkTipState, window: &mut Window) {
        let Some(index) = self.document.block_index(&tip.block_id) else {
            return;
        };
        let len = self.document.text_of(index).len();
        self.document
            .set_cursor(Cursor::new(index, tip.end.min(len)), false);
        self.focus_handle.focus(window);
        self.table_edit = None;
    }

    // =========================================================================================
    // Ordinary link tip (`[text](url)` — the original's `anchorTip`)
    // =========================================================================================

    /// The ordinary link the caret is in, and its first line's rectangle (the original measures the
    /// `<a>`'s `getBoundingClientRect`).
    fn url_tip_candidate(&mut self) -> Option<UrlTipState> {
        // One floating surface at a time, and the wiki tip wins its own link kind.
        if self.block_selection.is_some()
            || self.table_edit.is_some()
            || self.slash.is_some()
            || self.wiki_menu.is_some()
            || self.block_menu.is_some()
            || self.link_editor.is_some()
            || self.alt_edit.is_some()
            || self.drag.is_some()
            || self.tip_edit.is_some()
            || self.language_picker.is_some()
            || self.callout_picker.is_some()
            || self.anchor_edit.is_some()
            || self.image_resize.is_some()
            || self.link_tip.is_some()
        {
            return None;
        }
        let selection = self.document.selection();
        let (start, end) = selection.normalized();
        if start != end || start.block >= self.document.block_count() {
            return None;
        }
        let index = start.block;
        let (block_id, editable, block_type) = {
            let block = self.document.block(index)?;
            (block.id.clone(), block.is_editable(), block.block_type)
        };
        if !editable || block_type == BlockType::Code {
            return None;
        }
        let doc = self.document.inline_doc(index);
        let span = link::link_at(&doc, start.offset)?;
        if span.href.trim().is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let block_layout = layout.block(index)?;
        let shaped = block_layout.text.as_ref()?;
        let origin = block_layout.text_origin(layout);
        let first = shaped.caret_point(span.range.start);
        let last_offset = if span.range.end > span.range.start {
            span.range.end - 1
        } else {
            span.range.start
        };
        let last = shaped.caret_point(last_offset);
        let x = origin.x + first.x;
        let top = origin.y + first.y;
        let bottom = origin.y + last.y + shaped.line_height;
        Some(UrlTipState {
            block_id,
            range: span.range,
            href: span.href,
            x: f32::from(x),
            top: f32::from(top),
            bottom: f32::from(bottom),
        })
    }

    /// Keep the link tip in step with the caret (the original's `selectionchange`): shown when the
    /// caret sits inside/against a `[text](url)`, hidden otherwise.
    fn sync_url_tip(&mut self, focused: bool) -> bool {
        if self.tip_edit.is_some() || self.anchor_edit.is_some() || self.callout_picker.is_some() {
            return false;
        }
        let next = focused.then(|| self.url_tip_candidate()).flatten();
        if next == self.url_tip {
            return false;
        }
        self.url_tip = next;
        true
    }

    fn close_url_tip(&mut self) -> bool {
        let had = self.url_tip.is_some();
        self.url_tip = None;
        self.url_tip_rect_local = None;
        had
    }

    /// "Open": hand an external URL to the browser (relative attachment links are a shell concern
    /// the port does not have an action for here).
    fn open_url_tip_link(&mut self, cx: &mut Context<Self>) {
        let Some(tip) = self.url_tip.take() else {
            return;
        };
        if link::is_external_url(&tip.href) {
            cx.open_url(&tip.href);
        }
        cx.notify();
    }

    /// "Edit": select the whole link and open the ⌘K card on it (`selectAnchor` + `linkRequest`).
    fn edit_url_tip_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tip) = self.url_tip.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&tip.block_id) else {
            cx.notify();
            return;
        };
        self.document.set_selection(Selection {
            anchor: Cursor::new(index, tip.range.start),
            focus: Cursor::new(index, tip.range.end),
        });
        self.open_link_editor(window, cx);
    }

    /// "Unlink": strip the link markup, keep its words (`unlinkAnchor`).
    fn remove_url_tip_link(&mut self, cx: &mut Context<Self>) {
        let Some(tip) = self.url_tip.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&tip.block_id) else {
            cx.notify();
            return;
        };
        self.document
            .set_cursor(Cursor::new(index, tip.range.start), false);
        if self.document.set_link_range(index, tip.range.clone(), None) {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
    }

    // =========================================================================================
    // The ⌘K link card
    // =========================================================================================

    /// ⌘K: open the link card for the link under the caret, or for the current text selection.
    fn open_link_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (start, end) = self.document.selection().normalized();
        let Some(link) = self.document.link_target() else {
            // No link: wrap the selection, so an empty/cross-block selection has nothing to do.
            if start == end || start.block != end.block {
                return false;
            }
            let Some(block) = self.document.block(start.block) else {
                return false;
            };
            if block.block_type == BlockType::Code {
                return false;
            }
            let block_id = block.id.clone();
            self.show_link_card(block_id, start.offset..end.offset, None, window, cx);
            return true;
        };
        let Some(block) = self.document.block(start.block) else {
            return false;
        };
        let block_id = block.id.clone();
        self.show_link_card(block_id, link.range.clone(), Some(link.href), window, cx);
        true
    }

    fn show_link_card(
        &mut self,
        block_id: String,
        range: std::ops::Range<usize>,
        href: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let style = self.text_input_style(13.0, 18.0);
        let editor = cx.entity();
        let submit_editor = editor.clone();
        let escape_editor = editor.clone();
        let input = cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Paste link")
                .on_submit(move |window, cx| {
                    let _ =
                        submit_editor.update(cx, |editor, cx| editor.save_link_card(window, cx));
                })
                .on_escape(move |window, cx| {
                    let _ =
                        escape_editor.update(cx, |editor, cx| editor.cancel_link_card(window, cx));
                })
        });
        let existing = href.is_some();
        if let Some(href) = href {
            let _ = input.update(cx, |input, cx| input.set_text(href, cx));
        }
        self.link_editor = Some(LinkEditorState {
            block_id,
            range,
            existing,
            input: input.clone(),
        });
        let _ = input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(cx);
        });
        cx.notify();
    }

    /// The link card's field value, normalised; `None` while the card is not open.
    fn link_card_href(&self, cx: &App) -> Option<String> {
        let state = self.link_editor.as_ref()?;
        Some(link::normalize_href(state.input.read(cx).content()))
    }

    /// Enter in the link card: wrap the selection, or re-point the existing link.
    fn save_link_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.link_editor.take() else {
            return;
        };
        let value = state.input.read(cx).content().trim().to_string();
        let href = link::href_from_field(&value);
        let Some(index) = self.document.block_index(&state.block_id) else {
            cx.notify();
            return;
        };
        let changed = match state.existing {
            true => self
                .document
                .set_link_range(index, state.range.clone(), href.as_deref()),
            false => match &href {
                Some(href) => self.document.apply_link(href),
                // An empty field on a fresh selection leaves the text unlinked.
                None => false,
            },
        };
        self.document
            .set_cursor(Cursor::new(index, state.range.end), false);
        if changed {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
        self.focus_handle.focus(window);
    }

    fn cancel_link_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link_editor = None;
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// "Remove link" in the card: strip the link markup, keep the text.
    fn remove_link_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.link_editor.take() else {
            return;
        };
        let Some(index) = self.document.block_index(&state.block_id) else {
            cx.notify();
            return;
        };
        let changed = self
            .document
            .set_link_range(index, state.range.clone(), None);
        self.document
            .set_cursor(Cursor::new(index, state.range.start), false);
        if changed {
            self.after_edit(cx);
        } else {
            cx.notify();
        }
        self.focus_handle.focus(window);
    }

    /// "Open" in the card: hand an external URL to the browser (attachments are a shell concern).
    fn open_link_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(href) = self.link_card_href(cx) else {
            return;
        };
        if link::is_external_url(&href) {
            cx.open_url(&href);
        }
        self.cancel_link_card(window, cx);
    }

    // =========================================================================================
    // Table cells
    // =========================================================================================

    fn table_edit_index(&self) -> Option<usize> {
        let state = self.table_edit.as_ref()?;
        state.block_index(&self.document)
    }

    /// The plain text of the focused cell.
    fn table_cell_text(&self, index: usize, pos: CellPos) -> String {
        table_cell_plain_text(&self.document, index, pos)
    }

    /// Start (or move) cell editing at `pos`.
    fn begin_table_edit(
        &mut self,
        index: usize,
        pos: CellPos,
        cursor: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.document.block(index) else {
            return;
        };
        let block_id = block.id.clone();
        let shape = self
            .document
            .table_data(index)
            .map(table::shape)
            .unwrap_or(TableShape {
                rows: 1,
                columns: 1,
            });
        let pos = CellPos {
            row: pos.row.min(shape.rows.saturating_sub(1)),
            column: pos.column.min(shape.columns.saturating_sub(1)),
        };
        let len = self.table_cell_text(index, pos).len();
        self.table_edit = Some(TableEditState {
            block_id,
            pos,
            cursor: cursor.min(len),
            marked: None,
        });
        self.document.set_cursor(Cursor::new(index, 0), false);
        self.block_selection = None;
        self.wiki_menu = None;
        self.slash = None;
        self.block_menu = None;
        cx.notify();
    }

    fn exit_table_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.table_edit.take() {
            if let Some(index) = self.document.block_index(&state.block_id) {
                self.document.set_cursor(Cursor::new(index, 0), false);
            }
        }
        cx.notify();
    }

    /// Move the cell caret to another cell, keeping the edit alive.
    fn focus_table_cell(
        &mut self,
        index: usize,
        pos: CellPos,
        edge: TableFocusEdge,
        cx: &mut Context<Self>,
    ) {
        let len = self.table_cell_text(index, pos).len();
        let cursor = match edge {
            TableFocusEdge::Start => 0,
            TableFocusEdge::End => len,
        };
        self.begin_table_edit(index, pos, cursor, cx);
    }

    /// Route the keyboard while a table cell is being edited. Returns whether the key was used.
    fn on_table_key(&mut self, key: &str, shift: bool, cmd: bool, cx: &mut Context<Self>) -> bool {
        let Some(state) = self.table_edit.clone() else {
            return false;
        };
        let Some(index) = self.table_edit_index() else {
            self.table_edit = None;
            return false;
        };
        let shape = match self.document.table_data(index) {
            Some(data) => table::shape(data),
            None => {
                self.table_edit = None;
                return false;
            }
        };
        // An undo or toolbar action may have shrunk the grid under the saved cell address.
        let pos = CellPos {
            row: state.pos.row.min(shape.rows.saturating_sub(1)),
            column: state.pos.column.min(shape.columns.saturating_sub(1)),
        };
        if pos != state.pos {
            self.begin_table_edit(index, pos, state.cursor, cx);
        }
        let text = self.table_cell_text(index, pos);
        let caret = state.cursor.min(text.len());

        let set_caret = |editor: &mut Self, cursor: usize, cx: &mut Context<Self>| {
            let pos = editor.table_edit.as_ref().map(|state| state.pos);
            let len = match (editor.table_edit_index(), pos) {
                (Some(index), Some(pos)) => editor.table_cell_text(index, pos).len(),
                _ => 0,
            };
            if let Some(state) = &mut editor.table_edit {
                state.cursor = cursor.min(len);
                // Moving the cell caret ends any composition the input method left marked.
                state.marked = None;
            }
            cx.notify();
        };

        if cmd {
            match key {
                "enter" => {
                    let target = if shift {
                        self.document
                            .insert_table_column_right(index, pos.column)
                            .map(|column| CellPos {
                                row: pos.row,
                                column,
                            })
                    } else {
                        self.document
                            .insert_table_row_below(index, pos.row)
                            .map(|pos| CellPos {
                                row: pos.row,
                                column: pos.column,
                            })
                    };
                    if let Some(pos) = target {
                        self.begin_table_edit(index, pos, 0, cx);
                        self.after_edit(cx);
                    }
                    return true;
                }
                _ => return false,
            }
        }

        match key {
            "escape" => {
                self.exit_table_edit(cx);
                true
            }
            "tab" | "backtab" => {
                let forward = key == "tab" && !shift;
                let target = if forward {
                    shape.next(pos)
                } else {
                    shape.previous(pos)
                };
                match target {
                    Some(pos) => self.focus_table_cell(index, pos, TableFocusEdge::Start, cx),
                    None if forward => {
                        if let Some(pos) = self.document.add_table_row(index) {
                            self.begin_table_edit(index, pos, 0, cx);
                            self.after_edit(cx);
                        }
                    }
                    None => {
                        self.exit_table_edit(cx);
                        if let Some(previous) = self.document.previous_editable_block(index) {
                            let len = self.document.text_of(previous).len();
                            self.document.set_cursor(Cursor::new(previous, len), false);
                        }
                    }
                }
                true
            }
            "enter" => {
                let target = shape.below(pos);
                match target {
                    Some(pos) => self.focus_table_cell(index, pos, TableFocusEdge::Start, cx),
                    None => {
                        if let Some(pos) = self.document.add_table_row(index) {
                            self.begin_table_edit(index, pos, 0, cx);
                            self.after_edit(cx);
                        }
                    }
                }
                true
            }
            "left" => {
                let next = document::prev_grapheme_boundary(&text, caret);
                set_caret(self, next, cx);
                true
            }
            "right" => {
                let next = document::next_grapheme_boundary(&text, caret);
                set_caret(self, next, cx);
                true
            }
            "home" => {
                set_caret(self, 0, cx);
                true
            }
            "end" => {
                set_caret(self, text.len(), cx);
                true
            }
            "up" | "down" => {
                let target = if key == "up" {
                    shape.above(pos)
                } else {
                    shape.below(pos)
                };
                match target {
                    Some(pos) => self.focus_table_cell(index, pos, TableFocusEdge::End, cx),
                    None => {
                        set_caret(self, caret, cx);
                    }
                }
                true
            }
            "backspace" => {
                if caret == 0 {
                    return true;
                }
                if let Some(next) = self.document.backspace_table_cell(index, pos, caret) {
                    set_caret(self, next, cx);
                    self.after_edit(cx);
                }
                true
            }
            "delete" => {
                if let Some(next) = self.document.delete_forward_table_cell(index, pos, caret) {
                    set_caret(self, next, cx);
                    self.after_edit(cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Type a character into the focused cell.
    /// Paste clipboard text into the focused table cell (`onTableCellPaste`). A single line is
    /// typed at the caret; anything with a tab or a newline is a grid: it fills the table from this
    /// cell, growing rows/columns, and the caret lands at the paste's bottom-right corner. One undo
    /// step for the whole paste.
    fn paste_into_table_cell(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(state) = self.table_edit.clone() else {
            return;
        };
        let Some(index) = self.table_edit_index() else {
            return;
        };
        if table::is_single_cell_paste(text) {
            self.type_table_cell(text, cx);
            return;
        }
        let raw = table::paste_matrix(text);
        // Cells are inline HTML, so the clipboard's text has to be escaped before it can be one.
        let matrix: Vec<Vec<String>> = raw
            .iter()
            .map(|line| {
                line.iter()
                    .map(|cell| table::escape_cell_text(cell))
                    .collect()
            })
            .collect();
        if matrix.is_empty() {
            return;
        }
        if !self
            .document
            .paste_table_grid(index, state.pos.row, state.pos.column, &matrix)
        {
            cx.notify();
            return;
        }
        let last_row = matrix.len() - 1;
        let last_column = matrix[last_row].len().saturating_sub(1);
        let target = CellPos {
            row: state.pos.row + last_row,
            column: state.pos.column + last_column,
        };
        self.begin_table_edit(index, target, 0, cx);
        let len = self.table_cell_text(index, target).len();
        if let Some(edit) = &mut self.table_edit {
            edit.cursor = len;
        }
        self.hover_table = self.document.block(index).map(|block| block.id.clone());
        self.after_edit(cx);
    }

    fn type_table_cell(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(state) = self.table_edit.clone() else {
            return;
        };
        let Some(index) = self.table_edit_index() else {
            return;
        };
        if let Some(next) =
            self.document
                .insert_table_cell_text(index, state.pos, state.cursor, text)
        {
            if let Some(state) = &mut self.table_edit {
                state.cursor = next;
                state.marked = None;
            }
            self.after_edit(cx);
        }
    }

    /// Run a structural table action (the hover toolbar) and keep the cell focus valid.
    fn run_table_action(&mut self, index: usize, action: TableAction, cx: &mut Context<Self>) {
        let pos = Some(
            self.table_edit
                .as_ref()
                .map(|state| state.pos)
                .unwrap_or(CellPos { row: 0, column: 0 }),
        );
        let focused = self.table_edit_index() == Some(index);
        match action {
            TableAction::ToggleHeaderRow => {
                self.document.toggle_table_header(index, true);
                self.after_edit(cx);
            }
            TableAction::ToggleHeaderColumn => {
                self.document.toggle_table_header(index, false);
                self.after_edit(cx);
            }
            TableAction::AddRow => {
                if let Some(pos) = self.document.add_table_row(index) {
                    self.begin_table_edit(index, pos, 0, cx);
                }
                self.after_edit(cx);
            }
            TableAction::AddColumn => {
                self.document.add_table_column(index);
                self.after_edit(cx);
            }
            TableAction::DeleteRow => {
                let Some(pos) = pos else { return };
                if let Some(row) = self.document.delete_table_row(index, pos.row) {
                    if focused {
                        self.begin_table_edit(
                            index,
                            CellPos {
                                row,
                                column: pos.column,
                            },
                            0,
                            cx,
                        );
                    }
                }
                self.after_edit(cx);
            }
            TableAction::DeleteColumn => {
                let Some(pos) = pos else { return };
                if let Some(column) = self.document.delete_table_column(index, pos.column) {
                    if focused {
                        self.begin_table_edit(
                            index,
                            CellPos {
                                row: pos.row,
                                column,
                            },
                            0,
                            cx,
                        );
                    }
                }
                self.after_edit(cx);
            }
        }
    }
}

/// Which end of a cell a move lands the caret at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableFocusEdge {
    Start,
    End,
}

/// One row of the table hover toolbar (`TableBlock.tsx`'s buttons plus the add strips).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TableAction {
    ToggleHeaderRow,
    ToggleHeaderColumn,
    AddRow,
    AddColumn,
    DeleteRow,
    DeleteColumn,
}

impl Focusable for BlockEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// IME / text input
// ---------------------------------------------------------------------------------------------
//
// Everything the platform input context needs. `text_for_range`/`selected_text_range`/`bounds_for_range`
// present the *virtual* document (blocks joined by newlines, UTF-16 offsets); while a table cell is
// focused the same methods present that cell's text instead, because the cell editor is the surface
// the input method is typing into. The replacement methods own all document mutation: the keyboard
// handler never types a printable character (see [`key_route`]), so every typed character, dead-key
// sequence and IME candidate flows through the functions at the top of this file.

impl BlockEditor {
    /// The focused table cell: its block index plus a copy of the caret/composition state.
    fn table_edit_context(&self) -> Option<(usize, TableEditState)> {
        let state = self.table_edit.clone()?;
        let index = state.block_index(&self.document)?;
        Some((index, state))
    }

    /// Route a platform text edit into the focused table cell. Returns whether the cell was edited.
    fn table_cell_ime_edit(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        mark: bool,
        selected_utf16: Option<std::ops::Range<usize>>,
    ) -> bool {
        let Some(state) = self.table_edit.as_mut() else {
            return false;
        };
        replace_table_cell_ime(
            &mut self.document,
            state,
            range_utf16,
            text,
            mark,
            selected_utf16,
        )
    }
}

impl EntityInputHandler for BlockEditor {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some((index, state)) = self.table_edit_context() {
            let text = self.table_cell_text(index, state.pos);
            let start = document::utf16_to_utf8(&text, range_utf16.start);
            let end = document::utf16_to_utf8(&text, range_utf16.end).max(start);
            actual_range.replace(utf8_to_utf16(&text, start)..utf8_to_utf16(&text, end));
            return Some(text[start..end].to_string());
        }
        let start = self.document.cursor_from_global(range_utf16.start);
        let end = self.document.cursor_from_global(range_utf16.end);
        actual_range.replace(self.document.global_offset(start)..self.document.global_offset(end));
        Some(self.document.text_between(start, end))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if let Some((index, state)) = self.table_edit_context() {
            let text = self.table_cell_text(index, state.pos);
            let caret = utf8_to_utf16(&text, state.cursor.min(text.len()));
            return Some(UTF16Selection {
                range: caret..caret,
                reversed: false,
            });
        }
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
        if let Some(state) = &self.table_edit {
            let index = state.block_index(&self.document)?;
            let text = table_cell_plain_text(&self.document, index, state.pos);
            let marked = state.marked.as_ref()?;
            return Some(utf8_to_utf16(&text, marked.start)..utf8_to_utf16(&text, marked.end));
        }
        let marked = self.document.marked()?;
        let start = Cursor::new(marked.block, marked.range.start);
        let end = Cursor::new(marked.block, marked.range.end);
        Some(self.document.global_offset(start)..self.document.global_offset(end))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.table_edit {
            state.marked = None;
        }
        ime_unmark(&mut self.document);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_edit.is_some() {
            if self.table_cell_ime_edit(range_utf16, text, false, None) {
                self.after_edit(cx);
            }
            return;
        }
        if self.language_picker.is_some() && self.insert_into_language_filter(text, cx) {
            return;
        }
        // The callout-kind picker has no filter box: while it is up, typed text is dropped rather
        // than landing in the callout underneath (the picker owns the interaction).
        if self.callout_picker.is_some() {
            cx.notify();
            return;
        }
        // An explicit replacement range or a composition commit edits the marked range directly;
        // anything else is a plain character and runs the Markdown/menu funnel.
        if ime_replace_explicit(&mut self.document, range_utf16, text) {
            self.after_edit(cx);
            return;
        }
        let typed = type_platform_text(
            &mut self.document,
            text,
            self.slash.is_some(),
            self.wiki_menu.is_some(),
            self.block_selection.is_some(),
        );
        if let Some(anchor) = typed.slash {
            let block = self.document.caret().block;
            self.open_slash_at(block, anchor, 1);
        } else if let Some((block, anchor)) = typed.wiki {
            self.open_wiki_menu(block, anchor);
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
        if self.table_edit.is_some() {
            if self.table_cell_ime_edit(range_utf16, new_text, true, new_selected_range_utf16) {
                self.after_edit(cx);
            }
            return;
        }
        if self.language_picker.is_some() && self.insert_into_language_filter(new_text, cx) {
            return;
        }
        if self.callout_picker.is_some() {
            cx.notify();
            return;
        }
        // Composition text is provisional: it edits the document and is underlined, but it never
        // runs Markdown-as-you-type or the menu triggers (the original's `isComposing` guards), and
        // one composition is one undo step (see `EditorDocument::replace_marked`).
        ime_replace_marked(
            &mut self.document,
            range_utf16,
            new_text,
            new_selected_range_utf16,
        );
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
        if let Some((index, state)) = self.table_edit_context() {
            let block = layout.block(index)?;
            let caret = layout.table_caret_rect(block, state.pos, state.cursor)?;
            return Some(Bounds::new(
                Point::new(
                    element_bounds.left() + caret.left(),
                    element_bounds.top() + caret.top(),
                ),
                size(caret.size.width.max(px(2.0)), caret.size.height),
            ));
        }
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
        if let Some((index, state)) = self.table_edit_context() {
            let layout = self.layout.as_ref()?;
            let hit = layout.table_cell_at(local)?;
            if hit.block != index || hit.pos != state.pos {
                return None;
            }
            let block = layout.block(index)?;
            let offset = layout.table_cell_offset(block, state.pos, local);
            let text = self.table_cell_text(index, state.pos);
            return Some(utf8_to_utf16(&text, offset));
        }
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

        // Both link tips follow the caret (`selectionchange`'s job in the original). The anchor is
        // measured from the last layout pass, so a change asks for one more frame; a stationary tip
        // settles after that second frame and stops re-requesting.
        let focused = self.focus_handle.is_focused(window);
        let wiki_tip_changed = self.sync_link_tip(focused);
        let url_tip_changed = self.sync_url_tip(focused);
        if wiki_tip_changed || url_tip_changed {
            window.request_animation_frame();
        }

        let element = DocumentElement {
            editor: cx.entity(),
        };
        // The editor owns its scrolling surface (the pane hands it the height left under the title,
        // like the source editor): the document element's measured height becomes the scroll range,
        // and the pass-2 menus hang off the scroll handle's offset.
        let drop_editor = cx.entity().downgrade();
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
            // External file drops: `gpui` routes a platform drop as an internal drag whose value is
            // the dropped paths; the images among them are stored in `Attachments/` and inserted.
            .on_drop::<gpui::ExternalPaths>(move |paths, window, cx| {
                let position = window.mouse_position();
                let paths = paths.paths().to_vec();
                let editor = drop_editor.clone();
                let _ = editor.update(cx, |editor, cx| {
                    editor.drop_external_images(paths, position, cx)
                });
            })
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
        if let Some(overlay) = self.build_overlay(window, cx) {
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
    fn claim_app_chord(
        &mut self,
        escape: bool,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        if self.anchor_edit.is_some() {
            // The field's own Escape action runs first; this is the fallback for the card itself.
            self.cancel_anchor_edit(window, cx);
            return true;
        }
        if self.callout_picker.is_some() {
            self.callout_picker = None;
            cx.notify();
            return true;
        }
        if self.image_resize.is_some() {
            self.cancel_image_resize(cx);
            return true;
        }
        if self.language_picker.is_some() {
            self.language_picker = None;
            cx.notify();
            return true;
        }
        if self.link_tip.is_some() || self.tip_edit.is_some() {
            self.escape_link_tip(cx);
            return true;
        }
        if self.url_tip.is_some() {
            self.close_url_tip();
            cx.notify();
            return true;
        }
        if self.link_editor.is_some() {
            self.link_editor = None;
            cx.notify();
            return true;
        }
        if self.wiki_menu.is_some() {
            self.close_wiki_menu();
            cx.notify();
            return true;
        }
        if self.alt_edit.is_some() {
            self.alt_edit = None;
            cx.notify();
            return true;
        }
        if self.table_edit.is_some() {
            self.exit_table_edit(cx);
            return true;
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
            move |event: &MouseDownEvent, phase: gpui::DispatchPhase, window, cx| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                let position = event.position;
                let _ = down.update(cx, |this, cx| {
                    this.on_window_mouse_down(position, window, cx)
                });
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
        let layout_id =
            window.request_measured_layout(style, move |known, available, window, cx| {
                let width = known
                    .width
                    .or(match available.width {
                        gpui::AvailableSpace::Definite(width) => Some(width),
                        _ => None,
                    })
                    .unwrap_or_else(|| px(700.0));
                let layout = editor.update(cx, |editor, cx| {
                    let focused = editor.focus_handle.is_focused(window);
                    let caret = focused.then(|| editor.document.caret());
                    editor.measure_document(width, caret, window, cx)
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
        let (
            focus_handle,
            options,
            caret,
            selected,
            dragging,
            handle_block,
            hovered,
            needs_pointer_tracking,
            image_store,
            hovered_image,
            hovered_callout,
            hovered_anchor,
            focused_cell,
            cell_marked,
        ) = {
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
            // A focused table cell paints its own caret; the block-level one would sit at the
            // table's corner.
            let caret =
                (focused && editor.block_selection.is_none() && editor.table_edit.is_none())
                    .then_some(editor.document.caret());
            let needs_pointer_tracking = editor.slash.is_some()
                || editor.block_menu.is_some()
                || editor.wiki_menu.is_some()
                || editor.alt_edit.is_some()
                || editor.link_editor.is_some()
                || editor.language_picker.is_some()
                || editor.callout_picker.is_some()
                || editor.link_tip.is_some()
                || editor.url_tip.is_some()
                || editor.anchor_edit.is_some()
                || editor.image_resize.is_some()
                || editor.hover_image_grip.is_some()
                || editor.drag.is_some()
                || editor.handle_press.is_some();
            let image_store = editor.host.store.clone();
            let hovered_image = editor
                .hover_image
                .as_ref()
                .and_then(|id| editor.document.block_index(id));
            let hovered_callout = editor
                .hover_callout
                .as_ref()
                .and_then(|id| editor.document.block_index(id));
            let hovered_anchor = editor
                .hover_anchor
                .as_ref()
                .and_then(|id| editor.document.block_index(id));
            let focused_cell = editor.table_edit.as_ref().and_then(|state| {
                editor
                    .document
                    .block_index(&state.block_id)
                    .map(|index| (index, state.pos, state.cursor))
            });
            // A cell composition is marked on the cell state; the cell runs are shaped by
            // `layout`, so its underline is painted on top below.
            let cell_marked = editor.table_edit.as_ref().and_then(|state| {
                let marked = state.marked.clone()?;
                editor
                    .document
                    .block_index(&state.block_id)
                    .map(|index| (index, state.pos, marked))
            });
            (
                editor.focus_handle.clone(),
                editor.options.clone(),
                caret,
                selected,
                dragging,
                handle_block,
                hovered,
                needs_pointer_tracking,
                image_store,
                hovered_image,
                hovered_callout,
                hovered_anchor,
                focused_cell,
                cell_marked,
            )
        };
        // The resize grip and the two block buttons override the surface's I-beam while hovered
        // (`cursor: ew-resize`, `cursor: pointer` in editor.css). The whole-window style is used
        // because these surfaces are custom-painted rather than element hitboxes.
        let cursor = {
            let editor = self.editor.read(cx);
            if editor.image_resize.is_some() || editor.hover_image_grip.is_some() {
                Some(CursorStyle::ResizeLeftRight)
            } else if editor.hover_callout.is_some() || editor.hover_anchor.is_some() {
                Some(CursorStyle::PointingHand)
            } else {
                None
            }
        };
        if let Some(cursor) = cursor {
            window.set_window_cursor_style(cursor);
        }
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
            image_store,
            hovered_image,
            hovered_callout,
            hovered_anchor,
            focused_cell,
        };
        paint_document(&layout, &options, &chrome, bounds.origin, window, cx);
        if let Some((index, pos, marked)) = cell_marked {
            paint_cell_composition(
                &layout,
                index,
                pos,
                &marked,
                bounds.origin,
                &options,
                window,
            );
        }
    }
}

/// Paint the provisional composition text inside a focused table cell.
///
/// Block-level marked text is underlined by `layout::inline_runs`; a table cell's runs are shaped by
/// `layout::layout_table` without a marked range, so this draws the same 1px text-coloured underline
/// over the already-painted cell instead.
fn paint_cell_composition(
    layout: &DocLayout,
    index: usize,
    pos: CellPos,
    marked: &std::ops::Range<usize>,
    origin: Point<Pixels>,
    options: &BlockEditorOptions,
    window: &mut Window,
) {
    let Some(block) = layout.block(index) else {
        return;
    };
    let (Some(start), Some(end)) = (
        layout.table_caret_rect(block, pos, marked.start),
        layout.table_caret_rect(block, pos, marked.end),
    ) else {
        return;
    };
    let left = start.left().min(end.left());
    let right = start.right().max(end.right());
    if right <= left {
        return;
    }
    let bottom = start.bottom();
    let underline = Bounds::from_corners(
        point(origin.x + left, origin.y + bottom - px(1.0)),
        point(origin.x + right, origin.y + bottom),
    );
    window.paint_quad(fill(underline, options.text_1));
}

impl BlockEditor {
    // ── Command surface for the app's editor toolbar ───────────────────────────────────────────
    // The keyboard handlers above are the primary path; these mirror them for chrome that lives
    // outside the editor (the optional toolbar), keeping one implementation per command.

    /// Toggle an inline mark on the current selection.
    pub fn toggle_mark_command(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.document.toggle_mark(mark);
        self.after_edit(cx);
    }

    /// Turn the caret's block (or the selection's blocks) into `block_type`.
    pub fn set_block_type_command(
        &mut self,
        block_type: gn_core::block_model::BlockType,
        cx: &mut Context<Self>,
    ) {
        self.document.set_block_type(block_type);
        self.after_edit(cx);
    }

    pub fn undo_command(&mut self, cx: &mut Context<Self>) {
        self.document.undo();
        self.after_edit(cx);
    }

    pub fn redo_command(&mut self, cx: &mut Context<Self>) {
        self.document.redo();
        self.after_edit(cx);
    }

    /// Open the ⌘K link card for the selection / caret (the toolbar's link button).
    pub fn open_link_card_command(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_link_editor(window, cx)
    }

    /// The Edit menu's Copy: the selection as Markdown on the clipboard — the same command the ⌘C
    /// key path runs, so the two can never drift.
    pub fn copy_command(&mut self, cx: &mut Context<Self>) {
        self.copy_selection_markdown(cx);
    }

    /// The Edit menu's Cut: copy the selection as Markdown, then delete it (⌘X).
    pub fn cut_command(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.cut_selection_markdown(cx);
    }

    /// The Edit menu's Paste: plain text becomes blocks, a clipboard bitmap becomes an attachment
    /// and an image block, and a focused table cell takes a flattened single line (⌘V).
    pub fn paste_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_from_clipboard(window, cx);
    }
}

// ---------------------------------------------------------------------------------------------
// Tests: the platform text-input pipeline without a window
// ---------------------------------------------------------------------------------------------
//
// `EntityInputHandler` takes a `Window`, which a unit test cannot build. Everything the handler
// does to the document lives in the plain functions above (`ime_replace_explicit`,
// `ime_replace_marked`, `ime_unmark`, `type_platform_text`, `replace_table_cell_ime`, `key_route`),
// so these tests drive the exact call sequence macOS produces — `setMarkedText` candidates,
// `insertText` commit, `unmarkText`, and the printable-key routing — against a real
// `EditorDocument`.

#[cfg(test)]
mod tests {
    use super::*;
    use gn_core::block_model::{TableData, new_block};

    fn text_block(id: &str, text: &str) -> Block {
        let mut block = new_block(BlockType::Text, text);
        block.id = id.to_string();
        block
    }

    fn document_with(text: &str) -> EditorDocument {
        EditorDocument::new(vec![text_block("block-1", text)])
    }

    fn compose(document: &mut EditorDocument, caret: usize, text: &str) {
        document.set_cursor(Cursor::new(0, caret), false);
        ime_replace_marked(document, None, text, None);
    }

    fn table_document() -> EditorDocument {
        let mut block = new_block(BlockType::Table, "");
        block.id = "table-1".to_string();
        block.table = Some(TableData {
            cells: vec![vec!["ab".to_string(), "cd".to_string()]],
            header_row: Some(false),
            header_column: Some(false),
            align: None,
            widths: None,
            pad: None,
        });
        EditorDocument::new(vec![block])
    }

    fn cell_state(cursor: usize) -> TableEditState {
        TableEditState {
            block_id: "table-1".to_string(),
            pos: CellPos { row: 0, column: 0 },
            cursor,
            marked: None,
        }
    }

    fn keystroke(key: &str, key_char: Option<&str>, modifiers: gpui::Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    // ----- composition (setMarkedText → insertText commit) ---------------------------------

    #[test]
    fn composition_marks_candidates_then_commits_as_one_undo_step() {
        let mut doc = document_with("ab");
        doc.set_cursor(Cursor::new(0, 2), false);

        // setMarkedText("に"): provisional text appears and is marked.
        ime_replace_marked(&mut doc, None, "に", None);
        assert_eq!(doc.text_of(0), "abに");
        assert_eq!(
            doc.marked()
                .map(|marked| (marked.block, marked.range.clone())),
            Some((0, 2..5))
        );

        // setMarkedText("にほ"): the input method replaces its own marked range.
        ime_replace_marked(&mut doc, None, "にほ", None);
        assert_eq!(doc.text_of(0), "abにほ");
        let marked = doc.marked().expect("still composing");
        let utf16 = doc.global_offset(Cursor::new(marked.block, marked.range.start))
            ..doc.global_offset(Cursor::new(marked.block, marked.range.end));
        // The candidate window speaks UTF-16: "にほ" is one unit per kana.
        assert_eq!(utf16, 2..4);

        // insertText with no range: the composition commits as ordinary text.
        assert!(ime_replace_explicit(&mut doc, None, "日本"));
        assert_eq!(doc.text_of(0), "ab日本");
        assert!(doc.marked().is_none());

        // One snapshot for the whole composition: undo removes the committed text in one step and
        // there is no per-candidate history left over.
        assert!(doc.undo());
        assert_eq!(doc.text_of(0), "ab");
        assert!(!doc.undo());
    }

    #[test]
    fn composition_puts_the_caret_inside_the_candidate_selection() {
        let mut doc = document_with("ab");
        doc.set_cursor(Cursor::new(0, 2), false);
        // IMEs report a selected range (UTF-16) inside the candidate text; the caret follows it —
        // byte offset 5 is after "ab" + the 3-byte "に".
        ime_replace_marked(&mut doc, None, "にほん", Some(1..2));
        assert_eq!(doc.text_of(0), "abにほん");
        assert_eq!(doc.selection().focus, Cursor::new(0, 5));
        assert_eq!(doc.selection().anchor, Cursor::new(0, 5));
    }

    #[test]
    fn unmark_ends_the_composition_without_changing_the_text() {
        let mut doc = document_with("ab");
        compose(&mut doc, 2, "に");
        assert!(doc.marked().is_some());

        ime_unmark(&mut doc);
        assert!(doc.marked().is_none());
        assert_eq!(doc.text_of(0), "abに");

        // Plain typing continues from the composition's caret.
        type_platform_text(&mut doc, "x", false, false, false);
        assert_eq!(doc.text_of(0), "abにx");
    }

    #[test]
    fn composed_text_never_runs_markdown_as_you_type() {
        // The original test: typing a complete Markdown prefix while composing must not rewrite
        // the block until the composition ends (and the commit itself is just text).
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        for candidate in ["-", "--", "---"] {
            ime_replace_marked(&mut doc, None, candidate, None);
        }
        assert_eq!(doc.text_of(0), "---");
        assert_eq!(
            doc.block(0).map(|block| block.block_type),
            Some(BlockType::Text)
        );

        assert!(ime_replace_explicit(&mut doc, None, "---"));
        assert_eq!(
            doc.block(0).map(|block| block.block_type),
            Some(BlockType::Text)
        );
        assert_eq!(doc.text_of(0), "---");

        assert!(doc.undo());
        assert_eq!(doc.text_of(0), "");
    }

    // ----- the plain insertText funnel -----------------------------------------------------

    #[test]
    fn a_platform_inserted_space_completes_a_markdown_prefix() {
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        let typed = type_platform_text(&mut doc, "#", false, false, false);
        assert_eq!(typed, TypedText::default());
        assert_eq!(doc.text_of(0), "#");

        // The space that completes `# ` converts the block and is swallowed, exactly as the old
        // raw-key path did.
        let typed = type_platform_text(&mut doc, " ", false, false, false);
        assert!(typed.converted);
        assert_eq!(doc.text_of(0), "");
        assert_eq!(
            doc.block(0).map(|block| block.block_type),
            Some(BlockType::Heading1)
        );

        // The conversion is one undo step.
        assert!(doc.undo());
        assert_eq!(
            doc.block(0).map(|block| block.block_type),
            Some(BlockType::Text)
        );
        assert_eq!(doc.text_of(0), "#");
    }

    #[test]
    fn a_space_while_the_slash_menu_is_open_stays_literal() {
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        type_platform_text(&mut doc, "#", false, false, false);
        let typed = type_platform_text(&mut doc, " ", true, false, false);
        assert!(!typed.converted);
        assert_eq!(doc.text_of(0), "# ");
    }

    #[test]
    fn the_plain_funnel_opens_the_slash_menu_at_a_line_start_or_after_whitespace() {
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        let typed = type_platform_text(&mut doc, "/", false, false, false);
        assert_eq!(typed.slash, Some(0));
        assert_eq!(doc.text_of(0), "/");

        let mut doc = document_with("hello ");
        doc.set_cursor(Cursor::new(0, 6), false);
        assert_eq!(
            type_platform_text(&mut doc, "/", false, false, false).slash,
            Some(6)
        );

        // Mid-word `/` is ordinary text.
        let mut doc = document_with("hello");
        doc.set_cursor(Cursor::new(0, 5), false);
        assert_eq!(
            type_platform_text(&mut doc, "/", false, false, false).slash,
            None
        );

        // Never in a code block.
        let mut code = new_block(BlockType::Code, "");
        code.id = "code-1".to_string();
        let mut doc = EditorDocument::new(vec![code]);
        doc.set_cursor(Cursor::new(0, 0), false);
        assert_eq!(
            type_platform_text(&mut doc, "/", false, false, false).slash,
            None
        );
    }

    #[test]
    fn the_second_bracket_completes_the_wiki_picker_trigger() {
        // The original opens the picker from its `input` handler, i.e. after the second `[` has
        // landed; the old key path checked before inserting the character and never fired.
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        let typed = type_platform_text(&mut doc, "[", false, false, false);
        assert_eq!(typed.wiki, None);
        let typed = type_platform_text(&mut doc, "[", false, false, false);
        assert_eq!(typed.wiki, Some((0, 0)));
        assert_eq!(doc.text_of(0), "[[");

        // Never in a code block.
        let mut code = new_block(BlockType::Code, "");
        code.id = "code-1".to_string();
        let mut doc = EditorDocument::new(vec![code]);
        doc.set_cursor(Cursor::new(0, 0), false);
        type_platform_text(&mut doc, "[", false, false, false);
        assert_eq!(
            type_platform_text(&mut doc, "[", false, false, false).wiki,
            None
        );
    }

    #[test]
    fn marked_ranges_render_as_an_underlined_run() {
        // The document marks the composition range; the shaping layer is what turns it into the
        // 1px underline the source editor also draws. Assert the run the painter receives carries
        // exactly the marked bytes (and that the run lengths still cover the text).
        let doc = crate::ui::inline::InlineDoc::parse("plain にほん");
        let options = BlockEditorOptions::default();
        let style = layout::RunStyle {
            base_color: options.text_1,
            weight: gpui::FontWeight::NORMAL,
            mono: false,
            italic: false,
            strike: false,
            dim: false,
            selection: None,
            marked: Some((6, 15)),
        };
        let (text, runs) = layout::inline_runs(&doc, &options, &style, &[], &[]);
        assert_eq!(text.as_ref(), "plain にほん");
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
        let underlined: Vec<(usize, usize)> = {
            let mut offset = 0usize;
            runs.iter()
                .filter_map(|run| {
                    let start = offset;
                    offset += run.len;
                    run.underline.is_some().then_some((start, offset))
                })
                .collect()
        };
        assert_eq!(underlined, vec![(6, 15)]);
    }

    // ----- keyboard routing (the double-insert guard) -------------------------------------

    #[test]
    fn printable_keys_belong_to_the_platform_and_are_typed_exactly_once() {
        // `on_key_down` returns for `PlatformText` keys instead of inserting the character; the
        // platform's one `insertText` is the only insert. (Before this switch the key handler typed
        // the character AND consumed the event, so the IME never ran — and a platform insert would
        // have doubled it.)
        let letter = keystroke("a", Some("a"), gpui::Modifiers::default());
        assert_eq!(key_route(&letter), KeyRoute::PlatformText);
        let space = keystroke("space", Some(" "), gpui::Modifiers::default());
        assert_eq!(key_route(&space), KeyRoute::PlatformText);
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        type_platform_text(&mut doc, "a", false, false, false);
        assert_eq!(
            doc.text_of(0),
            "a",
            "a lone printable key inserts exactly once"
        );

        // Editing keys carry control characters (Enter/Tab) or none (Backspace) and stay with the
        // editor; chords are the editor's too.
        let enter = keystroke("enter", Some("\n"), gpui::Modifiers::default());
        assert_eq!(key_route(&enter), KeyRoute::Editor);
        let tab = keystroke("tab", Some("\t"), gpui::Modifiers::default());
        assert_eq!(key_route(&tab), KeyRoute::Editor);
        let backspace = keystroke("backspace", None, gpui::Modifiers::default());
        assert_eq!(key_route(&backspace), KeyRoute::Editor);
        let cmd_a = keystroke(
            "a",
            Some("a"),
            gpui::Modifiers {
                platform: true,
                ..gpui::Modifiers::default()
            },
        );
        assert_eq!(key_route(&cmd_a), KeyRoute::Editor);
    }

    #[test]
    fn consecutive_platform_inserts_coalesce_into_one_typing_undo_step() {
        let mut doc = document_with("");
        doc.set_cursor(Cursor::new(0, 0), false);
        for ch in ["a", "b", "c"] {
            type_platform_text(&mut doc, ch, false, false, false);
        }
        assert_eq!(doc.text_of(0), "abc");
        assert!(doc.undo());
        assert_eq!(doc.text_of(0), "");
    }

    // ----- explicit ranges (insertText with a replacementRange) ----------------------------

    #[test]
    fn explicit_replacement_ranges_are_utf16() {
        let mut doc = document_with("aé😀b");
        doc.set_cursor(Cursor::new(0, 0), false);
        // UTF-16: a=0, é=1, 😀=2..4, b=4. Replace the astral character only.
        assert!(ime_replace_explicit(&mut doc, Some(2..4), "X"));
        assert_eq!(doc.text_of(0), "aéXb");
    }

    // ----- table cells --------------------------------------------------------------------

    #[test]
    fn a_table_cell_composition_edits_and_commits_its_own_cell() {
        let mut doc = table_document();
        let mut state = cell_state(2);
        let cell = |doc: &EditorDocument, state: &TableEditState| {
            table_cell_plain_text(doc, state.block_index(doc).unwrap(), state.pos)
        };
        assert_eq!(cell(&doc, &state), "ab");

        // setMarkedText("日") in the cell: text lands in the cell and is marked.
        assert!(replace_table_cell_ime(
            &mut doc, &mut state, None, "日", true, None
        ));
        assert_eq!(cell(&doc, &state), "ab日");
        assert_eq!(state.marked, Some(2..5));
        assert_eq!(state.cursor, 5);

        // The next candidate replaces the cell's marked range, not appends.
        assert!(replace_table_cell_ime(
            &mut doc,
            &mut state,
            None,
            "日本",
            true,
            Some(0..1)
        ));
        assert_eq!(cell(&doc, &state), "ab日本");
        assert_eq!(state.marked, Some(2..8));
        assert_eq!(
            state.cursor, 5,
            "the candidate's selection puts the caret after 日"
        );

        // insertText commit: the cell text stays and stops being marked.
        assert!(replace_table_cell_ime(
            &mut doc, &mut state, None, "日本", false, None
        ));
        assert_eq!(state.marked, None);
        assert_eq!(cell(&doc, &state), "ab日本");

        // One undo step for the whole cell composition.
        assert!(doc.undo());
        assert_eq!(cell(&doc, &state), "ab");
    }

    // ----- clipboard text (the Edit menu's copy/cut commands' pure half) -------------------

    fn select(doc: &mut EditorDocument, anchor: (usize, usize), focus: (usize, usize)) {
        doc.set_selection(Selection {
            anchor: Cursor::new(anchor.0, anchor.1),
            focus: Cursor::new(focus.0, focus.1),
        });
    }

    #[test]
    fn copy_serialises_the_selection_as_markdown_not_rendered_text() {
        // Inline marks become their Markdown spelling, exactly as ⌘C writes them.
        let mut doc = EditorDocument::new(vec![text_block("b", "say <strong>bold</strong> now")]);
        select(&mut doc, (0, 4), (0, 8));
        assert_eq!(selection_markdown(&mut doc), "**bold**");
        // Plain text (⇧⌘C) is the same selection without the markup.
        assert_eq!(selection_plain_text(&doc), "bold");
        // A caret-only selection copies nothing.
        select(&mut doc, (0, 4), (0, 4));
        assert_eq!(selection_markdown(&mut doc), "");
        assert_eq!(selection_plain_text(&doc), "");
    }

    #[test]
    fn copy_across_blocks_keeps_whole_middle_blocks_in_block_syntax() {
        let mut doc = EditorDocument::new(vec![
            text_block("a", "first line"),
            {
                let mut heading = new_block(BlockType::Heading2, "Middle heading");
                heading.id = "b".to_string();
                heading
            },
            text_block("c", "last line"),
        ]);
        // From the start of block 0 to `last` in block 2: block 1 is fully selected and keeps its
        // block-level Markdown spelling (`##`), the two edge blocks are sliced.
        select(&mut doc, (0, 6), (2, 4));
        let markdown = selection_markdown(&mut doc);
        assert_eq!(markdown, "line\n## Middle heading\nlast");
    }

    #[test]
    fn cut_removes_exactly_what_it_put_on_the_clipboard() {
        let mut doc = EditorDocument::new(vec![text_block("a", "hello world")]);
        select(&mut doc, (0, 6), (0, 11));
        let cut = cut_selection(&mut doc).expect("a non-empty selection is cut");
        assert_eq!(cut, "world");
        assert_eq!(doc.text_of(0), "hello ");
        // One undo puts it back, and an empty selection cuts nothing.
        assert!(doc.undo());
        assert_eq!(doc.text_of(0), "hello world");
        assert_eq!(
            doc.selection().normalized(),
            (Cursor::new(0, 6), Cursor::new(0, 11))
        );
        select(&mut doc, (0, 3), (0, 3));
        assert_eq!(cut_selection(&mut doc), None);
        assert_eq!(doc.text_of(0), "hello world");
    }

    #[test]
    fn cut_across_blocks_leaves_the_document_consistent() {
        let mut doc = EditorDocument::new(vec![
            text_block("a", "keep one"),
            text_block("b", "second"),
            text_block("c", "third tail"),
        ]);
        select(&mut doc, (0, 5), (2, 6));
        let cut = cut_selection(&mut doc).expect("cross-block cut");
        assert_eq!(cut, "one\nsecond\nthird ");
        assert!(doc.undo());
        assert_eq!(doc.blocks().len(), 3);
        assert_eq!(doc.text_of(2), "third tail");
    }

    #[test]
    fn paste_command_inserts_the_clipboard_text_as_markdown_blocks() {
        // The command surface itself needs a Window/Context; the content rule it delegates to is
        // `EditorDocument::insert_plain_text`, exercised here: blank-line separated Markdown.
        let mut doc = EditorDocument::new(vec![text_block("a", "")]);
        doc.set_cursor(Cursor::new(0, 0), false);
        doc.insert_plain_text("# Title\n\n- item\n- item");
        // The port's paste heuristic splits the text into plain blocks (Markdown block syntax is
        // not interpreted on paste — the original's pass-1 clipboard behaviour).
        let lines: Vec<(BlockType, &str)> = doc
            .blocks()
            .iter()
            .map(|block| (block.block_type, block.html.as_str()))
            .collect();
        assert_eq!(
            lines,
            vec![
                (BlockType::Text, "# Title"),
                (BlockType::Text, ""),
                (BlockType::Text, "- item"),
                (BlockType::Text, "- item"),
            ]
        );
        // The paste is one undo step, not one per line.
        assert!(doc.undo());
        assert_eq!(doc.blocks().len(), 1);
        assert_eq!(doc.text_of(0), "");
    }
}
