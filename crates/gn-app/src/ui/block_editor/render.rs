//! Painting: block chrome, inline runs, selection and caret.
//!
//! One pass over the whole document: backgrounds/washes first, then text, then the caret. The
//! selection is painted by gpui's own text background (the runs built in `layout::inline_runs` carry
//! `background_color = accent_selection` where they overlap the selection), which is what makes a
//! multi-line selection wrap with the text for free.
//!
//! Everything is translated from `blockEditor/editor.css`; the numbers live in [`super::styles`].

use gpui::{App, Bounds, Pixels, Point, TextAlign, Window, fill, outline, point, px, size};

use gn_core::block_model::{BlockType, ColumnAlign};

use super::BlockEditorOptions;
use super::document::Cursor;
use super::layout::{BlockLayout, DocLayout, ImageLayout, ShapedBlock, TableLayout};
use super::menus;
use super::styles;
use super::table::CellPos;
use crate::storage::Store;
use crate::theme::NoteColor;

/// Pass-2 chrome: everything painted around the text that the editor state decides — the block
/// selection wash, the gutter handles, the drag insertion bar and the dragged blocks' fade.
pub struct ChromeState<'a> {
    pub caret: Option<Cursor>,
    /// The block-selection indices (document order); empty outside block-selection mode.
    pub selected_blocks: &'a [usize],
    /// The block whose 14px handle + plus button are showing.
    pub handle_block: Option<usize>,
    /// Whether the pointer is on the handle (paints its hover pill).
    pub handle_hovered: bool,
    /// The subtree roots currently being dragged (painted faded).
    pub dragging_blocks: &'a [usize],
    /// Where the drag would drop.
    pub drop_target: Option<menus::DropTarget>,
    /// The workspace store: image blocks paint real attachment pixels through it.
    pub image_store: Option<Store>,
    /// The image block under the pointer (paints its hover ring).
    pub hovered_image: Option<usize>,
    /// The callout whose icon button is under the pointer (paints its hover fill).
    pub hovered_callout: Option<usize>,
    /// The heading whose `{#id}` control is under the pointer (paints its hover fill).
    pub hovered_anchor: Option<usize>,
    /// The table cell being edited: (block index, cell, caret offset in the cell's text).
    pub focused_cell: Option<(usize, CellPos, usize)>,
}

impl Default for ChromeState<'_> {
    fn default() -> Self {
        Self {
            caret: None,
            selected_blocks: &[],
            handle_block: None,
            handle_hovered: false,
            dragging_blocks: &[],
            drop_target: None,
            image_store: None,
            hovered_image: None,
            hovered_callout: None,
            hovered_anchor: None,
            focused_cell: None,
        }
    }
}

/// Paint the whole document at `origin` (the element's top-left in window coordinates).
pub fn paint_document(
    layout: &DocLayout,
    options: &BlockEditorOptions,
    chrome: &ChromeState<'_>,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    for block in &layout.blocks {
        paint_block_background(block, layout, options, origin, window);
    }
    // The block selection is a wash over the block bodies, under the text.
    paint_block_selection(layout, options, chrome.selected_blocks, origin, window);
    for block in &layout.blocks {
        paint_block_content(block, layout, options, origin, chrome, window, cx);
    }
    paint_dragging(layout, options, chrome.dragging_blocks, origin, window);
    paint_drop_indicator(layout, options, chrome.drop_target, origin, window);
    if let Some(handle_block) = chrome.handle_block {
        if let Some(block) = layout.block(handle_block) {
            paint_gutter_furniture(
                block,
                layout,
                options,
                chrome.handle_hovered,
                origin,
                window,
            );
        }
    }
    if let Some(caret) = chrome.caret {
        if let Some(rect) = layout.caret_rect(caret) {
            window.paint_quad(fill(translate_bounds(origin, rect), options.text_1));
        }
    }
}

/// The block-selection wash: one rounded body rectangle per selected block, with the gaps between
/// consecutive selected blocks filled so a run reads as one highlight (`.block.selected`).
fn paint_block_selection(
    layout: &DocLayout,
    options: &BlockEditorOptions,
    selected: &[usize],
    origin: Point<Pixels>,
    window: &mut Window,
) {
    if selected.is_empty() {
        return;
    }
    let wash = options.selection_wash();
    let mut previous: Option<&BlockLayout> = None;
    for index in selected {
        let Some(block) = layout.block(*index) else {
            continue;
        };
        window.paint_quad(
            fill(
                translate_bounds(origin, layout.block_body_rect(block)),
                wash,
            )
            .corner_radii(px(styles::SELECTION_RADIUS)),
        );
        if let Some(previous) = previous {
            let gap_top = previous.top + previous.height;
            if block.top > gap_top {
                let left = block.left(layout);
                let right = layout.text_right();
                window.paint_quad(fill(
                    translate_bounds(
                        origin,
                        gpui::Bounds::new(
                            point(left, gap_top),
                            size(px(f32::from(right - left).max(0.0)), block.top - gap_top),
                        ),
                    ),
                    wash,
                ));
            }
        }
        previous = Some(block);
    }
}

/// The dragged blocks fade to paper (the original paints `.block.dragging { opacity: .45 }`).
fn paint_dragging(
    layout: &DocLayout,
    options: &BlockEditorOptions,
    dragging: &[usize],
    origin: Point<Pixels>,
    window: &mut Window,
) {
    if dragging.is_empty() {
        return;
    }
    let veil = gpui::Hsla {
        a: 0.45,
        ..options.bg_paper
    };
    for index in dragging {
        if let Some(block) = layout.block(*index) {
            window.paint_quad(fill(
                translate_bounds(origin, layout.block_body_rect(block)),
                veil,
            ));
        }
    }
}

/// The insertion bar at the drop point: `--n-blue-drop` (the accent at 40%), 4px, 3px clear of the
/// target block's edge, spanning the block's own depth-inset width (`.drop-before` / `.drop-after`).
fn paint_drop_indicator(
    layout: &DocLayout,
    options: &BlockEditorOptions,
    target: Option<menus::DropTarget>,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let Some(target) = target else {
        return;
    };
    let Some(block) = layout.block(target.index) else {
        return;
    };
    let left = block.left(layout);
    let width = px(f32::from(layout.text_right() - left).max(0.0));
    let y = match target.edge {
        gn_core::block_model::DropEdge::Before => {
            block.top - px(styles::DROP_INDICATOR_HEIGHT - styles::DROP_INDICATOR_OFFSET)
        }
        gn_core::block_model::DropEdge::After => {
            block.top + block.height + px(styles::DROP_INDICATOR_OFFSET)
        }
    };
    let bounds = gpui::Bounds::new(
        point(left, y),
        size(width, px(styles::DROP_INDICATOR_HEIGHT)),
    );
    window.paint_quad(
        fill(translate_bounds(origin, bounds), options.drop_indicator()).corner_radii(px(1.0)),
    );
}

/// The 14px six-dot drag handle and the plus button in a block's left margin (`.drag-btn` and the
/// task's add control). Drawn only for the hovered/selected/menu-open block.
fn paint_gutter_furniture(
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    hovered: bool,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let handle = translate_bounds(origin, layout.handle_rect(block));
    if hovered {
        window.paint_quad(fill(handle, options.bg_hover).corner_radii(px(5.0)));
    }
    // The plus button: two 1.5px bars, a 9px cross, centred in its 14x20 box.
    let plus = translate_bounds(origin, layout.plus_rect(block));
    let center = point(
        plus.left() + plus.size.width * 0.5,
        plus.top() + plus.size.height * 0.5,
    );
    let bar = px(9.0);
    let thickness = px(1.5);
    window.paint_quad(fill(
        gpui::Bounds::new(
            point(center.x - bar * 0.5, center.y - thickness * 0.5),
            size(bar, thickness),
        ),
        options.text_4,
    ));
    window.paint_quad(fill(
        gpui::Bounds::new(
            point(center.x - thickness * 0.5, center.y - bar * 0.5),
            size(thickness, bar),
        ),
        options.text_4,
    ));

    // The six-dot grip (`mask` of 6 r=1.3 circles in an 11x15 box).
    let grip_left = handle.left() + handle.size.width * 0.5 - px(styles::HANDLE_GRIP_WIDTH / 2.0);
    let grip_top = handle.top() + handle.size.height * 0.5 - px(styles::HANDLE_GRIP_HEIGHT / 2.0);
    let dot = px(styles::HANDLE_DOT);
    let columns = [3.3f32, 7.7];
    let rows = [2.36f32, 7.5, 12.64];
    for row in rows {
        for column in columns {
            let center = point(grip_left + px(column), grip_top + px(row));
            window.paint_quad(
                fill(
                    gpui::Bounds::new(
                        point(center.x - dot * 0.5, center.y - dot * 0.5),
                        size(dot, dot),
                    ),
                    options.text_4,
                )
                .corner_radii(px(styles::HANDLE_DOT / 2.0)),
            );
        }
    }
}

fn translate(value: Point<Pixels>, origin: Point<Pixels>) -> Point<Pixels> {
    point(origin.x + value.x, origin.y + value.y)
}

fn translate_bounds(origin: Point<Pixels>, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(translate(bounds.origin, origin), bounds.size)
}

/// The block body box: from the block's (depth-inset) left edge to the end of the text column, like
/// `.block-body` inside `.block`.
fn block_body_rect(block: &BlockLayout, layout: &DocLayout) -> Bounds<Pixels> {
    let left = block.left(layout);
    let right = layout.content_left + layout.content_width;
    Bounds::new(
        point(left, block.top),
        size(px(f32::from(right - left).max(0.0)), block.height),
    )
}

/// The text column's right edge (where a code block's wash ends).
fn text_right(layout: &DocLayout) -> Pixels {
    layout.content_left + layout.content_width
}

fn paint_block_background(
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    // A block colour wash (`.block[data-color$='_background'] > .block-body`).
    if let Some(color) = block.background {
        if let Some(index) = NoteColor::ALL
            .iter()
            .position(|candidate| *candidate == color)
        {
            window.paint_quad(
                fill(
                    translate_bounds(origin, block_body_rect(block, layout)),
                    options.note_color_bgs[index],
                )
                .corner_radii(px(3.0)),
            );
        }
    }

    match block.block_type {
        BlockType::Code => {
            // `.code-wrap { margin-left: 2px; background: var(--bg-selected); border-radius: 4px }`.
            let left = block.left(layout) + px(2.0);
            let bounds = Bounds::new(
                point(left, block.top),
                size(
                    px(f32::from(text_right(layout) - left).max(0.0)),
                    block.height,
                ),
            );
            window.paint_quad(
                fill(translate_bounds(origin, bounds), options.bg_selected).corner_radii(px(4.0)),
            );
        }
        BlockType::Callout => {
            // `.callout-wrap { background: var(--bg-panel); border-radius: 6px }`.
            window.paint_quad(
                fill(
                    translate_bounds(origin, block_body_rect(block, layout)),
                    options.bg_panel,
                )
                .corner_radii(px(6.0)),
            );
        }
        BlockType::Quote => {
            // `.quote-wrap { border-left: 3px solid currentColor }`.
            let color = block
                .color
                .and_then(|color| {
                    NoteColor::ALL
                        .iter()
                        .position(|candidate| *candidate == color)
                })
                .map(|index| options.note_colors[index])
                .unwrap_or(options.text_1);
            window.paint_quad(fill(
                translate_bounds(
                    origin,
                    Bounds::new(
                        point(block.left(layout), block.top),
                        size(px(3.0), block.height),
                    ),
                ),
                color,
            ));
        }
        BlockType::Divider => {
            // `.divider-wrap { padding: 6px 0 }`, the rule itself 1px.
            window.paint_quad(fill(
                translate_bounds(
                    origin,
                    Bounds::new(
                        point(block.left(layout), block.top + px(6.0)),
                        size(
                            px(f32::from(text_right(layout) - block.left(layout)).max(0.0)),
                            px(1.0),
                        ),
                    ),
                ),
                options.line,
            ));
        }
        _ => {}
    }
}

fn paint_block_content(
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    chrome: &ChromeState<'_>,
    window: &mut Window,
    cx: &mut App,
) {
    let text_origin = translate(block.text_origin(layout), origin);

    match block.block_type {
        BlockType::Table => {
            if let Some(table) = &block.table {
                let focused = match chrome.focused_cell {
                    Some((index, pos, caret)) if index == block.index => Some((pos, caret)),
                    _ => None,
                };
                paint_table(table, block, layout, options, origin, focused, window, cx);
            }
        }
        BlockType::Image => {
            if let Some(image) = block.image {
                paint_image(
                    image,
                    block,
                    layout,
                    options,
                    origin,
                    chrome.image_store.as_ref(),
                    chrome.hovered_image == Some(block.index),
                    window,
                    cx,
                );
            }
        }
        BlockType::Divider => {}
        _ => {
            // The callout icon is a button: `.callout-icon:hover { background: var(--n-hover);
            // outline: none }`. The wash paints under the glyph.
            if chrome.hovered_callout == Some(block.index) {
                if let Some(rect) = layout.callout_icon_rect(block) {
                    window.paint_quad(
                        fill(translate_bounds(origin, rect), options.bg_hover)
                            .corner_radii(px(4.0)),
                    );
                }
            }
            // Same for a heading's `{#id}` control (`.heading-anchor:hover`).
            if chrome.hovered_anchor == Some(block.index) {
                if let Some(rect) = layout.heading_anchor_rect(block) {
                    window.paint_quad(
                        fill(translate_bounds(origin, rect), options.bg_hover)
                            .corner_radii(px(4.0)),
                    );
                }
            }
            if block.block_type == BlockType::Todo {
                // The box first, then the check glyph on top of it.
                paint_todo_box(block, layout, options, origin, window);
            }
            if let Some(marker) = &block.marker {
                paint_marker(block, marker, layout, options, origin, window, cx);
            }
            if let Some(placeholder) = &block.placeholder {
                paint_shaped(placeholder, text_origin, window, cx);
            } else if let Some(text) = &block.text {
                paint_shaped(text, text_origin, window, cx);
            }
            // Heading anchors (`{#id}`) sit after the heading's words, vertically centred on the
            // first line (`.heading-anchor { margin-left: 8px; font-size: 12px }`).
            if let (Some(anchor), Some(text)) = (&block.caption, &block.text) {
                if block.block_type.heading_level().is_some() {
                    let anchor_origin = translate(
                        point(
                            block.text_origin(layout).x + text.width() + px(8.0),
                            block.top
                                + px((block.style.line_height - f32::from(anchor.height)) / 2.0),
                        ),
                        origin,
                    );
                    paint_shaped(anchor, anchor_origin, window, cx);
                }
            }
        }
    }
}

fn paint_marker(
    block: &BlockLayout,
    marker: &ShapedBlock,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let left = block.left(layout);
    let marker_width = marker.width();
    let (x, y) = match block.block_type {
        BlockType::Bulleted => (
            // `.list-marker { width: 24px; text-align: center }`.
            left + px(styles::MARKER_COL / 2.0) - px(f32::from(marker_width) / 2.0),
            block.top,
        ),
        BlockType::Numbered => (
            // `.number-marker { text-align: left; padding-left: 2px }`.
            left + px(2.0),
            block.top,
        ),
        BlockType::Toggle => (
            // A 22×22 button centred on the first line.
            left + px(1.0) + px((22.0 - f32::from(marker_width)) / 2.0),
            block.top + px((block.style.line_height - f32::from(marker.height)) / 2.0),
        ),
        BlockType::Callout => (
            // `.callout-wrap { padding-left: 12px }`, the icon top-aligned at the 16px padding.
            left + px(styles::CALLOUT_PAD_LEFT)
                + px((styles::CALLOUT_ICON_SIZE - f32::from(marker_width)) / 2.0),
            block.top + px(styles::CALLOUT_PAD_Y),
        ),
        BlockType::Todo => (
            // The check glyph inside the 16px box.
            left + px(2.0) + px((16.0 - f32::from(marker_width)) / 2.0),
            block.top + px((block.style.line_height - f32::from(marker.height)) / 2.0),
        ),
        _ => (left, block.top),
    };
    let _ = options;
    paint_shaped(marker, translate(point(x, y), origin), window, cx);
}

fn paint_todo_box(
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    // `.todo-col { width: 24px; padding-top: (line - 16)/2 }`, `.todo-box { 16×16; margin-left: 2px;
    // border: 1.5px solid var(--n-text) }`.
    let left = block.left(layout) + px(2.0);
    let top = block.top + px((block.style.line_height - 16.0) / 2.0);
    let bounds = Bounds::new(point(left, top), size(px(16.0), px(16.0)));
    let quad = if block.checked {
        fill(translate_bounds(origin, bounds), options.accent)
            .border_widths(px(1.5))
            .border_color(options.accent)
    } else {
        fill(translate_bounds(origin, bounds), options.bg_paper)
            .border_widths(px(1.5))
            .border_color(options.text_1)
    };
    window.paint_quad(quad);
}

fn paint_image(
    image: ImageLayout,
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    store: Option<&Store>,
    hovered: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let box_bounds = Bounds::new(
        point(block.left(layout), block.top + px(styles::IMAGE_MARGIN_Y)),
        size(image.width, image.height),
    );
    // Real attachment pixels: the decoded tier is custom-painted here (the element path in
    // `ui::images` is for preview surfaces). `fit_bounds` keeps the aspect ratio inside the box.
    let mut painted = false;
    if let Some(data) = &block.image_data {
        if let Some(store) = store {
            if crate::ui::images::is_attachment_ref(&data.src) {
                if let Some((pixels, size)) =
                    crate::ui::images::loaded_render_image(cx, store, &data.src)
                {
                    if let Some(size) = size {
                        // Aspect-fit inside the reserved box (the box follows the intrinsic ratio,
                        // but the first frame after a decode may still hold the placeholder size).
                        let (width, height) = size.fit_within(
                            f32::from(box_bounds.size.width),
                            Some(f32::from(box_bounds.size.height)),
                        );
                        let bounds =
                            Bounds::new(box_bounds.origin, gpui::size(px(width), px(height)));
                        window
                            .paint_image(
                                translate_bounds(origin, bounds),
                                gpui::Corners::all(px(crate::ui::images::IMAGE_RADIUS)),
                                pixels,
                                0,
                                false,
                            )
                            .ok();
                        painted = true;
                    }
                }
            }
        }
    }
    if !painted {
        // Loading / missing / external: the quiet placeholder box the original shows before the
        // blob URL resolves (the caption below names the image).
        window.paint_quad(
            fill(translate_bounds(origin, box_bounds), options.bg_selected)
                .corner_radii(px(4.0))
                .border_widths(px(1.0))
                .border_color(options.line),
        );
    }
    if hovered {
        // The hover ring the overlay's expand/alt/replace buttons hang from.
        window.paint_quad(
            gpui::outline(
                translate_bounds(origin, box_bounds),
                options.accent,
                gpui::BorderStyle::Solid,
            )
            .corner_radii(px(4.0)),
        );
    }
    // The alt text / source, as the original's `figcaption` below the image.
    if let Some(caption) = &block.caption {
        let caption_origin = translate(
            point(
                block.left(layout) + px(2.0),
                block.top + px(styles::IMAGE_MARGIN_Y) + image.height + px(6.0),
            ),
            origin,
        );
        paint_shaped(caption, caption_origin, window, cx);
    }
}

fn paint_table(
    table: &TableLayout,
    block: &BlockLayout,
    layout: &DocLayout,
    options: &BlockEditorOptions,
    origin: Point<Pixels>,
    focused: Option<(CellPos, usize)>,
    window: &mut Window,
    cx: &mut App,
) {
    let left = block.left(layout) + px(2.0);
    let top = block.top;
    let grid_height = px(table.rows.iter().map(|height| f32::from(*height)).sum());

    // Outer border: `.simple-table { border: 1px solid var(--line); border-radius: 8px }`.
    window.paint_quad(
        outline(
            translate_bounds(
                origin,
                Bounds::new(point(left, top), size(table.width, grid_height)),
            ),
            options.line,
            gpui::BorderStyle::Solid,
        )
        .corner_radii(px(8.0)),
    );

    let mut y = top + px(1.0);
    for (row_index, row_height) in table.rows.iter().enumerate() {
        let mut x = left + px(1.0);
        for (column_index, column_width) in table.columns.iter().enumerate() {
            let cell_bounds = Bounds::new(point(x, y), size(*column_width, *row_height));
            let header =
                (table.header_row && row_index == 0) || (table.header_column && column_index == 0);
            // `.simple-table td { background: var(--n-surface) }`,
            // `.simple-table .table-header-cell { background: var(--bg-hover) }`.
            let background = if header {
                options.bg_hover
            } else {
                options.bg_paper
            };
            window.paint_quad(fill(translate_bounds(origin, cell_bounds), background));

            // Inner rules: right border except the last column, bottom except the last row.
            if column_index + 1 < table.columns.len() {
                window.paint_quad(fill(
                    translate_bounds(
                        origin,
                        Bounds::new(point(x + *column_width, y), size(px(1.0), *row_height)),
                    ),
                    options.line,
                ));
            }
            if row_index + 1 < table.rows.len() {
                window.paint_quad(fill(
                    translate_bounds(
                        origin,
                        Bounds::new(point(x, y + *row_height), size(*column_width, px(1.0))),
                    ),
                    options.line,
                ));
            }

            if let Some(Some(shaped)) = table
                .cells
                .get(row_index)
                .and_then(|row| row.get(column_index))
            {
                let available = px((f32::from(*column_width) - styles::CELL_PAD_X * 2.0).max(0.0));
                let align = table
                    .align
                    .get(column_index)
                    .copied()
                    .flatten()
                    .unwrap_or(ColumnAlign::Left);
                let offset = match align {
                    ColumnAlign::Left => px(0.0),
                    ColumnAlign::Center => {
                        px(((f32::from(available) - f32::from(shaped.width())) / 2.0).max(0.0))
                    }
                    ColumnAlign::Right => {
                        px((f32::from(available) - f32::from(shaped.width())).max(0.0))
                    }
                };
                let cell_origin = translate(
                    point(
                        x + px(styles::CELL_PAD_X) + offset,
                        y + px(styles::CELL_PAD_Y),
                    ),
                    origin,
                );
                paint_shaped(shaped, cell_origin, window, cx);
            }
            x += *column_width;
        }
        y += *row_height;
    }

    // The focused cell: a 2px accent inset ring (`.table-cell-content:focus`) and the caret.
    if let Some((pos, cursor)) = focused {
        if pos.row < table.rows.len() && pos.column < table.columns.len() {
            let offset_x: f32 = table.columns[..pos.column]
                .iter()
                .map(|width| f32::from(*width))
                .sum();
            let offset_y: f32 = table.rows[..pos.row]
                .iter()
                .map(|height| f32::from(*height))
                .sum();
            let cell = Bounds::new(
                point(left + px(1.0) + px(offset_x), top + px(1.0) + px(offset_y)),
                size(table.columns[pos.column], table.rows[pos.row]),
            );
            window.paint_quad(
                fill(translate_bounds(origin, cell), gpui::transparent_black())
                    .border_widths(px(2.0))
                    .border_color(options.accent),
            );
            if let Some(caret) = layout.table_caret_rect(block, pos, cursor) {
                window.paint_quad(fill(translate_bounds(origin, caret), options.text_1));
            }
        }
    }
}

/// Paint one shaped block: per source line, its run backgrounds first (selection / highlight /
/// inline-code washes), then the glyphs.
fn paint_shaped(shaped: &ShapedBlock, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let line_height = shaped.line_height;
    let mut y = origin.y;
    for line in &shaped.lines {
        let line_origin = point(origin.x, y);
        let measured = line.size(line_height);
        let bounds = Bounds::new(line_origin, size(measured.width, measured.height));
        line.paint_background(
            line_origin,
            line_height,
            TextAlign::Left,
            Some(bounds),
            window,
            cx,
        )
        .ok();
        line.paint(
            line_origin,
            line_height,
            TextAlign::Left,
            Some(bounds),
            window,
            cx,
        )
        .ok();
        y += measured.height;
    }
}
