//! The read-only preview — the Rust port of `NotePreview.tsx` / `NotePreview.css`.
//!
//! The original's preview does **not** render the block editor's model: it takes the note's
//! Markdown, runs it through `@diplodoc/transform` (YFM's markdown-it build) and displays the
//! resulting HTML in a `.note-preview__body.yfm` column. This module keeps that contract: it takes
//! Markdown, parses it back into the same flat [`Block`] model the editor uses
//! ([`gn_core::markdown::markdown_to_blocks`]) and renders every block kind with the typography the
//! original's CSS gives it, so a note looks the same on both surfaces.
//!
//! Typography is measured from the original stylesheets, not guessed:
//!
//! * `NotePreview.css` owns the reading rhythm (paragraph/heading/list metrics, the 24px list
//!   marker column + 26px per nesting level, callout boxes, checkbox chrome, colour spans).
//! * `index.css` owns the per-editor-font body size, leading and list rhythm
//!   (`--gn-editor-font-size`, `--gn-editor-line-height`, `--gn-editor-list-line-height`,
//!   `--gn-editor-list-gap`) — all of which live on [`crate::theme::EditorFont`].
//! * `@diplodoc/transform`'s `base.css`/`yfm.css` own the parts `NotePreview.css` only adjusts:
//!   blockquote rule, table chrome, code block metrics, YFM notes/cuts, the `pre > code` box.
//!
//! Those values were verified against a headless-Chromium render of the app's real stylesheets
//! (computed styles per element), so the numbers below are the browser's resolved values for the
//! active editor font rather than a reading of the CSS cascade.
//!
//! Deviations from the original, all deliberate (see the per-item notes):
//!
//! * The text column is capped at [`crate::theme::TextWidth::column`] and inset by [`GUTTER`]
//!   (= the pane's 28px `--editor-gutter` + the preview body's 2px), so the note's text column is
//!   identical in the block editor and in the preview.
//! * Fenced code is highlighted by the hand-written tokenizer in [`crate::ui::syntax`] with the
//!   same YFM/highlight.js palette the original's `@diplodoc/transform` output uses (measured from
//!   the live reference in light and dark); the block keeps its grey wash, mono face and metrics.
//! * Images render as placeholders — image loading from the attachment store lands separately.
//! * Inline `code` / `sup` / `sub` need per-run font sizes, which gpui's shaped text runs do not
//!   carry. Blocks that contain any of them are laid out as a wrapping row of per-run elements
//!   (`inline_run_row`): prose is split at word boundaries so flex wrapping stays greedy like the
//!   browser, inline code becomes a padded/rounded chip, and sup/sub get their own size and
//!   baseline. Every other block uses one shaped `StyledText`, which wraps exactly like the browser
//!   across style boundaries.
//! * A YFM note without a quoted title gets the English kind label ("Warning"), not the original's
//!   Russian autotitle: `@diplodoc/transform` defaults its autotitles to Russian and the app never
//!   passes a `lang`, so the original preview shows "Важно" over `{% note warning %}`.
//! * Block colours are painted per block; the original lifts a colour wrapper onto the block only
//!   when it covers every run, which the block model already recorded as [`Block::color`].
//!
//! Plain-text mode ([`PreviewMode::PlainText`]) is the "Markup" surface: the literal Markdown at
//! the editor font, wrapping like `white-space: pre-wrap` but without any formatting.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Div, FontStyle, FontWeight, Hsla, IntoElement, SharedString,
    StrikethroughStyle, StyledText, TextAlign, TextRun, UnderlineStyle, div, font, px, white,
};

use gn_core::block_model::{
    self, Block, BlockColor, BlockType, ColumnAlign, ListNumber, TableData,
};
use gn_core::markdown;

use crate::storage::Store;
use crate::theme::{self, EditorFont, MONO_FONT, Theme, UI_FONT};
use crate::ui::glyph::glyph;
use crate::ui::inline::{self, InlineDoc, LinkKind, Run, resolve_style};
use crate::ui::syntax::{self, CodeRun};

// ── The column ──────────────────────────────────────────────────────────────────────────────

/// Horizontal padding of the preview body: `4px calc(var(--editor-gutter) + 2px) 16px` from
/// `NotePreview.css` with the pane's 28px `--editor-gutter` (EditorPane.css).
pub const GUTTER: f32 = 30.0;
/// `.note-preview__body { padding: 4px … 16px }`.
const TOP_PADDING: f32 = 4.0;
const BOTTOM_PADDING: f32 = 16.0;
/// The raw-Markdown surface insets one notch further: `calc(--editor-gutter + 4px)` = 32px with
/// the pane's 28px gutter (EditorPane.css `.plain-text-preview`).
const PLAIN_TEXT_GUTTER: f32 = GUTTER + 2.0;

// ── Typography (NotePreview.css + YFM base.css, resolved per editor font) ───────────────────

/// `--fs-h1/lh-h1` … `h6`; H1/H2 are the app's type scale, H3–H6 are YFM's absolute pixel sizes.
const HEADING_METRICS: [(f32, f32); 6] = [
    (27.0, 33.0),
    (20.0, 27.0),
    (17.0, 24.0),
    (15.0, 24.0),
    (14.0, 20.0),
    (13.0, 18.0),
];
/// Heading margins: `NotePreview.css` gives each level a top margin and a shared 4px bottom.
const HEADING_TOP: [f32; 6] = [24.0, 19.0, 15.0, 12.0, 9.0, 9.0];
const HEADING_BOTTOM: f32 = 4.0;
/// A paragraph's gap (`NotePreview.css` `.note-preview__body.yfm p { margin-bottom: 6px }`).
const PARAGRAPH_BOTTOM: f32 = 6.0;
/// YFM's big block gap — `pre`, `table`, `blockquote`, lists all end with 15px.
const BLOCK_GAP: f32 = 15.0;
/// The extra air above code/tables/quotes/callouts (`:where(pre, table, blockquote) { margin-top }
/// plus the editor's own 12px`).
const BLOCK_TOP: f32 = 12.0;
/// YFM list geometry: a 24px marker column, 26px per nesting level (the editor's own numbers).
const MARKER_COLUMN: f32 = 24.0;
pub const LIST_INDENT: f32 = 26.0;
/// YFM list bottom margin (`ul/ol { margin-block: 0 15px }`).
const LIST_BOTTOM: f32 = BLOCK_GAP;
/// Quote: 3px accent rule, 12px to the text (YFM `blockquote`).
const QUOTE_RULE: f32 = 3.0;
const QUOTE_PADDING: f32 = 12.0;
/// Fenced code: `pre > code`'s 16px padding + YFM's 0.875em body-derived size and 1.2 leading.
const CODE_PADDING: f32 = 16.0;
const CODE_RADIUS: f32 = 4.0;
const CODE_SIZE_FACTOR: f32 = 0.875;
const CODE_LINE_FACTOR: f32 = 1.2;
/// Inline code chip (`.yfm code`): `padding: 0.1em 0.4em 0.15em`, `border-radius: 4px`, painted in
/// `--yfm-inline-code-background` (= `--bg-selected`). The padding is `em` of the CODE size, which
/// is what makes the chip a pill around a smaller mono run.
const CODE_CHIP_PAD_X: f32 = 0.4;
const CODE_CHIP_PAD_TOP: f32 = 0.1;
const CODE_CHIP_PAD_BOTTOM: f32 = 0.15;
const CODE_CHIP_RADIUS: f32 = 4.0;
/// `sup`/`sub` are small and shifted off the line's baseline; `line-height: 0` in YFM keeps them
/// from growing the line box, which the row layout emulates by keeping every item `line` tall.
const SCRIPT_SIZE_FACTOR: f32 = 0.72;
const SUP_LIFT: f32 = 0.12;
const SUB_DROP: f32 = 0.12;
/// Table chrome (YFM `base.css`): 1px hairline, 8px radius, 10×20 cell padding.
const TABLE_BORDER: f32 = 1.0;
const TABLE_RADIUS: f32 = 8.0;
const TABLE_CELL_X: f32 = 20.0;
const TABLE_CELL_Y: f32 = 10.0;
/// `--yfm-table` has no minimum, but a column narrower than this can no longer show a word.
pub const TABLE_MIN_COLUMN: f32 = 80.0;
/// HR: `--yfm-hr-height: 4px; --yfm-hr-margin: 24px 0` (yfm-tokens.css).
const DIVIDER_HEIGHT: f32 = 4.0;
const DIVIDER_MARGIN: f32 = 24.0;
/// YFM note (`{% note … %}`): tinted 10% box, 20px padding, icon in the 64px left gutter.
const NOTE_PADDING: f32 = 20.0;
const NOTE_RADIUS: f32 = 10.0;
const NOTE_MARGIN: f32 = 20.0;
const NOTE_ICON: f32 = 24.0;
const NOTE_ICON_GAP: f32 = 20.0;
/// Obsidian callout (`> [!kind]`): the `.note-preview-callout` box.
const CALLOUT_RADIUS: f32 = 6.0;
const CALLOUT_PADDING_TOP: f32 = 16.0;
const CALLOUT_PADDING_LEFT: f32 = 12.0;
const CALLOUT_ICON_SIZE: f32 = 20.0;
const CALLOUT_ICON_LINE: f32 = 24.0;
const CALLOUT_ICON_GAP: f32 = 10.0;
/// YFM cut / toggle (`details.yfm-cut`): 5px around the 20px arrow, 30px indent, 15px tail.
const CUT_INDENT: f32 = 30.0;
const CUT_TITLE_PADDING_Y: f32 = 5.0;
const CUT_BODY_PADDING_Y: f32 = 5.0;
const CUT_BOTTOM_PADDING: f32 = 15.0;
const CUT_CHEVRON: f32 = 20.0;
const CUT_CHEVRON_GAP: f32 = 10.0;
/// Notion-style todo box (NotePreview.css overrides YFM's native input).
const CHECKBOX_SIZE: f32 = 17.0;
const CHECKBOX_RADIUS: f32 = 5.0;
const CHECKBOX_BORDER: f32 = 1.5;
/// Task rows are spaced by the checkbox margin (`.checkbox { margin-bottom: 6px }`), not the list gap.
const TODO_GAP: f32 = 6.0;
/// Images: placeholder box until the attachment store can feed real pixels.
const IMAGE_RADIUS: f32 = 4.0;
const IMAGE_PLACEHOLDER_HEIGHT: f32 = 180.0;

/// Which surface to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PreviewMode {
    /// The rendered YFM preview (⌘⇧P), and the temporary Blocks-mode body.
    #[default]
    Full,
    /// Literal Markdown, pre-wrap at the editor font — the read-only text-file body (the port's
    /// `.plain-text-preview`), ready for the surface that currently parses non-Markdown notes.
    #[allow(dead_code)]
    PlainText,
}

impl PreviewMode {
    /// The body's horizontal padding for this mode.
    fn gutter(self) -> f32 {
        match self {
            PreviewMode::Full => GUTTER,
            PreviewMode::PlainText => PLAIN_TEXT_GUTTER,
        }
    }
}

/// Render a note's Markdown as the read-only preview.
///
/// The returned element is the whole centred text column — `max-width` capped at
/// [`crate::theme::TextWidth::column`], centred with `margin-inline: auto`, and padded with the
/// shared gutter — so the pane can drop it straight into its scroll container beneath the title.
///
/// ```ignore
/// // in ui/editor_pane.rs, replacing the placeholder body:
/// let markdown = session.content.clone();
/// let mode = match session.mode {
///     EditorMode::Preview => ui::preview::PreviewMode::Full,
///     EditorMode::Blocks => ui::preview::PreviewMode::Full, // temporary body
///     _ => ui::preview::PreviewMode::PlainText,
/// };
/// ui::preview::render(&theme, &markdown, mode, cx)
/// ```
pub fn render(
    theme: &Theme,
    markdown: &str,
    mode: PreviewMode,
    store: Option<&Store>,
    cx: &mut App,
) -> AnyElement {
    let column = theme.text_width.column();
    let mut root = div()
        .flex()
        .flex_col()
        .w_full()
        .mx_auto()
        .px(px(mode.gutter()))
        .pt(px(TOP_PADDING))
        .pb(px(BOTTOM_PADDING));
    if let Some(max) = column {
        root = root.max_w(px(max));
    }

    match mode {
        PreviewMode::PlainText => root.child(plain_text(theme, markdown)).into_any_element(),
        PreviewMode::Full => {
            let blocks = markdown::markdown_to_blocks(markdown);
            // The space a table may occupy: the column cap less the two gutters. `None` when the
            // user picked `unlimited` (the table then keeps its intrinsic width and the column
            // clips it, like a narrow pane in the original).
            let available = column.map(|width| width - 2.0 * GUTTER);
            let family = reader_family(cx, theme.editor_font);
            let mono = mono_family(cx);
            let body_size = theme.editor_font.size();
            let body_face = face_metrics(cx, &family, body_size, FontWeight::NORMAL);
            let code_face =
                face_metrics(cx, &mono, body_size * CODE_SIZE_FACTOR, FontWeight::NORMAL);
            let preview = Preview::new(
                theme, &blocks, available, family, mono, body_face, code_face, store,
            );
            let children = preview.render_range(&blocks, 0..blocks.len(), 0, true, cx);
            root.children(children).into_any_element()
        }
    }
}

// ── The renderer ────────────────────────────────────────────────────────────────────────────

/// Everything one note's preview needs: the resolved per-font metrics, the list numbering of the
/// whole document (so an item nested under a callout still counts inside its run) and the width a
/// table has to fit in.
struct Preview<'a> {
    theme: &'a Theme,
    font: EditorFont,
    /// Body reading size in px (`--gn-editor-font-size`).
    body: f32,
    /// Body leading in px (`--gn-editor-line-height`).
    body_line: f32,
    /// List-item leading in px (`--gn-editor-list-line-height`).
    list_line: f32,
    /// Gap between list items in px (`--gn-editor-list-gap`).
    list_gap: f32,
    family: SharedString,
    mono: SharedString,
    /// Body face ascent/descent at [`Preview::body`] size, and the monospace face's at the fenced
    /// code size — used to sit an inline-code chip's text on the body's baseline.
    body_face: FaceMetrics,
    code_face: FaceMetrics,
    numbers: BTreeMap<String, ListNumber>,
    /// Numbered-list markers, already spelled the way the preview draws them: YFM's ordered lists
    /// count hierarchically (`2.1. `), unlike the editor's flat per-depth numbers (`2. `).
    markers: BTreeMap<String, String>,
    table_width: Option<f32>,
    /// The workspace store, for resolving `Attachments/…` image bytes (None on standalone surfaces).
    store: Option<&'a Store>,
}

/// A block's natural vertical margins, before adjacent margins are collapsed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spacing {
    top: f32,
    bottom: f32,
}

impl<'a> Preview<'a> {
    fn new(
        theme: &'a Theme,
        blocks: &[Block],
        table_width: Option<f32>,
        family: SharedString,
        mono: SharedString,
        body_face: FaceMetrics,
        code_face: FaceMetrics,
        store: Option<&'a Store>,
    ) -> Self {
        let font = theme.editor_font;
        let body = font.size();
        Self {
            theme,
            font,
            body,
            body_line: body * font.line_height(),
            list_line: body * font.list_line_height(),
            list_gap: font.list_gap(),
            family,
            mono,
            body_face,
            code_face,
            markers: numbered_markers(blocks),
            numbers: block_model::list_numbers(blocks),
            table_width,
            store,
        }
    }

    /// The document body: every block in order, with the original's collapsed-margin rhythm.
    ///
    /// CSS sibling margins collapse to the larger of the two, and the preview relies on that
    /// (a paragraph's 6px bottom against a heading's 24px top gives 24px, not 30px). gpui has no
    /// margin collapsing, so each element carries only its *top* offset, computed as the larger of
    /// the previous block's natural bottom and this block's natural top.
    fn render_range(
        &self,
        blocks: &[Block],
        range: Range<usize>,
        depth_base: i32,
        first_in_container: bool,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut elements: Vec<AnyElement> = Vec::new();
        let mut previous_bottom = 0.0f32;
        let mut is_first = first_in_container;
        let mut index = range.start;

        while index < range.end {
            let block = &blocks[index];
            let (element, next, spacing) = if is_list_item(block.block_type) {
                self.list_run(blocks, index, range.end, depth_base)
            } else if let Some(end) = container_end(blocks, index, range.end) {
                (
                    self.container(blocks, index, end, depth_base, cx),
                    end,
                    block_spacing(block, self.list_gap),
                )
            } else {
                (
                    self.block_element(block, relative_depth(block, depth_base), cx),
                    index + 1,
                    block_spacing(block, self.list_gap),
                )
            };
            let top = if is_first {
                0.0
            } else {
                spacing.top.max(previous_bottom)
            };
            elements.push(div().w_full().mt(px(top)).child(element).into_any_element());
            previous_bottom = spacing.bottom;
            is_first = false;
            index = next;
        }
        elements
    }

    /// One non-list block. Lists are rendered as a run (`list_run`), containers recurse.
    fn block_element(&self, block: &Block, depth: usize, cx: &mut App) -> AnyElement {
        let indent = depth as f32 * LIST_INDENT;
        let element = match block.block_type {
            BlockType::Heading1
            | BlockType::Heading2
            | BlockType::Heading3
            | BlockType::Heading4
            | BlockType::Heading5
            | BlockType::Heading6 => return self.heading(block, indent, cx),
            BlockType::Text => self.text_block(block, indent),
            BlockType::Quote => self.quote(block, indent),
            BlockType::Callout => self.callout(block, indent),
            BlockType::Toggle => self.cut(block, Vec::new(), indent),
            BlockType::Code => self.code_block(block, indent),
            BlockType::Table => match &block.table {
                Some(table) => self.table(table, cx),
                None => div().into_any_element(),
            },
            BlockType::Divider => div()
                .w_full()
                .h(px(DIVIDER_HEIGHT))
                .bg(self.theme.line)
                .into_any_element(),
            BlockType::Image => self.image(block, indent, cx),
            // A list item reached outside a run (malformed nesting): draw it as a plain row.
            BlockType::Bulleted | BlockType::Numbered | BlockType::Todo => {
                self.list_item(block, depth)
            }
        };
        element
    }

    // ── Containers ─────────────────────────────────────────────────────────────────────────

    /// A block that owns the following deeper blocks: a YFM note/callout or a cut/toggle.
    fn container(
        &self,
        blocks: &[Block],
        index: usize,
        end: usize,
        depth_base: i32,
        cx: &mut App,
    ) -> AnyElement {
        let block = &blocks[index];
        let child_depth = block.depth_or_zero() + 1;
        let children = self.render_range(blocks, index + 1..end, child_depth, true, cx);
        let depth = relative_depth(block, depth_base);
        let indent = depth as f32 * LIST_INDENT;
        match block.block_type {
            BlockType::Toggle => self.cut(block, children, indent),
            BlockType::Callout if block.yfm.is_some() => self.yfm_note(block, children, indent),
            _ => self.callout(block, indent),
        }
    }

    // ── Headings ───────────────────────────────────────────────────────────────────────────

    fn heading(&self, block: &Block, indent: f32, _cx: &App) -> AnyElement {
        let level = block.block_type.heading_level().unwrap_or(1) as usize;
        let (size, line) = heading_metrics(block.block_type);
        // Headings are set in the note's own font at 600; a serif's H1/H2 read as headings at
        // their regular weight (NotePreview.css), which is also the editor's rule.
        let weight = if self.font == EditorFont::Serif && level <= 2 {
            FontWeight::NORMAL
        } else {
            FontWeight::SEMIBOLD
        };
        let (color, background) = self.block_colors(block);
        // `.note-preview__body.yfm h1 { letter-spacing: -0.005em }`,
        // `h2 { letter-spacing: -0.004em }`; h3–h6 declare none (and inherit nothing).
        let tracking = match level {
            1 => Some(crate::theme::track(crate::theme::TRACK_H1, size)),
            2 => Some(crate::theme::track(crate::theme::TRACK_H2, size)),
            _ => None,
        };
        let content = self.inline_html_at(&block.html, size, line, color, weight, tracking);
        let element = div().w_full().ml(px(indent)).child(content);
        self.paint_block_color(element, background, true)
    }

    // ── Paragraphs ─────────────────────────────────────────────────────────────────────────

    fn text_block(&self, block: &Block, indent: f32) -> AnyElement {
        let (color, background) = self.block_colors(block);
        let content = self.inline_html(&block.html, color);
        let element = div().w_full().ml(px(indent)).child(content);
        self.paint_block_color(element, background, false)
    }

    // ── Lists ──────────────────────────────────────────────────────────────────────────────

    /// One run of list items: contiguous list blocks at (or under) the run's first depth.
    ///
    /// A run ends at anything that is not a list item, at a shallower depth, or when a different
    /// list kind starts at the run's own depth — that last one is two lists in Markdown, so the
    /// original renders 15px between them rather than a list-item gap.
    fn list_run(
        &self,
        blocks: &[Block],
        start: usize,
        end: usize,
        depth_base: i32,
    ) -> (AnyElement, usize, Spacing) {
        let stop = list_run_end(blocks, start, end, depth_base);
        let mut container = div().flex().flex_col().w_full();
        for index in start..stop {
            let block = &blocks[index];
            let depth = relative_depth(block, depth_base);
            let next_depth = blocks
                .get(index + 1)
                .filter(|_| index + 1 < stop)
                .map(|next| relative_depth(next, depth_base));
            // A nested item starts flush under its parent (the nested list has no top margin), and
            // the LAST item's gap collapses into the list's own 15px bottom margin.
            let bottom = if index + 1 >= stop {
                0.0
            } else if next_depth.is_some_and(|next| next > depth) {
                0.0
            } else if block.block_type == BlockType::Todo {
                TODO_GAP
            } else {
                self.list_gap
            };
            container = container.child(
                div()
                    .w_full()
                    .mb(px(bottom))
                    .child(self.list_item(block, depth)),
            );
        }
        (
            container.into_any_element(),
            stop,
            Spacing {
                top: 0.0,
                bottom: LIST_BOTTOM,
            },
        )
    }

    /// A marker column (24px) plus the item's text, indented 26px per nesting level.
    fn list_item(&self, block: &Block, depth: usize) -> AnyElement {
        let (color, background) = self.block_colors(block);
        let marker: Div = if block.block_type == BlockType::Todo {
            self.todo_marker(block)
        } else {
            let label = self
                .markers
                .get(&block.id)
                .cloned()
                .unwrap_or_else(|| list_marker(block, &self.numbers));
            self.text_marker(label)
        };
        let content = self.inline_html_at(
            &block.html,
            self.body,
            self.list_line,
            color,
            FontWeight::NORMAL,
            None,
        );
        let row = div()
            .flex()
            .items_start()
            .w_full()
            .ml(px(depth as f32 * LIST_INDENT))
            .child(marker)
            .child(div().flex_1().min_w_0().child(content));
        self.paint_block_color(row, background, false)
    }

    /// The bullet / number column: right-aligned in 24px, like a CSS `::marker` box.
    fn text_marker(&self, marker: String) -> Div {
        div()
            .w(px(MARKER_COLUMN))
            .flex_none()
            .flex()
            .justify_end()
            .text_size(px(self.body))
            .line_height(px(self.list_line))
            .font_family(self.family.clone())
            .text_color(self.theme.text_1)
            .child(marker)
    }

    /// The task checkbox, standing in the marker column as the original's `li > .checkbox` does.
    fn todo_marker(&self, block: &Block) -> Div {
        let checked = block.checked.unwrap_or(false);
        let mut boxed = div()
            .w(px(CHECKBOX_SIZE))
            .h(px(CHECKBOX_SIZE))
            .rounded(px(CHECKBOX_RADIUS))
            .border(px(CHECKBOX_BORDER))
            .border_color(if checked {
                self.theme.accent
            } else {
                self.theme.text_4
            })
            .flex()
            .items_center()
            .justify_center();
        if checked {
            boxed =
                boxed
                    .bg(self.theme.accent)
                    .child(glyph("check", CHECKBOX_SIZE * 0.65, white()));
        }
        div()
            .w(px(MARKER_COLUMN))
            .flex_none()
            .flex()
            .items_start()
            .pt(px((self.list_line - CHECKBOX_SIZE) / 2.0))
            .child(boxed)
    }

    // ── Quotes ─────────────────────────────────────────────────────────────────────────────

    fn quote(&self, block: &Block, indent: f32) -> AnyElement {
        let (color, background) = self.block_colors(block);
        let content = self.inline_html(&block.html, color);
        let element = div()
            .w_full()
            .ml(px(indent))
            .border_l(px(QUOTE_RULE))
            .border_color(self.theme.accent)
            .pl(px(QUOTE_PADDING))
            .child(content);
        self.paint_block_color(element, background, false)
    }

    // ── Callouts ───────────────────────────────────────────────────────────────────────────

    /// A callout block outside a YFM note: Obsidian's `> [!kind]` box, icon + text on a tinted
    /// panel (`NotePreview.css` `.note-preview-callout`).
    fn callout(&self, block: &Block, indent: f32) -> AnyElement {
        let (color, _) = self.block_colors(block);
        let icon = callout_icon(block.callout_kind.as_deref());
        let content = self.inline_html(&block.html, color);
        div()
            .flex()
            .items_start()
            .w_full()
            .ml(px(indent))
            .rounded(px(CALLOUT_RADIUS))
            .bg(self.theme.bg_hover)
            .pt(px(CALLOUT_PADDING_TOP))
            .pb(px(CALLOUT_PADDING_TOP))
            .pr(px(CALLOUT_PADDING_TOP))
            .pl(px(CALLOUT_PADDING_LEFT))
            .child(
                div()
                    .flex_none()
                    .mr(px(CALLOUT_ICON_GAP))
                    .px(px(2.0))
                    .text_size(px(CALLOUT_ICON_SIZE))
                    .line_height(px(CALLOUT_ICON_LINE))
                    .child(icon),
            )
            .child(div().flex_1().min_w_0().child(content))
            .into_any_element()
    }

    /// A YFM note (`{% note warning %}`): the kind's tinted box with its icon in the 64px gutter.
    /// The body is the blocks nested under it (the block model keeps the quoted title as the
    /// block's own html).
    fn yfm_note(&self, block: &Block, children: Vec<AnyElement>, indent: f32) -> AnyElement {
        let kind = block.callout_kind.as_deref().unwrap_or("info");
        let accent = yfm_kind_color(kind, self.theme);
        let title = inline_text(&block.html);
        let title = if title.trim().is_empty() {
            yfm_kind_label(kind).to_string()
        } else {
            title
        };
        let mut content = div().flex().flex_col().flex_1().min_w_0();
        // `.yfm-note .yfm-note-title { font-weight: 700 }`, 6px below (NotePreview's `p` margin).
        content = content.child(
            div().mb(px(PARAGRAPH_BOTTOM)).child(
                div()
                    .text_size(px(self.body))
                    .line_height(px(self.body_line))
                    .font_family(self.family.clone())
                    .font_weight(FontWeight::BOLD)
                    .text_color(self.theme.text_1)
                    .child(title),
            ),
        );
        content = content.children(children);

        div()
            .flex()
            .items_start()
            .w_full()
            .ml(px(indent))
            .p(px(NOTE_PADDING))
            .rounded(px(NOTE_RADIUS))
            .bg(Hsla { a: 0.10, ..accent })
            .child(
                div()
                    .w(px(NOTE_ICON))
                    .h(px(NOTE_ICON))
                    .flex_none()
                    .mr(px(NOTE_ICON_GAP))
                    .rounded_full()
                    .bg(accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .font_family(SharedString::new_static(UI_FONT))
                    .font_weight(FontWeight::BOLD)
                    .text_color(white())
                    .child("i"),
            )
            .child(content)
            .into_any_element()
    }

    // ── Cuts / toggles ─────────────────────────────────────────────────────────────────────

    /// A YFM cut / `<details>` toggle: a chevron + title row, and (when expanded) the body blocks
    /// indented 30px, as `details.yfm-cut` lays them out. There is no input handling yet, so a cut
    /// renders in the state the file recorded.
    fn cut(&self, block: &Block, children: Vec<AnyElement>, indent: f32) -> AnyElement {
        let collapsed = block.collapsed.unwrap_or(false);
        let (color, _) = self.block_colors(block);
        let title = self.inline_html_at(
            &block.html,
            self.body,
            self.body * 1.2,
            color,
            FontWeight::NORMAL,
            None,
        );
        let chevron = glyph(
            if collapsed {
                "chevron-right"
            } else {
                "chevron-down"
            },
            12.0,
            self.theme.text_2,
        );
        let mut element = div().flex().flex_col().w_full().ml(px(indent)).child(
            div()
                .flex()
                .items_start()
                .w_full()
                .py(px(CUT_TITLE_PADDING_Y))
                .pl(px(CUT_INDENT))
                .child(
                    div()
                        .w(px(CUT_CHEVRON))
                        .h(px(CUT_CHEVRON))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(chevron),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(CUT_CHEVRON_GAP))
                        .child(title),
                ),
        );
        if !collapsed && !children.is_empty() {
            element = element.child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .pl(px(CUT_INDENT))
                    .pt(px(CUT_BODY_PADDING_Y))
                    .pb(px(CUT_BOTTOM_PADDING))
                    .children(children),
            );
        }
        element.into_any_element()
    }

    // ── Code ───────────────────────────────────────────────────────────────────────────────

    /// A fenced code block: YFM's `pre > code` — `bg-panel-2` wash, 4px radius, 16px padding, mono at
    /// `0.875em` and 1.2 leading, wrapping long lines (`pre-wrap` + `word-break`).
    fn code_block(&self, block: &Block, indent: f32) -> AnyElement {
        let code = markdown::inline_html_to_code_text(&block.html).replace('\t', "  ");
        let size = self.body * CODE_SIZE_FACTOR;
        let line = size * CODE_LINE_FACTOR;
        let runs = self.code_runs(block.language.as_deref(), &code);
        div()
            .w_full()
            .ml(px(indent))
            .p(px(CODE_PADDING))
            .rounded(px(CODE_RADIUS))
            // `--yfm-color-code-background: var(--bg-panel-2)` in yfm-tokens.css — the fence sits a
            // shade lighter than the inline-code wash (`--bg-selected`).
            .bg(self.theme.bg_panel_2)
            .overflow_hidden()
            .text_size(px(size))
            .line_height(px(line))
            .font_family(self.mono.clone())
            .text_color(self.theme.text_1)
            .whitespace_normal()
            .child(StyledText::new(SharedString::from(code)).with_runs(runs))
            .into_any_element()
    }

    /// The gpui text runs for a fence's code: the syntax tokenizer's palette mapped onto the
    /// preview's mono face. The wrapper keeps the code block's geometry; only the run colours and
    /// the keyword/title weights change (the original's highlight.js theme bolds those classes).
    fn code_runs(&self, language: Option<&str>, code: &str) -> Vec<TextRun> {
        let mono = &self.mono;
        syntax::code_runs(language, code, self.theme)
            .into_iter()
            .map(|run: CodeRun| {
                let mut run_font = font(mono.clone());
                if run.bold {
                    run_font.weight = FontWeight::BOLD;
                }
                TextRun {
                    len: run.range.end.saturating_sub(run.range.start),
                    font: run_font,
                    color: run.color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                    letter_spacing: None,
                }
            })
            .collect()
    }

    // ── Tables ─────────────────────────────────────────────────────────────────────────────

    /// A GFM table. The browser lays the original's `<table>` out with auto table layout: columns
    /// are as wide as their content wants, the table is only as wide as its columns, and when the
    /// content does not fit the text column the columns share the shortfall. `column_widths` is
    /// that algorithm, measured with the text system so a column is as wide as its widest cell.
    fn table(&self, table: &TableData, cx: &App) -> AnyElement {
        let header = table.header_row.unwrap_or(false);
        let columns = table_columns(table);
        if columns == 0 {
            return div().into_any_element();
        }
        let head: Vec<String> = if header {
            (0..columns)
                .map(|column| {
                    table
                        .cells
                        .first()
                        .and_then(|row| row.get(column))
                        .cloned()
                        .unwrap_or_default()
                })
                .collect()
        } else {
            // GFM has no headerless table: the file carries an empty header row, and the original
            // preview renders it as one (a blank row with the header's wash).
            vec![String::new(); columns]
        };
        let body: &[Vec<String>] = if header && !table.cells.is_empty() {
            &table.cells[1..]
        } else {
            &table.cells
        };

        // A cell needs its text width plus the 2×20px padding; the extra 2px absorbs advance-sum
        // rounding (and a cell's trailing space), so a word never wraps by a hair.
        let mut natural: Vec<f32> = vec![0.0; columns];
        for (column, cell) in head.iter().enumerate() {
            natural[column] = natural[column]
                .max(self.measure_cell(cx, cell, FontWeight(500.0)) + 2.0 * TABLE_CELL_X + 2.0);
        }
        for row in body {
            for (column, cell) in row.iter().enumerate().take(columns) {
                natural[column] = natural[column].max(
                    self.measure_cell(cx, cell, FontWeight::NORMAL) + 2.0 * TABLE_CELL_X + 2.0,
                );
            }
        }
        let widths = column_widths(&natural, self.table_width, TABLE_MIN_COLUMN);
        let aligns: Vec<TextAlign> = (0..columns)
            .map(|column| text_align(column_align(table, column)))
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + 2.0 * TABLE_BORDER;

        let mut container = div()
            .flex()
            .flex_col()
            .w(px(total))
            .rounded(px(TABLE_RADIUS))
            .border(px(TABLE_BORDER))
            .border_color(self.theme.line)
            .overflow_hidden();
        container = container.child(self.table_row(&head, None, &widths, &aligns, columns, true));
        for (index, row) in body.iter().enumerate() {
            let last = index + 1 == body.len();
            // `.yfm table tr:nth-child(2n)`: the second, fourth, … BODY row carries the stripe wash.
            let stripe = (index + 1) % 2 == 0;
            container =
                container.child(self.table_row(row, Some(stripe), &widths, &aligns, columns, last));
        }
        container.into_any_element()
    }

    /// One `<tr>`: equal-height cells, a header wash on the first row, YFM's stripe wash on even
    /// body rows, and no inner rule on the last row.
    #[allow(clippy::too_many_arguments)]
    fn table_row(
        &self,
        cells: &[String],
        stripe: Option<bool>,
        widths: &[f32],
        aligns: &[TextAlign],
        columns: usize,
        last_row: bool,
    ) -> AnyElement {
        let header = stripe.is_none();
        let mut row = div().flex().w_full();
        if header || stripe == Some(true) {
            row = row.bg(self.theme.bg_panel_2);
        }
        for column in 0..columns {
            let html = cells.get(column).map(String::as_str).unwrap_or("");
            row = row.child(self.table_cell(
                html,
                column,
                columns,
                widths.get(column).copied().unwrap_or(TABLE_MIN_COLUMN),
                aligns.get(column).copied().unwrap_or(TextAlign::Left),
                header,
                last_row,
            ));
        }
        row.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn table_cell(
        &self,
        html: &str,
        column: usize,
        columns: usize,
        width: f32,
        align: TextAlign,
        header: bool,
        last_row: bool,
    ) -> AnyElement {
        let weight = if header {
            FontWeight(500.0)
        } else {
            FontWeight::NORMAL
        };
        let content = self.inline_html_at(
            html,
            self.body,
            self.body_line,
            self.theme.text_1,
            weight,
            None,
        );
        let mut cell = div()
            .w(px(width))
            .min_w_0()
            .py(px(TABLE_CELL_Y))
            .px(px(TABLE_CELL_X))
            .text_align(align)
            .border_color(self.theme.line);
        if column + 1 < columns {
            cell = cell.border_r(px(TABLE_BORDER));
        }
        if !last_row {
            cell = cell.border_b(px(TABLE_BORDER));
        }
        cell.child(content).into_any_element()
    }

    /// The widest unwrapped line of a cell, measured with the active editor font. Table layout is
    /// the one place the port needs real measurements — a column has to be as wide as its content,
    /// which gpui only reports through the text system.
    fn measure_cell(&self, cx: &App, html: &str, weight: FontWeight) -> f32 {
        let text = self.doc(html).text();
        let mut widest = 0.0f32;
        for line in text.split('\n') {
            if line.is_empty() {
                continue;
            }
            widest = widest.max(measure_text(cx, line, self.body, &self.family, weight));
        }
        widest
    }

    // ── Images ─────────────────────────────────────────────────────────────────────────────

    /// Images are placeholders until the attachment store can hand the preview real pixels: a
    /// rounded box in the code wash with the picture glyph and the alt text, sized to the width
    /// the note recorded (or the full text column).
    fn image(&self, block: &Block, indent: f32, cx: &mut App) -> AnyElement {
        let image = block.image.clone().unwrap_or_default();
        // A workspace attachment renders as real pixels when the store is available; external and
        // unknown sources keep the labelled placeholder below.
        if let Some(store) = self.store {
            if crate::ui::images::is_attachment_ref(&image.src) {
                let cap = self.table_width.unwrap_or(760.0);
                let max_width = image
                    .width
                    .map(|width| (width as f32).min(cap))
                    .unwrap_or(cap);
                let alt = image.alt.clone().unwrap_or_default();
                return div()
                    .w_full()
                    .ml(px(indent))
                    .flex()
                    .flex_col()
                    .child(crate::ui::images::render_image(
                        self.theme, store, &image.src, &alt, max_width, None, cx,
                    ))
                    .into_any_element();
            }
        }
        let alt = image
            .alt
            .as_deref()
            .map(str::trim)
            .filter(|alt| !alt.is_empty());
        let label = alt
            .map(str::to_string)
            .unwrap_or_else(|| file_label(&image.src));
        let external = is_external_src(&image.src);
        let width = image
            .width
            .map(|width| width as f32)
            .filter(|width| *width > 1.0);
        let mut placeholder = div()
            .h(px(IMAGE_PLACEHOLDER_HEIGHT))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .rounded(px(IMAGE_RADIUS))
            .bg(self.theme.bg_selected);
        placeholder = match (width, self.table_width) {
            (Some(width), Some(available)) => placeholder.w(px(width.min(available).max(80.0))),
            (Some(width), None) => placeholder.w(px(width.max(80.0))),
            (None, _) => placeholder.w_full(),
        };
        placeholder = placeholder
            .child(glyph("image-icon", 28.0, self.theme.text_3))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_family(SharedString::new_static(UI_FONT))
                    .text_color(self.theme.text_3)
                    .child(label),
            );
        let mut element = div().w_full().ml(px(indent)).flex().flex_col();
        element = element.child(placeholder);
        if external {
            element = element.child(
                div()
                    .mt(px(4.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .font_family(SharedString::new_static(UI_FONT))
                    .text_color(self.theme.text_4)
                    .child("External image"),
            );
        }
        element.into_any_element()
    }

    // ── Colour / inline plumbing ───────────────────────────────────────────────────────────

    /// The text colour and background wash recorded on a block (`{red}(…)` / `{bg:red}(…)`).
    fn block_colors(&self, block: &Block) -> (Hsla, Option<Hsla>) {
        match block.color {
            None | Some(BlockColor::Default) => (self.theme.text_1, None),
            Some(color) => {
                let index = BlockColor::ALL
                    .iter()
                    .position(|candidate| *candidate == color)
                    .unwrap_or(0);
                if color.is_background() {
                    (self.theme.text_1, Some(self.theme.note_color_bgs[index]))
                } else {
                    (self.theme.note_colors[index], None)
                }
            }
        }
    }

    /// Paint a block's colour wash: `NotePreview.css` gives a coloured block 2px of padding that
    /// reaches past the text (and the margins give it back).
    fn paint_block_color(
        &self,
        element: Div,
        background: Option<Hsla>,
        heading: bool,
    ) -> AnyElement {
        match background {
            Some(background) if heading => element
                .bg(background)
                .px(px(2.0))
                .mx(px(-2.0))
                .rounded(px(3.0))
                .into_any_element(),
            Some(background) => element
                .bg(background)
                .p(px(2.0))
                .mx(px(-2.0))
                .rounded(px(3.0))
                .into_any_element(),
            None => element.into_any_element(),
        }
    }

    /// Parse a block's inline HTML into a preview doc (soft breaks become real line breaks, as the
    /// original's transform renders them as `<br>`; wiki-link brackets are hidden read-only).
    fn doc(&self, html: &str) -> InlineDoc {
        InlineDoc::parse(&html_line_breaks(html))
    }

    fn inline_html(&self, html: &str, color: Hsla) -> AnyElement {
        let doc = self.doc(html);
        self.inline_doc_at(
            &doc,
            self.body,
            self.body_line,
            color,
            FontWeight::NORMAL,
            None,
        )
    }

    /// Shape one inline doc at the given face/size, with optional CSS `letter-spacing` applied to
    /// every run (only the headings declare tracking in `NotePreview.css`).
    fn inline_html_at(
        &self,
        html: &str,
        size: f32,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        let doc = self.doc(html);
        self.inline_doc_at(&doc, size, line, color, weight, letter_spacing)
    }

    /// Shape one inline doc at the given face/size.
    ///
    /// Almost every block is a single [`StyledText`], which wraps across style boundaries exactly
    /// like the browser. A block that mixes in something shaped text cannot express — a padded
    /// inline-code chip, or a `sup`/`sub` at another size and baseline — takes the per-run row
    /// layout instead ([`Preview::inline_run_row`]).
    fn inline_doc_at(
        &self,
        doc: &InlineDoc,
        size: f32,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        if doc.runs.is_empty() {
            return div().into_any_element();
        }
        if doc
            .runs
            .iter()
            .any(|run| run.marks.code || run.marks.sup || run.marks.sub)
        {
            return self.inline_run_row(doc, size, line, color, weight, letter_spacing);
        }
        let (text, runs) = self.text_runs(doc, color, weight, letter_spacing);
        if text.is_empty() {
            return div().into_any_element();
        }
        div()
            .w_full()
            .whitespace_normal()
            .text_size(px(size))
            .line_height(px(line))
            .font_family(self.family.clone())
            .child(StyledText::new(text).with_runs(runs))
            .into_any_element()
    }

    /// The gpui text runs for one inline doc, plus the text they spell.
    ///
    /// [`inline::text_runs`] cannot carry a block's base weight (a heading is 600 without a `<b>`),
    /// so the runs are built here from [`inline::resolve_style`] with the preview's own colour rules:
    /// YFM links are accent-coloured and NOT underlined, wiki links use `--accent`, and inline code
    /// gets the mono face plus the grey wash.
    fn text_runs(
        &self,
        doc: &InlineDoc,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> (SharedString, Vec<TextRun>) {
        let mut text = String::new();
        let mut runs = Vec::with_capacity(doc.runs.len());
        for run in &doc.runs {
            let display = display_run_text(run);
            if display.is_empty() {
                continue;
            }
            text.push_str(&display);
            runs.push(self.text_run(run, &display, color, weight, letter_spacing));
        }
        (text.into(), runs)
    }

    /// How one run paints: the face (family/weight/style), ink colour, background wash and the two
    /// decorations. Shared by the shaped path and the per-run row so the two cannot drift.
    fn run_paint(&self, run: &Run, color: Hsla, weight: FontWeight) -> RunPaint {
        let style = resolve_style(run, self.theme);
        let mut font = gpui::font(self.family.clone());
        font.weight = if run.marks.bold {
            FontWeight::BOLD
        } else {
            weight
        };
        if run.marks.italic {
            font.style = FontStyle::Italic;
        }
        if run.marks.code || run.marks.samp {
            font.family = self.mono.clone();
        }
        let mut run_color = run_color(run, &style, self.theme, color);
        let mut background = style.background;
        if run.marks.code {
            // `.yfm code { background: var(--bg-selected) }`; a link keeps its own colour
            // (`.yfm a code { color: inherit }`).
            background = Some(self.theme.bg_selected);
            if run.marks.link.is_none() {
                run_color = self.theme.text_1;
            }
        }
        RunPaint {
            font,
            color: run_color,
            background,
            underline: run.marks.underline,
            strike: run.marks.strike,
        }
    }

    /// One gpui [`TextRun`] for `text`, which must be a slice of this run's display text.
    fn text_run(
        &self,
        run: &Run,
        text: &str,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> TextRun {
        let paint = self.run_paint(run, color, weight);
        TextRun {
            len: text.len(),
            font: paint.font,
            color: paint.color,
            background_color: paint.background,
            // YFM strips the underline from links (`.yfm a { text-decoration: none }`); only an
            // explicit `<u>` / `<ins>` mark draws one in the preview.
            underline: paint.underline.then(|| UnderlineStyle {
                color: Some(paint.color),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: paint.strike.then(|| StrikethroughStyle {
                color: Some(paint.color),
                thickness: px(1.0),
            }),
            letter_spacing,
        }
    }

    /// The body face's ascent/descent scaled to `size` (font metrics are linear in px, so a heading's
    /// row can align a chip against its own baseline).
    fn body_face_at(&self, size: f32) -> FaceMetrics {
        self.body_face.scaled(size / self.body)
    }

    /// The monospace face's ascent/descent at the code size for a block set at `size`.
    fn code_face_at(&self, size: f32) -> FaceMetrics {
        self.code_face.scaled(size / self.body)
    }

    /// The per-run row: prose split into word-sized flex items, inline code as chips, `sup`/`sub` as
    /// small shifted items. Fixed item heights (`line`) make every wrapped line exactly one body
    /// line tall, and the greedy flex wrap keeps line breaks close to the browser's.
    fn inline_run_row(
        &self,
        doc: &InlineDoc,
        size: f32,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        let mut row = div()
            .flex()
            .flex_wrap()
            .w_full()
            .whitespace_normal()
            .text_size(px(size))
            .line_height(px(line))
            .font_family(self.family.clone());
        for run in &doc.runs {
            let display = display_run_text(run);
            if display.is_empty() {
                continue;
            }
            if run.marks.code {
                // A chip is atomic (`Seq Scan` must not break between its words); only a hard line
                // break splits it.
                for (index, part) in display.split('\n').enumerate() {
                    if index > 0 {
                        row = row.child(row_line_break());
                    }
                    if !part.is_empty() {
                        row = row.child(self.code_chip(
                            part,
                            run,
                            size,
                            line,
                            color,
                            weight,
                            letter_spacing,
                        ));
                    }
                }
            } else if run.marks.sup || run.marks.sub {
                for (index, part) in display.split('\n').enumerate() {
                    if index > 0 {
                        row = row.child(row_line_break());
                    }
                    if !part.is_empty() {
                        row = row.child(self.script_item(
                            part,
                            run,
                            size,
                            line,
                            color,
                            weight,
                            letter_spacing,
                        ));
                    }
                }
            } else {
                for chunk in prose_chunks(&display) {
                    row = match chunk {
                        ProseChunk::Word(word) => row.child(self.prose_item(
                            word,
                            run,
                            line,
                            color,
                            weight,
                            letter_spacing,
                        )),
                        ProseChunk::Break => row.child(row_line_break()),
                    };
                }
            }
        }
        row.into_any_element()
    }

    /// One word (with its trailing space) of prose, as a fixed-height flex item (the row supplies
    /// the text size and leading).
    fn prose_item(
        &self,
        text: &str,
        run: &Run,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        div()
            .h(px(line))
            .child(
                StyledText::new(SharedString::from(text.to_string())).with_runs(vec![
                    self.text_run(run, text, color, weight, letter_spacing),
                ]),
            )
            .into_any_element()
    }

    /// `sup`/`sub`: the same family at `0.72em`, shifted off the computed body baseline (YFM's
    /// `line-height: 0` is emulated by keeping the item `line` tall, so the line box does not grow).
    fn script_item(
        &self,
        text: &str,
        run: &Run,
        size: f32,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        let script_size = size * SCRIPT_SIZE_FACTOR;
        let delta = baseline_of(line, self.body_face_at(size))
            - baseline_of(line, self.body_face_at(script_size));
        let offset = if run.marks.sup {
            -delta - size * SUP_LIFT
        } else {
            delta + size * SUB_DROP
        };
        div()
            .h(px(line))
            .relative()
            .top(px(offset))
            .child(div().text_size(px(script_size)).child(
                StyledText::new(SharedString::from(text.to_string())).with_runs(vec![
                    self.text_run(run, text, color, weight, letter_spacing),
                ]),
            ))
            .into_any_element()
    }

    /// Inline code as the preview's chip: mono at `0.875em`, `--bg-selected` wash, 4px radius and
    /// the stylesheet's `0.1em / 0.4em / 0.15em` padding. The chip's text is lifted onto the body
    /// baseline with the measured font metrics, so the pill sits centred on the text line rather
    /// than enlarging it.
    fn code_chip(
        &self,
        text: &str,
        run: &Run,
        size: f32,
        line: f32,
        color: Hsla,
        weight: FontWeight,
        letter_spacing: Option<gpui::Pixels>,
    ) -> AnyElement {
        let chip_size = size * CODE_SIZE_FACTOR;
        let face = self.code_face_at(size);
        let pad_x = chip_size * CODE_CHIP_PAD_X;
        let pad_top = chip_size * CODE_CHIP_PAD_TOP;
        let pad_bottom = chip_size * CODE_CHIP_PAD_BOTTOM;
        // Where the pill has to start so that its text's baseline lands on the body's baseline.
        let offset = baseline_of(line, self.body_face_at(size)) - pad_top - face.ascent;
        let mut text_run = self.text_run(run, text, color, weight, letter_spacing);
        // The pill paints the wash; the run must not paint a second rectangle over it.
        text_run.background_color = None;
        div()
            .h(px(line))
            .child(
                div()
                    .mt(px(offset))
                    .px(px(pad_x))
                    .pt(px(pad_top))
                    .pb(px(pad_bottom))
                    .rounded(px(CODE_CHIP_RADIUS))
                    .bg(self.theme.bg_selected)
                    .text_size(px(chip_size))
                    .line_height(px(face.ascent + face.descent))
                    .child(
                        StyledText::new(SharedString::from(text.to_string()))
                            .with_runs(vec![text_run]),
                    ),
            )
            .into_any_element()
    }
}

/// How a run paints, before it is turned into gpui [`TextRun`]s.
struct RunPaint {
    font: gpui::Font,
    color: Hsla,
    background: Option<Hsla>,
    underline: bool,
    strike: bool,
}

/// The ascent/descent of one face at one size, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FaceMetrics {
    ascent: f32,
    descent: f32,
}

impl FaceMetrics {
    fn scaled(self, factor: f32) -> Self {
        Self {
            ascent: self.ascent * factor,
            descent: self.descent * factor,
        }
    }
}

/// The baseline of a gpui line box: the font box is centred in `line`, so the baseline sits
/// `(line - ascent - descent) / 2 + ascent` below the box top.
fn baseline_of(line: f32, face: FaceMetrics) -> f32 {
    (line - face.ascent - face.descent) / 2.0 + face.ascent
}

/// A zero-height full-width flex item: in a wrapping row it forces everything after it onto the
/// next line, i.e. a hard line break.
fn row_line_break() -> AnyElement {
    div().w_full().h(px(0.0)).flex_none().into_any_element()
}

/// A chunk of prose for the per-run row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProseChunk<'a> {
    /// A word plus the single space that follows it (so a flex line's width includes the gap that
    /// precedes the next word, like the browser's line breaking). A run of spaces keeps its own
    /// chunks.
    Word(&'a str),
    /// A hard line break (`<br>` → newline in the block html).
    Break,
}

/// Split prose into row items at word boundaries and hard line breaks.
fn prose_chunks(text: &str) -> Vec<ProseChunk<'_>> {
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < text.len() {
        let ch = text[index..].chars().next().unwrap_or(' ');
        match ch {
            '\n' => {
                if start < index {
                    chunks.push(ProseChunk::Word(&text[start..index]));
                }
                chunks.push(ProseChunk::Break);
                index += 1;
                start = index;
            }
            ' ' => {
                // Attach the space to the word on its left; a leading space (or the second of two)
                // becomes its own chunk so it is not lost.
                let end = index + 1;
                if start < index {
                    chunks.push(ProseChunk::Word(&text[start..end]));
                } else {
                    chunks.push(ProseChunk::Word(&text[index..end]));
                }
                index = end;
                start = index;
            }
            _ => index += ch.len_utf8(),
        }
    }
    if start < text.len() {
        chunks.push(ProseChunk::Word(&text[start..]));
    }
    chunks
}

// ── Font resolution ────────────────────────────────────────────────────────────────────────

/// The face note content is read in: the appearance setting's family, with the mono option
/// resolved against the machine's actual fonts (see [`mono_family`]).
fn reader_family(cx: &App, font: EditorFont) -> SharedString {
    match font {
        EditorFont::Mono => mono_family(cx),
        _ => font.family(),
    }
}

/// The preview's monospace face.
///
/// YFM's `--yfm-font-family-monospace` starts at Menlo, and Chrome uses exactly that for fenced
/// code and inline-code chips in the original preview, so Menlo is preferred here and the app's
/// own mono token (`ui-monospace` → SF Mono) is the fallback. The first face the machine actually
/// has is remembered: naming a missing family would otherwise silently resolve to a proportional
/// fallback inside gpui (that is how code blocks used to render before this resolver existed).
fn mono_family(cx: &App) -> SharedString {
    static MONO: OnceLock<SharedString> = OnceLock::new();
    MONO.get_or_init(|| {
        let available = cx.text_system().all_font_names();
        // The YFM preview stack (`--yfm-font-family-monospace`) starts at Menlo, and that is what
        // Chrome resolves for the code and inline-code chips in the reference; the app's own mono
        // token (`ui-monospace` → SF Mono) is the fallback if Menlo is ever missing.
        const CANDIDATES: [&str; 5] = ["Menlo", MONO_FONT, "Monaco", "Consolas", "Andale Mono"];
        for candidate in CANDIDATES {
            if available.iter().any(|name| name == candidate) {
                return SharedString::new_static(candidate);
            }
        }
        SharedString::new_static(MONO_FONT)
    })
    .clone()
}

/// The ascent/descent of `family` at `size`, from the text system's platform metrics — used to sit
/// an inline-code chip's baseline on the surrounding body text's baseline.
fn face_metrics(cx: &App, family: &SharedString, size: f32, weight: FontWeight) -> FaceMetrics {
    let text_system = cx.text_system();
    let mut font = gpui::font(family.clone());
    font.weight = weight;
    let font_id = text_system.resolve_font(&font);
    FaceMetrics {
        ascent: f32::from(text_system.ascent(font_id, px(size))),
        // CoreText reports the descent as a negative offset; gpui's line layout uses its magnitude
        // (`max(-metrics.descent)`) for the font box, so store the positive distance here too.
        descent: f32::from(text_system.descent(font_id, px(size))).abs(),
    }
}

// ── Inline text helpers ─────────────────────────────────────────────────────────────────────

/// The text a run contributes to the preview: a wiki link hides its brackets read-only (the same
/// rewrite the original's `withWikiLinks` does), everything else is verbatim.
fn display_run_text(run: &Run) -> String {
    if matches!(run.marks.link, Some(LinkKind::Wiki)) {
        let text = run.text.as_str();
        let text = text.strip_prefix("[[").unwrap_or(text);
        let text = text.strip_suffix("]]").unwrap_or(text);
        text.to_string()
    } else {
        run.text.clone()
    }
}

/// The colour a run paints with in the preview.
fn run_color(run: &Run, style: &inline::RunStyle, theme: &Theme, base: Hsla) -> Hsla {
    if let Some(link) = &run.marks.link {
        return match link {
            LinkKind::Wiki => theme.accent,
            LinkKind::Url(_) => theme.link,
        };
    }
    if run.marks.color.is_some() {
        style.color
    } else {
        base
    }
}

/// A block's html as literal text (no marks) — the callout title and image alt fallbacks.
fn inline_text(html: &str) -> String {
    InlineDoc::parse(&html_line_breaks(html)).text()
}

/// Replace the inline `<br>` spellings with real newlines.
///
/// The block model stores a soft line break as `<br>` (`from_markdown` joins a paragraph's
/// continuation lines that way), and the original's YFM transform renders a Markdown soft break as
/// a `<br>` too — so the preview shows a line break where `ui::inline`'s editor parser shows a
/// space. gpui's `shape_text` splits on `\n`, so this is all it takes.
fn html_line_breaks(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    loop {
        let Some(open) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let lower = rest.get(..4).unwrap_or(rest).to_ascii_lowercase();
        let lower6 = rest.get(..6).unwrap_or(rest).to_ascii_lowercase();
        let skip = if lower6.starts_with("<br />") {
            Some(6)
        } else if lower.starts_with("<br>") {
            Some(4)
        } else if rest
            .get(..5)
            .is_some_and(|start| start.eq_ignore_ascii_case("<br/>"))
        {
            Some(5)
        } else {
            None
        };
        match skip {
            Some(len) => {
                out.push('\n');
                rest = &rest[len..];
            }
            None => {
                let ch = rest.chars().next().unwrap_or('<');
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
    }
    out
}

// ── Pure layout helpers (unit-tested below) ─────────────────────────────────────────────────

/// Whether a block is a list item (bulleted / numbered / todo).
fn is_list_item(block_type: BlockType) -> bool {
    matches!(
        block_type,
        BlockType::Bulleted | BlockType::Numbered | BlockType::Todo
    )
}

/// A block's depth relative to the container it is being drawn in (clamped at 0).
fn relative_depth(block: &Block, depth_base: i32) -> usize {
    (block.depth_or_zero() - depth_base).max(0) as usize
}

/// The end (exclusive) of the run of list items that starts at `start`.
///
/// A run continues through deeper items (nested lists) and through sibling items of the same kind;
/// a different list kind at the run's own depth is a NEW list in Markdown and ends the run.
fn list_run_end(blocks: &[Block], start: usize, end: usize, depth_base: i32) -> usize {
    let Some(first) = blocks.get(start) else {
        return start;
    };
    let run_depth = relative_depth(first, depth_base);
    let run_kind = first.block_type;
    let mut index = start + 1;
    while index < end {
        let block = &blocks[index];
        if !is_list_item(block.block_type) {
            break;
        }
        let depth = relative_depth(block, depth_base);
        if depth < run_depth {
            break;
        }
        if depth == run_depth && block.block_type != run_kind {
            break;
        }
        index += 1;
    }
    index
}

/// For a block that owns nested blocks (a YFM note/callout, a cut/toggle): the end (exclusive) of
/// its children. `None` for everything else, including an Obsidian callout, whose body is inline
/// HTML rather than nested blocks.
fn container_end(blocks: &[Block], index: usize, end: usize) -> Option<usize> {
    let block = blocks.get(index)?;
    let owns_children = block.block_type == BlockType::Toggle
        || (block.block_type == BlockType::Callout && block.yfm.is_some());
    if !owns_children {
        return None;
    }
    let base = block.depth_or_zero();
    let mut next = index + 1;
    while next < end && blocks[next].depth_or_zero() > base {
        next += 1;
    }
    Some(next)
}

/// The natural vertical margins of a block, before adjacent margins collapse. Values are the
/// original's resolved CSS margins for the active font.
fn block_spacing(block: &Block, list_gap: f32) -> Spacing {
    let (top, bottom) = match block.block_type {
        BlockType::Heading1 => (HEADING_TOP[0], HEADING_BOTTOM),
        BlockType::Heading2 => (HEADING_TOP[1], HEADING_BOTTOM),
        BlockType::Heading3 => (HEADING_TOP[2], HEADING_BOTTOM),
        BlockType::Heading4 => (HEADING_TOP[3], HEADING_BOTTOM),
        BlockType::Heading5 => (HEADING_TOP[4], HEADING_BOTTOM),
        BlockType::Heading6 => (HEADING_TOP[5], HEADING_BOTTOM),
        BlockType::Text | BlockType::Image => (0.0, PARAGRAPH_BOTTOM),
        BlockType::Bulleted | BlockType::Numbered | BlockType::Todo => (0.0, list_gap),
        BlockType::Quote | BlockType::Code | BlockType::Table => (BLOCK_TOP, BLOCK_GAP),
        BlockType::Callout => {
            if block.yfm.is_some() {
                (NOTE_MARGIN, NOTE_MARGIN)
            } else {
                (BLOCK_TOP, BLOCK_GAP)
            }
        }
        BlockType::Toggle => (0.0, BLOCK_GAP),
        BlockType::Divider => (DIVIDER_MARGIN, DIVIDER_MARGIN),
    };
    Spacing { top, bottom }
}

/// The (size, line-height) pair of a heading, from `NotePreview.css`.
fn heading_metrics(block_type: BlockType) -> (f32, f32) {
    let level = block_type.heading_level().unwrap_or(1) as usize;
    HEADING_METRICS[level.saturating_sub(1).min(HEADING_METRICS.len() - 1)]
}

/// The marker the preview draws for a list item: an Apple-Notes en dash for bullets, the item's
/// ordinal for numbered lists (`block_model::list_numbers`, honouring `list_start`).
fn list_marker(block: &Block, numbers: &BTreeMap<String, ListNumber>) -> String {
    match block.block_type {
        BlockType::Bulleted => "–  ".to_string(),
        BlockType::Numbered => {
            let ordinal = numbers
                .get(&block.id)
                .map(|number| number.ordinal)
                .unwrap_or(1);
            format!("{ordinal}. ")
        }
        _ => String::new(),
    }
}

/// Every numbered item's marker as the preview draws it: YFM's ordered lists are hierarchical, so
/// an item nested under item 2 is `2.1. ` (`base.css` `counter(hier-list-item) "." counter(…)`).
/// The per-item ordinals still come from [`block_model::list_numbers`]; this records the ancestor
/// chain, which is empty when a numbered list is nested under a bulleted one — a hierarchy YFM does
/// not nest either, so that item keeps its flat `1. ` spelling.
fn numbered_markers(blocks: &[Block]) -> BTreeMap<String, String> {
    let numbers = block_model::list_numbers(blocks);
    let mut markers = BTreeMap::new();
    let mut ancestors: BTreeMap<i32, i64> = BTreeMap::new();
    for block in blocks {
        let depth = block.depth_or_zero();
        let numbered = block.block_type == BlockType::Numbered;
        // A block that is not a numbered item ends its depth's count (and every deeper one), exactly
        // like `list_numbers`.
        ancestors.retain(|level, _| {
            if numbered {
                *level <= depth
            } else {
                *level < depth
            }
        });
        if !numbered {
            continue;
        }
        let Some(number) = numbers.get(&block.id) else {
            continue;
        };
        ancestors.insert(depth, number.ordinal);
        let mut parts: Vec<String> = Vec::new();
        for level in 0..=depth {
            match ancestors.get(&level) {
                Some(ordinal) => parts.push(ordinal.to_string()),
                None => {
                    parts.clear();
                    parts.push(number.ordinal.to_string());
                    break;
                }
            }
        }
        markers.insert(block.id.clone(), format!("{}. ", parts.join(".")));
    }
    markers
}

/// The column count of a table: its widest row, at least one.
fn table_columns(table: &TableData) -> usize {
    table.cells.iter().map(Vec::len).max().unwrap_or(0).max(1)
}

/// GFM alignment for one column: the separator's marker, or left when the table does not say.
fn column_align(table: &TableData, column: usize) -> ColumnAlign {
    table
        .align
        .as_ref()
        .and_then(|align| align.get(column).copied().flatten())
        .unwrap_or(ColumnAlign::Left)
}

/// The gpui text alignment for a GFM column alignment.
fn text_align(align: ColumnAlign) -> TextAlign {
    match align {
        ColumnAlign::Left => TextAlign::Left,
        ColumnAlign::Center => TextAlign::Center,
        ColumnAlign::Right => TextAlign::Right,
    }
}

/// Fit natural column widths into the available text width.
///
/// The browser's auto table layout gives each column its content width; when the sum overflows, the
/// columns concede width in proportion to their *slack* (the part above `min_width`), so a short
/// column stops giving width once it reaches the minimum and the long ones take the rest.
fn column_widths(natural: &[f32], available: Option<f32>, min_width: f32) -> Vec<f32> {
    let natural: Vec<f32> = natural.iter().map(|width| width.max(min_width)).collect();
    if natural.is_empty() {
        return natural;
    }
    let Some(available) = available else {
        return natural;
    };
    let total: f32 = natural.iter().sum();
    if total <= available {
        return natural;
    }
    let minimum_total = min_width * natural.len() as f32;
    if minimum_total >= available {
        let equal = (available / natural.len() as f32).max(0.0);
        return vec![equal; natural.len()];
    }
    let slack: f32 = natural.iter().map(|width| width - min_width).sum();
    if slack <= 0.0 {
        return natural;
    }
    let factor = ((total - available) / slack).clamp(0.0, 1.0);
    natural
        .iter()
        .map(|width| width - (width - min_width) * factor)
        .collect()
}

/// The label a callout of `kind` draws. Obsidian allows any word; unknown kinds get the default
/// icon, exactly like the original's `calloutIcon`.
fn callout_icon(kind: Option<&str>) -> &'static str {
    const ALIASES: [(&str, &str); 18] = [
        ("abstract", "note"),
        ("summary", "note"),
        ("tldr", "note"),
        ("todo", "info"),
        ("hint", "tip"),
        ("important", "tip"),
        ("check", "success"),
        ("done", "success"),
        ("help", "question"),
        ("faq", "question"),
        ("caution", "warning"),
        ("attention", "warning"),
        ("fail", "failure"),
        ("missing", "failure"),
        ("error", "danger"),
        ("cite", "quote"),
        ("warning", "warning"),
        ("danger", "danger"),
    ];
    let name = kind.unwrap_or("note").to_ascii_lowercase();
    let resolved = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map(|(_, resolved)| *resolved)
        .unwrap_or(name.as_str());
    match resolved {
        "note" => "\u{1f4dd}",                 // 📝
        "info" | "todo" => "\u{2139}\u{fe0f}", // ℹ️
        "tip" => "\u{1f4a1}",                  // 💡
        "success" => "\u{2705}",               // ✅
        "question" => "\u{2753}",              // ❓
        "warning" => "\u{26a0}\u{fe0f}",       // ⚠️
        "failure" => "\u{274c}",               // ❌
        "danger" => "\u{1f6d1}",               // 🛑
        "bug" => "\u{1f41e}",                  // 🐞
        "example" => "\u{1f4cb}",              // 📋
        "quote" => "\u{1f4ac}",                // 💬
        _ => "\u{1f4a1}",                      // 💡 (unknown kind, like the original)
    }
}

/// The English autotitle of a YFM note kind. (`@diplodoc/transform` defaults these to Russian —
/// the app never passes a `lang` — which is a quirk, not a feature, so the port uses English.)
fn yfm_kind_label(kind: &str) -> &'static str {
    match kind {
        "tip" => "Tip",
        "warning" => "Warning",
        "alert" => "Alert",
        _ => "Note",
    }
}

/// The tint of a YFM note kind: the four hues `yfm-tokens.css` states at `:root` (they do not flip
/// with the theme) plus Sol's danger for the alert.
fn yfm_kind_color(kind: &str, theme: &Theme) -> Hsla {
    match kind {
        "tip" => theme::oklch(0.55, 0.13, 150.0),
        "warning" => theme::oklch(0.62, 0.15, 55.0),
        "alert" => theme.danger,
        _ => theme::oklch(0.55, 0.14, 250.0),
    }
}

/// A filename to show when an image has no alt text.
fn file_label(src: &str) -> String {
    let without_query = src.split(['?', '#']).next().unwrap_or(src);
    let name = without_query.rsplit('/').next().unwrap_or(without_query);
    if name.is_empty() {
        "Image".to_string()
    } else {
        name.to_string()
    }
}

/// Whether an image source points off-machine (rendered as a placeholder too, but labelled).
fn is_external_src(src: &str) -> bool {
    let lower = src.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The width of one unwrapped line of text, measured with the app's text system.
///
/// `render` only gets `&App`, whose [`gpui::TextSystem`] exposes glyph advances but not full
/// shaping; summing advances ignores kerning (a couple of px over a table cell), which is exactly
/// the resolution table layout needs — the browser's auto layout measures content widths the same
/// way before distributing slack.
fn measure_text(cx: &App, text: &str, size: f32, family: &SharedString, weight: FontWeight) -> f32 {
    let text_system = cx.text_system();
    let mut font = gpui::font(family.clone());
    font.weight = weight;
    let font_id = text_system.resolve_font(&font);
    let mut width = 0.0;
    for ch in text.chars() {
        match text_system.advance(font_id, px(size), ch) {
            Ok(advance) => width += f32::from(advance.width),
            Err(_) => width += size * 0.5,
        }
    }
    width
}

// ── Plain-text ("Markup") mode ─────────────────────────────────────────────────────────────

/// The literal note source at the editor font, `pre-wrap`.
fn plain_text(theme: &Theme, markdown: &str) -> AnyElement {
    let font = theme.editor_font;
    let size = font.size();
    let line = size * font.line_height();
    let text = markdown.trim_end_matches('\n').replace('\t', "  ");
    div()
        .w_full()
        .whitespace_normal()
        .text_size(px(size))
        .line_height(px(line))
        .font_family(font.family())
        .text_color(theme.text_1)
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gn_core::block_model::YfmKind;

    fn block(block_type: BlockType, html: &str) -> Block {
        block_model::new_block(block_type, html)
    }

    fn at_depth(mut block: Block, depth: i32) -> Block {
        block.depth = Some(depth);
        block
    }

    #[test]
    fn br_tags_become_line_breaks() {
        assert_eq!(html_line_breaks("a<br>b"), "a\nb");
        assert_eq!(html_line_breaks("a<br/>b"), "a\nb");
        assert_eq!(html_line_breaks("a<br />b"), "a\nb");
        assert_eq!(html_line_breaks("a<BR>b"), "a\nb");
        assert_eq!(
            html_line_breaks("<strong>a<br>b</strong>"),
            "<strong>a\nb</strong>"
        );
        // Not a break: an escaped one, or a tag that merely starts the same way.
        assert_eq!(html_line_breaks("a&lt;br&gt;b"), "a&lt;br&gt;b");
        assert_eq!(html_line_breaks("a<brigade>b"), "a<brigade>b");
        assert_eq!(html_line_breaks("no tags"), "no tags");
    }

    #[test]
    fn prose_chunks_keep_word_gaps_and_hard_breaks() {
        // A word keeps the space that follows it, so a wrapped line's width includes the gap.
        assert_eq!(
            prose_chunks("ask the planner."),
            vec![
                ProseChunk::Word("ask "),
                ProseChunk::Word("the "),
                ProseChunk::Word("planner.")
            ]
        );
        // A hard break is its own item, and the words either side survive.
        assert_eq!(
            prose_chunks("runs\nacross two"),
            vec![
                ProseChunk::Word("runs"),
                ProseChunk::Break,
                ProseChunk::Word("across "),
                ProseChunk::Word("two"),
            ]
        );
        // Leading/repeated/trailing spaces are preserved as their own items.
        assert_eq!(
            prose_chunks(" a  b"),
            vec![
                ProseChunk::Word(" "),
                ProseChunk::Word("a "),
                ProseChunk::Word(" "),
                ProseChunk::Word("b")
            ]
        );
        assert_eq!(prose_chunks(""), Vec::<ProseChunk<'_>>::new());
        assert_eq!(prose_chunks("\n"), vec![ProseChunk::Break]);
        // Non-ASCII words are not split mid-character.
        assert_eq!(
            prose_chunks("привет мир"),
            vec![ProseChunk::Word("привет "), ProseChunk::Word("мир")]
        );
    }

    #[test]
    fn line_box_baselines_centre_the_font_box() {
        let face = FaceMetrics {
            ascent: 10.0,
            descent: 4.0,
        };
        // A perfectly fitting line puts the baseline at the ascent.
        assert_eq!(baseline_of(14.0, face), 10.0);
        // Loose leading is split evenly above and below the font box.
        assert_eq!(baseline_of(24.0, face), 15.0);
        // Scaling keeps the ratio, so a heading's row aligns a chip against its own baseline.
        assert_eq!(
            face.scaled(2.0),
            FaceMetrics {
                ascent: 20.0,
                descent: 8.0
            }
        );
        assert_eq!(baseline_of(48.0, face.scaled(2.0)), 30.0);
    }

    #[test]
    fn wiki_brackets_are_hidden_like_the_original() {
        let run = |text: &str| Run {
            text: text.to_string(),
            marks: inline::Marks {
                link: Some(LinkKind::Wiki),
                ..Default::default()
            },
        };
        assert_eq!(display_run_text(&run("[[Roadmap]]")), "Roadmap");
        assert_eq!(
            display_run_text(&run("[[Folder/Deep|alias]]")),
            "Folder/Deep|alias"
        );
        assert_eq!(display_run_text(&run("plain")), "plain");
        assert_eq!(display_run_text(&run("[[A]] and [[B]]")), "A]] and [[B");
        let plain = Run {
            text: "[[not a link]]".into(),
            marks: inline::Marks::default(),
        };
        assert_eq!(display_run_text(&plain), "[[not a link]]");
    }

    #[test]
    fn heading_metrics_follow_the_type_scale() {
        assert_eq!(heading_metrics(BlockType::Heading1), (27.0, 33.0));
        assert_eq!(heading_metrics(BlockType::Heading2), (20.0, 27.0));
        assert_eq!(heading_metrics(BlockType::Heading3), (17.0, 24.0));
        assert_eq!(heading_metrics(BlockType::Heading4), (15.0, 24.0));
        assert_eq!(heading_metrics(BlockType::Heading5), (14.0, 20.0));
        assert_eq!(heading_metrics(BlockType::Heading6), (13.0, 18.0));
    }

    #[test]
    fn block_spacing_matches_the_preview_rhythm() {
        let gap = 4.0;
        assert_eq!(
            block_spacing(&block(BlockType::Text, ""), gap),
            Spacing {
                top: 0.0,
                bottom: 6.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Heading1, ""), gap),
            Spacing {
                top: 24.0,
                bottom: 4.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Heading3, ""), gap),
            Spacing {
                top: 15.0,
                bottom: 4.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Heading6, ""), gap),
            Spacing {
                top: 9.0,
                bottom: 4.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Code, ""), gap),
            Spacing {
                top: 12.0,
                bottom: 15.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Divider, ""), gap),
            Spacing {
                top: 24.0,
                bottom: 24.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Todo, ""), gap),
            Spacing {
                top: 0.0,
                bottom: 4.0
            }
        );
        assert_eq!(
            block_spacing(&block(BlockType::Toggle, ""), gap),
            Spacing {
                top: 0.0,
                bottom: 15.0
            }
        );
    }

    #[test]
    fn a_yfm_note_has_its_own_bigger_margins() {
        let mut note = block(BlockType::Callout, "Title");
        note.yfm = Some(block_model::Yfm {
            kind: YfmKind::Note,
            quoted_title: true,
            blank_before_body: 1,
            blank_after_body: 1,
        });
        assert_eq!(
            block_spacing(&note, 4.0),
            Spacing {
                top: 20.0,
                bottom: 20.0
            }
        );
        // An Obsidian callout is just a block.
        let obsidian = block(BlockType::Callout, "Body");
        assert_eq!(
            block_spacing(&obsidian, 4.0),
            Spacing {
                top: 12.0,
                bottom: 15.0
            }
        );
    }

    #[test]
    fn containers_own_only_their_deeper_blocks() {
        let mut note = block(BlockType::Callout, "Title");
        note.yfm = Some(block_model::Yfm {
            kind: YfmKind::Note,
            quoted_title: true,
            blank_before_body: 1,
            blank_after_body: 1,
        });
        let blocks = vec![
            at_depth(note, 0),
            at_depth(block(BlockType::Text, "body"), 1),
            at_depth(block(BlockType::Heading3, "nested"), 1),
            at_depth(block(BlockType::Text, "after"), 0),
        ];
        assert_eq!(container_end(&blocks, 0, blocks.len()), Some(3));
        assert_eq!(container_end(&blocks, 1, blocks.len()), None);
        // Empty container: just its own row.
        let empty = vec![
            at_depth(block(BlockType::Toggle, "T"), 0),
            at_depth(block(BlockType::Text, "after"), 0),
        ];
        assert_eq!(container_end(&empty, 0, empty.len()), Some(1));
        // An Obsidian callout keeps its body inline, so it owns nothing.
        let obsidian = vec![
            at_depth(block(BlockType::Callout, "body"), 0),
            at_depth(block(BlockType::Text, "child"), 1),
        ];
        assert_eq!(container_end(&obsidian, 0, obsidian.len()), None);
        let mut cut = block(BlockType::Toggle, "T");
        cut.yfm = Some(block_model::Yfm {
            kind: YfmKind::Cut,
            quoted_title: true,
            blank_before_body: 1,
            blank_after_body: 1,
        });
        assert_eq!(
            container_end(
                &[at_depth(cut, 2), at_depth(block(BlockType::Text, "c"), 3)],
                0,
                2
            ),
            Some(2)
        );
    }

    #[test]
    fn list_runs_nest_but_break_on_a_new_kind_at_their_own_depth() {
        // Four bullets with two nested items: one run.
        let blocks = vec![
            at_depth(block(BlockType::Bulleted, "a"), 0),
            at_depth(block(BlockType::Bulleted, "b"), 0),
            at_depth(block(BlockType::Bulleted, "b1"), 1),
            at_depth(block(BlockType::Numbered, "b1i"), 2),
            at_depth(block(BlockType::Bulleted, "b2"), 1),
            at_depth(block(BlockType::Bulleted, "c"), 0),
        ];
        assert_eq!(list_run_end(&blocks, 0, blocks.len(), 0), blocks.len());
        // A numbered list at the same depth is a separate list.
        let mixed = vec![
            at_depth(block(BlockType::Bulleted, "a"), 0),
            at_depth(block(BlockType::Numbered, "1"), 0),
            at_depth(block(BlockType::Numbered, "2"), 0),
        ];
        assert_eq!(list_run_end(&mixed, 0, mixed.len(), 0), 1);
        assert_eq!(list_run_end(&mixed, 1, mixed.len(), 0), 3);
        // A paragraph ends the list.
        let interrupted = vec![
            at_depth(block(BlockType::Bulleted, "a"), 0),
            at_depth(block(BlockType::Text, "para"), 0),
            at_depth(block(BlockType::Bulleted, "b"), 0),
        ];
        assert_eq!(list_run_end(&interrupted, 0, interrupted.len(), 0), 1);
        // Depths are relative to the container they are drawn in.
        let nested = vec![
            at_depth(block(BlockType::Bulleted, "a"), 1),
            at_depth(block(BlockType::Bulleted, "b"), 2),
        ];
        assert_eq!(list_run_end(&nested, 0, nested.len(), 1), 2);
        let foreign = vec![
            at_depth(block(BlockType::Bulleted, "a"), 0),
            at_depth(block(BlockType::Bulleted, "b"), 1),
        ];
        // Depths shallower than the container clamp to its first level, so these are siblings.
        assert_eq!(list_run_end(&foreign, 0, foreign.len(), 1), 2);
    }

    #[test]
    fn list_markers_use_ordinals_and_list_starts() {
        let mut five = block(BlockType::Numbered, "five");
        five.list_start = Some(5);
        let blocks = vec![
            block(BlockType::Bulleted, "a"),
            five,
            block(BlockType::Numbered, "six"),
            block(BlockType::Todo, "task"),
        ];
        let numbers = block_model::list_numbers(&blocks);
        assert_eq!(list_marker(&blocks[0], &numbers), "–  ");
        assert_eq!(list_marker(&blocks[1], &numbers), "5. ");
        assert_eq!(list_marker(&blocks[2], &numbers), "6. ");
        // A todo's checkbox stands in for the marker.
        assert_eq!(list_marker(&blocks[3], &numbers), "");
    }

    #[test]
    fn numbering_restarts_after_an_interruption() {
        let blocks = vec![
            block(BlockType::Numbered, "one"),
            block(BlockType::Numbered, "two"),
            block(BlockType::Text, "break"),
            block(BlockType::Numbered, "again"),
        ];
        let numbers = block_model::list_numbers(&blocks);
        assert_eq!(list_marker(&blocks[3], &numbers), "1. ");
    }

    #[test]
    fn numbered_markers_are_hierarchical_like_yfm() {
        let blocks = vec![
            block(BlockType::Numbered, "one"),
            block(BlockType::Numbered, "two"),
            at_depth(block(BlockType::Numbered, "two-a"), 1),
            at_depth(block(BlockType::Numbered, "two-b"), 1),
            at_depth(block(BlockType::Numbered, "two-b-i"), 2),
            block(BlockType::Numbered, "three"),
        ];
        let markers = numbered_markers(&blocks);
        let marker = |index: usize| markers.get(&blocks[index].id).cloned().unwrap_or_default();
        assert_eq!(marker(0), "1. ");
        assert_eq!(marker(1), "2. ");
        assert_eq!(marker(2), "2.1. ");
        assert_eq!(marker(3), "2.2. ");
        assert_eq!(marker(4), "2.2.1. ");
        assert_eq!(marker(5), "3. ");
        // A numbered list nested under a bulleted item has no ordered ancestors to chain, so it
        // keeps YFM's flat spelling.
        let under_bullet = vec![
            block(BlockType::Bulleted, "a"),
            at_depth(block(BlockType::Numbered, "b"), 1),
            at_depth(block(BlockType::Numbered, "c"), 1),
        ];
        let markers = numbered_markers(&under_bullet);
        let marker = |index: usize| {
            markers
                .get(&under_bullet[index].id)
                .cloned()
                .unwrap_or_default()
        };
        assert_eq!(marker(1), "1. ");
        assert_eq!(marker(2), "2. ");
    }

    #[test]
    fn table_alignment_maps_gfm_markers() {
        let mut table = TableData {
            cells: vec![vec!["a".into(), "b".into(), "c".into(), "d".into()]],
            ..Default::default()
        };
        assert_eq!(column_align(&table, 0), ColumnAlign::Left);
        table.align = Some(vec![
            Some(ColumnAlign::Left),
            Some(ColumnAlign::Center),
            Some(ColumnAlign::Right),
            None,
        ]);
        assert_eq!(column_align(&table, 0), ColumnAlign::Left);
        assert_eq!(column_align(&table, 1), ColumnAlign::Center);
        assert_eq!(column_align(&table, 2), ColumnAlign::Right);
        assert_eq!(column_align(&table, 3), ColumnAlign::Left);
        // A shorter separator row than the table still leaves later columns left-aligned.
        assert_eq!(column_align(&table, 9), ColumnAlign::Left);
        assert_eq!(text_align(ColumnAlign::Center), TextAlign::Center);
        assert_eq!(text_align(ColumnAlign::Right), TextAlign::Right);
        assert_eq!(text_align(ColumnAlign::Left), TextAlign::Left);
    }

    #[test]
    fn table_columns_are_as_wide_as_their_content_wants() {
        // Fits: widths are kept exactly, so a small table is not stretched across the column.
        assert_eq!(
            column_widths(&[120.0, 200.0, 80.0], Some(752.0), TABLE_MIN_COLUMN),
            vec![120.0, 200.0, 80.0]
        );
        // No cap (unlimited text width): content widths again.
        assert_eq!(
            column_widths(&[120.0, 200.0], None, TABLE_MIN_COLUMN),
            vec![120.0, 200.0]
        );
        // The minimum applies to a narrow column even when nothing needs shrinking.
        assert_eq!(
            column_widths(&[10.0], Some(752.0), TABLE_MIN_COLUMN),
            vec![TABLE_MIN_COLUMN]
        );
        assert!(column_widths(&[], Some(752.0), TABLE_MIN_COLUMN).is_empty());
    }

    #[test]
    fn table_columns_share_the_shortfall_by_slack() {
        // 400 available, natural 300 + 300 + 200 = 800; each column gives up 200/3 of its slack.
        let widths = column_widths(&[300.0, 300.0, 200.0], Some(400.0), TABLE_MIN_COLUMN);
        let total: f32 = widths.iter().sum();
        assert!((total - 400.0).abs() < 0.01, "total {total}");
        // Every column gives up the same FRACTION of its slack, so the narrow one stays narrow
        // (it conceded less absolute width than the wide ones).
        assert!(widths[2] < widths[0]);
        assert!(widths[0] > 0.0);
        // Every column keeps at least the minimum.
        assert!(widths.iter().all(|width| *width >= TABLE_MIN_COLUMN - 0.01));
        // Impossible to fit: split equally.
        assert_eq!(
            column_widths(&[500.0, 500.0], Some(60.0), TABLE_MIN_COLUMN),
            vec![30.0, 30.0]
        );
    }

    #[test]
    fn callout_icons_and_labels_fall_back_like_the_original() {
        assert_eq!(callout_icon(None), "\u{1f4dd}");
        assert_eq!(callout_icon(Some("warning")), "\u{26a0}\u{fe0f}");
        assert_eq!(callout_icon(Some("Attention")), "\u{26a0}\u{fe0f}");
        assert_eq!(callout_icon(Some("hint")), "\u{1f4a1}");
        assert_eq!(callout_icon(Some("nonsense")), "\u{1f4a1}");
        assert_eq!(yfm_kind_label("info"), "Note");
        assert_eq!(yfm_kind_label("tip"), "Tip");
        assert_eq!(yfm_kind_label("warning"), "Warning");
        assert_eq!(yfm_kind_label("alert"), "Alert");
        assert_eq!(yfm_kind_label("unknown"), "Note");
    }

    #[test]
    fn image_labels_fall_back_to_the_file_name() {
        assert_eq!(file_label("Attachments/photo.png"), "photo.png");
        assert_eq!(file_label("https://example.com/a/b.jpg?raw=1"), "b.jpg");
        assert_eq!(file_label(""), "Image");
        assert!(is_external_src("https://example.com/x.png"));
        assert!(is_external_src("HTTP://example.com/x.png"));
        assert!(!is_external_src("Attachments/x.png"));
    }

    #[test]
    fn plain_inline_text_flattens_marks_and_breaks() {
        assert_eq!(
            inline_text("Hello <strong>world</strong><br>again"),
            "Hello world\nagain"
        );
        assert_eq!(
            inline_text("<span class=\"wiki-link\">[[A]]</span>"),
            "[[A]]"
        );
    }

    #[test]
    fn yfm_note_colours_are_the_four_tokens() {
        let theme = Theme::default();
        assert_eq!(
            yfm_kind_color("info", &theme),
            theme::oklch(0.55, 0.14, 250.0)
        );
        assert_eq!(
            yfm_kind_color("tip", &theme),
            theme::oklch(0.55, 0.13, 150.0)
        );
        assert_eq!(
            yfm_kind_color("warning", &theme),
            theme::oklch(0.62, 0.15, 55.0)
        );
        assert_eq!(yfm_kind_color("alert", &theme), theme.danger);
    }

    #[test]
    fn list_items_and_depth_helpers() {
        assert!(is_list_item(BlockType::Bulleted));
        assert!(is_list_item(BlockType::Numbered));
        assert!(is_list_item(BlockType::Todo));
        assert!(!is_list_item(BlockType::Text));
        assert!(!is_list_item(BlockType::Code));
        let nested = at_depth(block(BlockType::Text, ""), 3);
        assert_eq!(relative_depth(&nested, 0), 3);
        assert_eq!(relative_depth(&nested, 3), 0);
        // A depth shallower than its container clamps to the container's first level.
        assert_eq!(relative_depth(&nested, 5), 0);
    }
}
