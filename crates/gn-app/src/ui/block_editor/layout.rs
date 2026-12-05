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
use gn_core::types::NoteMeta;

use super::BlockEditorOptions;
use super::decorate::{self, Decorated, WikiLinkSpan};
use super::document::{Cursor, EditorDocument};
use super::menus;
use super::styles::{self, BlockStyle};
use super::table::CellPos;
use super::url;
use crate::theme::NoteColor;
use crate::ui::images::ImageSize;
use crate::ui::inline::{InlineDoc, Marks};
use crate::ui::spellcheck;
use crate::ui::syntax;

/// The caret-space ↔ shaped-text mapping of a decorated block. `None` for plain text, where the two
/// spaces are identical. Owned by the shaped entry so a cache hit keeps the exact map it was shaped
/// with.
pub struct ShapeMapping {
    pub source_len: usize,
    pub source_to_display: Rc<Vec<usize>>,
    pub display_to_source: Rc<Vec<usize>>,
}

/// One block's shaped text plus the byte offsets that map into it.
pub struct ShapedBlock {
    /// The text that was actually shaped: for a decorated block this is the display text (a collapsed
    /// wiki chip's brackets are not in it), otherwise the block's plain text.
    pub text: SharedString,
    pub lines: Vec<WrappedLine>,
    /// Byte start of each `\n`-separated source line within `text`.
    pub line_starts: Vec<usize>,
    /// Absolute y of each source line's first visual line.
    pub y_offsets: Vec<Pixels>,
    pub line_height: Pixels,
    pub font_size: Pixels,
    pub height: Pixels,
    /// The block's caret/selection space: the plain text's byte length.
    pub source_len: usize,
    /// `Some` when hidden wiki-link text makes the display text differ from the source.
    pub mapping: Option<ShapeMapping>,
}

impl ShapedBlock {
    /// The shaped text's byte length (display space).
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// A caret offset in the block's plain text → the shaped text's byte offset.
    pub fn display_offset(&self, source: usize) -> usize {
        match &self.mapping {
            Some(mapping) => mapping.source_to_display[source.min(self.source_len)],
            None => source.min(self.text.len()),
        }
    }

    /// A shaped-text byte offset → the block's plain-text offset (clicks / hit testing).
    pub fn source_offset(&self, display: usize) -> usize {
        match &self.mapping {
            Some(mapping) => mapping.display_to_source[display.min(self.text.len())],
            None => display.min(self.source_len),
        }
    }

    /// The widest visual line, in px.
    pub fn width(&self) -> Pixels {
        self.lines
            .iter()
            .map(|line| line.width())
            .fold(px(0.0), |widest, width| widest.max(width))
    }

    /// Caret position of a byte offset (in the block's plain text), relative to the text origin.
    pub fn caret_point(&self, offset: usize) -> Point<Pixels> {
        if self.lines.is_empty() {
            return point(px(0.0), px(0.0));
        }
        let offset = self.display_offset(offset.min(self.source_len));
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
        self.source_offset((start + index.min(line.len())).min(self.len()))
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
        self.entries.retain(|_, (used, _)| *used + 2 > generation);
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
    /// The plain-text length when wiki-link decoration hid text (0 for undecorated entries).
    source_len: usize,
    /// A hash of the source text + hidden ranges, so two blocks that decorate to the same display
    /// text but carry different caret maps cannot share a shaped entry.
    deco: u64,
    /// A hash of the spell-check ranges painted as wavy underlines (0 when spelling is off or the
    /// block is clean), so a re-check that changes the underlines cannot reuse a stale shaped entry.
    spell: u64,
}

impl ShapeKey {
    fn with_mapping(mut self, source_len: usize, deco: u64) -> Self {
        self.source_len = source_len;
        self.deco = deco;
        self
    }

    fn with_spell(mut self, spell: u64) -> Self {
        self.spell = spell;
        self
    }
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
        source_len: 0,
        deco: 0,
        spell: 0,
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
    mapping: Option<ShapeMapping>,
) -> Rc<ShapedBlock> {
    if let Some(block) = cache.get(&key) {
        return block;
    }
    let lines: Vec<WrappedLine> =
        match window
            .text_system()
            .shape_text(text.clone(), font_size, &runs, wrap_width, None)
        {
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
    let source_len = mapping.as_ref().map_or(text.len(), |map| map.source_len);
    let shaped = Rc::new(ShapedBlock {
        text,
        lines,
        line_starts,
        y_offsets,
        line_height,
        font_size,
        height: total.max(line_height),
        source_len,
        mapping,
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
fn push_run(
    runs: &mut Vec<TextRun>,
    marks: &Marks,
    style: &RunStyle,
    options: &BlockEditorOptions,
    len: usize,
    spell: bool,
    url: bool,
) {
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
    // A bare `http(s)://` URL is a link the file does not carry: the run is painted in the link ink
    // (`editor.css`'s `.url-link`), exactly like a real `[text](url)` run, but the document keeps the
    // plain text and Markdown is untouched.
    if marks.link.is_some() || url {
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
    // A spell-check squiggle only paints where the run carries no underline of its own: marks,
    // links and broken chips keep their decoration (the original's `<u>`/`<a>` overrode the
    // WebKit squiggle the same way), and prose ink is where a dictionary underline belongs. A bare
    // URL takes the same solid link underline its CSS class asks for.
    let underline = if marks.underline || marks.link.is_some() || url {
        Some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        })
    } else if spell {
        // gpui renders `wavy` exactly like a macOS spell-check squiggle: a 1px sine wave three
        // pixels tall. `--danger` is the editor's red token in both themes.
        Some(UnderlineStyle {
            color: Some(options.danger),
            thickness: px(1.0),
            wavy: true,
        })
    } else {
        None
    };
    runs.push(TextRun {
        len,
        font,
        color,
        background_color: background,
        underline,
        strikethrough: (marks.strike || style.strike).then(|| StrikethroughStyle {
            color: Some(color),
            thickness: px(1.0),
        }),
        letter_spacing: None,
    });
}

/// Whether a byte range overlaps any of the (sorted, non-overlapping) decoration ranges — the
/// spell-check squiggles, or the bare-URL link runs.
fn overlaps_ranges(ranges: &[Range<usize>], from: usize, to: usize) -> bool {
    if ranges.is_empty() || from >= to {
        return false;
    }
    let index = ranges.partition_point(|range| range.end <= from);
    ranges
        .get(index)
        .is_some_and(|range| range.start < to && range.end > from)
}

/// Drop the checker's ranges that fall inside a `[[wiki link]]`.
///
/// A chip is an atomic, non-editable span in the original (`contenteditable=false`), so WebKit never
/// spell-checked one, and while a link is being edited its raw brackets/name are not prose either.
/// The ranges are returned untouched when nothing overlaps, which is the common case.
fn spell_ranges_outside_wiki(
    ranges: Rc<Vec<Range<usize>>>,
    spans: &[WikiLinkSpan],
) -> Rc<Vec<Range<usize>>> {
    if ranges.is_empty() || spans.is_empty() {
        return ranges;
    }
    let filtered: Vec<Range<usize>> = ranges
        .iter()
        .filter(|range| {
            !spans
                .iter()
                .any(|span| range.start < span.range.end && range.end > span.range.start)
        })
        .cloned()
        .collect();
    if filtered.len() == ranges.len() {
        ranges
    } else {
        Rc::new(filtered)
    }
}

/// A stable fingerprint of the spell-check decoration, part of the shaped-text cache key: the same
/// text can gain or lose squiggles when the checker's dictionary learns a word, and the shaped
/// entry must then be rebuilt. `0` when nothing is underlined (spelling off / clean block), which
/// keeps the pre-spell-check cache keys unchanged.
fn spell_signature(spell: &[Range<usize>]) -> u64 {
    if spell.is_empty() {
        return 0;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    spell.hash(&mut hasher);
    // 0 is reserved for "no decorating", so a real signature can never be confused with it.
    hasher.finish() | 1
}

/// Build the styled runs for one inline document, split at the selection / IME boundaries so the
/// selection can be painted through gpui's own text background.
///
/// `spell` holds the misspelled byte ranges of `doc.text()` (empty when Settings › Check spelling
/// is off); run starts are split at their boundaries and underlined with gpui's wavy style. `urls`
/// holds the bare `http(s)://` URLs of `doc.text()` (see [`url::doc_urls`]) — those runs paint in
/// the link ink, with the same underline a real link run gets.
pub fn inline_runs(
    doc: &InlineDoc,
    options: &BlockEditorOptions,
    style: &RunStyle,
    spell: &[Range<usize>],
    urls: &[Range<usize>],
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
    // Split at every misspelling boundary: the squiggle must cover the word, not the whole run.
    for range in spell {
        cuts.push(range.start.min(total));
        cuts.push(range.end.min(total));
    }
    // And at every bare-URL boundary: only the URL itself becomes a link run.
    for range in urls {
        cuts.push(range.start.min(total));
        cuts.push(range.end.min(total));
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
            push_run(
                &mut sub,
                &run.marks,
                style,
                options,
                to - from,
                overlaps_ranges(spell, from, to),
                overlaps_ranges(urls, from, to),
            );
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

/// The shape-cache `flags` value for a fenced code block: the old constant (10) plus a hash of the
/// info string, because the token colours now depend on the language — two blocks with identical
/// text but different languages must not share a cached shaped entry.
fn code_block_flags(language: Option<&str>) -> u32 {
    let mut hash: u32 = 0;
    for byte in language.unwrap_or_default().bytes() {
        hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
    }
    10 ^ (hash << 8)
}

/// The runs for a fence's text: the syntax tokenizer's palette on the editor's mono face.
///
/// The original paints this surface with the CSS Custom Highlight API (`codeHighlight.ts` + the
/// `::highlight(gn-hl-*)` rules in `editor.css`), which colours only the classes in its `GROUPS`
/// table and keeps the block's ink for everything else — the tokenizer reproduces that, and the
/// runs stay in `options.mono_family` with the block's resolved colour as the fallback.
fn code_block_runs(
    language: Option<&str>,
    text: &str,
    options: &BlockEditorOptions,
    base: Hsla,
) -> Vec<TextRun> {
    syntax::block_editor_code_runs(language, text, options.text_1, base)
        .into_iter()
        .map(|run| TextRun {
            len: run.range.end.saturating_sub(run.range.start),
            font: gpui::font(options.mono_family.clone()),
            color: run.color,
            background_color: None,
            underline: None,
            strikethrough: None,
            letter_spacing: None,
        })
        .collect()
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
        letter_spacing: None,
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

/// A `[[wiki link]]` as the layout found it in a block's plain text: where it is and whether its
/// target resolves (the renderer paints broken chips differently, and clicks follow it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLinkView {
    pub range: Range<usize>,
    pub target: String,
    pub broken: bool,
}

/// One visible block: where it sits, how it is drawn, and its shaped text.
pub struct BlockLayout {
    pub index: usize,
    pub block_type: BlockType,
    pub depth: i32,
    pub top: Pixels,
    pub height: Pixels,
    pub style: BlockStyle,
    /// The block's own text column: `content_width` minus its depth inset and the type's insets.
    /// The image resize drag clamps to this.
    pub text_width: Pixels,
    /// The editable text (None for divider/table/image).
    pub text: Option<Rc<ShapedBlock>>,
    /// Placeholder text shown when the block is empty (`placeholderFor` in `blockConfig.tsx`).
    pub placeholder: Option<Rc<ShapedBlock>>,
    /// Bullet / number / disclosure glyph / callout icon.
    pub marker: Option<Rc<ShapedBlock>>,
    /// Image alt text (the figcaption); a code fence's language is an overlay toolbar, not a caption.
    pub caption: Option<Rc<ShapedBlock>>,
    pub table: Option<Rc<TableLayout>>,
    /// The image block's data (source + alt), for the paint pass's attachment lookup.
    pub image_data: Option<gn_core::block_model::ImageData>,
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
    /// The `[[wiki links]]` in this block's plain text, in document order.
    pub wiki: Vec<WikiLinkView>,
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

/// A click on a table cell: which block, which cell, and the cell's rectangle.
#[derive(Clone, Debug, PartialEq)]
pub struct TableCellHit {
    pub block: usize,
    pub pos: CellPos,
    pub cell: Bounds<Pixels>,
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
            None => (origin.x, origin.y, px(block.style.line_height.max(16.0))),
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
        Some(Bounds::new(
            point(left, top),
            size(right - left, bottom - top),
        ))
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

    /// The wiki link a caret/click offset in `block` touches (inclusive at both ends — the caret
    /// against a bracket still links to it, like the original's `wikiLinkRangeAt`).
    pub fn wiki_link_at(&self, block: usize, offset: usize) -> Option<&WikiLinkView> {
        self.block(block)?
            .wiki
            .iter()
            .find(|link| offset >= link.range.start && offset <= link.range.end)
    }

    /// The image block body under a point (element-local), for click-to-zoom and the hover
    /// affordances.
    pub fn image_at(&self, position: Point<Pixels>) -> Option<&BlockLayout> {
        self.blocks.iter().find(|block| {
            block.block_type == BlockType::Image && block.image.is_some() && {
                let rect = self.image_rect(block).expect("image layout");
                rect.contains(&position)
            }
        })
    }

    /// The box an image block reserves for its picture (element-local).
    pub fn image_rect(&self, block: &BlockLayout) -> Option<Bounds<Pixels>> {
        let image = block.image?;
        Some(Bounds::new(
            point(block.left(self), block.top + px(styles::IMAGE_MARGIN_Y)),
            size(image.width, image.height),
        ))
    }

    /// The image resize grip (`.image-resize`): a 10px-wide strip on the image's right edge,
    /// running from 20% to 80% of its height, extending 3px past the frame.
    pub fn image_resize_rect(&self, block: &BlockLayout) -> Option<Bounds<Pixels>> {
        let image = self.image_rect(block)?;
        let height = image.size.height * styles::IMAGE_RESIZE_HEIGHT;
        Some(Bounds::new(
            point(
                image.right() - px(styles::IMAGE_RESIZE_WIDTH - styles::IMAGE_RESIZE_OFFSET),
                image.top() + image.size.height * styles::IMAGE_RESIZE_TOP,
            ),
            size(px(styles::IMAGE_RESIZE_WIDTH), height),
        ))
    }

    /// The image block whose resize grip is under `position` (element-local).
    pub fn image_resize_at(&self, position: Point<Pixels>) -> Option<&BlockLayout> {
        self.blocks.iter().find(|block| {
            self.image_resize_rect(block)
                .is_some_and(|rect| rect.contains(&position))
        })
    }

    /// A heading's `{#id}` control (`.heading-anchor`): a text button right after the heading's
    /// words, vertically centred on the first line, with 1px/5px padding around its glyph.
    pub fn heading_anchor_rect(&self, block: &BlockLayout) -> Option<Bounds<Pixels>> {
        if block.block_type.heading_level().is_none() {
            return None;
        }
        let text = block.text.as_ref()?;
        let anchor = block.caption.as_ref()?;
        let origin = block.text_origin(self);
        Some(Bounds::new(
            point(
                origin.x + text.width() + px(8.0) - px(5.0),
                block.top
                    + px((f32::from(block.style.line_height) - f32::from(anchor.height)) / 2.0)
                    - px(1.0),
            ),
            size(anchor.width() + px(10.0), anchor.height + px(2.0)),
        ))
    }

    /// The heading whose `{#id}` control is under `position`.
    pub fn heading_anchor_at(&self, position: Point<Pixels>) -> Option<&BlockLayout> {
        self.blocks.iter().find(|block| {
            self.heading_anchor_rect(block)
                .is_some_and(|rect| rect.contains(&position))
        })
    }

    /// A callout's icon button (`.callout-icon`): the 20px glyph plus its 2px side padding, on the
    /// 24px icon line.
    pub fn callout_icon_rect(&self, block: &BlockLayout) -> Option<Bounds<Pixels>> {
        if block.block_type != BlockType::Callout {
            return None;
        }
        Some(Bounds::new(
            point(
                block.left(self) + px(styles::CALLOUT_PAD_LEFT),
                block.top + px(styles::CALLOUT_PAD_Y),
            ),
            size(
                px(styles::CALLOUT_ICON_SIZE + 4.0),
                px(styles::CALLOUT_ICON_LINE),
            ),
        ))
    }

    /// The callout whose icon is under `position`.
    pub fn callout_icon_at(&self, position: Point<Pixels>) -> Option<&BlockLayout> {
        self.blocks.iter().find(|block| {
            self.callout_icon_rect(block)
                .is_some_and(|rect| rect.contains(&position))
        })
    }

    /// The table grid rectangle of a table block (element-local), or `None`.
    pub fn table_grid_rect(&self, block: &BlockLayout) -> Option<Bounds<Pixels>> {
        let table = block.table.as_ref()?;
        let height = px(table.rows.iter().map(|row| f32::from(*row)).sum());
        Some(Bounds::new(
            point(block.left(self) + px(2.0), block.top),
            size(table.width, height),
        ))
    }

    /// The table cell under a point, with the block index and the cell's address.
    pub fn table_cell_at(&self, position: Point<Pixels>) -> Option<TableCellHit> {
        for block in &self.blocks {
            if block.block_type != BlockType::Table {
                continue;
            }
            let Some(table) = block.table.as_ref() else {
                continue;
            };
            let Some(grid) = self.table_grid_rect(block) else {
                continue;
            };
            if !grid.contains(&position) {
                continue;
            }
            let mut x = grid.left() + px(1.0);
            let mut column = None;
            for (index, width) in table.columns.iter().enumerate() {
                if position.x >= x && position.x < x + *width {
                    column = Some(index);
                    break;
                }
                x += *width;
            }
            let column = column?;
            let mut y = grid.top() + px(1.0);
            let mut row = None;
            for (index, height) in table.rows.iter().enumerate() {
                if position.y >= y && position.y < y + *height {
                    row = Some(index);
                    break;
                }
                y += *height;
            }
            let row = row?;
            let cell = Bounds::new(point(x, y), size(table.columns[column], table.rows[row]));
            return Some(TableCellHit {
                block: block.index,
                pos: CellPos { row, column },
                cell,
            });
        }
        None
    }

    /// The caret rectangle inside a table cell: the cell text's shaped offset, or the cell origin
    /// for an empty cell.
    pub fn table_caret_rect(
        &self,
        block: &BlockLayout,
        pos: CellPos,
        offset: usize,
    ) -> Option<Bounds<Pixels>> {
        let table = block.table.as_ref()?;
        if pos.row >= table.rows.len() || pos.column >= table.columns.len() {
            return None;
        }
        let x: f32 = table.columns[..pos.column]
            .iter()
            .map(|width| f32::from(*width))
            .sum();
        let y: f32 = table.rows[..pos.row]
            .iter()
            .map(|height| f32::from(*height))
            .sum();
        let origin = point(
            block.left(self) + px(2.0) + px(x) + px(styles::CELL_PAD_X),
            block.top + px(1.0) + px(y) + px(styles::CELL_PAD_Y),
        );
        let shaped = table
            .cells
            .get(pos.row)
            .and_then(|row| row.get(pos.column))
            .and_then(|cell| cell.as_ref());
        let height = px(table
            .rows
            .get(pos.row)
            .map(|h| f32::from(*h))
            .unwrap_or(0.0))
        .min(px(styles::CELL_PAD_Y * 2.0 + 15.0 * 1.6));
        let (caret_x, caret_y, caret_height) = match shaped {
            Some(shaped) => {
                let caret = shaped.caret_point(offset);
                (
                    origin.x + caret.x,
                    origin.y + caret.y,
                    (shaped.font_size + px(3.0)).min(shaped.line_height),
                )
            }
            None => (origin.x, origin.y, px(18.0)),
        };
        let _ = height;
        Some(Bounds::new(
            point(caret_x, caret_y),
            size(px(1.5), caret_height),
        ))
    }

    /// The caret offset inside a table cell nearest an element-local point.
    pub fn table_cell_offset(
        &self,
        block: &BlockLayout,
        pos: CellPos,
        position: Point<Pixels>,
    ) -> usize {
        let Some(table) = block.table.as_ref() else {
            return 0;
        };
        if pos.row >= table.rows.len() || pos.column >= table.columns.len() {
            return 0;
        }
        let x: f32 = table.columns[..pos.column]
            .iter()
            .map(|width| f32::from(*width))
            .sum();
        let y: f32 = table.rows[..pos.row]
            .iter()
            .map(|height| f32::from(*height))
            .sum();
        let origin = point(
            block.left(self) + px(2.0) + px(x) + px(styles::CELL_PAD_X),
            block.top + px(1.0) + px(y) + px(styles::CELL_PAD_Y),
        );
        match table
            .cells
            .get(pos.row)
            .and_then(|row| row.get(pos.column))
            .and_then(|cell| cell.as_ref())
        {
            Some(shaped) => shaped.offset_for_point(gpui::point(
                position.x - origin.x,
                (position.y - origin.y).max(px(0.0)),
            )),
            None => 0,
        }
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
    /// The caret when the editor is focused and it is inside this block.
    caret: Option<Cursor>,
}

/// The wiki-link context a layout pass needs: the note list (chip broken state), the open note id,
/// and the live selection (a link under the caret stays raw while it is being edited).
pub struct WikiLayout<'a> {
    pub notes: &'a [NoteMeta],
    pub note_id: &'a str,
}

/// Decorated-text runs handed to the renderer: where a run is a collapsed chip (and whether its
/// target is broken), so the paint can colour it like a link instead of like source text.
///
/// `spell` holds the misspelled byte ranges of the block's *source* text; they are mapped through
/// the decoration's offset table so a squiggle lands on the same word even when hidden `[[` brackets
/// shifted the display text. `urls` holds the block's bare URLs the same way: the scan runs on the
/// source text (chips and real links are opaque), the paint follows the decorated text.
pub fn decorated_runs(
    decorated: &Decorated,
    options: &BlockEditorOptions,
    style: &RunStyle,
    spell: &[Range<usize>],
    urls: &[Range<usize>],
) -> (SharedString, Vec<TextRun>) {
    let text = decorated.text.as_str();
    let total = text.len();
    let spell: Vec<Range<usize>> = spell
        .iter()
        .map(|range| decorated.display_offset(range.start)..decorated.display_offset(range.end))
        .filter(|range| range.start < range.end)
        .collect();
    let urls: Vec<Range<usize>> = urls
        .iter()
        .map(|range| decorated.display_offset(range.start)..decorated.display_offset(range.end))
        .filter(|range| range.start < range.end)
        .collect();
    // The selection / marked ranges live in the block's plain text; map them to the decorated text.
    let selection = style.selection.map(|(start, end)| {
        (
            decorated.display_offset(start),
            decorated.display_offset(end),
        )
    });
    let marked = style.marked.map(|(start, end)| {
        (
            decorated.display_offset(start),
            decorated.display_offset(end),
        )
    });
    let mut cuts: Vec<usize> = vec![0, total];
    for (start, end) in [selection, marked].into_iter().flatten() {
        cuts.push(start.min(total));
        cuts.push(end.min(total));
    }
    // Split at the mapped misspelling boundaries so the squiggle covers the word only.
    for range in &spell {
        cuts.push(range.start.min(total));
        cuts.push(range.end.min(total));
    }
    // Split at the mapped bare-URL boundaries so only the URL itself is inked like a link.
    for range in &urls {
        cuts.push(range.start.min(total));
        cuts.push(range.end.min(total));
    }
    let mut offset = 0usize;
    for run in &decorated.runs {
        offset += run.text.len();
        cuts.push(offset.min(total));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut runs: Vec<TextRun> = Vec::new();
    let mut offset = 0usize;
    for run in &decorated.runs {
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
            let selected = selection.is_some_and(|(start, end)| middle >= start && middle < end);
            let marked = marked.is_some_and(|(start, end)| middle >= start && middle < end);
            let mut sub = Vec::with_capacity(1);
            push_run(
                &mut sub,
                &run.marks,
                style,
                options,
                to - from,
                overlaps_ranges(&spell, from, to),
                overlaps_ranges(&urls, from, to),
            );
            let Some(mut text_run) = sub.pop() else {
                continue;
            };
            if let Some(chip) = run.chip.and_then(|index| decorated.chips.get(index)) {
                let ink = if chip.broken {
                    options.text_3
                } else {
                    options.link
                };
                text_run.color = if style.dim { options.text_3 } else { ink };
                // The block model wraps `[[…]]` in a style-only wiki span, so the runs arrive
                // underlined like a URL link; a chip is not underlined (only a broken one is).
                text_run.underline = None;
                if !chip.broken && !selected {
                    text_run.background_color = Some(options.chip_wash());
                }
                if chip.broken && !selected {
                    text_run.underline = Some(UnderlineStyle {
                        color: Some(options.text_3),
                        thickness: px(1.0),
                        wavy: false,
                    });
                }
            }
            if selected {
                text_run.background_color = Some(options.accent_selection);
            }
            if marked {
                text_run.underline = text_run.underline.or(Some(UnderlineStyle {
                    color: Some(text_run.color),
                    thickness: px(1.0),
                    wavy: false,
                }));
            }
            runs.push(text_run);
        }
    }
    (SharedString::from(text.to_string()), runs)
}

/// Lay the document out for an available width. Callers pass the width their parent gave them.
#[allow(clippy::too_many_arguments)]
pub fn layout_document(
    document: &mut EditorDocument,
    options: &BlockEditorOptions,
    available_width: Pixels,
    focused: Option<Cursor>,
    image_sizes: &HashMap<String, ImageSize>,
    wiki: &WikiLayout<'_>,
    window: &mut Window,
    cache: &mut ShapingCache,
    // `(block index, live width)` while an image resize drag is in flight: the drag previews
    // without touching the document, so the gesture commits as one undo step on release.
    image_resize: Option<(usize, f32)>,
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
    // The chip broken-state resolver: built once per layout pass, not once per link.
    let resolver = gn_core::wiki_links::create_wiki_link_resolver(wiki.notes);
    let corpus_loaded = !wiki.notes.is_empty();
    let is_broken = |target: &str| corpus_loaded && resolver(target, wiki.note_id).is_none();

    let mut inputs: Vec<BlockInput> = Vec::with_capacity(visible.len());
    for index in &visible {
        let block = document.blocks()[*index].clone();
        let inline = document.inline_doc(*index);
        let list_number = list_numbers.get(&block.id).map(|number| number.ordinal);
        let placeholder = placeholder_for(
            &block,
            focused.is_some_and(|c| c.block == *index),
            only_block,
        );
        let selection = document.selection_within(*index);
        let marked = document.marked_within(*index);
        let caret = focused.filter(|cursor| cursor.block == *index);
        inputs.push(BlockInput {
            block,
            inline,
            list_number,
            placeholder,
            selection,
            marked,
            caret,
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
        let text_width = px(f32::from(
            content_width - block_depth_inset - px(style.text_left) - px(style.text_right),
        )
        .max(16.0));

        let mut layout = BlockLayout {
            index: visible[visible_position],
            block_type: block.block_type,
            depth,
            top: cursor_y,
            height: px(0.0),
            style,
            text_width,
            text: None,
            placeholder: None,
            marker: None,
            caption: None,
            table: None,
            image_data: None,
            image: None,
            checked: block.checked.unwrap_or(false),
            collapsed: block.collapsed.unwrap_or(false),
            // `.block[data-color='red']` recolours the text; `red_background` only paints the wash,
            // leaving the ink alone (see the two families of rules in `editor.css`).
            color: block
                .color
                .filter(|color| !color.is_background())
                .and_then(note_color_of),
            background: block
                .color
                .filter(|color| color.is_background())
                .and_then(note_color_of),
            list_number: input.list_number,
            heading_anchor: block
                .heading_anchor
                .as_deref()
                .map(heading_anchor_label)
                .filter(|anchor| !anchor.is_empty())
                .map(SharedString::from),
            wiki: Vec::new(),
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
                let mut image = block.image.clone().unwrap_or_default();
                // A live resize drag previews its width without writing the document: the gesture
                // commits on release, so it is one undo step (`AttachmentImage.onResizeDown`).
                if let Some((resize_index, resize_width)) = image_resize {
                    if resize_index == layout.index {
                        image.width = Some(f64::from(resize_width));
                        image.height = None;
                    }
                }
                let (box_width, box_height) =
                    image_box(&image, image_sizes.get(&image.src).copied(), text_width);
                layout.image_data = Some(image.clone());
                layout.image = Some(ImageLayout {
                    width: box_width,
                    height: box_height,
                });
                // The figcaption is the alt text only when it is a real caption; a file-name seed
                // (and a plain source) never becomes one, exactly like `isCaption` in the original.
                let caption = super::image::caption_for(&image)
                    .or_else(|| {
                        (!crate::ui::images::is_attachment_ref(&image.src))
                            .then(|| image.src.clone())
                    })
                    .unwrap_or_default();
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
                let language = block.language.as_deref().filter(|value| !value.is_empty());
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
                    code_block_flags(language),
                    color,
                );
                let runs = code_block_runs(language, &text, options, color);
                let shaped = shape_cached(
                    cache,
                    window,
                    key,
                    SharedString::from(text),
                    runs,
                    px(style.font_size),
                    px(style.line_height),
                    Some(text_width),
                    None,
                );
                content_height = shaped.height;
                layout.text = Some(shaped);
                // The fence's language and Copy live in a hover toolbar painted as an overlay
                // (`overlay::build_code_toolbar`), not in a caption shaped with the block: the
                // original only shows them over a hovered/focused fence.
            }
            _ => {
                match block.block_type {
                    BlockType::Toggle => {
                        let glyph = if layout.collapsed {
                            "\u{25b8}"
                        } else {
                            "\u{25be}"
                        };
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
                    // `heading_anchor_label` already spells each id with its `#` (the original's
                    // `anchors.map(id => '#' + id).join(' ')`); prefixing another one drew `##id`.
                    layout.caption = Some(shape_single_line(
                        cache,
                        window,
                        options,
                        anchor,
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
                    let run_style = RunStyle {
                        base_color: body_color,
                        weight,
                        mono: false,
                        italic: false,
                        strike: block.block_type == BlockType::Todo && layout.checked,
                        dim: block.block_type == BlockType::Todo && layout.checked,
                        selection: input
                            .selection
                            .as_ref()
                            .map(|range| (range.start, range.end)),
                        marked: input.marked.as_ref().map(|range| (range.start, range.end)),
                    };
                    // `[[wiki links]]` are literal text; decoration hides their brackets while the
                    // caret is elsewhere. Code never decorates (`matrix[[1]]` is code).
                    let plain_text = input.inline.text();
                    let spans: Vec<WikiLinkSpan> = if block.block_type == BlockType::Code {
                        Vec::new()
                    } else {
                        decorate::wiki_spans(&plain_text)
                    };
                    // Settings › Editor › "Check spelling": every editable block inherits the
                    // preference in the original (the browser underlines its contenteditable), which
                    // is why every block that reaches this arm — Text, headings, quote, list/todo/
                    // toggle and callout bodies — is checked here. Code, tables, images and dividers
                    // have their own layout arms above and never get here.
                    let spell: Option<Rc<Vec<Range<usize>>>> = options
                        .check_spelling
                        .then(|| spellcheck::misspelled_ranges(&plain_text));
                    let spell = spell.map(|ranges| spell_ranges_outside_wiki(ranges, &spans));
                    let spell_slice: &[Range<usize>] =
                        spell.as_deref().map(Vec::as_slice).unwrap_or(&[]);
                    // The caret must be strictly INSIDE the link to expand it: a caret merely
                    // touching either edge leaves the chip collapsed, so a plain click on it (which
                    // lands on the nearer edge, exactly like the original's atomic
                    // `contenteditable=false` span) can show the link tip under an unchanged chip.
                    // A selection that overlaps the link still expands it — that is text editing.
                    let expanded: Vec<bool> = spans
                        .iter()
                        .map(|span| {
                            let caret_inside = input.caret.is_some_and(|cursor| {
                                cursor.offset > span.range.start && cursor.offset < span.range.end
                            });
                            let selection_overlaps =
                                input.selection.as_ref().is_some_and(|range| {
                                    range.start < span.range.end && range.end > span.range.start
                                });
                            caret_inside || selection_overlaps
                        })
                        .collect();
                    layout.wiki = spans
                        .iter()
                        .map(|span| WikiLinkView {
                            range: span.range.clone(),
                            target: span.target.clone(),
                            broken: is_broken(&span.target),
                        })
                        .collect();
                    let decorated = decorate::decorate(&input.inline, &spans, &expanded, |span| {
                        is_broken(&span.target)
                    });
                    // Bare `http(s)://` URLs paint as links although the file keeps them as text (see
                    // `url.rs`). The scan runs on the block's source text; `<code>`/`<a>` runs and
                    // the wiki spans are opaque, exactly like the original's `decorateUrls` walking
                    // around `<code>`, `<a>` and `.wiki-link` spans in the block's HTML.
                    let wiki_ranges: Vec<Range<usize>> =
                        spans.iter().map(|span| span.range.clone()).collect();
                    let urls = url::doc_urls(&input.inline, &wiki_ranges);
                    let url_slice: &[Range<usize>] = &urls;
                    let (text, runs) = if decorated.is_decorated() {
                        decorated_runs(&decorated, options, &run_style, spell_slice, url_slice)
                    } else {
                        inline_runs(&input.inline, options, &run_style, spell_slice, url_slice)
                    };
                    let mut key = make_key(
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
                    if decorated.is_decorated() {
                        key = key.with_mapping(decorated.source_len, decorated.signature);
                    }
                    // The same text can gain/lose squiggles when the dictionary changes; the
                    // signature keeps the shaped entry in step with the decoration.
                    key = key.with_spell(spell_signature(spell_slice));
                    let mapping = decorated.is_decorated().then(|| ShapeMapping {
                        source_len: decorated.source_len,
                        source_to_display: Rc::new(
                            decorated.source_to_display.clone().unwrap_or_default(),
                        ),
                        display_to_source: Rc::new(
                            decorated.display_to_source.clone().unwrap_or_default(),
                        ),
                    });
                    let shaped = shape_cached(
                        cache,
                        window,
                        key,
                        text,
                        runs,
                        px(style.font_size),
                        px(style.line_height),
                        Some(wrapped_width),
                        mapping,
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
            _ => content_height.max(px(style.line_height)) + px(style.text_top + style.text_bottom),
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

/// The box an image block reserves: the recorded `=WxH` width when the note carries one, the
/// attachment's intrinsic width otherwise, scaled down to the text column (never enlarged past the
/// intrinsic size). Height follows the intrinsic aspect ratio; with no decoded size / metadata yet,
/// the original placeholder's 360×180 is the fallback.
pub fn image_box(
    image: &gn_core::block_model::ImageData,
    natural: Option<ImageSize>,
    text_width: Pixels,
) -> (Pixels, Pixels) {
    let (intrinsic_width, intrinsic_height) = match natural {
        Some(size) => (size.width as f32, size.height as f32),
        None => (
            image
                .width
                .filter(|width| *width > 0.0)
                .map_or(360.0, |width| width as f32),
            image
                .height
                .filter(|height| *height > 0.0)
                .map_or(180.0, |height| height as f32),
        ),
    };
    let desired_width = image
        .width
        .filter(|width| *width > 0.0)
        .map_or(intrinsic_width, |width| width as f32)
        .max(48.0);
    let aspect = if intrinsic_width > 0.0 {
        (intrinsic_width / intrinsic_height.max(1.0)).max(0.05)
    } else {
        2.0
    };
    let desired_height = if image.width.is_none() && image.height.is_some_and(|height| height > 0.0)
    {
        image
            .height
            .map_or(desired_width / aspect, |height| height as f32)
    } else {
        desired_width / aspect
    };
    let available = f32::from(text_width).max(48.0);
    let scale = (available / desired_width).min(1.0);
    (
        px((desired_width * scale).max(48.0)),
        px((desired_height * scale).max(36.0)),
    )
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
    super::callout::icon(kind)
}

/// The text a heading's anchor control shows: `{#intro}` becomes `#intro` (AnchorEditor.tsx's
/// `anchorIds` strips the braces; see [`super::anchor::display_label`]).
fn heading_anchor_label(anchor: &str) -> String {
    super::anchor::display_label(Some(anchor))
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

/// The misspelled byte ranges of one table cell, gated by Settings › Editor › "Check spelling".
///
/// Shares [`spellcheck::misspelled_ranges`] (and its memo cache) with the prose blocks, so a note
/// with tables costs one dictionary question per distinct cell text, not one per frame.
fn table_cell_spell(inline: &InlineDoc, options: &BlockEditorOptions) -> Rc<Vec<Range<usize>>> {
    if !options.check_spelling {
        return Rc::new(Vec::new());
    }
    spellcheck::misspelled_ranges(&inline.text())
}

/// The styled runs of one table cell.
///
/// A cell has no selection/mark state of its own (its caret is painted from
/// [`DocLayout::table_caret_rect`] and its IME composition from the focused-cell overlay), but the
/// inline marks and the wavy spell-check underlines come from the same builder prose blocks use.
fn table_cell_runs(
    inline: &InlineDoc,
    options: &BlockEditorOptions,
    body_color: Hsla,
    weight: FontWeight,
    spell: &[Range<usize>],
) -> (SharedString, Vec<TextRun>) {
    inline_runs(
        inline,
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
        spell,
        &[],
    )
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

    let mut shape_cell = |html: &str,
                          wrap: Option<Pixels>,
                          flags: u32,
                          weight: FontWeight|
     -> Option<Rc<ShapedBlock>> {
        let inline = InlineDoc::parse(html);
        if inline.is_empty() {
            return None;
        }
        // Table cells are `contenteditable` in the original too, so they inherited the pane's
        // `spellCheck` and the browser underlined their misspellings. The cell shaping path is
        // separate from the prose arms, but it feeds the same run builder, so the same wavy
        // `--danger` decoration applies here (gated by the same preference and memoised in the same
        // checker cache). Table cells are NOT URL-decorated: the original runs `decorateUrls` on a
        // block's own html, and a table cell's html is stored outside it.
        let spell = table_cell_spell(&inline, options);
        let (text, runs) = table_cell_runs(&inline, options, body_color, weight, &spell);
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
        // A cell whose text gains/loses a squiggle must re-shape: same fingerprint rule as blocks.
        let key = key.with_spell(spell_signature(&spell));
        Some(shape_cached(
            cache,
            window,
            key,
            text,
            runs,
            font_size,
            line_height,
            wrap,
            None,
        ))
    };

    // Natural column widths: an unwrapped measure of every cell + the cell padding, at least 80px.
    let mut natural = vec![px(styles::CELL_MIN_WIDTH); columns];
    for (row_index, row) in rows_data.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            let header = (header_row && row_index == 0) || (header_column && column == 0);
            let weight = if header {
                FontWeight(500.0)
            } else {
                FontWeight::NORMAL
            };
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
            let wrap = Some(px((f32::from(
                columns_widths
                    .get(column)
                    .copied()
                    .unwrap_or(px(styles::CELL_MIN_WIDTH)),
            ) - styles::CELL_PAD_X * 2.0)
                .max(24.0)));
            let header = (header_row && row_index == 0) || (header_column && column == 0);
            let weight = if header {
                FontWeight(500.0)
            } else {
                FontWeight::NORMAL
            };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::images::ImageSize;

    fn options() -> BlockEditorOptions {
        BlockEditorOptions::default()
    }

    fn plain_style(selection: Option<(usize, usize)>) -> RunStyle {
        RunStyle {
            base_color: options().text_1,
            weight: FontWeight::NORMAL,
            mono: false,
            italic: false,
            strike: false,
            dim: false,
            selection,
            marked: None,
        }
    }

    fn decorated(text: &str, expanded: &[bool], broken: &[bool]) -> Decorated {
        let doc = InlineDoc::parse(text);
        let spans = decorate::wiki_spans(&doc.text());
        let decorated = decorate::decorate(&doc, &spans, expanded, |span| {
            let index = spans
                .iter()
                .position(|candidate| candidate == span)
                .unwrap_or(0);
            broken.get(index).copied().unwrap_or(false)
        });
        decorated
    }

    #[test]
    fn decorated_runs_cover_exactly_the_display_text() {
        let decorated = decorated("a [[Note]] b", &[false], &[false]);
        let (text, runs) = decorated_runs(&decorated, &options(), &plain_style(None), &[], &[]);
        assert_eq!(text.as_ref(), "a Note b");
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
    }

    #[test]
    fn chip_runs_use_link_ink_and_a_wash() {
        let decorated = decorated("a [[Note]] b", &[false], &[false]);
        let options = options();
        let (text, runs) = decorated_runs(&decorated, &options, &plain_style(None), &[], &[]);
        let chip_start = text.find("Note").expect("chip text");
        let mut cursor = 0usize;
        let mut chip_run = None;
        for run in &runs {
            if chip_start >= cursor && chip_start < cursor + run.len {
                chip_run = Some(run.clone());
            }
            cursor += run.len;
        }
        let chip_run = chip_run.expect("a run covers the chip");
        assert_eq!(chip_run.color, options.link);
        assert_eq!(chip_run.background_color, Some(options.chip_wash()));
        assert!(chip_run.underline.is_none());
    }

    #[test]
    fn broken_chips_are_muted_and_underlined() {
        let decorated = decorated("[[Missing]]", &[false], &[true]);
        let options = options();
        let (_, runs) = decorated_runs(&decorated, &options, &plain_style(None), &[], &[]);
        let chip = runs.first().expect("one run");
        assert_eq!(chip.color, options.text_3);
        assert!(chip.underline.is_some());
        assert!(chip.background_color.is_none());
    }

    #[test]
    fn the_selection_paints_over_a_chip() {
        let decorated = decorated("a [[Note]] b", &[false], &[false]);
        // Source 2..9 covers `[[Note`; the decorated equivalent is 2..7.
        let options = options();
        let (_, runs) = decorated_runs(&decorated, &options, &plain_style(Some((2, 10))), &[], &[]);
        let selected: Vec<&TextRun> = runs
            .iter()
            .filter(|run| run.background_color == Some(options.accent_selection))
            .collect();
        assert!(!selected.is_empty(), "the chip text is selected");
    }

    /// The byte ranges of the wavy (spell-check) underline runs, with their flags.
    fn wavy_runs(runs: &[TextRun]) -> Vec<(usize, usize, Hsla)> {
        let mut offset = 0usize;
        let mut found = Vec::new();
        for run in runs {
            let start = offset;
            offset += run.len;
            if let Some(underline) = run.underline.as_ref()
                && underline.wavy
            {
                found.push((start, offset, underline.color.unwrap_or_default()));
            }
        }
        found
    }

    #[test]
    fn misspelled_ranges_paint_as_wavy_danger_underlines() {
        let doc = InlineDoc::parse("teh quikc brownn foxx");
        let options = options();
        let (text, runs) = inline_runs(&doc, &options, &plain_style(None), &[0..3, 4..9], &[]);
        assert_eq!(text.as_ref(), "teh quikc brownn foxx");
        // The misspelled bytes (0..3 = "teh", 4..9 = "quikc") carry exactly the squiggle; the
        // clean remainder of the block is not underlined.
        let wavy = wavy_runs(&runs);
        let spans: Vec<(usize, usize)> = wavy.iter().map(|(a, b, _)| (*a, *b)).collect();
        assert_eq!(spans, vec![(0, 3), (4, 9)]);
        for (.., color) in &wavy {
            assert_eq!(*color, options.danger);
        }
        // Run lengths still cover the whole text (no bytes dropped by the spell cuts).
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
    }

    #[test]
    fn spell_underline_never_stacks_over_an_existing_one() {
        // `<u>` keeps its solid underline; the plain word next to it gets the wavy squiggle.
        let doc = InlineDoc::parse("<u>teh</u> quikc");
        let options = options();
        let (_, runs) = inline_runs(&doc, &options, &plain_style(None), &[0..3, 4..9], &[]);
        let mut offset = 0usize;
        let mut first = None;
        let mut second = None;
        for run in &runs {
            if offset == 0 {
                first = run.underline.clone();
            }
            if offset == 4 {
                second = run.underline.clone();
            }
            offset += run.len;
        }
        let first = first.expect("run for the <u> word");
        assert!(!first.wavy, "the mark's own underline wins");
        let second = second.expect("run for the plain word");
        assert!(second.wavy, "plain prose gets the spell squiggle");
    }

    #[test]
    fn spell_underline_never_stacks_over_a_link() {
        // Ordinary links paint their own solid underline (`.content a` in editor.css); a URL is
        // flagged by no dictionary, but the link's display text must keep its decoration even when
        // the link text itself is misspelled.
        let doc = InlineDoc::parse("<a href=\"https://example.com\">teh</a> quikc");
        let options = options();
        let (_, runs) = inline_runs(&doc, &options, &plain_style(None), &[0..3, 4..9], &[]);
        let mut offset = 0usize;
        let mut link = None;
        let mut prose = None;
        for run in &runs {
            if offset == 0 {
                link = run.underline.clone();
            }
            if offset == 4 {
                prose = run.underline.clone();
            }
            offset += run.len;
        }
        let link = link.expect("run for the link text");
        assert!(!link.wavy, "the link keeps its solid underline");
        let prose = prose.expect("run for the plain word");
        assert!(prose.wavy, "plain prose gets the squiggle");
    }

    #[test]
    fn spell_ranges_inside_wiki_links_are_dropped() {
        // "see [[Note]] ther": `Note` (6..10) lives in the atomic chip, `ther` (13..17) is prose.
        let spans = decorate::wiki_spans("see [[Note]] ther");
        assert_eq!(spans.len(), 1);
        let ranges = Rc::new(vec![6..10, 13..17]);
        let filtered = spell_ranges_outside_wiki(ranges, &spans);
        assert_eq!(filtered.as_slice(), &[13..17]);
        // Nothing to filter: the same allocation is handed back.
        let ranges = Rc::new(vec![13..17]);
        let filtered = spell_ranges_outside_wiki(ranges.clone(), &spans);
        assert!(Rc::ptr_eq(&ranges, &filtered));
        // No wiki links at all: untouched.
        let ranges = Rc::new(vec![0..3]);
        assert!(Rc::ptr_eq(
            &ranges,
            &spell_ranges_outside_wiki(ranges.clone(), &[])
        ));
    }

    #[test]
    fn spell_ranges_follow_the_wiki_decoration_mapping() {
        // "a [[Note]] teh": the chip hides four bytes, so source 11..14 ("teh") is display 7..10.
        let decorated = decorated("a [[Note]] teh", &[false], &[false]);
        let options = options();
        let (text, runs) = decorated_runs(&decorated, &options, &plain_style(None), &[11..14], &[]);
        assert_eq!(text.as_ref(), "a Note teh");
        let wavy = wavy_runs(&runs);
        assert_eq!(
            wavy.iter().map(|(a, b, _)| (*a, *b)).collect::<Vec<_>>(),
            vec![(7, 10)],
            "the squiggle moved with the collapsed chip"
        );
    }

    #[test]
    fn spell_signature_is_zero_only_for_clean_blocks() {
        assert_eq!(spell_signature(&[]), 0);
        // A real decoration can never hash to the reserved 0.
        assert_ne!(spell_signature(&[0..3]), 0);
        assert_eq!(spell_signature(&[0..3]), spell_signature(&[0..3]));
        assert_ne!(spell_signature(&[0..3]), spell_signature(&[4..9]));
    }

    #[test]
    fn image_boxes_follow_the_intrinsic_ratio_and_recorded_width() {
        let natural = ImageSize::new(480, 300);
        let image = gn_core::block_model::ImageData {
            src: "Attachments/x.png".into(),
            alt: None,
            width: None,
            height: None,
        };
        let (width, height) = image_box(&image, natural, px(700.0));
        assert_eq!((f32::from(width), f32::from(height)), (480.0, 300.0));
        // A narrow column scales both sides.
        let (width, height) = image_box(&image, natural, px(240.0));
        assert_eq!((f32::from(width), f32::from(height)), (240.0, 150.0));
        // A recorded `=WxH` width wins, the height follows the aspect ratio.
        let recorded = gn_core::block_model::ImageData {
            width: Some(320.0),
            ..image.clone()
        };
        let (width, height) = image_box(&recorded, natural, px(700.0));
        assert_eq!((f32::from(width), f32::from(height)), (320.0, 200.0));
        // Before the decode lands the placeholder size is the fallback.
        let (width, height) = image_box(&image, None, px(700.0));
        assert_eq!((f32::from(width), f32::from(height)), (360.0, 180.0));
    }

    #[test]
    fn code_block_runs_cover_the_text_in_the_mono_face() {
        let options = options();
        let text = "fn main() { let x: u32 = 7; }";
        let runs = code_block_runs(Some("rust"), text, &options, options.text_1);
        let total: usize = runs.iter().map(|run| run.len).sum();
        assert_eq!(total, text.len(), "runs must cover every byte");
        assert!(
            runs.iter()
                .all(|run| run.font.family == options.mono_family),
            "token runs stay on the code face"
        );
        // The original's editor highlights only its colour groups: a keyword keeps the block ink,
        // a number gets the string colour.
        let mut cursor = 0usize;
        let mut keyword = None;
        let mut number = None;
        for run in &runs {
            let slice = &text[cursor..cursor + run.len];
            if slice == "fn" {
                keyword = Some(run.clone());
            }
            if slice == "7" {
                number = Some(run.clone());
            }
            cursor += run.len;
        }
        assert_eq!(keyword.expect("fn run").color, options.text_1);
        assert_ne!(number.expect("number run").color, options.text_1);
    }

    #[test]
    fn code_block_shape_key_depends_on_the_language() {
        assert_ne!(
            code_block_flags(Some("json")),
            code_block_flags(Some("javascript")),
            "identical text in two languages must not share a shaped entry"
        );
        assert_eq!(code_block_flags(None), 10);
        assert_eq!(code_block_flags(Some("")), 10);
    }

    // -------------------------------------------------------------------------------------
    // Pass 7: bare URLs and table-cell spell checking
    // -------------------------------------------------------------------------------------

    /// The runs covering `[from, to)` of the shaped text, with their byte ranges.
    fn runs_in(runs: &[TextRun], from: usize, to: usize) -> Vec<(usize, usize, TextRun)> {
        let mut offset = 0usize;
        let mut found = Vec::new();
        for run in runs {
            let start = offset;
            offset += run.len;
            if start < to && offset > from {
                found.push((start, offset, run.clone()));
            }
        }
        found
    }

    #[test]
    fn bare_urls_paint_in_link_ink_with_a_link_underline() {
        let doc = InlineDoc::parse("see https://example.com/a. now");
        let options = options();
        let text = doc.text();
        let start = text.find("https://").expect("url start");
        let end = start + "https://example.com/a".len();
        let urls = url::doc_urls(&doc, &[]);
        assert_eq!(urls, vec![start..end], "trailing `.` stays outside the URL");

        let (shaped, runs) = inline_runs(&doc, &options, &plain_style(None), &[], &urls);
        assert_eq!(shaped.as_ref(), text);
        let url_runs = runs_in(&runs, start, end);
        assert!(!url_runs.is_empty());
        for (.., run) in &url_runs {
            assert_eq!(run.color, options.link, "a bare URL uses the link ink");
            let underline = run.underline.as_ref().expect("a URL is underlined");
            assert!(!underline.wavy, "the URL gets a link's solid underline");
            assert_eq!(underline.color, Some(options.link));
        }
        // The surrounding prose keeps the block ink and no underline.
        for (.., run) in runs_in(&runs, 0, start) {
            assert_eq!(run.color, options.text_1);
            assert!(run.underline.is_none());
        }
        assert_eq!(
            runs.iter().map(|run| run.len).sum::<usize>(),
            text.len(),
            "the URL cuts drop no bytes"
        );
    }

    #[test]
    fn a_bare_url_keeps_its_link_underline_over_the_spell_squiggle() {
        // A dictionary does not normally flag a URL, but the painting rule is the same as for a real
        // link: the URL's own solid underline wins over the wavy squiggle.
        let doc = InlineDoc::parse("https://example.com");
        let options = options();
        let (_, runs) = inline_runs(&doc, &options, &plain_style(None), &[0..5], &[0..19]);
        let run = runs.first().expect("one run");
        assert_eq!(run.color, options.link);
        let underline = run.underline.as_ref().expect("underline");
        assert!(!underline.wavy);
        assert_eq!(underline.color, Some(options.link));
    }

    #[test]
    fn bare_url_decoration_follows_the_wiki_decoration_mapping() {
        // Collapsing the chip hides four bytes, so the URL's display range moves left by four even
        // though the scan ran on the source text.
        let html = "a [[Note]] then https://example.com/x";
        let doc = InlineDoc::parse(html);
        let spans = decorate::wiki_spans(&doc.text());
        let decorated = decorate::decorate(&doc, &spans, &[false], |_| false);
        let wiki_ranges: Vec<Range<usize>> = spans.iter().map(|span| span.range.clone()).collect();
        let urls = url::doc_urls(&doc, &wiki_ranges);
        assert_eq!(urls.len(), 1);
        let options = options();
        let (text, runs) = decorated_runs(&decorated, &options, &plain_style(None), &[], &urls);
        assert_eq!(text.as_ref(), "a Note then https://example.com/x");
        let display_start = text.find("https://").expect("url in display text");
        for (.., run) in runs_in(&runs, display_start, text.len()) {
            assert_eq!(run.color, options.link);
            assert!(run.underline.is_some());
        }
    }

    #[test]
    fn table_cell_runs_split_misspellings_into_wavy_runs() {
        let doc = InlineDoc::parse("teh quikc brownn foxx");
        let options = options();
        let spell = [0..3, 4..9];
        let (text, runs) =
            table_cell_runs(&doc, &options, options.text_1, FontWeight::NORMAL, &spell);
        assert_eq!(text.as_ref(), "teh quikc brownn foxx");
        assert_eq!(
            wavy_runs(&runs)
                .iter()
                .map(|(start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (4, 9)],
            "the squiggle covers the misspelled word, not the cell run"
        );
        assert!(
            wavy_runs(&runs)
                .iter()
                .all(|(.., color)| *color == options.danger)
        );
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
    }

    #[test]
    fn table_cell_runs_keep_their_own_underlines_over_the_squiggle() {
        // `<u>` in a cell keeps its solid underline; a link in a cell keeps its solid link underline.
        let doc = InlineDoc::parse("<u>teh</u> <a href=\"https://x.y\">quikc</a>");
        let options = options();
        let spell = [0..3, 4..9];
        let (_, runs) = table_cell_runs(&doc, &options, options.text_1, FontWeight::NORMAL, &spell);
        let mut offset = 0usize;
        let mut underlines = Vec::new();
        for run in &runs {
            underlines.push((offset, run.underline.clone()));
            offset += run.len;
        }
        let first = underlines[0]
            .1
            .clone()
            .expect("the <u> word has an underline");
        assert!(!first.wavy, "the mark's own underline wins");
        let link = underlines
            .iter()
            .find(|(start, _)| *start == 4)
            .and_then(|(_, underline)| underline.clone())
            .expect("the link word has an underline");
        assert!(!link.wavy, "the link keeps its solid underline");
    }

    #[test]
    fn table_cells_do_not_decorate_bare_urls() {
        // The original runs `decorateUrls` on a block's own html; a table cell's html lives outside
        // it, so a URL in a cell stays plain cell ink (its own `<a>` links are still styled).
        let doc = InlineDoc::parse("see https://example.com now");
        let options = options();
        let (_, runs) = table_cell_runs(&doc, &options, options.text_1, FontWeight::NORMAL, &[]);
        assert!(
            runs.iter().all(|run| run.color != options.link),
            "a cell URL is not painted in the link ink"
        );
    }

    #[test]
    fn table_cell_spell_is_gated_by_the_check_spelling_preference() {
        let doc = InlineDoc::parse("teh quikc");
        let mut options = options();
        options.check_spelling = false;
        assert!(
            table_cell_spell(&doc, &options).is_empty(),
            "spelling off: the cell never asks the checker"
        );
        options.check_spelling = true;
        let ranges = table_cell_spell(&doc, &options);
        // The system checker is macOS's NSSpellChecker; the plain `teh quikc` pair is what the
        // pass-6 spellchecker tests already rely on.
        #[cfg(target_os = "macos")]
        assert!(!ranges.is_empty(), "NSSpellChecker should flag a cell typo");
        #[cfg(not(target_os = "macos"))]
        assert!(ranges.is_empty());
        // The cell's key must distinguish a clean cell from an underlined one, like the block keys.
        let clean = Rc::new(Vec::new());
        assert_eq!(spell_signature(&clean), 0);
        #[cfg(target_os = "macos")]
        assert_ne!(spell_signature(&ranges), 0);
    }
}
