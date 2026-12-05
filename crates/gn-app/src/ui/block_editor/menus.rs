//! Pure interaction logic for pass 2 of the block editor.
//!
//! Everything here is plain data and arithmetic — no gpui, no window: the slash menu's item table
//! and the original's fuzzy filter, the block menu's turn-into / colour tables, block-selection
//! ranges, the drag-and-drop target math and the floating-menu placement rules. The view layer
//! (`overlay.rs`, `mod.rs`, `render.rs`) only turns these answers into pixels, and the tests at the
//! foot of this file are what pin the behaviour down.
//!
//! Source of truth: `blockEditor/blockConfig.tsx` (`MENU_ITEMS`, `IMAGE_ITEM`,
//! `filterMenuItems`, `blockLabel`), `blockColors.tsx` (`COLOR_OPTIONS`, the 10/9 split),
//! `blockDropTarget.ts` (`findBlockDropTarget`), `Editor.tsx`'s slash trigger/query sync rules,
//! `autoScroll.ts` (the ramped edge scroller) and `useAnchoredOverlay.ts` / `SlashMenu.tsx` (the
//! viewport clamp + flip placement).

use std::collections::HashSet;

use gn_core::block_model::{Block, BlockColor, BlockType, DropEdge};

// ---------------------------------------------------------------------------------------------
// Block-menu items (blockConfig.tsx)
// ---------------------------------------------------------------------------------------------

/// One row of the slash menu / the block menu's "Turn into" page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockMenuItem {
    pub block_type: BlockType,
    pub label: &'static str,
    /// The Markdown shortcut shown right-aligned in the menu.
    pub hint: Option<&'static str>,
    /// Extra search terms — the original's `keywords`.
    pub keywords: &'static [&'static str],
    /// `icons.tsx` component name, resolved through `crate::ui::glyph::glyph`.
    pub icon: &'static str,
}

impl BlockMenuItem {
    /// The lower-case search targets for this row (label + keywords), exactly the original's.
    fn search_values(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once(self.label.to_lowercase())
            .chain(self.keywords.iter().map(|keyword| keyword.to_lowercase()))
    }
}

/// The rows shared by the slash menu and the block menu's Turn into page, in `MENU_ITEMS` order.
pub const MENU_ITEMS: [BlockMenuItem; 16] = [
    BlockMenuItem {
        block_type: BlockType::Text,
        label: "Text",
        hint: None,
        keywords: &["text", "plain", "paragraph", "p"],
        icon: "TextIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading1,
        label: "Heading 1",
        hint: Some("#"),
        keywords: &["heading", "h1", "1", "title"],
        icon: "H1Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading2,
        label: "Heading 2",
        hint: Some("##"),
        keywords: &["heading", "h2", "2", "subheading"],
        icon: "H2Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading3,
        label: "Heading 3",
        hint: Some("###"),
        keywords: &["heading", "h3", "3", "subheading"],
        icon: "H3Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading4,
        label: "Heading 4",
        hint: Some("####"),
        keywords: &["heading", "h4", "4", "subheading"],
        icon: "H4Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading5,
        label: "Heading 5",
        hint: Some("#####"),
        keywords: &["heading", "h5", "5", "subheading"],
        icon: "H5Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Heading6,
        label: "Heading 6",
        hint: Some("######"),
        keywords: &["heading", "h6", "6", "subheading"],
        icon: "H6Icon",
    },
    BlockMenuItem {
        block_type: BlockType::Todo,
        label: "To-do list",
        hint: Some("[]"),
        keywords: &["todo", "to-do", "task", "checkbox", "check"],
        icon: "TodoIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Bulleted,
        label: "Bulleted list",
        hint: Some("-"),
        keywords: &["bullet", "bulleted", "list", "unordered", "ul"],
        icon: "BulletedIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Numbered,
        label: "Numbered list",
        hint: Some("1."),
        keywords: &["numbered", "number", "list", "ordered", "ol"],
        icon: "NumberedIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Toggle,
        label: "Toggle list",
        hint: Some(">"),
        keywords: &["toggle", "disclosure", "collapse", "details"],
        icon: "ToggleIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Table,
        label: "Table",
        hint: None,
        keywords: &["table", "grid", "rows", "columns", "cells"],
        icon: "TableIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Quote,
        label: "Quote",
        hint: Some("\""),
        keywords: &["quote", "blockquote", "citation"],
        icon: "QuoteIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Divider,
        label: "Divider",
        hint: Some("---"),
        keywords: &["divider", "separator", "hr", "rule", "line"],
        icon: "DividerIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Callout,
        label: "Callout",
        hint: None,
        keywords: &["callout", "banner", "notice", "info"],
        icon: "CalloutIcon",
    },
    BlockMenuItem {
        block_type: BlockType::Code,
        label: "Code",
        hint: Some("```"),
        keywords: &["code", "codeblock", "snippet", "pre"],
        icon: "CodeIcon",
    },
];
/// Slash-menu only: an image is inserted from a file rather than turned into, so it has no place in
/// Turn into or the toolbar — exactly the original's split.
pub const IMAGE_ITEM: BlockMenuItem = BlockMenuItem {
    block_type: BlockType::Image,
    label: "Image",
    hint: None,
    keywords: &["image", "picture", "photo", "img", "upload"],
    icon: "ImageIcon",
};

/// The full slash-menu list, optionally including the image row (`filterMenuItems(query, withImage)`).
pub fn menu_items(with_image: bool) -> Vec<BlockMenuItem> {
    let mut items = MENU_ITEMS.to_vec();
    if with_image {
        items.push(IMAGE_ITEM);
    }
    items
}

/// The original's ranking: exact match 0, prefix 1, substring 2, subsequence 3, else no match.
fn match_score(value: &str, query: &str) -> u8 {
    let value = value.to_lowercase();
    if value == query {
        return 0;
    }
    if value.starts_with(query) {
        return 1;
    }
    if value.contains(query) {
        return 2;
    }
    let mut chars = value.chars();
    for wanted in query.chars() {
        loop {
            let Some(candidate) = chars.next() else {
                return u8::MAX;
            };
            if candidate == wanted {
                break;
            }
        }
    }
    3
}

/// Filter the slash-menu rows by a query, best match first and stable by table order within a score
/// — the original's `filterMenuItems`.
pub fn filter_menu_items(query: &str, with_image: bool) -> Vec<BlockMenuItem> {
    let items = menu_items(with_image);
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return items;
    }
    let mut ranked: Vec<(u8, usize, BlockMenuItem)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let score = item
                .search_values()
                .map(|value| match_score(&value, &query))
                .min()
                .unwrap_or(u8::MAX);
            (score != u8::MAX).then_some((score, index, item))
        })
        .collect();
    ranked.sort_by_key(|(score, index, _)| (*score, *index));
    ranked.into_iter().map(|(_, _, item)| item).collect()
}

/// The label for a block kind (`blockLabel`), used by the block menu's current-type row and the
/// selection toolbar's turn-into button.
pub fn block_label(block_type: BlockType) -> &'static str {
    menu_items(true)
        .into_iter()
        .find(|item| item.block_type == block_type)
        .map(|item| item.label)
        .unwrap_or("Text")
}

/// The menu row for a block kind, if the block menu lists it.
pub fn menu_item(block_type: BlockType) -> Option<BlockMenuItem> {
    menu_items(true)
        .into_iter()
        .find(|item| item.block_type == block_type)
}

// ---------------------------------------------------------------------------------------------
// Slash trigger / query sync (Editor.tsx)
// ---------------------------------------------------------------------------------------------

/// Whether a `/` typed with `text_before` before the caret should open the slash menu: at the start
/// of the block or after whitespace, and never inside a code block (the caller checks the type).
pub fn slash_should_open(text_before: &str) -> bool {
    text_before.is_empty() || text_before.ends_with(char::is_whitespace)
}

/// The menu's filter text after an edit, or `None` when the trigger is gone and the menu must close.
///
/// `anchor` is the byte offset of the `/` (or of the caret for a menu opened from the plus button,
/// where `slash_len` is 0) and `caret` the current caret; the text between them is the query.
pub fn slash_query(text: &str, anchor: usize, caret: usize, slash_len: usize) -> Option<String> {
    if anchor > caret || caret > text.len() || !text.is_char_boundary(anchor) {
        return None;
    }
    if slash_len == 1 && text.as_bytes().get(anchor) != Some(&b'/') {
        return None;
    }
    let start = anchor + slash_len;
    if start > caret || !text.is_char_boundary(start) {
        return None;
    }
    Some(text[start..caret].to_string())
}

/// The original closes a query that ends in a space when nothing matches any more: the reader has
/// moved on to ordinary prose.
pub fn slash_closes_after_space(query: &str, with_image: bool) -> bool {
    query.ends_with(' ') && filter_menu_items(query, with_image).is_empty()
}

/// The slash-menu section heading.
pub const SLASH_SECTION: &str = "Basic blocks";

// ---------------------------------------------------------------------------------------------
// Colours (blockColors.tsx)
// ---------------------------------------------------------------------------------------------

/// One swatch: the block-model token plus the label the original's `ColorPalette` shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorOption {
    pub color: BlockColor,
    pub label: &'static str,
}

/// `COLOR_OPTIONS`, in order: Default then the nine text inks, then the nine backgrounds.
pub const COLOR_OPTIONS: [ColorOption; 19] = [
    ColorOption {
        color: BlockColor::Default,
        label: "Default",
    },
    ColorOption {
        color: BlockColor::Gray,
        label: "Gray text",
    },
    ColorOption {
        color: BlockColor::Brown,
        label: "Brown text",
    },
    ColorOption {
        color: BlockColor::Orange,
        label: "Orange text",
    },
    ColorOption {
        color: BlockColor::Yellow,
        label: "Yellow text",
    },
    ColorOption {
        color: BlockColor::Green,
        label: "Green text",
    },
    ColorOption {
        color: BlockColor::Blue,
        label: "Blue text",
    },
    ColorOption {
        color: BlockColor::Purple,
        label: "Purple text",
    },
    ColorOption {
        color: BlockColor::Pink,
        label: "Pink text",
    },
    ColorOption {
        color: BlockColor::Red,
        label: "Red text",
    },
    ColorOption {
        color: BlockColor::GrayBackground,
        label: "Gray background",
    },
    ColorOption {
        color: BlockColor::BrownBackground,
        label: "Brown background",
    },
    ColorOption {
        color: BlockColor::OrangeBackground,
        label: "Orange background",
    },
    ColorOption {
        color: BlockColor::YellowBackground,
        label: "Yellow background",
    },
    ColorOption {
        color: BlockColor::GreenBackground,
        label: "Green background",
    },
    ColorOption {
        color: BlockColor::BlueBackground,
        label: "Blue background",
    },
    ColorOption {
        color: BlockColor::PurpleBackground,
        label: "Purple background",
    },
    ColorOption {
        color: BlockColor::PinkBackground,
        label: "Pink background",
    },
    ColorOption {
        color: BlockColor::RedBackground,
        label: "Red background",
    },
];

/// Where the background half of the palette starts (`BACKGROUND_COLORS_AT`).
pub const BACKGROUND_COLORS_AT: usize = 10;

/// A colour rides on a block's own text, so the four text-less kinds cannot keep one — the
/// original's `canCarryColor`.
pub fn can_carry_color(block_type: BlockType) -> bool {
    !matches!(
        block_type,
        BlockType::Code | BlockType::Table | BlockType::Divider | BlockType::Image
    )
}

/// The `color` a block should store for a picked swatch: `Default` clears it.
pub fn applied_color(color: BlockColor) -> Option<BlockColor> {
    (color != BlockColor::Default).then_some(color)
}

/// The index into `theme.note_colors` / `theme.note_color_bgs` for a block colour token.
pub fn note_color_index(color: BlockColor) -> Option<usize> {
    let key = color.as_str().trim_end_matches("_background");
    crate::theme::NoteColor::ALL
        .iter()
        .position(|candidate| candidate.key() == key)
}

/// The default colour row (`Default`); the block menu's current-colour row reads it.
pub fn color_option(color: Option<BlockColor>) -> ColorOption {
    let wanted = color.unwrap_or(BlockColor::Default);
    COLOR_OPTIONS
        .into_iter()
        .find(|option| option.color == wanted)
        .unwrap_or(COLOR_OPTIONS[0])
}

// ---------------------------------------------------------------------------------------------
// Block selection ranges
// ---------------------------------------------------------------------------------------------

/// The visible blocks: a collapsed toggle hides the contiguous, more deeply nested run under it.
pub fn visible_indices(blocks: &[Block]) -> Vec<usize> {
    let mut visible = Vec::with_capacity(blocks.len());
    let mut hidden_below: Option<i32> = None;
    for (index, block) in blocks.iter().enumerate() {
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

/// The block ids between two anchors (inclusive, either direction) — the original's
/// `blockRangeIds`; empty when either id is gone (a stale anchor after an edit).
pub fn range_ids(blocks: &[Block], anchor_id: &str, focus_id: &str) -> HashSet<String> {
    let (Some(anchor), Some(focus)) = (index_of(blocks, anchor_id), index_of(blocks, focus_id))
    else {
        return HashSet::new();
    };
    let (start, end) = if anchor <= focus {
        (anchor, focus)
    } else {
        (focus, anchor)
    };
    blocks[start..=end]
        .iter()
        .map(|block| block.id.clone())
        .collect()
}

/// Every block's id, in document order (⌘A over a block selection).
pub fn all_ids(blocks: &[Block]) -> HashSet<String> {
    blocks.iter().map(|block| block.id.clone()).collect()
}

fn index_of(blocks: &[Block], id: &str) -> Option<usize> {
    blocks.iter().position(|block| block.id == id)
}

/// The next visible block index in `direction` from `from`, or `None` at either end. Used to walk a
/// block selection with the arrow keys (hidden blocks are not navigable).
pub fn next_visible_index(blocks: &[Block], from: usize, direction: i32) -> Option<usize> {
    let visible = visible_indices(blocks);
    let position = visible.iter().position(|index| *index == from)?;
    if direction < 0 {
        position
            .checked_sub(1)
            .and_then(|previous| visible.get(previous).copied())
    } else {
        visible.get(position + 1).copied()
    }
}

/// The selected blocks that carry their own subtree: the roots every block-selection operation acts
/// on (`selectionRoots`). Order is document order.
pub fn selection_roots(blocks: &[Block], ids: &HashSet<String>) -> Vec<String> {
    gn_core::block_model::selection_roots(blocks, ids)
}

// ---------------------------------------------------------------------------------------------
// Drag-and-drop target maths (blockDropTarget.ts)
// ---------------------------------------------------------------------------------------------

/// A rectangle in the document's own coordinate space (no gpui types, so the maths is testable).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

/// One visible block's drop-testing rectangle, tagged with its real document index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockRect {
    pub index: usize,
    pub left: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Which side of which block a drop would land on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub index: usize,
    pub edge: DropEdge,
}

/// `findBlockDropTarget`: the insertion point nearest a pointer, with a bias towards landing after
/// the block above when the pointer is in the gap between two blocks (the original's distance
/// comparison — it is what makes dropping into a gap feel like it attaches to the line above).
pub fn find_drop_target(rects: &[BlockRect], bounds: RectF, x: f32, y: f32) -> Option<DropTarget> {
    if !bounds.contains(x, y) || rects.is_empty() {
        return None;
    }
    let mut low = 0usize;
    let mut high = rects.len() - 1;
    while low < high {
        let middle = (low + high) / 2;
        if rects[middle].bottom < y {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let block = rects[low];
    if low > 0 && y < block.top {
        let previous = rects[low - 1];
        if y - previous.bottom < block.top - y {
            return Some(DropTarget {
                index: previous.index,
                edge: DropEdge::After,
            });
        }
    }
    let edge = if y < block.top + (block.bottom - block.top) / 2.0 {
        DropEdge::Before
    } else {
        DropEdge::After
    };
    Some(DropTarget {
        index: block.index,
        edge,
    })
}

// ---------------------------------------------------------------------------------------------
// Drag auto-scroll (autoScroll.ts)
// ---------------------------------------------------------------------------------------------

/// How close to the viewport edge the pointer has to be to start scrolling.
pub const AUTO_SCROLL_EDGE: f32 = 64.0;
/// The most a single step moves, right at the edge.
pub const AUTO_SCROLL_MAX_STEP: f32 = 18.0;

/// One ramped auto-scroll step for a pointer at `pointer_y`, in viewport coordinates. Negative
/// scrolls up (towards earlier content), positive down; 0 inside the dead zone.
pub fn autoscroll_step(pointer_y: f32, viewport_top: f32, viewport_bottom: f32) -> f32 {
    let above = viewport_top + AUTO_SCROLL_EDGE - pointer_y;
    let below = pointer_y - (viewport_bottom - AUTO_SCROLL_EDGE);
    if above > 0.0 {
        let ramp = (above.min(AUTO_SCROLL_EDGE) / AUTO_SCROLL_EDGE).clamp(0.0, 1.0);
        -(ramp * AUTO_SCROLL_MAX_STEP).ceil()
    } else if below > 0.0 {
        let ramp = (below.min(AUTO_SCROLL_EDGE) / AUTO_SCROLL_EDGE).clamp(0.0, 1.0);
        (ramp * AUTO_SCROLL_MAX_STEP).ceil()
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------------------------
// Floating-menu placement (SlashMenu.tsx / useAnchoredOverlay.ts)
// ---------------------------------------------------------------------------------------------

/// The line of text a caret menu hangs from, in document coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuAnchor {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The visible document rectangle (scrolled area) a menu must stay inside, in document coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// The distance the slash menu keeps below the caret line and from the viewport edge.
pub const CARET_MENU_GAP: f32 = 5.0;
/// The window margin every overlay keeps (`Math.max(12, …)`).
pub const MENU_VIEWPORT_MARGIN: f32 = 12.0;
/// The floating card's width (`.slash-menu { width: 244px }`, rounded to the app's 240px cards).
pub const MENU_WIDTH: f32 = 240.0;
/// `.overlay-menu { max-height: 320px }`.
pub const MENU_MAX_HEIGHT: f32 = 320.0;

/// Place a menu under its caret line, flipping it above when it would run off the bottom and
/// sliding it left when it would run off the right (`SlashMenu.tsx`'s `useLayoutEffect`).
pub fn place_caret_menu(anchor: MenuAnchor, menu: (f32, f32), viewport: Viewport) -> (f32, f32) {
    let (width, height) = menu;
    let mut top = anchor.bottom + CARET_MENU_GAP;
    if top + height > viewport.bottom - MENU_VIEWPORT_MARGIN {
        top = (anchor.top - height - CARET_MENU_GAP).max(viewport.top + MENU_VIEWPORT_MARGIN);
    }
    let left = anchor
        .x
        .max(viewport.left + MENU_VIEWPORT_MARGIN)
        .min(viewport.right - width - MENU_VIEWPORT_MARGIN);
    (left.max(viewport.left + MENU_VIEWPORT_MARGIN), top)
}

/// Place a menu under a control (a block's handle, a toolbar button), flipping it above the control
/// when it would run off the bottom (`useAnchoredOverlay`, which keeps `flipGap` above the anchor).
pub fn place_anchored_menu(
    anchor: MenuAnchor,
    menu: (f32, f32),
    viewport: Viewport,
    flip_gap: f32,
) -> (f32, f32) {
    let (width, height) = menu;
    let mut top = anchor.bottom;
    if top + height > viewport.bottom - MENU_VIEWPORT_MARGIN {
        top = (anchor.top - height - flip_gap).max(viewport.top + MENU_VIEWPORT_MARGIN);
    }
    let left = anchor
        .x
        .max(viewport.left + MENU_VIEWPORT_MARGIN)
        .min(viewport.right - width - MENU_VIEWPORT_MARGIN);
    (left.max(viewport.left + MENU_VIEWPORT_MARGIN), top)
}

/// The menu card's height for a list of rows, one group label and a separator count (the card's 4px
/// padding, 28px rows, 24px group labels and 9px inset separators).
pub fn menu_height(rows: usize, sections: usize, separators: usize) -> f32 {
    (2.0 * MENU_PADDING
        + rows as f32 * MENU_ROW_HEIGHT
        + sections as f32 * MENU_SECTION_HEIGHT
        + separators as f32 * MENU_SEPARATOR_HEIGHT)
        .min(MENU_MAX_HEIGHT)
}

pub const MENU_PADDING: f32 = 4.0;
pub const MENU_ROW_HEIGHT: f32 = 28.0;
pub const MENU_SECTION_HEIGHT: f32 = 24.0;
pub const MENU_SEPARATOR_HEIGHT: f32 = 9.0;
/// The colour grid's cell metrics (`.color-swatch { width 38; height 32 }`, 5 columns, 4px gap).
pub const SWATCH_WIDTH: f32 = 38.0;
pub const SWATCH_HEIGHT: f32 = 32.0;
pub const SWATCH_GAP: f32 = 4.0;
pub const SWATCH_PAD_X: f32 = 10.0;
pub const SWATCH_PAD_TOP: f32 = 3.0;
pub const SWATCH_PAD_BOTTOM: f32 = 8.0;
pub const SWATCH_COLUMNS: usize = 5;
/// The selection toolbar (`.sel-toolbar`): 34px tall with a 5px horizontal padding.
pub const TOOLBAR_HEIGHT: f32 = 34.0;
pub const TOOLBAR_PAD_X: f32 = 5.0;
/// The gap a selection toolbar keeps over the selected block (`.sel-toolbar`'s
/// `translateY(calc(-100% - 8px))`).
pub const TOOLBAR_GAP: f32 = 8.0;

/// The height of a colour palette section's swatch grid for `count` options.
pub fn color_grid_height(count: usize) -> f32 {
    let rows = count.div_ceil(SWATCH_COLUMNS).max(1);
    SWATCH_PAD_TOP
        + SWATCH_PAD_BOTTOM
        + rows as f32 * SWATCH_HEIGHT
        + (rows.saturating_sub(1)) as f32 * SWATCH_GAP
}

/// The block-menu page the menu is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockMenuPage {
    Main,
    Turn,
    Color,
}

/// What activating a block-menu row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockMenuAction {
    /// "Add block below": a fresh empty line after the block, slash menu open.
    AddBelow,
    /// Reorder the target among its siblings (the task's menu exposes the original's Cmd-arrows).
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
    /// Swap the page to the turn-into list.
    OpenTurnInto,
    /// Swap the page to the colour palette.
    OpenColor,
    /// Go back to the main page (the left-chevron rows).
    Back,
    /// Convert the targets to this block kind.
    TurnInto(BlockType),
    /// Open the `{#id}` editor for a heading (`BlockMenu.tsx`'s `anchor` row).
    EditAnchor,
}

/// One row of a block-menu page: an item or a separator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockMenuRow {
    Separator,
    Item {
        label: String,
        hint: Option<String>,
        /// `icons.tsx` component name, or none for a blank icon column.
        icon: Option<&'static str>,
        action: BlockMenuAction,
        checked: bool,
    },
}

fn item_row(
    label: &str,
    hint: Option<&str>,
    icon: Option<&'static str>,
    action: BlockMenuAction,
    checked: bool,
) -> BlockMenuRow {
    BlockMenuRow::Item {
        label: label.to_string(),
        hint: hint.map(str::to_string),
        icon,
        action,
        checked,
    }
}

/// The rows of one block-menu page (`BlockMenu.tsx`), with the current type/colour substituted into
/// the two drill-down rows exactly as the original does. A heading gets the trailing anchor row.
pub fn block_menu_rows(
    page: BlockMenuPage,
    current_type: BlockType,
    current_color: Option<BlockColor>,
    // A heading's anchor suffix: `None` for a block that cannot carry one, `Some("")` for an
    // unanchored heading, `Some(" {#id}")` for an anchored one.
    heading_anchor: Option<&str>,
) -> Vec<BlockMenuRow> {
    match page {
        BlockMenuPage::Main => {
            let mut rows = vec![
                item_row(
                    "Add block below",
                    None,
                    Some("PlusIcon"),
                    BlockMenuAction::AddBelow,
                    false,
                ),
                BlockMenuRow::Separator,
                item_row(
                    "Move up",
                    Some("\u{2318}\u{2191}"),
                    None,
                    BlockMenuAction::MoveUp,
                    false,
                ),
                item_row(
                    "Move down",
                    Some("\u{2318}\u{2193}"),
                    None,
                    BlockMenuAction::MoveDown,
                    false,
                ),
                BlockMenuRow::Separator,
                item_row(
                    "Duplicate",
                    Some("\u{2318}D"),
                    Some("DuplicateIcon"),
                    BlockMenuAction::Duplicate,
                    false,
                ),
                item_row(
                    "Delete",
                    Some("Del"),
                    Some("TrashIcon"),
                    BlockMenuAction::Delete,
                    false,
                ),
                BlockMenuRow::Separator,
                item_row(
                    block_label(current_type),
                    None,
                    menu_item(current_type).map(|item| item.icon),
                    BlockMenuAction::OpenTurnInto,
                    false,
                ),
                item_row(
                    color_option(current_color).label,
                    None,
                    None,
                    BlockMenuAction::OpenColor,
                    false,
                ),
            ];
            // `BlockMenu.tsx`'s `anchor` row, added last: "Add anchor" until the heading has one,
            // then "Edit anchor".
            if let Some(anchor) = heading_anchor {
                rows.push(item_row(
                    if anchor.is_empty() {
                        "Add anchor"
                    } else {
                        "Edit anchor"
                    },
                    None,
                    None,
                    BlockMenuAction::EditAnchor,
                    false,
                ));
            }
            rows
        }
        BlockMenuPage::Turn => {
            let mut rows = vec![
                item_row(
                    "Turn into",
                    None,
                    Some("ChevronLeftIcon"),
                    BlockMenuAction::Back,
                    false,
                ),
                BlockMenuRow::Separator,
            ];
            rows.extend(MENU_ITEMS.iter().map(|item| {
                item_row(
                    item.label,
                    item.hint,
                    Some(item.icon),
                    BlockMenuAction::TurnInto(item.block_type),
                    item.block_type == current_type,
                )
            }));
            rows
        }
        // The colour page is a grid rather than rows; the back row is the only item row.
        BlockMenuPage::Color => vec![
            item_row(
                "Color",
                None,
                Some("ChevronLeftIcon"),
                BlockMenuAction::Back,
                false,
            ),
            BlockMenuRow::Separator,
        ],
    }
}

/// The highlighted row on a menu page after arrow navigation: separators are skipped and the ring
/// wraps. The result is an index into `rows`.
pub fn next_block_menu_row(rows: &[BlockMenuRow], current: usize, direction: i32) -> usize {
    let items: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, BlockMenuRow::Item { .. }))
        .map(|(index, _)| index)
        .collect();
    if items.is_empty() {
        return 0;
    }
    let position = items
        .iter()
        .position(|index| *index == current)
        .unwrap_or(0);
    let next = if direction < 0 {
        (position + items.len() - 1) % items.len()
    } else {
        (position + 1) % items.len()
    };
    items[next]
}

/// The height a list of rows occupies inside the menu card.
pub fn rows_height(rows: &[BlockMenuRow]) -> f32 {
    let content: f32 = rows
        .iter()
        .map(|row| match row {
            BlockMenuRow::Item { .. } => MENU_ROW_HEIGHT,
            BlockMenuRow::Separator => MENU_SEPARATOR_HEIGHT,
        })
        .sum();
    (2.0 * MENU_PADDING + content).min(MENU_MAX_HEIGHT)
}

/// The total card height for each block-menu page (used by the flip placement before it is built).
pub fn block_menu_height(
    page: BlockMenuPage,
    current_type: BlockType,
    current_color: Option<BlockColor>,
    heading_anchor: Option<&str>,
) -> f32 {
    match page {
        BlockMenuPage::Main => rows_height(&block_menu_rows(
            page,
            current_type,
            current_color,
            heading_anchor,
        )),
        BlockMenuPage::Turn => {
            rows_height(&block_menu_rows(page, current_type, current_color, None))
        }
        BlockMenuPage::Color => color_menu_height(),
    }
}

/// The colour page's card height: the back row + two group labels + the two swatch grids.
pub fn color_menu_height() -> f32 {
    let grid = color_grid_height(BACKGROUND_COLORS_AT)
        + color_grid_height(COLOR_OPTIONS.len() - BACKGROUND_COLORS_AT);
    (2.0 * MENU_PADDING
        + MENU_ROW_HEIGHT
        + MENU_SEPARATOR_HEIGHT
        + 2.0 * MENU_SECTION_HEIGHT
        + grid)
        .min(MENU_MAX_HEIGHT)
}

/// The next swatch in the colour page's arrow-key ring (grid order).
pub fn next_color_option(current: usize, direction: i32) -> usize {
    if COLOR_OPTIONS.is_empty() {
        return 0;
    }
    let len = COLOR_OPTIONS.len();
    if direction < 0 {
        (current + len - 1) % len
    } else {
        (current + 1) % len
    }
}

/// The slash menu's card height for the filtered rows.
pub fn slash_menu_height(rows: usize) -> f32 {
    menu_height(rows, 1, 0).min(MENU_MAX_HEIGHT)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use gn_core::block_model::new_block;

    fn block(block_type: BlockType, html: &str) -> Block {
        let mut block = new_block(block_type, html);
        block.id = format!("b-{}-{html}", block_type.as_str());
        block
    }

    // ---- slash menu items ----

    #[test]
    fn slash_menu_lists_the_original_rows_in_order() {
        let items = filter_menu_items("", false);
        assert_eq!(items.len(), 16);
        assert_eq!(items[0].block_type, BlockType::Text);
        assert_eq!(items[1].label, "Heading 1");
        assert_eq!(items[6].block_type, BlockType::Heading6);
        assert_eq!(items[7].block_type, BlockType::Todo);
        assert_eq!(items[8].block_type, BlockType::Bulleted);
        assert_eq!(items[9].block_type, BlockType::Numbered);
        assert_eq!(items[10].block_type, BlockType::Toggle);
        assert_eq!(items[11].block_type, BlockType::Table);
        assert_eq!(items[12].block_type, BlockType::Quote);
        assert_eq!(items[13].block_type, BlockType::Divider);
        assert_eq!(items[14].block_type, BlockType::Callout);
        assert_eq!(items[15].block_type, BlockType::Code);
        // Only the slash menu offers the image row.
        let with_image = filter_menu_items("", true);
        assert_eq!(with_image.len(), 17);
        assert_eq!(with_image[16].block_type, BlockType::Image);
    }

    #[test]
    fn slash_menu_keyword_queries_find_the_expected_type() {
        for (query, expected) in [
            ("h1", BlockType::Heading1),
            ("heading 1", BlockType::Heading1),
            ("title", BlockType::Heading1),
            ("todo", BlockType::Todo),
            ("task", BlockType::Todo),
            ("bullet", BlockType::Bulleted),
            ("number", BlockType::Numbered),
            ("ol", BlockType::Numbered),
            ("quote", BlockType::Quote),
            ("code", BlockType::Code),
            ("divider", BlockType::Divider),
            ("hr", BlockType::Divider),
            ("table", BlockType::Table),
            ("callout", BlockType::Callout),
            ("toggle", BlockType::Toggle),
            ("text", BlockType::Text),
            ("paragraph", BlockType::Text),
        ] {
            let items = filter_menu_items(query, false);
            assert_eq!(
                items.first().map(|item| item.block_type),
                Some(expected),
                "query {query:?} should rank {expected:?} first, got {:?}",
                items.iter().map(|item| item.label).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn slash_image_only_matches_when_image_is_offered() {
        assert!(filter_menu_items("image", false).is_empty());
        let items = filter_menu_items("image", true);
        assert_eq!(
            items.first().map(|item| item.block_type),
            Some(BlockType::Image)
        );
    }

    #[test]
    fn slash_filter_is_stable_and_ranked() {
        // `list` matches four rows by keyword; ties keep the table order.
        let labels: Vec<&str> = filter_menu_items("list", false)
            .iter()
            .map(|item| item.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "Bulleted list",
                "Numbered list",
                "To-do list",
                "Toggle list"
            ]
        );
        // An exact label match outranks every keyword match.
        let items = filter_menu_items("quote", false);
        assert_eq!(items[0].block_type, BlockType::Quote);
        // Random letters match nothing.
        assert!(filter_menu_items("qqqq", true).is_empty());
    }

    #[test]
    fn slash_query_only_opens_at_a_line_start_or_after_space() {
        assert!(slash_should_open(""));
        assert!(slash_should_open("hello "));
        assert!(slash_should_open("hello\t"));
        assert!(!slash_should_open("hello"));
        assert!(!slash_should_open("hello."));
    }

    #[test]
    fn slash_query_tracks_the_typed_filter_and_closes_when_the_trigger_goes() {
        assert_eq!(slash_query("/to", 0, 3, 1).as_deref(), Some("to"));
        assert_eq!(slash_query("/", 0, 1, 1).as_deref(), Some(""));
        // The `/` itself was deleted.
        assert_eq!(slash_query("to", 0, 2, 1), None);
        // The caret moved before the trigger.
        assert_eq!(slash_query("/x", 0, 0, 1), None);
        // Plus-button menus have no `/` to look for.
        assert_eq!(slash_query("abc", 0, 3, 0).as_deref(), Some("abc"));
    }

    #[test]
    fn slash_menu_closes_on_a_non_matching_space() {
        assert!(slash_closes_after_space("zzz ", false));
        assert!(!slash_closes_after_space("zzz", false));
        // A space that still matches ("heading ") keeps the menu open.
        assert!(!slash_closes_after_space("heading ", false));
    }

    #[test]
    fn block_labels_match_the_menu() {
        assert_eq!(block_label(BlockType::Text), "Text");
        assert_eq!(block_label(BlockType::Heading3), "Heading 3");
        assert_eq!(block_label(BlockType::Image), "Image");
        assert_eq!(block_label(BlockType::Numbered), "Numbered list");
    }

    // ---- colours ----

    #[test]
    fn color_options_are_the_nineteen_original_swatches() {
        assert_eq!(COLOR_OPTIONS.len(), 19);
        assert_eq!(COLOR_OPTIONS[0].color, BlockColor::Default);
        assert_eq!(COLOR_OPTIONS[0].label, "Default");
        assert_eq!(
            COLOR_OPTIONS[BACKGROUND_COLORS_AT - 1].color,
            BlockColor::Red
        );
        assert_eq!(
            COLOR_OPTIONS[BACKGROUND_COLORS_AT].color,
            BlockColor::GrayBackground
        );
        assert_eq!(COLOR_OPTIONS[18].label, "Red background");
        assert!(COLOR_OPTIONS[BACKGROUND_COLORS_AT].color.is_background());
        assert!(
            !COLOR_OPTIONS[BACKGROUND_COLORS_AT - 1]
                .color
                .is_background()
        );
        // The palette is exactly the block model's colour list.
        assert_eq!(
            COLOR_OPTIONS.map(|option| option.color).to_vec(),
            BlockColor::ALL.to_vec()
        );
    }

    #[test]
    fn only_text_carrying_blocks_keep_a_colour() {
        assert!(!can_carry_color(BlockType::Code));
        assert!(!can_carry_color(BlockType::Table));
        assert!(!can_carry_color(BlockType::Divider));
        assert!(!can_carry_color(BlockType::Image));
        for block_type in [
            BlockType::Text,
            BlockType::Heading1,
            BlockType::Bulleted,
            BlockType::Numbered,
            BlockType::Todo,
            BlockType::Toggle,
            BlockType::Quote,
            BlockType::Callout,
        ] {
            assert!(can_carry_color(block_type), "{block_type:?}");
        }
    }

    #[test]
    fn default_clears_a_stored_colour() {
        assert_eq!(applied_color(BlockColor::Default), None);
        assert_eq!(
            applied_color(BlockColor::RedBackground),
            Some(BlockColor::RedBackground)
        );
        assert_eq!(color_option(None).color, BlockColor::Default);
        assert_eq!(color_option(Some(BlockColor::Blue)).label, "Blue text");
        assert_eq!(note_color_index(BlockColor::Red), Some(8));
        assert_eq!(note_color_index(BlockColor::RedBackground), Some(8));
        assert_eq!(note_color_index(BlockColor::Default), None);
    }

    // ---- block selection ----

    #[test]
    fn block_range_selection_covers_both_directions() {
        let mut a = block(BlockType::Text, "a");
        a.id = "a".into();
        let mut b = block(BlockType::Text, "b");
        b.id = "b".into();
        let mut c = block(BlockType::Text, "c");
        c.id = "c".into();
        let blocks = vec![a, b, c];
        let ids = range_ids(&blocks, "b", "c");
        assert_eq!(ids.len(), 2);
        assert!(ids.contains("b") && ids.contains("c"));
        // A stale anchor selects nothing rather than the whole document.
        assert!(range_ids(&blocks, "a", "gone").is_empty());
        assert_eq!(all_ids(&blocks).len(), 3);
    }

    #[test]
    fn block_selection_walks_visible_blocks_only() {
        let mut toggle = block(BlockType::Toggle, "toggle");
        toggle.collapsed = Some(true);
        let mut child = block(BlockType::Text, "child");
        child.depth = Some(1);
        let sibling = block(BlockType::Text, "sibling");
        let blocks = vec![toggle, child, sibling];
        assert_eq!(visible_indices(&blocks), vec![0, 2]);
        assert_eq!(next_visible_index(&blocks, 0, 1), Some(2));
        assert_eq!(next_visible_index(&blocks, 2, -1), Some(0));
        assert_eq!(next_visible_index(&blocks, 0, -1), None);
    }

    #[test]
    fn selection_roots_skip_children_of_a_selected_parent() {
        let mut parent = block(BlockType::Bulleted, "parent");
        parent.id = "parent".into();
        parent.depth = Some(0);
        let mut child = block(BlockType::Bulleted, "child");
        child.id = "child".into();
        child.depth = Some(1);
        let blocks = vec![parent, child];
        let ids = range_ids(&blocks, "parent", "child");
        assert_eq!(selection_roots(&blocks, &ids), vec!["parent".to_string()]);
    }

    // ---- drop target maths ----

    fn rects() -> Vec<BlockRect> {
        vec![
            BlockRect {
                index: 0,
                left: 100.0,
                top: 0.0,
                bottom: 50.0,
            },
            BlockRect {
                index: 1,
                left: 100.0,
                top: 50.0,
                bottom: 100.0,
            },
            BlockRect {
                index: 2,
                left: 126.0,
                top: 120.0,
                bottom: 170.0,
            },
        ]
    }

    fn bounds() -> RectF {
        RectF {
            left: 100.0,
            top: 0.0,
            right: 800.0,
            bottom: 600.0,
        }
    }

    #[test]
    fn drop_target_picks_before_or_after_by_midline() {
        let target = find_drop_target(&rects(), bounds(), 300.0, 10.0).unwrap();
        assert_eq!((target.index, target.edge), (0, DropEdge::Before));
        let target = find_drop_target(&rects(), bounds(), 300.0, 40.0).unwrap();
        assert_eq!((target.index, target.edge), (0, DropEdge::After));
        let target = find_drop_target(&rects(), bounds(), 300.0, 90.0).unwrap();
        assert_eq!((target.index, target.edge), (1, DropEdge::After));
    }

    #[test]
    fn drop_target_snaps_a_gap_to_the_closer_edge() {
        // In the 100..120 gap: closer to the block above → after it.
        let target = find_drop_target(&rects(), bounds(), 300.0, 104.0).unwrap();
        assert_eq!((target.index, target.edge), (1, DropEdge::After));
        // Closer to the block below → before it.
        let target = find_drop_target(&rects(), bounds(), 300.0, 116.0).unwrap();
        assert_eq!((target.index, target.edge), (2, DropEdge::Before));
    }

    #[test]
    fn drop_target_ignores_pointers_outside_the_document() {
        assert_eq!(find_drop_target(&rects(), bounds(), 50.0, 40.0), None);
        assert_eq!(find_drop_target(&rects(), bounds(), 300.0, -1.0), None);
        assert_eq!(find_drop_target(&rects(), bounds(), 300.0, 601.0), None);
        assert_eq!(find_drop_target(&[], bounds(), 300.0, 40.0), None);
    }

    // ---- auto scroll ----

    #[test]
    fn autoscroll_ramps_towards_the_edges_and_stops_inside() {
        assert_eq!(autoscroll_step(300.0, 0.0, 600.0), 0.0);
        // Right at the top edge the step is the full max, and it eases with distance.
        assert_eq!(autoscroll_step(0.0, 0.0, 600.0), -AUTO_SCROLL_MAX_STEP);
        assert_eq!(
            autoscroll_step(AUTO_SCROLL_EDGE / 2.0, 0.0, 600.0),
            -(AUTO_SCROLL_MAX_STEP / 2.0).ceil()
        );
        assert_eq!(autoscroll_step(600.0, 0.0, 600.0), AUTO_SCROLL_MAX_STEP);
        assert_eq!(autoscroll_step(600.0 - AUTO_SCROLL_EDGE, 0.0, 600.0), 0.0);
    }

    // ---- menu placement ----

    fn viewport() -> Viewport {
        Viewport {
            left: 0.0,
            top: 0.0,
            right: 1000.0,
            bottom: 700.0,
        }
    }

    #[test]
    fn caret_menu_hangs_below_the_caret_line() {
        let anchor = MenuAnchor {
            x: 200.0,
            top: 100.0,
            bottom: 120.0,
        };
        let (left, top) = place_caret_menu(anchor, (240.0, 200.0), viewport());
        assert_eq!((left, top), (200.0, 125.0));
    }

    #[test]
    fn caret_menu_flips_above_near_the_bottom() {
        let anchor = MenuAnchor {
            x: 200.0,
            top: 600.0,
            bottom: 620.0,
        };
        let (_, top) = place_caret_menu(anchor, (240.0, 200.0), viewport());
        // 620 + 5 + 200 overflows 700 - 12; the menu goes above the line.
        assert_eq!(top, 600.0 - 200.0 - 5.0);
    }

    #[test]
    fn caret_menu_slides_inside_the_horizontal_margins() {
        let far_right = MenuAnchor {
            x: 980.0,
            top: 10.0,
            bottom: 30.0,
        };
        let (left, _) = place_caret_menu(far_right, (240.0, 100.0), viewport());
        assert_eq!(left, 1000.0 - 240.0 - 12.0);
        let far_left = MenuAnchor {
            x: 0.0,
            top: 10.0,
            bottom: 30.0,
        };
        let (left, _) = place_caret_menu(far_left, (240.0, 100.0), viewport());
        assert_eq!(left, 12.0);
    }

    #[test]
    fn anchored_menu_flips_with_the_flip_gap() {
        let anchor = MenuAnchor {
            x: 40.0,
            top: 600.0,
            bottom: 620.0,
        };
        let (_, top) = place_anchored_menu(anchor, (240.0, 231.0), viewport(), 32.0);
        assert_eq!(top, 600.0 - 231.0 - 32.0);
    }

    #[test]
    fn menu_heights_cover_the_pages_and_are_capped() {
        assert_eq!(slash_menu_height(4), 2.0 * MENU_PADDING + 24.0 + 4.0 * 28.0);
        assert_eq!(slash_menu_height(0), 2.0 * MENU_PADDING + 24.0);
        // The full list is taller than the card's cap, so it scrolls.
        assert_eq!(slash_menu_height(16), MENU_MAX_HEIGHT);
        // Turn into is taller than the cap, so the card scrolls at 320.
        assert_eq!(
            block_menu_height(BlockMenuPage::Turn, BlockType::Text, None, None),
            MENU_MAX_HEIGHT
        );
        // The main page fits.
        assert!(
            block_menu_height(BlockMenuPage::Main, BlockType::Text, None, None) < MENU_MAX_HEIGHT
        );
        let grid = color_grid_height(10);
        assert_eq!(grid, 3.0 + 8.0 + 2.0 * 32.0 + 4.0);
    }

    #[test]
    fn block_menu_main_page_has_the_original_rows_and_actions() {
        let rows = block_menu_rows(
            BlockMenuPage::Main,
            BlockType::Heading2,
            Some(BlockColor::Blue),
            None,
        );
        let items: Vec<(&str, &BlockMenuAction)> = rows
            .iter()
            .filter_map(|row| match row {
                BlockMenuRow::Item { label, action, .. } => Some((label.as_str(), action)),
                BlockMenuRow::Separator => None,
            })
            .collect();
        assert_eq!(items.len(), 7);
        assert_eq!(items[0].0, "Add block below");
        assert_eq!(*items[0].1, BlockMenuAction::AddBelow);
        assert_eq!(items[1].0, "Move up");
        assert_eq!(*items[1].1, BlockMenuAction::MoveUp);
        assert_eq!(items[2].0, "Move down");
        assert_eq!(*items[2].1, BlockMenuAction::MoveDown);
        assert_eq!(items[3].0, "Duplicate");
        assert_eq!(items[4].0, "Delete");
        // The drill-down rows read the CURRENT type/colour, as the original does.
        assert_eq!(items[5].0, "Heading 2");
        assert_eq!(*items[5].1, BlockMenuAction::OpenTurnInto);
        assert_eq!(items[6].0, "Blue text");
        assert_eq!(*items[6].1, BlockMenuAction::OpenColor);
    }

    #[test]
    fn block_menu_turn_page_lists_every_type_with_the_current_one_checked() {
        let rows = block_menu_rows(BlockMenuPage::Turn, BlockType::Quote, None, None);
        let items: Vec<(String, BlockMenuAction, bool)> = rows
            .iter()
            .filter_map(|row| match row {
                BlockMenuRow::Item {
                    label,
                    action,
                    checked,
                    ..
                } => Some((label.clone(), *action, *checked)),
                BlockMenuRow::Separator => None,
            })
            .collect();
        assert_eq!(items.len(), 1 + 16);
        assert_eq!(items[0].1, BlockMenuAction::Back);
        assert_eq!(items[1].0, "Text");
        assert_eq!(items[1].1, BlockMenuAction::TurnInto(BlockType::Text));
        let checked: Vec<&BlockMenuAction> = items
            .iter()
            .filter(|(_, _, checked)| *checked)
            .map(|(_, action, _)| action)
            .collect();
        assert_eq!(checked, vec![&BlockMenuAction::TurnInto(BlockType::Quote)]);
    }

    #[test]
    fn block_menu_arrow_navigation_skips_separators() {
        let rows = block_menu_rows(BlockMenuPage::Main, BlockType::Text, None, None);
        let mut index = 0;
        for _ in 0..7 {
            index = next_block_menu_row(&rows, index, 1);
            assert!(matches!(rows[index], BlockMenuRow::Item { .. }));
        }
        assert_eq!(index, 0, "seven items wrap around");
        let back = next_block_menu_row(&rows, 0, -1);
        assert_eq!(back, rows.len() - 1);
        assert!(matches!(rows[back], BlockMenuRow::Item { .. }));
    }

    #[test]
    fn a_heading_gets_the_anchor_row_and_other_blocks_do_not() {
        // Unanchored heading: "Add anchor"; anchored: "Edit anchor"; both last on the main page.
        let rows = block_menu_rows(BlockMenuPage::Main, BlockType::Heading2, None, Some(""));
        let items: Vec<(&str, &BlockMenuAction)> = rows
            .iter()
            .filter_map(|row| match row {
                BlockMenuRow::Item { label, action, .. } => Some((label.as_str(), action)),
                BlockMenuRow::Separator => None,
            })
            .collect();
        assert_eq!(items.len(), 8);
        assert_eq!(items[7].0, "Add anchor");
        assert_eq!(*items[7].1, BlockMenuAction::EditAnchor);

        let rows = block_menu_rows(
            BlockMenuPage::Main,
            BlockType::Heading3,
            None,
            Some(" {#intro}"),
        );
        let anchor_row = rows
            .iter()
            .filter_map(|row| match row {
                BlockMenuRow::Item { label, action, .. } => Some((label.as_str(), action)),
                BlockMenuRow::Separator => None,
            })
            .last()
            .expect("last row");
        assert_eq!(anchor_row.0, "Edit anchor");
        assert_eq!(*anchor_row.1, BlockMenuAction::EditAnchor);

        // A paragraph gets no anchor row, and the row only exists on the main page.
        let rows = block_menu_rows(BlockMenuPage::Main, BlockType::Text, None, None);
        assert!(!rows.iter().any(|row| matches!(
            row,
            BlockMenuRow::Item {
                action: BlockMenuAction::EditAnchor,
                ..
            }
        )));
        let rows = block_menu_rows(BlockMenuPage::Turn, BlockType::Heading2, None, Some(""));
        assert!(!rows.iter().any(|row| matches!(
            row,
            BlockMenuRow::Item {
                action: BlockMenuAction::EditAnchor,
                ..
            }
        )));
    }

    #[test]
    fn color_page_wraps_its_swatch_ring() {
        assert_eq!(next_color_option(0, 1), 1);
        assert_eq!(next_color_option(0, -1), COLOR_OPTIONS.len() - 1);
        assert_eq!(next_color_option(COLOR_OPTIONS.len() - 1, 1), 0);
    }
}
