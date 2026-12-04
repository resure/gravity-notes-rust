//! The pass-2 floating surfaces: the slash menu, the block actions menu and the block-selection
//! toolbar.
//!
//! Like the app's other popups (`ui::menus`) these are **deferred** draws: a `deferred` child of the
//! editor root, so the scroller cannot clip them and they paint above every block. Positions are
//! computed in document coordinates from the last layout pass (caret line, handle rect, selection
//! bounds), converted into the editor's own space through the scroll offset, and then clamped/flipped
//! by the pure placement maths in [`super::menus`].
//!
//! The card recipe is the app's floating material (`widgets::menu`): paper, a hairline ring plus
//! `--shadow-3`, 10px radius, 4px padding and 28px rows; the selection toolbar follows
//! `SelectionToolbar.tsx`'s 34px strip.

use gpui::{
    AnyElement, Bounds, ClickEvent, Div, ElementId, Hsla, IntoElement, MouseButton, SharedString,
    Stateful, div, prelude::*, px,
};

use super::menus::{
    self, BlockMenuAction, BlockMenuPage, BlockMenuRow, ColorOption, MENU_WIDTH, MenuAnchor,
    TOOLBAR_HEIGHT,
};
use super::{BlockEditor, BlockEditorOptions, TableAction};
use crate::icons::{Icon, icon};
use crate::ui::glyph::glyph;
use gn_core::block_model::BlockType;

/// The `[[` picker row height (`WikiSuggestMenu`'s `.wiki-suggest-menu .menu-item { height: 44px }`).
const WIKI_ROW_HEIGHT: f32 = 44.0;
/// The `[[` picker's width (`.wiki-suggest-menu { width: 284px }`).
const WIKI_MENU_WIDTH: f32 = 284.0;
/// The ⌘K card's width.
const LINK_CARD_WIDTH: f32 = 264.0;
/// One image hover button (`.image-btn`): 24×24, 4px radius.
const IMAGE_BTN: f32 = 24.0;
/// The table hover toolbar's height (`TableBlock` `.table-toolbar button { height: 26px }` + padding).
const TABLE_TOOLBAR_HEIGHT: f32 = 34.0;
/// The table add strips (`-column` 16px wide, `-row` 16px tall).
const TABLE_ADD_STRIP: f32 = 16.0;

/// The selection toolbar's width (turn-into, colour, divider, duplicate, delete — `.sel-toolbar`).
const TOOLBAR_WIDTH: f32 = 132.0;

impl BlockEditor {
    /// Build the deferred overlay layer for this frame, or nothing when no floating surface is up.
    pub(super) fn build_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut layer = div().absolute().inset_0();
        let mut anything = false;
        self.menu_rect_local = None;

        if self.slash.is_some() {
            if let Some(card) = self.build_slash_menu(cx) {
                layer = layer.child(card);
                anything = true;
            }
        }
        if self.block_menu.is_some() {
            if let Some(card) = self.build_block_menu(cx) {
                layer = layer.child(card);
                anything = true;
            }
        }
        if self.block_selection.is_some() {
            if let Some(toolbar) = self.build_selection_toolbar(cx) {
                layer = layer.child(toolbar);
                anything = true;
            }
        }
        // The pass-3 hover surfaces sit under the menus: image controls, the alt field, the table
        // add/remove controls and the ⌘K link card.
        if self.hover_image.is_some() {
            if let Some(controls) = self.build_image_controls(cx) {
                layer = layer.child(controls);
                anything = true;
            }
        }
        if self.alt_edit.is_some() {
            if let Some(field) = self.build_alt_field() {
                layer = layer.child(field);
                anything = true;
            }
        }
        if self.hover_table.is_some() || self.table_edit.is_some() {
            if let Some(controls) = self.build_table_controls(cx) {
                layer = layer.child(controls);
                anything = true;
            }
        }
        if self.wiki_menu.is_some() {
            if let Some(card) = self.build_wiki_menu(cx) {
                layer = layer.child(card);
                anything = true;
            }
        }
        if self.link_editor.is_some() {
            if let Some(card) = self.build_link_card(cx) {
                layer = layer.child(card);
                anything = true;
            }
        }
        anything.then(|| gpui::deferred(layer).into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Geometry: document space ↔ the editor element's space
    // -------------------------------------------------------------------------------------

    /// The visible document rectangle in document coordinates (the scrolled viewport).
    fn doc_viewport(&self) -> menus::Viewport {
        let offset = self.scroll_handle.offset();
        let bounds = self.scroll_handle.bounds();
        let viewport_height = if f32::from(bounds.size.height) > 1.0 {
            f32::from(bounds.size.height)
        } else {
            f32::from(
                self.layout
                    .as_ref()
                    .map(|layout| layout.height)
                    .unwrap_or(px(600.0)),
            )
        };
        let visible_width = f32::from(self.viewport_width).max(320.0);
        menus::Viewport {
            left: -f32::from(offset.x),
            top: -f32::from(offset.y),
            right: -f32::from(offset.x) + visible_width,
            bottom: -f32::from(offset.y) + viewport_height,
        }
    }

    /// Convert a document-space menu position into the editor root's own coordinates
    /// (`local = document + scroll_offset`).
    fn layer_point(&self, x: f32, y: f32) -> (f32, f32) {
        let offset = self.scroll_handle.offset();
        (x + f32::from(offset.x), y + f32::from(offset.y))
    }

    // -------------------------------------------------------------------------------------
    // The shared card + row kit
    // -------------------------------------------------------------------------------------

    fn floating_shadow(&self) -> Vec<gpui::BoxShadow> {
        super::overlay_shadow(&self.options)
    }

    /// The floating card: paper, hairline + shadow-3, 10px radius, 4px padding.
    fn card(&mut self, left: f32, top: f32, height: f32) -> Stateful<Div> {
        self.card_sized(left, top, MENU_WIDTH, height)
    }

    /// A floating card with an explicit width (the `[[` picker and the ⌘K card are not 240px).
    fn card_sized(&mut self, left: f32, top: f32, width: f32, height: f32) -> Stateful<Div> {
        let (left, top) = self.layer_point(left, top);
        let clamped_height = height.min(menus::MENU_MAX_HEIGHT);
        // Remember the card's rectangle: a window-level press outside it dismisses the menu (and a
        // press inside it belongs to the menu).
        self.menu_rect_local = Some((left, top, left + width, top + clamped_height));
        div()
            .id("block-editor-menu")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .max_h(px(menus::MENU_MAX_HEIGHT))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(menus::MENU_PADDING))
            .rounded(px(10.0))
            .bg(self.options.bg_paper)
            .shadow(self.floating_shadow())
            .text_color(self.options.text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(13.0))
            .line_height(px(17.0))
            .cursor_default()
            // A press in the card is the menu's, not the document's: the editor's caret must not
            // move under the menu the reader is choosing from.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
    }

    /// One 28px menu row: 16px icon column, label, optional chord/hint on the right.
    fn row(
        &self,
        id: impl Into<ElementId>,
        icon: Option<&'static str>,
        label: impl Into<SharedString>,
        hint: Option<SharedString>,
        active: bool,
        checked: bool,
    ) -> Stateful<Div> {
        let icon_color = self.options.text_3;
        let leading = match icon {
            Some(icon) => glyph(icon, 16.0, icon_color).into_any_element(),
            None => div().into_any_element(),
        };
        self.row_with_leading(id, leading, label, hint, active, checked)
    }

    /// A menu row whose leading 16px slot is an arbitrary element (the colour page's swatch).
    fn row_with_leading(
        &self,
        id: impl Into<ElementId>,
        leading: AnyElement,
        label: impl Into<SharedString>,
        hint: Option<SharedString>,
        active: bool,
        checked: bool,
    ) -> Stateful<Div> {
        let hover_bg = self.options.bg_hover;
        let mut row = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(11.0))
            .h(px(menus::MENU_ROW_HEIGHT))
            .flex_none()
            .px(px(10.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(move |this| this.bg(hover_bg));
        if active {
            row = row.bg(self.options.bg_hover);
        }
        let icon_color = self.options.text_3;
        row = row.child(
            div()
                .flex_none()
                .w(px(16.0))
                .h(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .child(leading),
        );
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        );
        if checked {
            row = row.child(
                div()
                    .flex_none()
                    .text_color(icon_color)
                    .child(glyph("TickIcon", 16.0, icon_color)),
            );
        } else if let Some(hint) = hint {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(self.options.text_3)
                    .child(hint),
            );
        }
        row
    }

    fn separator_row(&self) -> Div {
        div()
            .h(px(1.0))
            .mx(px(10.0))
            .my(px(4.0))
            .flex_none()
            .bg(self.options.line)
    }

    fn section_label(&self, text: &'static str) -> Div {
        div()
            .h(px(menus::MENU_SECTION_HEIGHT))
            .flex_none()
            .px(px(10.0))
            .flex()
            .items_center()
            .text_size(px(11.0))
            .line_height(px(14.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(self.options.text_3)
            .child(text)
    }

    fn empty_row(&self, text: &'static str) -> Div {
        div()
            .h(px(menus::MENU_ROW_HEIGHT))
            .px(px(10.0))
            .flex()
            .items_center()
            .text_color(self.options.text_3)
            .child(text)
    }

    // -------------------------------------------------------------------------------------
    // Slash menu
    // -------------------------------------------------------------------------------------

    fn build_slash_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.slash.clone()?;
        let (cursor, items) = self.slash_menu_anchor()?;
        let layout = self.layout.clone()?;
        let caret = layout.caret_rect(cursor)?;
        let anchor = MenuAnchor {
            x: f32::from(caret.left()),
            top: f32::from(caret.top()),
            bottom: f32::from(caret.bottom()),
        };
        let height = menus::slash_menu_height(items.len());
        let viewport = self.doc_viewport();
        let (left, top) = menus::place_caret_menu(anchor, (MENU_WIDTH, height), viewport);

        let mut card = self.card(left, top, height);
        let mut inner = div().flex().flex_col();
        if items.is_empty() {
            inner = inner.child(self.empty_row("No results"));
        } else {
            inner = inner.child(self.section_label(menus::SLASH_SECTION));
            for (index, item) in items.iter().enumerate() {
                let active = index == state.active.min(items.len().saturating_sub(1));
                let mut row = self.row(
                    ("slash-row", index),
                    Some(item.icon),
                    item.label,
                    item.hint.map(SharedString::from),
                    active,
                    false,
                );
                let item = *item;
                let index = index;
                row = row
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(slash) = &mut this.slash {
                            if slash.active != index {
                                slash.active = index;
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apply_slash_item(item, cx);
                    }));
                inner = inner.child(row);
            }
        }
        card = card.child(inner);
        Some(card.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Block actions menu
    // -------------------------------------------------------------------------------------

    /// Current type / colour of the menu's first target, for the menu's dynamic labels.
    pub(super) fn block_menu_context(
        &self,
    ) -> (BlockType, Option<gn_core::block_model::BlockColor>) {
        let ids = self.block_menu_ids();
        let Some(block) = ids.first().and_then(|id| self.document.block_by_id(id)) else {
            return (BlockType::Text, None);
        };
        (block.block_type, block.color)
    }

    fn build_block_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.block_menu.clone()?;
        let (current_type, current_color) = self.block_menu_context();
        let height = menus::block_menu_height(state.page, current_type, current_color);
        let viewport = self.doc_viewport();
        let (left, top) =
            menus::place_anchored_menu(state.anchor, (MENU_WIDTH, height), viewport, 32.0);
        let mut card = self.card(left, top, height);

        match state.page {
            BlockMenuPage::Main | BlockMenuPage::Turn => {
                let rows = menus::block_menu_rows(state.page, current_type, current_color);
                let mut inner = div().flex().flex_col();
                let active_index = state.active.min(rows.len().saturating_sub(1));
                for (index, row) in rows.iter().enumerate() {
                    match row {
                        BlockMenuRow::Separator => {
                            inner = inner.child(self.separator_row());
                        }
                        BlockMenuRow::Item {
                            label,
                            hint,
                            icon,
                            action,
                            checked,
                        } => {
                            let action = *action;
                            let row_element = if matches!(action, BlockMenuAction::OpenColor) {
                                // The drill-down row shows the colour's own swatch instead of an icon.
                                let swatch = color_swatch_icon(
                                    &self.options,
                                    current_color
                                        .unwrap_or(gn_core::block_model::BlockColor::Default),
                                );
                                self.row_with_leading(
                                    ("block-menu-row", index),
                                    swatch.into_any_element(),
                                    label.clone(),
                                    hint.clone().map(SharedString::from),
                                    index == active_index,
                                    *checked,
                                )
                            } else {
                                self.row(
                                    ("block-menu-row", index),
                                    *icon,
                                    label.clone(),
                                    hint.clone().map(SharedString::from),
                                    index == active_index,
                                    *checked,
                                )
                            };
                            let mut row_element = row_element;
                            if action == BlockMenuAction::Delete {
                                row_element = row_element.text_color(self.options.danger);
                            }
                            let row_element = row_element
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.run_block_menu_action(action, cx)
                                }))
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if let Some(menu) = &mut this.block_menu {
                                        if menu.active != index {
                                            menu.active = index;
                                            cx.notify();
                                        }
                                    }
                                }));
                            inner = inner.child(row_element);
                        }
                    }
                }
                card = card.child(inner);
            }
            BlockMenuPage::Color => {
                let mut inner = div().flex().flex_col();
                inner = inner.child(
                    self.row(
                        ("block-menu-row", 0usize),
                        Some("ChevronLeftIcon"),
                        "Color",
                        None,
                        false,
                        false,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.run_block_menu_action(BlockMenuAction::Back, cx)
                    })),
                );
                inner = inner.child(self.separator_row());
                inner = inner.child(self.color_section(
                    "Text color",
                    &menus::COLOR_OPTIONS[..menus::BACKGROUND_COLORS_AT],
                    current_color,
                    state.active,
                    cx,
                ));
                inner = inner.child(self.color_section(
                    "Background color",
                    &menus::COLOR_OPTIONS[menus::BACKGROUND_COLORS_AT..],
                    current_color,
                    state.active,
                    cx,
                ));
                card = card.child(inner);
            }
        }
        Some(card.into_any_element())
    }

    /// One colour-page section: its label and a 5-column swatch grid.
    fn color_section(
        &self,
        title: &'static str,
        options: &[ColorOption],
        current: Option<gn_core::block_model::BlockColor>,
        active: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut section = div().flex().flex_col();
        section = section.child(self.section_label(title));
        let mut grid = div()
            .flex()
            .flex_wrap()
            .gap(px(menus::SWATCH_GAP))
            .px(px(menus::SWATCH_PAD_X))
            .pt(px(menus::SWATCH_PAD_TOP))
            .pb(px(menus::SWATCH_PAD_BOTTOM));
        for option in options {
            let index = menus::COLOR_OPTIONS
                .iter()
                .position(|candidate| candidate.color == option.color)
                .unwrap_or(0);
            grid = grid.child(self.color_swatch(option, index, current, active, cx));
        }
        section.child(grid)
    }

    fn color_swatch(
        &self,
        option: &ColorOption,
        index: usize,
        current: Option<gn_core::block_model::BlockColor>,
        active: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = current.unwrap_or(gn_core::block_model::BlockColor::Default) == option.color;
        let keyboard_active = index == active;
        let hover_bg = self.options.bg_hover;
        let accent = self.options.accent;
        let line = self.options.line;
        let mut button = div()
            .id(("color-swatch", index))
            .w(px(menus::SWATCH_WIDTH))
            .h(px(menus::SWATCH_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(move |this| this.bg(hover_bg));
        if selected {
            button = button
                .bg(self.options.bg_hover)
                .border_1()
                .border_color(accent);
        } else if keyboard_active {
            button = button.bg(self.options.bg_hover);
        }
        let (ink, wash) = swatch_colors(&self.options, option.color);
        button = button.child(
            div()
                .w(px(22.0))
                .h(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(line)
                .bg(wash)
                .text_color(ink)
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("A"),
        );
        let color = option.color;
        button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            let ids = this.block_menu_ids();
            this.color_block_targets(&ids, color, cx);
        }))
    }

    // -------------------------------------------------------------------------------------
    // Selection toolbar
    // -------------------------------------------------------------------------------------

    fn build_selection_toolbar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let indices = self.block_selection_indices();
        if indices.is_empty() {
            return None;
        }
        let layout = self.layout.clone()?;
        let bounds = layout.selection_bounds(&indices)?;
        let viewport = self.doc_viewport();
        let first_top = f32::from(bounds.top());
        let last_bottom = f32::from(bounds.bottom());
        let x = f32::from(bounds.left());
        let height = TOOLBAR_HEIGHT;
        let fits_above =
            first_top - height - menus::TOOLBAR_GAP >= viewport.top + menus::MENU_VIEWPORT_MARGIN;
        let top = if fits_above {
            first_top - height - menus::TOOLBAR_GAP
        } else {
            last_bottom + menus::TOOLBAR_GAP
        };
        let left = x
            .max(viewport.left + menus::MENU_VIEWPORT_MARGIN)
            .min(viewport.right - TOOLBAR_WIDTH - menus::MENU_VIEWPORT_MARGIN);
        self.toolbar_anchor = Some(MenuAnchor {
            x: left,
            top,
            bottom: top + height,
        });
        let (layer_left, layer_top) = self.layer_point(left, top);
        let hover_bg = self.options.bg_hover;
        let line = self.options.line;
        let text_1 = self.options.text_1;
        let text_3 = self.options.text_3;

        let mut bar = div()
            .id("block-editor-toolbar")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .h(px(height))
            .px(px(menus::TOOLBAR_PAD_X))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(1.0))
            .rounded(px(10.0))
            .bg(self.options.bg_paper)
            .shadow(self.floating_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

        // Turn into: opens the block menu's turn page, anchored below the toolbar.
        let anchor = MenuAnchor {
            x: left,
            top,
            bottom: top + height,
        };
        bar = bar.child(
            toolbar_button("tb-turn-into", hover_bg)
                .child(glyph("TextIcon", 16.0, text_3))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let ids = this.block_action_ids();
                    this.open_block_menu_for_targets(ids, BlockMenuPage::Turn, anchor);
                    cx.notify();
                })),
        );
        // Colour: opens the block menu's colour palette.
        bar = bar.child(
            toolbar_button("tb-color", hover_bg)
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(text_1)
                        .child("A"),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let ids = this.block_action_ids();
                    this.open_block_menu_for_targets(ids, BlockMenuPage::Color, anchor);
                    cx.notify();
                })),
        );
        bar = bar.child(div().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(line));
        // Duplicate.
        bar = bar.child(
            toolbar_button("tb-duplicate", hover_bg)
                .child(glyph("DuplicateIcon", 16.0, text_3))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let ids = this.block_action_ids();
                    this.duplicate_block_targets(&ids, true, cx);
                })),
        );
        // Delete.
        bar = bar.child(
            toolbar_button("tb-delete", hover_bg)
                .child(glyph("TrashIcon", 16.0, text_3))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let ids = this.block_action_ids();
                    this.delete_block_targets(&ids, cx);
                })),
        );
        Some(bar.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // `[[` note picker (WikiSuggestMenu.tsx)
    // -------------------------------------------------------------------------------------

    fn build_wiki_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.wiki_menu.clone()?;
        let index = state.block_index(&self.document)?;
        let items = self.wiki_items();
        let layout = self.layout.clone()?;
        let text_len = self.document.text_of_cached(index).len();
        let caret = layout.caret_rect(super::document::Cursor::new(
            index,
            (state.anchor + 2 + state.query.len()).min(text_len),
        ))?;
        let anchor = MenuAnchor {
            x: f32::from(caret.left()),
            top: f32::from(caret.top()),
            bottom: f32::from(caret.bottom()),
        };
        let height = (items.len() as f32 * WIKI_ROW_HEIGHT + 8.0).min(menus::MENU_MAX_HEIGHT);
        let viewport = self.doc_viewport();
        let (left, top) = menus::place_caret_menu(anchor, (WIKI_MENU_WIDTH, height), viewport);
        let mut card = self.card_sized(left, top, WIKI_MENU_WIDTH, height);
        let bg_hover = self.options.bg_hover;
        let mut inner = div().flex().flex_col();
        if items.is_empty() {
            inner = inner.child(self.empty_row("No matching notes"));
        }
        for (row_index, item) in items.iter().enumerate() {
            let active = row_index == state.active.min(items.len().saturating_sub(1));
            let label = item.label();
            let detail = item.detail();
            let mut row = div()
                .id(("wiki-row", row_index))
                .h(px(WIKI_ROW_HEIGHT))
                .flex_none()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(1.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(move |this| this.bg(bg_hover));
            if active {
                row = row.bg(self.options.bg_hover);
            }
            row = row.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(17.0))
                    .text_color(self.options.text_1)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(SharedString::from(label)),
            );
            if let Some(detail) = detail {
                row = row.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(15.0))
                        .text_color(self.options.text_3)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(SharedString::from(detail)),
                );
            }
            let item = item.clone();
            row = row
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(menu) = &mut this.wiki_menu {
                        if menu.active != row_index {
                            menu.active = row_index;
                            cx.notify();
                        }
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.apply_wiki_item(item.clone(), cx);
                }));
            inner = inner.child(row);
        }
        card = card.child(inner);
        Some(card.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Image hover controls + alt field
    // -------------------------------------------------------------------------------------

    fn image_layout_rect(&self, block_id: &str) -> Option<(usize, Bounds<gpui::Pixels>)> {
        let layout = self.layout.as_ref()?;
        let index = self.document.block_index(block_id)?;
        let block = layout.block(index)?;
        let image = layout.image_rect(block)?;
        Some((index, image))
    }

    fn build_image_controls(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let block_id = self.hover_image.clone()?;
        let (index, image) = self.image_layout_rect(&block_id)?;
        let controls_width = IMAGE_BTN * 3.0 + 8.0;
        let left = f32::from(image.left()) + f32::from(image.size.width) - controls_width - 6.0;
        let top = f32::from(image.top()) + 6.0;
        let (left, top) = self.layer_point(left, top);
        let white = gpui::white();
        let mut row = div()
            .id("image-controls")
            .absolute()
            .left(px(left))
            .top(px(top))
            .flex()
            .gap(px(4.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (key, icon_name) in [
            ("img-expand", Icon::ExpandIcon),
            ("img-alt", Icon::PencilIcon),
            ("img-replace", Icon::Refresh),
        ] {
            let button = div()
                .id(key)
                .w(px(IMAGE_BTN))
                .h(px(IMAGE_BTN))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .bg(gpui::rgba(0x0000008c))
                .cursor_pointer()
                .hover(move |this| this.bg(gpui::rgba(0x000000c0)))
                .child(icon(icon_name, 14.0, white))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            let button = match key {
                "img-expand" => {
                    button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_image_lightbox(index, window, cx);
                    }))
                }
                "img-alt" => {
                    button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.begin_alt_edit(index, window, cx);
                    }))
                }
                _ => button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let block_id = this.document.block(index).map(|block| block.id.clone());
                    if let Some(block_id) = block_id {
                        this.start_image_picker(super::ImagePick::Replace { block_id }, cx);
                    }
                })),
            };
            row = row.child(button);
        }
        Some(row.into_any_element())
    }

    fn build_alt_field(&mut self) -> Option<AnyElement> {
        let input = self.alt_edit.as_ref()?.input.clone();
        let block_id = self.alt_edit.as_ref()?.block_id.clone();
        let (_, image) = self.image_layout_rect(&block_id)?;
        let width = f32::from(image.size.width).clamp(240.0, 560.0);
        let height = 36.0;
        let (left, top) =
            self.layer_point(f32::from(image.left()), f32::from(image.bottom()) + 6.0);
        self.alt_rect_local = Some((left, top, left + width, top + height));
        Some(
            div()
                .id("image-alt-field")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .border_1()
                .border_color(self.options.accent)
                .bg(self.options.bg_paper)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().flex_1().min_w_0().child(input))
                .into_any_element(),
        )
    }

    // -------------------------------------------------------------------------------------
    // Table hover controls (TableBlock.tsx toolbar + the two add strips)
    // -------------------------------------------------------------------------------------

    fn build_table_controls(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let block_id = self.hover_table.clone()?;
        let layout = self.layout.clone()?;
        let index = self.document.block_index(&block_id)?;
        let block = layout.block(index)?;
        let grid = layout.table_grid_rect(block)?;
        let table = self.document.table_data(index)?.clone();
        let header_row = table.header_row.unwrap_or(false);
        let header_column = table.header_column.unwrap_or(false);

        let viewport = self.doc_viewport();
        let grid_left = f32::from(grid.left());
        let grid_right = f32::from(grid.right());
        // The toolbar sits entirely over the grid's horizontal span so the pointer can travel onto
        // it without leaving the table's hover envelope.
        let width = (grid_right - grid_left).clamp(180.0, 460.0);
        let mut left = grid_right - width;
        left = left
            .max(grid_left)
            .max(viewport.left + menus::MENU_VIEWPORT_MARGIN)
            .min(viewport.right - width - menus::MENU_VIEWPORT_MARGIN);
        let mut top = f32::from(grid.top()) - TABLE_TOOLBAR_HEIGHT - 4.0;
        if top < viewport.top + menus::MENU_VIEWPORT_MARGIN {
            top = f32::from(grid.bottom()) + 4.0;
        }
        let (layer_left, layer_top) = self.layer_point(left, top);
        let mut bar = div()
            .id("table-toolbar")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .h(px(TABLE_TOOLBAR_HEIGHT))
            .w(px(width))
            .px(px(4.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(self.options.bg_paper)
            .shadow(self.floating_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

        let buttons: [(&'static str, &'static str, TableAction, bool); 4] = [
            (
                "table-header-row",
                "Header row",
                TableAction::ToggleHeaderRow,
                header_row,
            ),
            (
                "table-header-column",
                "Header column",
                TableAction::ToggleHeaderColumn,
                header_column,
            ),
            (
                "table-delete-row",
                "Delete row",
                TableAction::DeleteRow,
                false,
            ),
            (
                "table-delete-column",
                "Delete column",
                TableAction::DeleteColumn,
                false,
            ),
        ];
        for (button_index, (id, label, action, active)) in buttons.into_iter().enumerate() {
            if button_index == 2 {
                bar = bar.child(
                    div()
                        .w(px(1.0))
                        .h(px(18.0))
                        .mx(px(2.0))
                        .flex_none()
                        .bg(self.options.line),
                );
            }
            let hover_bg = self.options.bg_hover;
            let mut button = div()
                .id(id)
                .flex_1()
                .h(px(26.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .whitespace_nowrap()
                .text_size(px(12.0))
                .text_color(if active {
                    self.options.text_1
                } else {
                    self.options.text_2
                })
                .cursor_pointer()
                .hover(move |this| this.bg(hover_bg));
            if active {
                button = button.bg(self.options.bg_hover);
            }
            bar = bar.child(button.child(label).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.run_table_action(index, action, cx);
                },
            )));
        }

        // The strips: `+` along the bottom edge (add row) and the right edge (add column).
        let mut controls = div().absolute().inset_0();
        controls = controls.child(bar);
        let add_bg = self.options.bg_selected;
        let hover_bg = self.options.bg_hover;
        let (row_left, row_top) =
            self.layer_point(f32::from(grid.left()), f32::from(grid.bottom()) + 2.0);
        controls = controls.child(
            div()
                .id("table-add-row")
                .absolute()
                .left(px(row_left))
                .top(px(row_top))
                .w(grid.size.width)
                .h(px(TABLE_ADD_STRIP))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .bg(add_bg)
                .cursor_pointer()
                .hover(move |this| this.bg(hover_bg))
                .text_size(px(12.0))
                .text_color(self.options.text_3)
                .child("+")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.run_table_action(index, TableAction::AddRow, cx);
                })),
        );
        let (column_left, column_top) =
            self.layer_point(f32::from(grid.right()) + 2.0, f32::from(grid.top()));
        controls = controls.child(
            div()
                .id("table-add-column")
                .absolute()
                .left(px(column_left))
                .top(px(column_top))
                .w(px(TABLE_ADD_STRIP))
                .h(grid.size.height)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .bg(add_bg)
                .cursor_pointer()
                .hover(move |this| this.bg(hover_bg))
                .text_size(px(12.0))
                .text_color(self.options.text_3)
                .child("+")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.run_table_action(index, TableAction::AddColumn, cx);
                })),
        );
        Some(controls.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // ⌘K link card
    // -------------------------------------------------------------------------------------

    fn build_link_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.link_editor.as_ref()?;
        let existing = state.existing;
        let input = state.input.clone();
        let block_id = state.block_id.clone();
        let range = state.range.clone();
        let layout = self.layout.clone()?;
        let index = self.document.block_index(&block_id)?;
        let caret = layout.caret_rect(super::document::Cursor::new(index, range.start))?;
        let anchor = MenuAnchor {
            x: f32::from(caret.left()),
            top: f32::from(caret.top()),
            bottom: f32::from(caret.bottom()),
        };
        let height = if existing { 76.0 } else { 46.0 };
        let viewport = self.doc_viewport();
        let (left, top) = menus::place_caret_menu(anchor, (LINK_CARD_WIDTH, height), viewport);
        let card = self.card_sized(left, top, LINK_CARD_WIDTH, height);
        self.link_rect_local = self.menu_rect_local.take();

        let mut inner = div().flex().flex_col().gap(px(4.0));
        inner = inner.child(
            div()
                .h(px(30.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(self.options.accent)
                .bg(self.options.bg_paper)
                .child(div().flex_1().min_w_0().child(input)),
        );
        if existing {
            let hover_bg = self.options.bg_hover;
            let text_2 = self.options.text_2;
            let text_1 = self.options.text_1;
            let mut row = div().flex().items_center().gap(px(2.0)).h(px(26.0));
            row = row.child(
                div()
                    .id("link-card-open")
                    .h(px(26.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .text_size(px(13.0))
                    .text_color(text_1)
                    .cursor_pointer()
                    .hover(move |this| this.bg(hover_bg))
                    .child("Open")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_link_card(window, cx);
                    })),
            );
            row = row.child(
                div()
                    .id("link-card-remove")
                    .h(px(26.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .text_size(px(13.0))
                    .text_color(text_2)
                    .cursor_pointer()
                    .hover(move |this| this.bg(hover_bg))
                    .child("Remove link")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.remove_link_card(window, cx);
                    })),
            );
            inner = inner.child(row);
        }
        Some(card.child(inner).into_any_element())
    }
    /// Open the block menu on an explicit id list (the selection toolbar's drill-downs).
    fn open_block_menu_for_targets(
        &mut self,
        ids: Vec<String>,
        page: BlockMenuPage,
        anchor: MenuAnchor,
    ) {
        if ids.is_empty() {
            return;
        }
        self.block_menu = Some(super::BlockMenuState {
            target_ids: ids,
            page,
            anchor,
            active: 0,
        });
        self.slash = None;
    }

    /// Run one block-menu row action.
    pub(super) fn run_block_menu_action(
        &mut self,
        action: BlockMenuAction,
        cx: &mut Context<Self>,
    ) {
        let ids = self.block_menu_ids();
        match action {
            BlockMenuAction::AddBelow => {
                self.close_block_menu();
                if let Some(id) = ids.first() {
                    let id = id.clone();
                    self.add_block_below(&id, cx);
                }
            }
            BlockMenuAction::MoveUp => self.move_block_targets(&ids, -1, cx),
            BlockMenuAction::MoveDown => self.move_block_targets(&ids, 1, cx),
            BlockMenuAction::Duplicate => self.duplicate_block_targets(&ids, false, cx),
            BlockMenuAction::Delete => self.delete_block_targets(&ids, cx),
            BlockMenuAction::OpenTurnInto => {
                if let Some(menu) = &mut self.block_menu {
                    menu.page = BlockMenuPage::Turn;
                    menu.active = 0;
                }
                cx.notify();
            }
            BlockMenuAction::OpenColor => {
                if let Some(menu) = &mut self.block_menu {
                    menu.page = BlockMenuPage::Color;
                    menu.active = 0;
                }
                cx.notify();
            }
            BlockMenuAction::Back => {
                if let Some(menu) = &mut self.block_menu {
                    menu.page = BlockMenuPage::Main;
                    menu.active = 0;
                }
                cx.notify();
            }
            BlockMenuAction::TurnInto(block_type) => {
                self.turn_block_targets_into(&ids, block_type, cx);
            }
        }
    }
}

/// A flat toolbar button (`.tb-btn`): 24x22 minimum, 5px radius, hover wash.
fn toolbar_button(id: &'static str, hover_bg: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .min_w(px(24.0))
        .h(px(22.0))
        .px(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(move |this| this.bg(hover_bg))
}

/// The little "A" swatch the block menu's colour row shows.
fn color_swatch_icon(options: &BlockEditorOptions, color: gn_core::block_model::BlockColor) -> Div {
    let (ink, wash) = swatch_colors(options, color);
    div()
        .w(px(20.0))
        .h(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .border_1()
        .border_color(options.line)
        .bg(wash)
        .text_color(ink)
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child("A")
}

/// The text ink + background wash for one palette option (Default = body ink on paper).
fn swatch_colors(
    options: &BlockEditorOptions,
    color: gn_core::block_model::BlockColor,
) -> (Hsla, Hsla) {
    match menus::note_color_index(color) {
        Some(index) if color.is_background() => (options.text_1, options.note_color_bgs[index]),
        Some(index) => (options.note_colors[index], options.bg_paper),
        None => (options.text_1, options.bg_paper),
    }
}
