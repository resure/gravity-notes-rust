//! Block-type metrics, translated from the original `blockEditor/editor.css`.
//!
//! The editor paints its own document (one custom element over the whole note), so every number the
//! browser would have derived from CSS has to be restated here: the block's own font size / leading,
//! the text column it leaves for markers and quote rules, its vertical margins, and the collapse
//! rule between neighbouring margins. Keep these in step with `editor.css` — they are the pixel facts
//! of the surface, and the reason a Rust block looks like the React one.
//!
//! Horizontal model, from the file:
//!
//! * `.page` is the whole column (`--gn-text-width` incl. its `--editor-gutter` padding, which the
//!   options carry as `text_width` / `gutter`), so the text column is the column minus the gutters.
//! * `.block` is inset by `depth * 26px` (`Block.tsx`'s `marginLeft: depth * 26`).
//! * `.content` adds 2px of horizontal padding (`padding: var(--gn-pad-y) 2px`, `--gn-pad-y: 0`).
//! * List/todo/toggle blocks put a 24px marker column in front of `.content`; a quote is indented by
//!   its 3px rule + 14px padding and padded 14px on the right; a callout by its 12px padding + a
//!   20px icon + 8px gap.
//!
//! Vertical spacing is the preview's rhythm restated as margins (`.block` has no padding), so
//! adjacent margins COLLAPSE: the gap between two blocks is `max` of the lower block's top margin and
//! the upper block's bottom margin, except where one of them is negative (nested lists are pulled
//! flush with `margin-top: -<list gap>`), in which case CSS's positive+negative sum rule applies.

use gpui::FontWeight;

use gn_core::block_model::{Block, BlockType};

/// `--gn-list-depth-indent`: `.block { margin-left: depth * 26 }`.
pub const DEPTH_INDENT: f32 = 26.0;
/// `.list-marker`, `.todo-col`, `.toggle-col`: `width: 24px`.
pub const MARKER_COL: f32 = 24.0;
/// `.content { padding: var(--gn-pad-y) 2px }`.
pub const CONTENT_PAD_X: f32 = 2.0;
/// `.block { margin-bottom: 6px }` (the default; lists/headings/code override it).
pub const DEFAULT_MARGIN_BOTTOM: f32 = 6.0;
/// `.page { padding: 4px … }` — the space above the first block.
pub const PAGE_PAD_TOP: f32 = 4.0;
/// `.page { padding-bottom: 30vh }`: the clickable air under a short note. Not literally 30vh in
/// gpui (no viewport units); a fixed tail is enough for the "click below the last line" gesture.
pub const PAGE_PAD_BOTTOM: f32 = 160.0;
/// `.divider-wrap { padding: 6px 0 }` + the 1px rule.
pub const DIVIDER_HEIGHT: f32 = 13.0;
/// `.handle-btn` / `.drag-btn`: the drag handle is 14x20, the plus button beside it 14x20.
pub const HANDLE_WIDTH: f32 = 14.0;
pub const HANDLE_HEIGHT: f32 = 20.0;
/// `.handle-slot_left { padding-right: 5px }` — the handle's right edge is 5px left of the block.
pub const HANDLE_RIGHT_PAD: f32 = 5.0;
/// `gap: 1px` between the plus button and the drag handle.
pub const HANDLE_GAP: f32 = 1.0;
/// The hover slot reaches `--editor-gutter + 24px` into the margin (and 8px below the block).
pub const HANDLE_SLOT_EXTRA: f32 = 24.0;
pub const HANDLE_SLOT_BOTTOM: f32 = 8.0;
/// `.drag-btn::before` draws a 6-dot grip 11x15 (two columns, three rows, 2.6px dots).
pub const HANDLE_GRIP_WIDTH: f32 = 11.0;
pub const HANDLE_GRIP_HEIGHT: f32 = 15.0;
pub const HANDLE_DOT: f32 = 2.6;
/// The block-selection wash's corner radius (`.block.selected .block-body { border-radius: 4px }`).
pub const SELECTION_RADIUS: f32 = 4.0;
/// The drag insertion bar (`.drop-before::before`: height 4, radius 1, 3px from the edge).
pub const DROP_INDICATOR_HEIGHT: f32 = 4.0;
pub const DROP_INDICATOR_OFFSET: f32 = 3.0;

/// The per-type vertical offset of the gutter handle (`editor.css`'s `--gn-handle-top`): these four
/// are offset by their container rather than by a line box.
pub fn handle_top_offset(block_type: BlockType) -> f32 {
    match block_type {
        BlockType::Callout => 16.0,
        BlockType::Table => 8.0,
        BlockType::Code => 32.0,
        BlockType::Divider => -5.0,
        _ => 0.0,
    }
}
/// `.callout-wrap { padding: 16px 16px 16px 12px }`.
pub const CALLOUT_PAD_Y: f32 = 16.0;
pub const CALLOUT_PAD_LEFT: f32 = 12.0;
pub const CALLOUT_ICON_SIZE: f32 = 20.0;
pub const CALLOUT_ICON_LINE: f32 = 24.0;
pub const CALLOUT_ICON_GAP: f32 = 8.0;
/// `.code-wrap .content { padding: 16px }`.
pub const CODE_PAD: f32 = 16.0;
/// `.table-cell-content { padding: 10px 20px }`.
pub const CELL_PAD_X: f32 = 20.0;
pub const CELL_PAD_Y: f32 = 10.0;
/// `.simple-table td { min-width: 80px }`.
pub const CELL_MIN_WIDTH: f32 = 80.0;
/// `.table-block-shell { padding: 0 0 20px 0 }`.
pub const TABLE_SHELL_PAD_BOTTOM: f32 = 20.0;
/// `.image-wrap { margin: 4px 0 }`.
pub const IMAGE_MARGIN_Y: f32 = 4.0;
/// `.image-resize { top: 20%; right: -3px; width: 10px; height: 60%; border-radius: 4px }`.
pub const IMAGE_RESIZE_WIDTH: f32 = 10.0;
pub const IMAGE_RESIZE_TOP: f32 = 0.2;
pub const IMAGE_RESIZE_HEIGHT: f32 = 0.6;
/// `right: -3px` — how far the grip pokes out past the frame's right edge.
pub const IMAGE_RESIZE_OFFSET: f32 = 3.0;
/// `.image-resize { border-radius: 4px }`.
pub const IMAGE_RESIZE_RADIUS: f32 = 4.0;
/// `.image-resize { background: rgba(var(--n-ink), 0.35) }`.
pub const IMAGE_RESIZE_ALPHA: f32 = 0.35;

/// The optional block prefix column a block type draws before its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    None,
    /// `–` in the 24px column.
    Bullet,
    /// `N.` in the 24px column.
    Number,
    /// A 16×16 checkbox.
    Todo,
    /// The disclosure triangle.
    Toggle,
}

/// Everything the layout and paint code needs to know about one block's typography and box.
#[derive(Clone, Copy, Debug)]
pub struct BlockStyle {
    /// Absolute font size in px (headings are their own scale, not `em` off the body).
    pub font_size: f32,
    /// Absolute line height in px (a multiplier already applied).
    pub line_height: f32,
    pub weight: FontWeight,
    /// Left inset of the text from the block's own box (depth inset excluded).
    pub text_left: f32,
    /// Right inset of the text.
    pub text_right: f32,
    /// Space inside the block box above the first line (code/callout padding).
    pub text_top: f32,
    /// Space inside the block box below the last line.
    pub text_bottom: f32,
    /// This block's own bottom margin.
    pub margin_bottom: f32,
    pub marker: MarkerKind,
}

/// Whether the type sits on the "list rhythm" (extra leading + a gap between items).
pub fn is_list_type(block_type: BlockType) -> bool {
    matches!(
        block_type,
        BlockType::Bulleted | BlockType::Numbered | BlockType::Todo
    )
}

fn is_quote(block_type: BlockType) -> bool {
    block_type == BlockType::Quote
}

/// Heading font size / line height, straight from `--fs-h*` / `--lh-h*` (`editor.css` H3–H6 are
/// literals there; H1/H2 come from Sol's type tokens).
fn heading_metrics(level: u8) -> (f32, f32) {
    match level {
        1 => (27.0, 33.0),
        2 => (20.0, 27.0),
        3 => (17.0, 24.0),
        4 => (15.0, 24.0),
        5 => (14.0, 20.0),
        _ => (13.0, 18.0),
    }
}

/// Base top margin for a type, before sibling-specific overrides (`--gn-mt` in the CSS).
fn base_margin_top(block_type: BlockType) -> f32 {
    match block_type {
        BlockType::Heading1 => 24.0,
        BlockType::Heading2 => 19.0,
        BlockType::Heading3 => 15.0,
        BlockType::Heading4 => 12.0,
        BlockType::Heading5 | BlockType::Heading6 => 9.0,
        BlockType::Code | BlockType::Callout | BlockType::Table => 12.0,
        BlockType::Quote => 12.0,
        _ => 0.0,
    }
}

/// Base bottom margin for a type (`margin-bottom` rules in the CSS, list gap included).
fn base_margin_bottom(block_type: BlockType, list_gap: f32) -> f32 {
    match block_type {
        BlockType::Heading1
        | BlockType::Heading2
        | BlockType::Heading3
        | BlockType::Heading4
        | BlockType::Heading5
        | BlockType::Heading6 => 4.0,
        BlockType::Code | BlockType::Callout | BlockType::Table => 15.0,
        BlockType::Bulleted | BlockType::Numbered => list_gap,
        BlockType::Todo => 6.0,
        _ => DEFAULT_MARGIN_BOTTOM,
    }
}

/// CSS's margin-collapse rule for two adjoining margins: the max of the positives plus the min of
/// the negatives (a lone negative margin simply pulls, and two of them take the more negative).
pub fn collapse_margins(a: f32, b: f32) -> f32 {
    let mut positive = 0.0f32;
    let mut negative = 0.0f32;
    for value in [a, b] {
        if value > 0.0 {
            positive = positive.max(value);
        } else {
            negative = negative.min(value);
        }
    }
    positive + negative
}

/// The vertical gap between two adjacent blocks: their collapsed margins, with the original's
/// sibling-specific overrides applied first (they are later rules in `editor.css`, so they win).
pub fn gap_between(
    previous: &Block,
    next: &Block,
    editor_font_size: f32,
    font_line_height: f32,
    list_line_height: f32,
    list_gap: f32,
) -> f32 {
    let _ = (editor_font_size, font_line_height, list_line_height);
    let prev_type = previous.block_type;
    let next_type = next.block_type;
    let mut margin_top = base_margin_top(next_type);
    let margin_bottom = base_margin_bottom(prev_type, list_gap);
    let prev_depth = previous.depth_or_zero();
    let next_depth = next.depth_or_zero();

    // `.block[data-type='quote'] + .block[data-type='quote'] { --gn-mt: 0 }`.
    if is_quote(prev_type) && is_quote(next_type) {
        margin_top = 0.0;
    }

    // A numbered list followed by a bulleted one (or the reverse) at the same depth is two lists in
    // Markdown, with the end-of-list margin between them.
    let cross_list = prev_depth == next_depth
        && ((prev_type == BlockType::Numbered
            && matches!(next_type, BlockType::Bulleted | BlockType::Todo))
            || (matches!(prev_type, BlockType::Bulleted | BlockType::Todo)
                && next_type == BlockType::Numbered));
    if cross_list {
        margin_top = 15.0;
    }

    // `.block:is(list…) + .block:not(list…), .block[quote] + .block:not(quote) { margin-top: max(15px, var(--gn-mt)) }`.
    let prev_tight = is_list_type(prev_type) || is_quote(prev_type);
    let next_tight = is_list_type(next_type) || is_quote(next_type);
    if prev_tight && !next_tight {
        margin_top = 15.0f32.max(margin_top);
    }

    // A nested list starts flush under its parent item (higher specificity than every rule above,
    // so it is applied last).
    if is_list_type(prev_type) && is_list_type(next_type) && next_depth == prev_depth + 1 {
        margin_top = -list_gap;
    }

    collapse_margins(margin_top, margin_bottom)
}

/// Resolve a block's typography and box insets.
pub fn style_for(block: &Block, options: &super::BlockEditorOptions) -> BlockStyle {
    let body_size = options.font_size;
    let body_line = (body_size * options.line_height).max(1.0);
    let list_line = (body_size * options.list_line_height).max(1.0);
    let mono_family_is_serif = false; // code blocks stay mono in every editor font
    let _ = mono_family_is_serif;

    let mut style = BlockStyle {
        font_size: body_size,
        line_height: body_line,
        weight: FontWeight::NORMAL,
        text_left: CONTENT_PAD_X,
        text_right: CONTENT_PAD_X,
        text_top: 0.0,
        text_bottom: 0.0,
        margin_bottom: base_margin_bottom(block.block_type, options.list_gap),
        marker: MarkerKind::None,
    };

    if let Some(level) = block.block_type.heading_level() {
        let (size, line) = heading_metrics(level);
        style.font_size = size;
        style.line_height = line;
        // Headings are 600; a serif reads as a heading at its regular weight.
        style.weight = if options.heading_serif_weight && level <= 2 {
            FontWeight::NORMAL
        } else {
            FontWeight::from(600.0)
        };
    }

    match block.block_type {
        BlockType::Bulleted => {
            style.margin_bottom = options.list_gap;
            style.line_height = list_line;
            style.marker = MarkerKind::Bullet;
            style.text_left = MARKER_COL + CONTENT_PAD_X;
        }
        BlockType::Numbered => {
            style.margin_bottom = options.list_gap;
            style.line_height = list_line;
            style.marker = MarkerKind::Number;
            style.text_left = MARKER_COL + CONTENT_PAD_X;
        }
        BlockType::Todo => {
            style.margin_bottom = DEFAULT_MARGIN_BOTTOM;
            style.line_height = list_line;
            style.marker = MarkerKind::Todo;
            style.text_left = MARKER_COL + CONTENT_PAD_X;
        }
        BlockType::Toggle => {
            style.line_height = list_line;
            style.marker = MarkerKind::Toggle;
            style.text_left = MARKER_COL + CONTENT_PAD_X;
        }
        BlockType::Quote => {
            // `.quote-wrap { border-left: 3px solid; padding-left: 14px; padding-right: 14px }`.
            style.text_left = 3.0 + 14.0 + CONTENT_PAD_X;
            style.text_right = 14.0 + CONTENT_PAD_X;
        }
        BlockType::Callout => {
            // `.callout-wrap { padding: 16px 16px 16px 12px }`, icon 20px + 8px gap, then `.content`
            // (whose own vertical padding is zeroed inside the callout) and its 2px sides.
            style.text_left =
                CALLOUT_PAD_LEFT + CALLOUT_ICON_SIZE + CALLOUT_ICON_GAP + CONTENT_PAD_X;
            style.text_right = 16.0 + CONTENT_PAD_X;
            style.text_top = CALLOUT_PAD_Y;
            style.text_bottom = CALLOUT_PAD_Y;
        }
        BlockType::Code => {
            // `.code-wrap { margin-left: 2px }`; `.code-wrap .content { font-size: .875em;
            // line-height: 1.2; padding: 16px }`.
            style.font_size = body_size * 0.875;
            style.line_height = (style.font_size * 1.2).max(1.0);
            style.text_left = 2.0 + CODE_PAD;
            style.text_right = CODE_PAD;
            style.text_top = CODE_PAD;
            style.text_bottom = CODE_PAD;
        }
        BlockType::Table => {
            // `.table-block-shell { margin-left: 2px; padding-bottom: 20px }` — the grid itself is
            // laid out separately; only the inset lives in the generic style.
            style.text_left = 2.0;
            style.text_right = 0.0;
        }
        _ => {}
    }

    style
}

/// The font weight for the 600-ish bold marks (`editor.css` uses `font-weight: 600`).
pub const BOLD_WEIGHT: FontWeight = FontWeight(600.0);
