//! Shaping and geometry: turn the document + options into lines of text with exact pixel positions.
//!
//! The block editor paints the whole document with one custom element, so this module is the
//! equivalent of what the browser's layout engine did for the React version:
//!
//! * [`ShapingCache`] memoises shaped text by (text hash, width, font, selection, marked range), so
//!   a keystroke re-shapes one block instead of the note (the original leaned on the browser's own
//!   text cache the same way).
//! * [`ShapedBlock`] wraps gpui's `WrappedLine`s and maps byte offsets ↔ pixels: caret position,
//!   hit testing, and the per-block height that makes the scroll length exact.
//! * [`DocLayout`] stacks visible blocks with the collapsing margins from `styles.rs`, resolves
//!   markers/captions/table cells/images, and answers "where is the caret for this cursor" and
//!   "which cursor is at this point".
//!
//! Nothing here mutates the document; text edits go through `super::document`.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    Bounds, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, StrikethroughStyle, TextRun,
    UnderlineStyle, Window, WrappedLine, point, px, size,
};

use gn_core::block_model::{Block, BlockType, ColumnAlign, TableData};

use super::document::EditorDocument;
use super::menus;
use super::styles::{self, BlockStyle};
use super::BlockEditorOptions;
use crate::theme::NoteColor;
use crate::ui::inline::{InlineDoc, Marks};

/// One block's shaped text plus the byte offsets that map into it.
pub struct ShapedBlock {
    pub text: SharedString,
    pub lines: Vec<WrappedLine>,
    /// Byte start of each `\n`-separated source line within `text`.
    pub line_starts: Vec<usize>,
    /// Absolute y of each source line's first visual line.
    pub y_offsets: Vec<Pixels>,
    pub line_height: Pixels,
    pub font_size: Pixels,
    pub height: Pixels,
}

impl ShapedBlock {
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// The widest visual line, in px.
    pub fn width(&self) -> Pixels {
        self.lines
            .iter()
            .map(|line| line.width())
            .fold(px(0.0), |widest, width| widest.max(width))
    }

    /// Caret position of a byte offset, relative to the block's text origin.
    pub fn caret_point(&self, offset: usize) -> Point<Pixels> {
        if self.lines.is_empty() {
            return point(px(0.0), px(0.0));
        }
        let offset = offset.min(self.len());
        for (index, line) in self.lines.iter().enumerate() {
            let start = self.line_starts.get(index).copied().unwrap_or(0);
            let line_len = line.len();
            let end = start + line_len;
            let last = index + 1 == self.lines.len();
            if offset <= end || last {
                let local = offset.saturating_sub(start).min(line_len);
                let caret = line
                    .position_for_index(local, self.line_height)
                    .unwrap_or_else(|| point(line.width(), px(0.0)));
                let y = self.y_offsets.get(index).copied().unwrap_or(px(0.0));
                return point(caret.x, caret.y + y);
            }
        }
        point(px(0.0), px(0.0))
    }

    /// The byte offset nearest a point given in the block's text coordinate space.
    pub fn offset_for_point(&self, position: Point<Pixels>) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let y = position.y.max(px(0.0));
        let mut line_index = self.lines.len() - 1;
        for (index, line) in self.lines.iter().enumerate() {
            let top = self.y_offsets.get(index).copied().unwrap_or(px(0.0));
            let height = line.size(self.line_height).height;
            if y < top + height {
                line_index = index;
                break;
            }
        }
        let line = &self.lines[line_index];
        let start = self.line_starts.get(line_index).copied().unwrap_or(0);
        let top = self.y_offsets.get(line_index).copied().unwrap_or(px(0.0));
        let local = point(position.x, (y - top).max(px(0.0)));
        let index = match line.closest_index_for_position(local, self.line_height) {
            Ok(index) | Err(index) => index,
        };
        (start + index.min(line.len())).min(self.len())
    }
}

/// Memoised shaped text. Entries survive one layout pass (plus the pass before it, since taffy may
/// measure twice per frame with the same available width).
#[derive(Default)]
pub struct ShapingCache {
    generation: u64,
    entries: HashMap<ShapeKey, (u64, Rc<ShapedBlock>)>,
}

impl ShapingCache {
    fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn end(&mut self) {
        let generation = self.generation;
        self.entries
            .retain(|_, (used, _)| *used + 2 > generation);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn get(&self, key: &ShapeKey) -> Option<Rc<ShapedBlock>> {
        self.entries.get(key).map(|(_, block)| block.clone())
    }

    fn insert(&mut self, key: ShapeKey, block: Rc<ShapedBlock>) {
        self.entries.insert(key, (self.generation, block));
    }
}

/// What a shaped entry is: block text, a marker/caption glyph, or a table cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeTag {
    Block,
    Marker,
    Caption,
    Cell,
}

/// The cache key for one shaped piece of text: everything that can change its glyphs or wrap.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShapeKey {
    tag: ShapeTag,
    text_hash: u64,
    text_len: usize,
    width: u32,
    font_size: u32,
    line_height: u32,
    weight: u32,
    mono: bool,
    italic: bool,
    /// Selection / marked ranges inside this text (they change run background/underline).
    selection: Option<(u32, u32)>,
    marked: Option<(u32, u32)>,
    /// Run-affecting block flags (todo strike/dim, placeholder, column index…).
    flags: u32,
    color: [u8; 4],
}

fn hash_text(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn color_bytes(color: Hsla) -> [u8; 4] {
    let rgba = color.to_rgb();
    [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[allow(clippy::too_many_arguments)]
fn make_key(
    tag: ShapeTag,
    text: &str,
    width: Option<Pixels>,
    font_size: Pixels,
    line_height: Pixels,
    weight: FontWeight,
    mono: bool,
    italic: bool,
    selection: Option<Range<usize>>,
    marked: Option<Range<usize>>,
    flags: u32,
    color: Hsla,
) -> ShapeKey {
    ShapeKey {
        tag,
        text_hash: hash_text(text),
        text_len: text.len(),
        width: width.map(|width| f32::from(width).to_bits()).unwrap_or(0),
        font_size: f32::from(font_size).to_bits(),
        line_height: f32::from(line_height).to_bits(),
        weight: weight.0.to_bits(),
        mono,
        italic,
        selection: selection.map(|range| (range.start as u32, range.end as u32)),
        marked: marked.map(|range| (range.start as u32, range.end as u32)),
        flags,
        color: color_bytes(color),
    }
}

/// Shape one piece of text, reusing the cached layout when the key matches.
#[allow(clippy::too_many_arguments)]
fn shape_cached(
    cache: &mut ShapingCache,
    window: &mut Window,
    key: ShapeKey,
    text: SharedString,
    runs: Vec<TextRun>,
    font_size: Pixels,
    line_height: Pixels,
    wrap_width: Option<Pixels>,
) -> Rc<ShapedBlock> {
    if let Some(block) = cache.get(&key) {
        return block;
    }
    let lines: Vec<WrappedLine> = match window.text_system().shape_text(
        text.clone(),
        font_size,
        &runs,
        wrap_width,
        None,
    ) {
        Ok(lines) => lines.into_vec(),
        Err(_) => Vec::new(),
    };
    let mut line_starts = Vec::new();
    let mut offset = 0usize;
    for piece in text.split('\n') {
        line_starts.push(offset);
        offset += piece.len() + 1; // the newline
    }
    while line_starts.len() < lines.len() {
        line_starts.push(text.len());
    }
    line_starts.truncate(lines.len().max(1));
    if line_starts.is_empty() {
        line_starts.push(0);
    }
    let mut total = px(0.0);
    let mut y_offsets = Vec::with_capacity(lines.len());
    for line in &lines {
        y_offsets.push(total);
        total += line.size(line_height).height;
    }
    if y_offsets.is_empty() {
        y_offsets.push(px(0.0));
    }
    let shaped = Rc::new(ShapedBlock {
        text,
        lines,
        line_starts,
        y_offsets,
        line_height,
        font_size,
        height: total.max(line_height),
    });
    cache.insert(key, shaped.clone());
    shaped
}

// ---------------------------------------------------------------------------------------------
// Inline runs
// ---------------------------------------------------------------------------------------------

/// Everything about how a block's runs are painted. `base_color` already resolves the block's own
/// colour; the flags mirror the editor's CSS classes.
#[derive(Clone, Copy)]
pub struct RunStyle {
    pub base_color: Hsla,
    pub weight: FontWeight,
    pub mono: bool,
    pub italic: bool,
    /// A checked to-do: `text-decoration: line-through` and faded ink.
    pub strike: bool,
    pub dim: bool,
    pub selection: Option<(usize, usize)>,
    pub marked: Option<(usize, usize)>,
}

fn note_color_index(color: NoteColor) -> usize {
    NoteColor::ALL
        .iter()
        .position(|candidate| *candidate == color)
        .unwrap_or(0)
}

/// Resolve a run's marks against the editor palette. Mirrors `ui::inline::resolve_style` (bold /
/// italic / strike / underline / mark / note colours / links) but can also switch to the mono
/// family for `<code>` and `<samp>`, which `editor.css` asks for and a single-family run builder
/// cannot express.
fn push_run(runs: &mut Vec<TextRun>, marks: &Marks, style: &RunStyle, options: &BlockEditorOptions, len: usize) {
    let mut color = if style.dim {
        options.text_3
    } else {
        style.base_color
    };
    let mut background = None;
    if marks.mark {
        background = Some(options.accent_soft());
    }
    if let Some(note_color) = marks.color {
        color = options.note_colors[note_color_index(note_color)];
    }
    if let Some(note_color) = marks.bg_color {
        background = Some(options.note_color_bgs[note_color_index(note_color)]);
    }
    if marks.link.is_some() {
        color = options.link;
    }
    let mono = style.mono || marks.code || marks.samp;
    let mut font = gpui::font(if mono {
        options.mono_family.clone()
    } else {
        options.font_family.clone()
    });
    font.weight = if marks.bold {
        styles::BOLD_WEIGHT
    } else {
        style.weight
    };
    font.style = if style.italic || marks.italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    runs.push(TextRun {
        len,
        font,
        color,
        background_color: background,
        underline: (marks.underline || marks.link.is_some()).then(|| UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        }),
        strikethrough: (marks.strike || style.strike).then(|| StrikethroughStyle {
            color: Some(color),
            thickness: px(1.0),
        }),
    });
}

/// Build the styled runs for one inline document, split at the selection / IME boundaries so the
/// selection can be painted through gpui's own text background.
pub fn inline_runs(
    doc: &InlineDoc,
    options: &BlockEditorOptions,
    style: &RunStyle,
) -> (SharedString, Vec<TextRun>) {
    let text = doc.text();
    let total = text.len();
    let mut cuts: Vec<usize> = vec![0, total];
    if let Some((start, end)) = style.selection {
        cuts.push(start.min(total));
        cuts.push(end.min(total));
    }
    if let Some((start, end)) = style.marked {
        cuts.push(start.min(total));
        cuts.push(end.min(total));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut runs: Vec<TextRun> = Vec::new();
    let mut offset = 0usize;
    for run in &doc.runs {
        let run_start = offset;
        let run_end = offset + run.text.len();
        offset = run_end;
        if run_start >= run_end {
            continue;
        }
        for window in cuts.windows(2) {
            let (cut_start, cut_end) = (window[0], window[1]);
            let from = cut_start.max(run_start);
            let to = cut_end.min(run_end);
            if from >= to {
                continue;
            }
            let middle = from + (to - from) / 2;
            let selected = style
                .selection
                .is_some_and(|(start, end)| middle >= start && middle < end);
            let marked = style
                .marked
                .is_some_and(|(start, end)| middle >= start && middle < end);
            let mut sub = Vec::with_capacity(1);
            push_run(&mut sub, &run.marks, style, options, to - from);
            if let Some(mut run) = sub.pop() {
                if selected {
                    run.background_color = Some(options.accent_selection);
                }
                if marked {
                    run.underline = run.underline.or(Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }));
                }
                runs.push(run);
            }
        }
    }
    (SharedString::from(text), runs)
}

/// A literal text run with no inline formatting (code blocks, placeholders, markers).
fn plain_runs(text: &str, mono: bool, options: &BlockEditorOptions, color: Hsla) -> Vec<TextRun> {
    vec![TextRun {
        len: text.len(),
        font: gpui::font(if mono {
            options.mono_family.clone()
        } else {
            options.font_family.clone()
        }),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }]
}

// ---------------------------------------------------------------------------------------------
// Per-block layout
// ---------------------------------------------------------------------------------------------

/// A laid-out table grid.
pub struct TableLayout {
    pub columns: Vec<Pixels>,
    pub rows: Vec<Pixels>,
    pub cells: Vec<Vec<Option<Rc<ShapedBlock>>>>,
    pub align: Vec<Option<ColumnAlign>>,
    pub header_row: bool,
    pub header_column: bool,
    pub width: Pixels,
}

/// A laid-out image placeholder (real image loading is pass 3 work).
#[derive(Clone, Copy, Debug)]
pub struct ImageLayout {
    pub width: Pixels,
    pub height: Pixels,
}

/// One visible block: where it sits, how it is drawn, and its shaped text.
pub struct BlockLayout {
    pub index: usize,
    pub block_type: BlockType,
    pub depth: i32,
    pub top: Pixels,
    pub height: Pixels,
    pub style: BlockStyle,
    /// The editable text (None for divider/table/image).
    pub text: Option<Rc<ShapedBlock>>,
    /// Placeholder text shown when the block is empty (`placeholderFor` in `blockConfig.tsx`).
    pub placeholder: Option<Rc<ShapedBlock>>,
    /// Bullet / number / disclosure glyph / callout icon.
    pub marker: Option<Rc<ShapedBlock>>,
    /// Code language caption, image alt text.
    pub caption: Option<Rc<ShapedBlock>>,
    pub table: Option<Rc<TableLayout>>,
    pub image: Option<ImageLayout>,
    pub checked: bool,
    pub collapsed: bool,
    /// Resolved block colour (text colour); the background variant is painted behind the block.
    pub color: Option<NoteColor>,
    pub background: Option<NoteColor>,
    /// The numbered-list ordinal to draw in the marker column, if any.
    pub list_number: Option<i64>,
    /// Heading anchor text (`{#id}`) — carried for parity; edited in a later pass.
    pub heading_anchor: Option<SharedString>,
}

impl BlockLayout {
    /// Absolute x of the block's own left edge inside the element.
    pub fn left(&self, layout: &DocLayout) -> Pixels {
        layout.content_left + px(self.depth as f32 * styles::DEPTH_INDENT)
    }

    /// Absolute origin of the block's text (inside the element's coordinate space).
    pub fn text_origin(&self, layout: &DocLayout) -> Point<Pixels> {
        point(
            self.left(layout) + px(self.style.text_left),
            self.top + px(self.style.text_top),
        )
    }
}

/// The whole document's geometry, in the element's local coordinate space.
pub struct DocLayout {
    pub blocks: Vec<BlockLayout>,
    pub height: Pixels,
    /// Left edge of the text (column_left + gutter).
    pub content_left: Pixels,
    /// Width of the text area (column width minus both gutters).
    pub content_width: Pixels,
    /// The page gutter (`--editor-gutter`); the hover handles live inside it.
    pub gutter: Pixels,
    /// The width the document was laid out for (the visible rectangle for menu placement).
    pub viewport_width: Pixels,
}

/// A chrome element that swallows a click before it reaches the text (to-do box, toggle arrow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeHit {
    Todo(usize),
    Toggle(usize),
    Divider(usize),
}

impl DocLayout {
    pub fn block(&self, index: usize) -> Option<&BlockLayout> {
        self.blocks.iter().find(|block| block.index == index)
    }

    /// The caret rectangle for a cursor, in element-local coordinates.
    pub fn caret_rect(&self, cursor: super::document::Cursor) -> Option<Bounds<Pixels>> {
        let block = self.block(cursor.block)?;
        let origin = block.text_origin(self);
        let (x, y, height) = match &block.text {
            Some(shaped) => {
                let caret = shaped.caret_point(cursor.offset);
                let line_height = shaped.line_height;
                let caret_height = (shaped.font_size + px(4.0)).min(line_height);
                (
                    origin.x + caret.x,
                    origin.y + caret.y + (line_height - caret_height) * 0.5,
                    caret_height,
                )
            }
            None => (
                origin.x,
                origin.y,
                px(block.style.line_height.max(16.0)),
            ),
        };
        Some(Bounds::new(point(x, y), size(px(1.5), height)))
    }

    /// The block under a y coordinate (the nearest one when the point falls in a gap between
    /// blocks), in document coordinates.
    pub fn block_at_point(&self, position: Point<Pixels>) -> Option<&BlockLayout> {
        if self.blocks.is_empty() {
            return None;
        }
        let y = position.y;
        let split_at = self.blocks.partition_point(|block| block.top <= y);
        let candidates = [
            split_at.saturating_sub(1).min(self.blocks.len() - 1),
            split_at.min(self.blocks.len() - 1),
        ];
        let mut chosen = self.blocks.len() - 1;
        let mut best = f32::INFINITY;
        for candidate in candidates {
            let block = &self.blocks[candidate];
            let distance = if y < block.top {
                f32::from(block.top - y)
            } else if y > block.top + block.height {
                f32::from(y - block.top - block.height)
            } else {
                0.0
            };
            if distance < best {
                best = distance;
                chosen = candidate;
            }
        }
        self.blocks.get(chosen)
    }

    /// The block's body rectangle: from its (depth-inset) left edge to the end of the text column,
    /// like `.block-body` inside `.block`. A block colour and the selection wash both fill it.
    pub fn block_body_rect(&self, block: &BlockLayout) -> Bounds<Pixels> {
        let left = block.left(self);
        let right = self.content_left + self.content_width;
        Bounds::new(
            point(left, block.top),
            size(px(f32::from(right - left).max(0.0)), block.height),
        )
    }

    /// The block's text-column right edge (where a code block's wash ends).
    pub fn text_right(&self) -> Pixels {
        self.content_left + self.content_width
    }

    /// Vertical centre of the gutter furniture: the block's first line box (per-type offsets from
    /// `--gn-handle-top`).
    pub fn handle_top(&self, block: &BlockLayout) -> Pixels {
        let offset = styles::handle_top_offset(block.block_type)
            + (block.style.line_height - styles::HANDLE_HEIGHT) / 2.0;
        block.top + px(offset)
    }

    /// The 14x20 drag handle in the left margin (`x = block.left - 5 - 14`).
    pub fn handle_rect(&self, block: &BlockLayout) -> Bounds<Pixels> {
        let left = block.left(self) - px(styles::HANDLE_RIGHT_PAD + styles::HANDLE_WIDTH);
        Bounds::new(
            point(left, self.handle_top(block)),
            size(px(styles::HANDLE_WIDTH), px(styles::HANDLE_HEIGHT)),
        )
    }

    /// The plus button just left of the drag handle (the task's "add block" gutter control).
    pub fn plus_rect(&self, block: &BlockLayout) -> Bounds<Pixels> {
        let handle = self.handle_rect(block);
        let left = handle.left() - px(styles::HANDLE_WIDTH + styles::HANDLE_GAP);
        Bounds::new(point(left, handle.top()), handle.size)
    }

    /// The hover target around the handle: the gutter and the gap below the block (`.handle-slot`).
    pub fn handle_slot_rect(&self, block: &BlockLayout) -> Bounds<Pixels> {
        let right = block.left(self);
        let left = right - self.gutter - px(styles::HANDLE_SLOT_EXTRA);
        let top = block.top;
        let bottom = block.top + block.height + px(styles::HANDLE_SLOT_BOTTOM);
        Bounds::new(point(left, top), size(right - left, bottom - top))
    }

    /// The drop target for a pointer in document coordinates (`findBlockDropTarget`).
    pub fn drop_target(&self, position: Point<Pixels>) -> Option<menus::DropTarget> {
        let rects: Vec<menus::BlockRect> = self
            .blocks
            .iter()
            .map(|block| menus::BlockRect {
                index: block.index,
                left: f32::from(block.left(self)),
                top: f32::from(block.top),
                bottom: f32::from(block.top + block.height),
            })
            .collect();
        let bounds = menus::RectF {
            left: 0.0,
            top: 0.0,
            right: f32::from(self.viewport_width),
            bottom: f32::from(self.height),
        };
        menus::find_drop_target(&rects, bounds, f32::from(position.x), f32::from(position.y))
    }

    /// The rectangle spanned by a run of blocks (first top, last bottom, text-column x range):
    /// where the block-selection toolbar hangs from.
    pub fn selection_bounds(&self, indices: &[usize]) -> Option<Bounds<Pixels>> {
        let mut blocks = indices.iter().filter_map(|index| self.block(*index));
        let first = blocks.next()?;
        let mut top = first.top;
        let mut bottom = first.top + first.height;
        let mut left = first.left(self);
        let mut right = self.text_right();
        for block in blocks {
            top = top.min(block.top);
            bottom = bottom.max(block.top + block.height);
            left = left.min(block.left(self));
            right = right.max(block.left(self) + px(block.style.text_left));
        }
        Some(Bounds::new(point(left, top), size(right - left, bottom - top)))
    }

    /// The cursor nearest an element-local point (click / drag hit testing).
    ///
    /// Clicks in the gaps between blocks and in the margins resolve to the nearest block edge, and
    /// clicks left/right of the text column resolve to the nearest character on that line, so the
    /// gesture the reader meant (put the caret at the start of this line) is what happens.
    pub fn point_to_cursor(&self, position: Point<Pixels>) -> super::document::Cursor {
        if self.blocks.is_empty() {
            return super::document::Cursor::default();
        }
        let y = position.y.max(px(0.0));
        let mut chosen = 0usize;
        let mut best_distance = f32::INFINITY;
        let split_at = self.blocks.partition_point(|block| block.top <= y);
        let candidates = [
            split_at.saturating_sub(1).min(self.blocks.len() - 1),
            split_at.min(self.blocks.len() - 1),
        ];
        for candidate in candidates {
            let block = &self.blocks[candidate];
            let distance = if y < block.top {
                f32::from(block.top - y)
            } else if y > block.top + block.height {
                f32::from(y - block.top - block.height)
            } else {
                0.0
            };
            if distance < best_distance {
                best_distance = distance;
                chosen = candidate;
            }
        }
        let block = &self.blocks[chosen];
        let Some(shaped) = &block.text else {
            return super::document::Cursor::new(block.index, 0);
        };
        if block.placeholder.is_some() {
            // An empty block's placeholder is painted at the text origin; any click in its line puts
            // the caret at offset 0.
            return super::document::Cursor::new(block.index, 0);
        }
        let origin = block.text_origin(self);
        let local = point(position.x - origin.x, (y - origin.y).max(px(0.0)));
        super::document::Cursor::new(block.index, shaped.offset_for_point(local))
    }

    /// Hit-test the interactive chrome of the document.
    pub fn chrome_at(&self, point: Point<Pixels>) -> Option<ChromeHit> {
        for block in &self.blocks {
            let left = block.left(self);
            if block.block_type == BlockType::Todo {
                let box_x = left + px(2.0);
                let box_y = block.top + px((block.style.line_height - 16.0) / 2.0);
                if point.x >= box_x
                    && point.x <= box_x + px(16.0)
                    && point.y >= box_y
                    && point.y <= box_y + px(16.0)
                {
                    return Some(ChromeHit::Todo(block.index));
                }
            }
            if block.block_type == BlockType::Toggle {
                let button_x = left + px(1.0);
                let button_y = block.top + px((block.style.line_height - 22.0) / 2.0);
                if point.x >= button_x
                    && point.x <= button_x + px(22.0)
                    && point.y >= button_y
                    && point.y <= button_y + px(22.0)
                {
                    return Some(ChromeHit::Toggle(block.index));
                }
            }
            if block.block_type == BlockType::Divider
                && point.y >= block.top
                && point.y <= block.top + block.height
            {
                return Some(ChromeHit::Divider(block.index));
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------
// The layout pass
// ---------------------------------------------------------------------------------------------

/// One block's inputs, snapshotted so shaping can borrow the cache without holding the document.
struct BlockInput {
    block: Block,
    inline: Rc<InlineDoc>,
    list_number: Option<i64>,
    placeholder: Option<&'static str>,
    selection: Option<Range<usize>>,
    marked: Option<Range<usize>>,
}

/// Lay the document out for an available width. Callers pass the width their parent gave them.
pub fn layout_document(
    document: &mut EditorDocument,
    options: &BlockEditorOptions,
    available_width: Pixels,
    focused_block: Option<usize>,
    window: &mut Window,
    cache: &mut ShapingCache,
) -> Rc<DocLayout> {
    cache.begin();
    let gutter = px(options.gutter.max(0.0));
    let column_width = options.column_width(available_width);
    let column_left = px((f32::from(available_width - column_width) / 2.0).max(0.0));
    let content_left = column_left + gutter;
    let content_width = px(f32::from(column_width - gutter * 2.0).max(40.0));

    let list_numbers = document.list_numbers();
    let visible = document.visible_indices();
    let only_block = visible.len() == 1;

    let mut inputs: Vec<BlockInput> = Vec::with_capacity(visible.len());
    for index in &visible {
        let block = document.blocks()[*index].clone();
        let inline = document.inline_doc(*index);
        let list_number = list_numbers.get(&block.id).map(|number| number.ordinal);
        let placeholder = placeholder_for(&block, focused_block == Some(*index), only_block);
        let selection = document.selection_within(*index);
        let marked = document.marked_within(*index);
        inputs.push(BlockInput {
            block,
            inline,
            list_number,
            placeholder,
            selection,
            marked,
        });
    }

    let mut blocks: Vec<BlockLayout> = Vec::with_capacity(inputs.len());
    let mut cursor_y = px(styles::PAGE_PAD_TOP);
    let mut previous_index: Option<usize> = None;
    for (visible_position, input) in inputs.iter().enumerate() {
        let block = &input.block;
        let depth = block.depth_or_zero();
        if let Some(previous) = previous_index {
            let gap = styles::gap_between(
                &inputs[previous].block,
                block,
                options.font_size,
                options.line_height,
                options.list_line_height,
                options.list_gap,
            );
            cursor_y += px(gap);
        }
        previous_index = Some(visible_position);

        let style = styles::style_for(block, options);
        let block_depth_inset = px(depth as f32 * styles::DEPTH_INDENT);
        let text_width = px(
            f32::from(content_width - block_depth_inset - px(style.text_left) - px(style.text_right))
                .max(16.0),
        );

        let mut layout = BlockLayout {
            index: visible[visible_position],
            block_type: block.block_type,
            depth,
            top: cursor_y,
            height: px(0.0),
            style,
            text: None,
            placeholder: None,
            marker: None,
            caption: None,
            table: None,
            image: None,
            checked: block.checked.unwrap_or(false),
            collapsed: block.collapsed.unwrap_or(false),
            // `.block[data-color='red']` recolours the text; `red_background` only paints the wash,
            // leaving the ink alone (see the two families of rules in `editor.css`).
            color: block.color.filter(|color| !color.is_background()).and_then(note_color_of),
            background: block.color.filter(|color| color.is_background()).and_then(note_color_of),
            list_number: input.list_number,
            heading_anchor: block
                .heading_anchor
                .as_deref()
                .map(heading_anchor_label)
                .filter(|anchor| !anchor.is_empty())
                .map(SharedString::from),
        };
        let body_color = layout
            .color
            .map(|color| options.note_colors[note_color_index(color)])
            .unwrap_or(options.text_1);
        let weight = style.weight;

        let content_height;

        match block.block_type {
            BlockType::Divider => {
                content_height = px(styles::DIVIDER_HEIGHT);
            }
            BlockType::Image => {
                let image = block.image.clone().unwrap_or_default();
                let natural = px(image.width.unwrap_or(360.0).clamp(80.0, 900.0) as f32);
                let box_width = natural.min(text_width).max(px(120.0));
                let box_height = px(image.height.unwrap_or(180.0).clamp(60.0, 900.0) as f32);
                layout.image = Some(ImageLayout {
                    width: box_width,
                    height: box_height,
                });
                let caption = match image.alt.as_deref().filter(|alt| !alt.is_empty()) {
                    Some(alt) => alt.to_string(),
                    None => image.src.clone(),
                };
                if !caption.is_empty() {
                    layout.caption = Some(shape_single_line(
                        cache,
                        window,
                        options,
                        &caption,
                        px(13.0),
                        px(18.0),
                        FontWeight::NORMAL,
                        false,
                        options.text_3,
                        ShapeTag::Caption,
                    ));
                }
                let caption_height = layout
                    .caption
                    .as_ref()
                    .map(|caption| caption.height + px(6.0))
                    .unwrap_or(px(0.0));
                content_height = box_height + px(styles::IMAGE_MARGIN_Y * 2.0) + caption_height;
            }
            BlockType::Table => {
                let table = block.table.clone().unwrap_or_default();
                let laid = layout_table(
                    &table,
                    cache,
                    window,
                    options,
                    text_width,
                    body_color,
                    px(style.font_size),
                    px(style.line_height),
                );
                content_height = laid.height;
                layout.table = Some(Rc::new(laid.table));
            }
            BlockType::Code => {
                let text = input.inline.text();
                let color = body_color;
                let key = make_key(
                    ShapeTag::Block,
                    &text,
                    Some(text_width),
                    px(style.font_size),
                    px(style.line_height),
                    FontWeight::NORMAL,
                    true,
                    false,
                    None,
                    None,
                    10,
                    color,
                );
                let runs = plain_runs(&text, true, options, color);
                let shaped = shape_cached(
                    cache,
                    window,
                    key,
                    SharedString::from(text),
                    runs,
                    px(style.font_size),
                    px(style.line_height),
                    Some(text_width),
                );
                content_height = shaped.height;
                layout.text = Some(shaped);
                if let Some(language) = block.language.as_deref().filter(|value| !value.is_empty())
                {
                    layout.caption = Some(shape_single_line(
                        cache,
                        window,
                        options,
                        language,
                        px(12.0),
                        px(17.0),
                        FontWeight::NORMAL,
                        false,
                        options.text_3,
                        ShapeTag::Caption,
                    ));
                }
            }
            _ => {
                match block.block_type {
                    BlockType::Toggle => {
                        let glyph = if layout.collapsed { "\u{25b8}" } else { "\u{25be}" };
                        layout.marker = Some(shape_single_line(
                            cache,
                            window,
                            options,
                            glyph,
                            px(style.font_size * 1.15),
                            px(style.line_height),
                            FontWeight::NORMAL,
                            false,
                            options.text_2,
                            ShapeTag::Marker,
                        ));
                    }
                    BlockType::Bulleted => {
                        layout.marker = Some(shape_single_line(
                            cache,
                            window,
                            options,
                            "\u{2013}",
                            px(style.font_size),
                            px(style.line_height),
                            style.weight,
                            false,
                            body_color,
                            ShapeTag::Marker,
                        ));
                    }
                    BlockType::Numbered => {
                        if let Some(number) = layout.list_number {
                            let marker_text = format!("{number}.");
                            layout.marker = Some(shape_single_line(
                                cache,
                                window,
                                options,
                                &marker_text,
                                px(style.font_size),
                                px(style.line_height),
                                style.weight,
                                false,
                                body_color,
                                ShapeTag::Marker,
                            ));
                        }
                    }
                    BlockType::Callout => {
                        let icon = callout_icon(block.callout_kind.as_deref());
                        layout.marker = Some(shape_single_line(
                            cache,
                            window,
                            options,
                            icon,
                            px(style.font_size * 1.33),
                            px(styles::CALLOUT_ICON_LINE),
                            FontWeight::NORMAL,
                            false,
                            body_color,
                            ShapeTag::Marker,
                        ));
                    }
                    BlockType::Todo => {
                        if layout.checked {
                            // `CheckIcon` is drawn with a white stroke whatever the theme does
                            // (`icons.tsx`), so the tick is white, not the theme's paper ink.
                            layout.marker = Some(shape_single_line(
                                cache,
                                window,
                                options,
                                "\u{2713}",
                                px(11.0),
                                px(16.0),
                                FontWeight(600.0),
                                false,
                                gpui::white(),
                                ShapeTag::Marker,
                            ));
                        }
                    }
                    _ => {}
                }

                if let Some(anchor) = &layout.heading_anchor {
                    let text = format!("#{anchor}");
                    layout.caption = Some(shape_single_line(
                        cache,
                        window,
                        options,
                        &text,
                        px(12.0),
                        px(17.0),
                        FontWeight::NORMAL,
                        false,
                        options.text_3,
                        ShapeTag::Caption,
                    ));
                }

                // Headings shrink to their words so the anchor sits right after them.
                let anchor_width = layout
                    .caption
                    .as_ref()
                    .map(|caption| caption.width() + px(8.0))
                    .unwrap_or(px(0.0));
                let wrapped_width = if anchor_width > px(0.0) {
                    px(f32::from(text_width - anchor_width).max(24.0))
                } else {
                    text_width
                };

                if input.inline.is_empty() {
                    if let Some(placeholder) = input.placeholder {
                        layout.placeholder = Some(shape_single_line(
                            cache,
                            window,
                            options,
                            placeholder,
                            px(style.font_size),
                            px(style.line_height),
                            weight,
                            false,
                            options.text_3,
                            ShapeTag::Caption,
                        ));
                    }
                    content_height = px(style.line_height);
                } else {
                    let (text, runs) = inline_runs(
                        &input.inline,
                        options,
                        &RunStyle {
                            base_color: body_color,
                            weight,
                            mono: false,
                            italic: false,
                            strike: block.block_type == BlockType::Todo && layout.checked,
                            dim: block.block_type == BlockType::Todo && layout.checked,
                            selection: input.selection.as_ref().map(|range| (range.start, range.end)),
                            marked: input.marked.as_ref().map(|range| (range.start, range.end)),
                        },
                    );
                    let key = make_key(
                        ShapeTag::Block,
                        &text,
                        Some(wrapped_width),
                        px(style.font_size),
                        px(style.line_height),
                        weight,
                        false,
                        false,
                        input.selection.clone(),
                        input.marked.clone(),
                        0,
                        body_color,
                    );
                    let shaped = shape_cached(
                        cache,
                        window,
                        key,
                        text,
                        runs,
                        px(style.font_size),
                        px(style.line_height),
                        Some(wrapped_width),
                    );
                    content_height = shaped.height;
                    layout.text = Some(shaped);
                }
            }
        }

        // ---- height ----
        let height = match block.block_type {
            BlockType::Divider | BlockType::Image | BlockType::Table => content_height,
            BlockType::Code => content_height + px(style.text_top + style.text_bottom),
            BlockType::Callout => {
                let icon_height = px(styles::CALLOUT_ICON_LINE);
                content_height.max(icon_height) + px(style.text_top + style.text_bottom)
            }
            _ => {
                content_height.max(px(style.line_height)) + px(style.text_top + style.text_bottom)
            }
        };
        layout.height = height;
        cursor_y += height;
        blocks.push(layout);
    }

    let height = cursor_y + px(styles::PAGE_PAD_BOTTOM);
    cache.end();
    Rc::new(DocLayout {
        blocks,
        height,
        content_left,
        content_width,
        gutter,
        viewport_width: available_width,
    })
}

/// `placeholderFor` from `blockConfig.tsx`: the hint a focused empty block shows.
pub fn placeholder_for(block: &Block, focused: bool, is_only_block: bool) -> Option<&'static str> {
    match block.block_type {
        BlockType::Text => (focused || is_only_block).then_some("Type '/' for commands"),
        BlockType::Heading1 => Some("Heading 1"),
        BlockType::Heading2 => Some("Heading 2"),
        BlockType::Heading3 => Some("Heading 3"),
        BlockType::Heading4 => Some("Heading 4"),
        BlockType::Heading5 => Some("Heading 5"),
        BlockType::Heading6 => Some("Heading 6"),
        BlockType::Bulleted | BlockType::Numbered => focused.then_some("List"),
        BlockType::Todo => focused.then_some("To-do"),
        BlockType::Toggle => focused.then_some("Toggle"),
        BlockType::Quote => focused.then_some("Empty quote"),
        BlockType::Callout => focused.then_some("Type something…"),
        _ => None,
    }
}

/// The emoji a callout kind draws (`callouts.ts`'s table; an unknown kind keeps the default icon).
pub fn callout_icon(kind: Option<&str>) -> &'static str {
    match kind.unwrap_or("note").to_ascii_lowercase().as_str() {
        "note" | "abstract" | "summary" | "tldr" => "\u{1f4dd}",
        "info" | "todo" => "\u{2139}\u{fe0f}",
        "tip" | "hint" | "important" => "\u{1f4a1}",
        "success" | "check" | "done" => "\u{2705}",
        "question" | "help" | "faq" => "\u{2753}",
        "warning" | "caution" | "attention" => "\u{26a0}\u{fe0f}",
        "failure" | "fail" | "missing" => "\u{274c}",
        "danger" | "error" => "\u{1f6d1}",
        "bug" => "\u{1f41e}",
        "example" => "\u{1f4cb}",
        "quote" | "cite" => "\u{1f4ac}",
        _ => "\u{1f4a1}",
    }
}

/// The text a heading's anchor control shows: `{#intro}` becomes `#intro` (AnchorEditor's
/// `anchorIds` strips the braces).
fn heading_anchor_label(anchor: &str) -> String {
    let mut ids = Vec::new();
    let mut rest = anchor;
    while let Some(start) = rest.find("{#") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        ids.push(format!("#{}", &after[..end]));
        rest = &after[end + 1..];
    }
    if ids.is_empty() {
        anchor.trim().to_string()
    } else {
        ids.join(" ")
    }
}

fn note_color_of(color: gn_core::block_model::BlockColor) -> Option<NoteColor> {
    let key = color.as_str().trim_end_matches("_background");
    NoteColor::ALL
        .into_iter()
        .find(|candidate| candidate.key() == key)
}

/// Shape a single line of literal text (marker glyph, caption): no wrapping, no inline marks.
#[allow(clippy::too_many_arguments)]
fn shape_single_line(
    cache: &mut ShapingCache,
    window: &mut Window,
    options: &BlockEditorOptions,
    text: &str,
    font_size: Pixels,
    line_height: Pixels,
    weight: FontWeight,
    mono: bool,
    color: Hsla,
    tag: ShapeTag,
) -> Rc<ShapedBlock> {
    let key = make_key(
        tag,
        text,
        None,
        font_size,
        line_height,
        weight,
        mono,
        false,
        None,
        None,
        20,
        color,
    );
    let runs = plain_runs(text, mono, options, color);
    shape_cached(
        cache,
        window,
        key,
        SharedString::from(text.to_string()),
        runs,
        font_size,
        line_height,
        None,
    )
}

// ---------------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------------

struct LaidTable {
    table: TableLayout,
    height: Pixels,
}

fn layout_table(
    table: &TableData,
    cache: &mut ShapingCache,
    window: &mut Window,
    options: &BlockEditorOptions,
    width: Pixels,
    body_color: Hsla,
    font_size: Pixels,
    line_height: Pixels,
) -> LaidTable {
    let rows_data = &table.cells;
    let columns = rows_data.iter().map(Vec::len).max().unwrap_or(0);
    let header_row = table.header_row.unwrap_or(false);
    let header_column = table.header_column.unwrap_or(false);
    let align: Vec<Option<ColumnAlign>> = (0..columns)
        .map(|column| {
            table
                .align
                .as_ref()
                .and_then(|align| align.get(column).copied().flatten())
        })
        .collect();

    let mut shape_cell = |html: &str, wrap: Option<Pixels>, flags: u32, weight: FontWeight| -> Option<Rc<ShapedBlock>> {
        let inline = InlineDoc::parse(html);
        if inline.is_empty() {
            return None;
        }
        let (text, runs) = inline_runs(
            &inline,
            options,
            &RunStyle {
                base_color: body_color,
                weight,
                mono: false,
                italic: false,
                strike: false,
                dim: false,
                selection: None,
                marked: None,
            },
        );
        let key = make_key(
            ShapeTag::Cell,
            &text,
            wrap,
            font_size,
            line_height,
            weight,
            false,
            false,
            None,
            None,
            flags,
            body_color,
        );
        Some(shape_cached(cache, window, key, text, runs, font_size, line_height, wrap))
    };

    // Natural column widths: an unwrapped measure of every cell + the cell padding, at least 80px.
    let mut natural = vec![px(styles::CELL_MIN_WIDTH); columns];
    for (row_index, row) in rows_data.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            let header = (header_row && row_index == 0) || (header_column && column == 0);
            let weight = if header { FontWeight(500.0) } else { FontWeight::NORMAL };
            if let Some(shaped) = shape_cell(cell, None, 100 + column as u32, weight) {
                if column < natural.len() {
                    natural[column] =
                        natural[column].max(shaped.width() + px(styles::CELL_PAD_X * 2.0));
                }
            }
        }
    }
    let total: f32 = natural.iter().map(|width| f32::from(*width)).sum();
    let available = f32::from(width);
    let scale = if total > available {
        (available / total).max(0.25)
    } else {
        1.0
    };
    let columns_widths: Vec<Pixels> = natural
        .iter()
        .map(|width| px((f32::from(*width) * scale).max(styles::CELL_MIN_WIDTH * 0.75)))
        .collect();

    // Height and the wrapped cell text.
    let mut cells: Vec<Vec<Option<Rc<ShapedBlock>>>> = Vec::with_capacity(rows_data.len());
    let mut row_heights: Vec<Pixels> = Vec::with_capacity(rows_data.len());
    for (row_index, row) in rows_data.iter().enumerate() {
        let mut row_cells = Vec::with_capacity(columns);
        let mut row_height = px(styles::CELL_PAD_Y * 2.0 + f32::from(line_height));
        for column in 0..columns {
            let html = row.get(column).map(String::as_str).unwrap_or("");
            let wrap = Some(px(
                (f32::from(
                    columns_widths
                        .get(column)
                        .copied()
                        .unwrap_or(px(styles::CELL_MIN_WIDTH)),
                ) - styles::CELL_PAD_X * 2.0)
                    .max(24.0),
            ));
            let header = (header_row && row_index == 0) || (header_column && column == 0);
            let weight = if header { FontWeight(500.0) } else { FontWeight::NORMAL };
            let shaped = shape_cell(html, wrap, 200 + column as u32, weight);
            if let Some(shaped) = &shaped {
                row_height = row_height.max(shaped.height + px(styles::CELL_PAD_Y * 2.0));
            }
            row_cells.push(shaped);
        }
        cells.push(row_cells);
        row_heights.push(row_height);
    }

    let rows_total: f32 = row_heights.iter().map(|height| f32::from(*height)).sum();
    let table_width: f32 = columns_widths.iter().map(|width| f32::from(*width)).sum();
    let height = px(rows_total) + px(2.0) + px(styles::TABLE_SHELL_PAD_BOTTOM);
    LaidTable {
        table: TableLayout {
            columns: columns_widths,
            rows: row_heights,
            cells,
            align,
            header_row,
            header_column,
            width: px(table_width),
        },
        height,
    }
}
