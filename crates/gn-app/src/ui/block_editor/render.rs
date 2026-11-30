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

use super::document::Cursor;
use super::layout::{BlockLayout, DocLayout, ImageLayout, ShapedBlock, TableLayout};
use super::styles;
use super::BlockEditorOptions;
use crate::theme::NoteColor;

/// Paint the whole document at `origin` (the element's top-left in window coordinates).
pub fn paint_document(
    layout: &DocLayout,
    options: &BlockEditorOptions,
    caret: Option<Cursor>,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    for block in &layout.blocks {
        paint_block_background(block, layout, options, origin, window);
    }
    for block in &layout.blocks {
        paint_block_content(block, layout, options, origin, window, cx);
    }
    if let Some(caret) = caret {
        if let Some(rect) = layout.caret_rect(caret) {
            window.paint_quad(fill(translate_bounds(origin, rect), options.text_1));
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
        if let Some(index) = NoteColor::ALL.iter().position(|candidate| *candidate == color) {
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
                size(px(f32::from(text_right(layout) - left).max(0.0)), block.height),
            );
            window.paint_quad(fill(translate_bounds(origin, bounds), options.bg_selected).corner_radii(px(4.0)));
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
                        size(px(f32::from(text_right(layout) - block.left(layout)).max(0.0)), px(1.0)),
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
    window: &mut Window,
    cx: &mut App,
) {
    let text_origin = translate(block.text_origin(layout), origin);

    match block.block_type {
        BlockType::Table => {
            if let Some(table) = &block.table {
                paint_table(table, block, layout, options, origin, window, cx);
            }
        }
        BlockType::Image => {
            if let Some(image) = block.image {
                paint_image(image, block, layout, options, origin, window, cx);
            }
        }
        BlockType::Divider => {}
        _ => {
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
                            block.top + px((block.style.line_height - f32::from(anchor.height)) / 2.0),
                        ),
                        origin,
                    );
                    paint_shaped(anchor, anchor_origin, window, cx);
                }
            }
            if block.block_type == BlockType::Code {
                // `.code-toolbar { top: 6px; right: 6px; font-size: 12px }` — the language label.
                if let Some(caption) = &block.caption {
                    let caption_origin = translate(
                        point(
                            text_right(layout) - px(6.0) - caption.width(),
                            block.top + px(6.0),
                        ),
                        origin,
                    );
                    paint_shaped(caption, caption_origin, window, cx);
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
            left + px(styles::CALLOUT_PAD_LEFT) + px((styles::CALLOUT_ICON_SIZE - f32::from(marker_width)) / 2.0),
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
    window: &mut Window,
    cx: &mut App,
) {
    let box_bounds = Bounds::new(
        point(block.left(layout), block.top + px(styles::IMAGE_MARGIN_Y)),
        size(image.width, image.height),
    );
    window.paint_quad(
        fill(translate_bounds(origin, box_bounds), options.bg_selected)
            .corner_radii(px(4.0))
            .border_widths(px(1.0))
            .border_color(options.line),
    );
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
            let header = (table.header_row && row_index == 0)
                || (table.header_column && column_index == 0);
            // `.simple-table td { background: var(--n-surface) }`,
            // `.simple-table .table-header-cell { background: var(--bg-hover) }`.
            let background = if header { options.bg_hover } else { options.bg_paper };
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

            if let Some(Some(shaped)) =
                table.cells.get(row_index).and_then(|row| row.get(column_index))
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
                    ColumnAlign::Center => px(((f32::from(available) - f32::from(shaped.width())) / 2.0).max(0.0)),
                    ColumnAlign::Right => px((f32::from(available) - f32::from(shaped.width())).max(0.0)),
                };
                let cell_origin = translate(
                    point(x + px(styles::CELL_PAD_X) + offset, y + px(styles::CELL_PAD_Y)),
                    origin,
                );
                paint_shaped(shaped, cell_origin, window, cx);
            }
            x += *column_width;
        }
        y += *row_height;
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
        line.paint(line_origin, line_height, TextAlign::Left, Some(bounds), window, cx)
            .ok();
        y += measured.height;
    }
}
