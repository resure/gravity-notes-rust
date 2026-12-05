//! The floating surfaces: the pass-2 slash menu, block actions menu and block-selection toolbar;
//! the pass-3 `[[` note picker, image/table hover controls and the ⌘K link card; the pass-4
//! code-block language/Copy pill, language picker, wiki-link tip and Copy toast; and the pass-5
//! callout-kind picker, ordinary-link tip, heading-anchor editor and image resize grip.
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
    AnyElement, Bounds, ClickEvent, CursorStyle, Div, ElementId, Hsla, IntoElement, MouseButton,
    SharedString, Stateful, TextRun, Window, div, point, prelude::*, px, rgb, rgba, size, white,
};

use super::callout;
use super::code;
use super::menus::{
    self, BlockMenuAction, BlockMenuPage, BlockMenuRow, ColorOption, MENU_WIDTH, MenuAnchor,
    TOOLBAR_HEIGHT,
};
use super::styles;
use super::tip::{self, TipAnchor, TipContent};
use super::{BlockEditor, BlockEditorOptions, TableAction, TipEditKind, TipEditState};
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
/// `.anchor-editor input { width: 220px }` and the card's `padding: 4px 8px`.
const ANCHOR_EDITOR_INPUT_WIDTH: f32 = 220.0;
const ANCHOR_EDITOR_PAD_X: f32 = 8.0;
/// The card's height: 4px padding + the 24px field row + 4px.
const ANCHOR_EDITOR_HEIGHT: f32 = 32.0;
/// `.link-tip-href { max-width: 240px }`; `.wiki-tip { padding: 4px }`.
const URL_TIP_HREF_MAX: f32 = 240.0;
const URL_TIP_HREF_PAD_X: f32 = 14.0;

/// The callout picker's height: `.picker-menu { padding: 6px }` +
/// `.picker-list { max-height: 260px }` of 32px rows (it has no filter row).
fn callout_picker_height(rows: usize) -> f32 {
    2.0 * code::PICKER_PADDING
        + (rows as f32 * code::PICKER_ROW_HEIGHT).min(code::PICKER_LIST_MAX_HEIGHT)
}

/// The anchor editor's measured width: the `#` prefix plus the fixed 220px field, inside the
/// card's 8px side padding.
fn anchor_editor_width(window: &mut Window) -> f32 {
    let family = SharedString::new_static(crate::theme::UI_FONT);
    2.0 * ANCHOR_EDITOR_PAD_X
        + ui_text_width(window, "#", 14.0, &family)
        + ANCHOR_EDITOR_INPUT_WIDTH
}

/// The ordinary-link tip's measured width: the URL label (capped at `.link-tip-href`'s 240px) plus
/// Open / Edit / Unlink and the wrapper's padding/gaps.
fn url_tip_width(window: &mut Window, href: &str) -> f32 {
    let family = SharedString::new_static(crate::theme::UI_FONT);
    let label = ui_text_width(window, href, tip::TIP_FONT_SIZE, &family).min(URL_TIP_HREF_MAX)
        + URL_TIP_HREF_PAD_X;
    let buttons: f32 = ["Open", "Edit", "Unlink"]
        .iter()
        .map(|text| {
            ui_text_width(window, text, tip::TIP_FONT_SIZE, &family) + 2.0 * tip::TIP_BUTTON_PAD_X
        })
        .sum();
    2.0 * tip::TIP_PADDING + label + buttons + 3.0 * tip::TIP_ROW_GAP
}
/// The table hover toolbar's height (`TableBlock` `.table-toolbar button { height: 26px }` + padding).
const TABLE_TOOLBAR_HEIGHT: f32 = 34.0;
/// The table add strips (`-column` 16px wide, `-row` 16px tall).
const TABLE_ADD_STRIP: f32 = 16.0;

/// The selection toolbar's width (turn-into, colour, divider, duplicate, delete — `.sel-toolbar`).
const TOOLBAR_WIDTH: f32 = 132.0;

impl BlockEditor {
    /// Build the deferred overlay layer for this frame, or nothing when no floating surface is up.
    pub(super) fn build_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut layer = div().absolute().inset_0();
        let mut anything = false;
        self.menu_rect_local = None;
        self.tip_rect_local = None;
        self.url_tip_rect_local = None;
        self.anchor_rect_local = None;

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
        // The hover surfaces sit under the menus: the code block's language/Copy pill, image
        // controls, the alt field, the table add/remove controls and the ⌘K link card.
        if let Some(toolbar) = self.build_code_toolbar(window, cx) {
            layer = layer.child(toolbar);
            anything = true;
        }
        // The resize grip lives with the image's hover controls: the image frame reveals both.
        if self.hover_image.is_some() || self.image_resize.is_some() {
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
        if self.language_picker.is_some() {
            if let Some(card) = self.build_language_picker(window, cx) {
                layer = layer.child(card);
                anything = true;
            }
        }
        if self.callout_picker.is_some() {
            if let Some(card) = self.build_callout_picker(cx) {
                layer = layer.child(card);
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
        if self.link_tip.is_some() {
            if let Some(tip) = self.build_wiki_tip(window, cx) {
                layer = layer.child(tip);
                anything = true;
            }
        }
        if self.url_tip.is_some() {
            if let Some(tip) = self.build_url_tip(window, cx) {
                layer = layer.child(tip);
                anything = true;
            }
        }
        if self.anchor_edit.is_some() {
            if let Some(card) = self.build_anchor_editor(window) {
                layer = layer.child(card);
                anything = true;
            }
        }
        // The toast is above everything, like the original's `z-index: 2000` feedback.
        if let Some(toast) = self.build_toast() {
            layer = layer.child(toast);
            anything = true;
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
            // `.gn-block-editor .menu-item { letter-spacing: -0.003em }` — rows are 13px, and the
            // hint/description children inherit it exactly like the CSS.
            .letter_spacing(crate::theme::track(
                crate::theme::TRACK_CHROME,
                crate::theme::FS_MENU,
            ))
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
            // `.gn-block-editor .menu-section { letter-spacing: 0.005em }` at 11px.
            .letter_spacing(crate::theme::track(
                crate::theme::TRACK_LABEL,
                crate::theme::FS_LABEL,
            ))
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
        let heading_anchor = self.block_menu_heading_anchor();
        let height = menus::block_menu_height(
            state.page,
            current_type,
            current_color,
            heading_anchor.as_deref(),
        );
        let viewport = self.doc_viewport();
        let (left, top) =
            menus::place_anchored_menu(state.anchor, (MENU_WIDTH, height), viewport, 32.0);
        let mut card = self.card(left, top, height);

        match state.page {
            BlockMenuPage::Main | BlockMenuPage::Turn => {
                let rows = menus::block_menu_rows(
                    state.page,
                    current_type,
                    current_color,
                    heading_anchor.as_deref(),
                );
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
                            let row_element = if matches!(action, BlockMenuAction::EditAnchor) {
                                // The original's `anchor` row leads with a plain `#` span.
                                self.row_with_leading(
                                    ("block-menu-row", index),
                                    div()
                                        .text_color(self.options.text_3)
                                        .text_size(px(13.0))
                                        .child("#")
                                        .into_any_element(),
                                    label.clone(),
                                    hint.clone().map(SharedString::from),
                                    index == active_index,
                                    *checked,
                                )
                            } else if matches!(action, BlockMenuAction::OpenColor) {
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
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.run_block_menu_action(action, window, cx)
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
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.run_block_menu_action(BlockMenuAction::Back, window, cx)
                        },
                    )),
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
                // `.wiki-suggest-menu .menu-item` is a menu item: -0.003em, inherited by the
                // description line below it.
                .letter_spacing(crate::theme::track(
                    crate::theme::TRACK_CHROME,
                    crate::theme::FS_MENU,
                ))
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
    // Code block hover toolbar (`Block.tsx` `.code-wrap:hover .code-toolbar`)
    // -------------------------------------------------------------------------------------

    /// The floating language / Copy pill at a fence's top-right corner. Shown while the pointer is
    /// over the code box (the CSS `:hover` half) or while that block's language picker is open (the
    /// `:focus-within` half — the picker hangs off the language button).
    fn build_code_toolbar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let block_id = self.hover_code.clone().or_else(|| {
            self.language_picker
                .as_ref()
                .map(|picker| picker.block_id.clone())
        })?;
        let layout = self.layout.clone()?;
        let index = self.document.block_index(&block_id)?;
        let block = layout.block(index)?;
        if block.block_type != BlockType::Code {
            return None;
        }
        let language = self
            .document
            .block(index)
            .and_then(|block| block.language.clone());
        let label = code::language_label(language.as_deref());

        let hover_bg = self.options.bg_hover;
        let text_3 = self.options.text_3;
        let text_1 = self.options.text_1;
        let mut pill = div()
            .id("code-toolbar")
            .absolute()
            .h(px(code::TOOLBAR_LINE_HEIGHT
                + 2.0 * code::TOOLBAR_BUTTON_PAD_Y
                + 2.0 * code::TOOLBAR_PADDING))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(code::TOOLBAR_GAP))
            .p(px(code::TOOLBAR_PADDING))
            .rounded(px(code::TOOLBAR_RADIUS))
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .font_family(self.options.font_family.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

        let language_button = toolbar_text_button(
            "code-lang",
            label.clone(),
            code::TOOLBAR_FONT_SIZE,
            code::TOOLBAR_LINE_HEIGHT,
            text_3,
            text_1,
            hover_bg,
        );
        let copy_button = toolbar_text_button(
            "code-copy",
            code::COPY_LABEL.to_string(),
            code::TOOLBAR_FONT_SIZE,
            code::TOOLBAR_LINE_HEIGHT,
            text_3,
            text_1,
            hover_bg,
        );

        // The pill is right-aligned in the code box (`.code-toolbar { top: 6px; right: 6px }`), so
        // its x is derived from the measured buttons: no layout pass is needed to place it.
        let pill_width = 2.0 * code::TOOLBAR_PADDING
            + ui_text_width(
                window,
                &label,
                code::TOOLBAR_FONT_SIZE,
                &self.options.font_family,
            )
            + ui_text_width(
                window,
                code::COPY_LABEL,
                code::TOOLBAR_FONT_SIZE,
                &self.options.font_family,
            )
            + 4.0 * code::TOOLBAR_BUTTON_PAD_X
            + code::TOOLBAR_GAP;
        let right = f32::from(layout.text_right()) - code::TOOLBAR_INSET;
        let left = right - pill_width;
        let top = f32::from(block.top) + code::TOOLBAR_INSET;
        let (layer_left, layer_top) = self.layer_point(left, top);
        pill = pill
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(pill_width));

        let language_anchor = MenuAnchor {
            x: left + code::TOOLBAR_PADDING,
            top,
            bottom: top + code::TOOLBAR_LINE_HEIGHT + 2.0 * code::TOOLBAR_BUTTON_PAD_Y,
        };
        pill = pill.child(language_button.on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                this.open_language_picker(index, language_anchor, String::new(), cx);
                this.focus_handle.focus(window);
            },
        )));
        pill = pill.child(copy_button.on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                this.copy_code_block(index, false, cx);
                this.focus_handle.focus(window);
            },
        )));
        Some(pill.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Code block language picker (`PickerMenu.tsx` from `onPickLanguage`)
    // -------------------------------------------------------------------------------------

    fn build_language_picker(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.language_picker.clone()?;
        let layout = self.layout.clone()?;
        let index = self.document.block_index(&picker.block_id)?;
        if layout.block(index).is_none() {
            return None;
        }
        let current = self
            .document
            .block(index)
            .and_then(|block| block.language.clone())
            .unwrap_or_default();
        let items = self.language_picker_items();
        let height = code::picker_height(items.len());
        let viewport = self.doc_viewport();
        let (left, top) = code::place_picker(
            (picker.anchor.x, picker.anchor.top, picker.anchor.bottom),
            (code::PICKER_WIDTH, height),
            viewport,
        );
        let (layer_left, layer_top) = self.layer_point(left, top);
        self.menu_rect_local = Some((
            layer_left,
            layer_top,
            layer_left + code::PICKER_WIDTH,
            layer_top + height,
        ));

        let accent = self.options.accent;
        let line = self.options.line;
        let text_4 = self.options.text_4;
        // The filter row: the original focuses a real input; the port keeps the editor's focus and
        // routes typed characters into the query (see `insert_into_language_filter`).
        let query = picker.query.clone();
        let filter = div()
            .flex_none()
            .h(px(code::PICKER_FILTER_HEIGHT))
            .mb(px(code::PICKER_FILTER_GAP))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(accent)
            .text_size(px(tip::TIP_FONT_SIZE))
            .child(if query.is_empty() {
                div()
                    .text_color(text_4)
                    .child("Search languages")
                    .into_any_element()
            } else {
                div()
                    .text_color(self.options.text_1)
                    .child(query.clone())
                    .into_any_element()
            });
        let mut list = div()
            .id("language-picker-list")
            .flex()
            .flex_col()
            .max_h(px(code::PICKER_LIST_MAX_HEIGHT))
            .overflow_y_scroll();
        if items.is_empty() {
            list = list.child(
                div()
                    .flex_none()
                    .h(px(code::PICKER_EMPTY_HEIGHT))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .text_color(self.options.text_3)
                    .child("No match"),
            );
        }
        let hover_bg = self.options.bg_hover;
        let text_1 = self.options.text_1;
        let text_3 = self.options.text_3;
        let active_index = picker.active.min(items.len().saturating_sub(1));
        for (row_index, option) in items.iter().enumerate() {
            let active = row_index == active_index;
            let is_current = option.token == current;
            let mut row = language_row(
                row_index,
                option.label,
                is_current,
                active,
                hover_bg,
                text_1,
                text_3,
            );
            let value = code::language_value(option);
            row = row.on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(picker) = &mut this.language_picker {
                    if picker.active != row_index {
                        picker.active = row_index;
                        cx.notify();
                    }
                }
            }));
            let value = value.clone();
            row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.apply_language(value.clone(), cx);
                this.focus_handle.focus(window);
            }));
            list = list.child(row);
        }

        let card = div()
            .id("language-picker")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(code::PICKER_WIDTH))
            .max_h(px(menus::MENU_MAX_HEIGHT))
            .flex()
            .flex_col()
            .p(px(code::PICKER_PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(line)
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .text_color(self.options.text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(13.0))
            .line_height(px(17.0))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        Some(card.child(filter).child(list).into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Callout-kind picker (`PickerMenu.tsx` from `onPickCalloutKind`)
    // -------------------------------------------------------------------------------------

    fn build_callout_picker(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.callout_picker.clone()?;
        let layout = self.layout.clone()?;
        let index = self.document.block_index(&picker.block_id)?;
        if layout.block(index).is_none() {
            return None;
        }
        // `current` in the original is `calloutKind ?? 'note'`: an unset kind reads as Note.
        let current = self
            .document
            .block(index)
            .and_then(|block| block.callout_kind.clone())
            .unwrap_or_else(|| "note".to_string());
        let items = self.callout_picker_items();
        if items.is_empty() {
            return None;
        }
        let height = callout_picker_height(items.len());
        let viewport = self.doc_viewport();
        let (left, top) = code::place_picker(
            (picker.anchor.x, picker.anchor.top, picker.anchor.bottom),
            (code::PICKER_WIDTH, height),
            viewport,
        );
        let (layer_left, layer_top) = self.layer_point(left, top);
        self.menu_rect_local = Some((
            layer_left,
            layer_top,
            layer_left + code::PICKER_WIDTH,
            layer_top + height,
        ));

        let line = self.options.line;
        let hover_bg = self.options.bg_hover;
        let text_1 = self.options.text_1;
        let text_3 = self.options.text_3;
        let current_index = callout::current_index(&items, Some(current.as_str()));
        let active_index = picker.active.min(items.len().saturating_sub(1));
        let mut list = div()
            .id("callout-picker-list")
            .flex()
            .flex_col()
            .max_h(px(code::PICKER_LIST_MAX_HEIGHT))
            .overflow_y_scroll();
        for (row_index, item) in items.iter().enumerate() {
            let mut row = div()
                .id(("callout-row", row_index))
                .flex_none()
                .h(px(code::PICKER_ROW_HEIGHT))
                .px(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(11.0))
                .rounded(px(7.0))
                // `.gn-block-editor .menu-item { letter-spacing: -0.003em }`.
                .letter_spacing(crate::theme::track(
                    crate::theme::TRACK_CHROME,
                    crate::theme::FS_MENU,
                ))
                .cursor_pointer()
                .text_color(text_1)
                .hover(move |this| this.bg(hover_bg));
            if row_index == active_index {
                row = row.bg(hover_bg);
            }
            row = row.child(
                div()
                    .flex_none()
                    .w(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.0))
                    .child(item.icon),
            );
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(item.label),
            );
            if row_index == current_index {
                row = row.child(div().flex_none().child(glyph("TickIcon", 16.0, text_3)));
            }
            row = row.on_mouse_move(cx.listener(move |this, _, _, cx| {
                if let Some(picker) = &mut this.callout_picker {
                    if picker.active != row_index {
                        picker.active = row_index;
                        cx.notify();
                    }
                }
            }));
            let value = item.value;
            row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.apply_callout_kind(value, cx);
                this.focus_handle.focus(window);
            }));
            list = list.child(row);
        }

        let card = div()
            .id("callout-picker")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(code::PICKER_WIDTH))
            .max_h(px(menus::MENU_MAX_HEIGHT))
            .flex()
            .flex_col()
            .p(px(code::PICKER_PADDING))
            .rounded(px(12.0))
            .border_1()
            .border_color(line)
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .text_color(text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(13.0))
            .line_height(px(17.0))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        Some(card.child(list).into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Wiki-link tip (`WikiLinkTip.tsx` + Editor.tsx's tip render)
    // -------------------------------------------------------------------------------------

    fn build_wiki_tip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tip = self.link_tip.clone()?;
        let rows = self.tip_note_rows(cx);
        let content = match &self.tip_edit {
            Some(TipEditState::Text { .. }) => TipContent::EditText,
            Some(TipEditState::Note { .. }) => TipContent::ChangeNote(rows.len()),
            None => TipContent::Actions,
        };
        let actions_width = tip_actions_width(window);
        let width = content.width(actions_width);
        let height = content.height();
        let viewport = self.doc_viewport();
        let placement = tip::place_tip(
            TipAnchor {
                x: tip.x,
                top: tip.top,
                bottom: tip.bottom,
            },
            (width, height),
            viewport,
        );
        let (layer_left, layer_top) = self.layer_point(placement.left, placement.top);
        self.tip_rect_local = Some((
            layer_left,
            layer_top,
            layer_left + width,
            layer_top + placement.max_height,
        ));
        let line = self.options.line;
        let mut card = div()
            .id("wiki-tip")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(width))
            .max_h(px(placement.max_height))
            .flex()
            .p(px(tip::TIP_PADDING))
            .overflow_y_scroll()
            .rounded(px(12.0))
            .border_1()
            .border_color(line)
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .text_color(self.options.text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(tip::TIP_FONT_SIZE))
            .line_height(px(tip::TIP_LINE_HEIGHT))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(Self::on_tip_field_key));

        match &self.tip_edit {
            Some(TipEditState::Text { input }) => {
                let input = input.clone();
                card = card.items_start();
                let field = tip_field(tip::TIP_TEXT_WIDTH, input, &self.options);
                card = card.child(field);
            }
            Some(TipEditState::Note { input, index }) => {
                let input = input.clone();
                card = card.flex_col().items_start();
                let active = (*index).min(rows.len().saturating_sub(1));
                let mut search = div()
                    .w(px(tip::TIP_SEARCH_WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(4.0));
                search = search.child(tip_field(tip::TIP_SEARCH_WIDTH, input, &self.options));
                let hover_bg = self.options.bg_hover;
                let text_3 = self.options.text_3;
                let mut list = div().id("wiki-tip-options").flex().flex_col();
                for (row_index, item) in rows.iter().enumerate() {
                    let label = tip::suggestion_label(item);
                    let detail = tip::suggestion_detail(item);
                    let selected = row_index == active;
                    let mut row = div()
                        .id(("wiki-tip-option", row_index))
                        .flex_none()
                        .h(px(tip::TIP_OPTION_HEIGHT))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(move |this| this.bg(hover_bg));
                    if selected {
                        row = row.bg(self.options.bg_hover);
                    }
                    row = row.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .child(SharedString::from(label)),
                    );
                    if let Some(detail) = detail {
                        row = row.child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .text_color(text_3)
                                .child(SharedString::from(detail)),
                        );
                    }
                    row = row.on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(TipEditState::Note { index, .. }) = &mut this.tip_edit {
                            if *index != row_index {
                                *index = row_index;
                                cx.notify();
                            }
                        }
                    }));
                    let item = item.clone();
                    row = row.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                            this.pick_tip_note(item.clone(), cx);
                            this.focus_handle.focus(window);
                        }),
                    );
                    list = list.child(row);
                }
                if rows.is_empty() {
                    list = list.child(
                        div()
                            .flex_none()
                            .h(px(tip::TIP_OPTION_HEIGHT))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .text_color(self.options.text_3)
                            .child("No matching notes"),
                    );
                }
                search = search.child(list);
                card = card.child(search);
            }
            None => {
                // Open / Change note / Edit text / Unlink, in the original's DOM order.
                card = card.flex_row().items_center().gap(px(tip::TIP_ROW_GAP));
                let open_tip = tip.clone();
                card = card.child(
                    tip_text_button("wiki-tip-open", "Open", false, &self.options).on_click(
                        cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            let _ = &open_tip;
                            this.open_link_tip(cx);
                        }),
                    ),
                );
                card = card.child(
                    tip_text_button("wiki-tip-change", "Change note", false, &self.options)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_tip_edit(TipEditKind::Note, window, cx);
                        })),
                );
                card = card.child(
                    tip_text_button("wiki-tip-edit", "Edit text", false, &self.options).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_tip_edit(TipEditKind::Text, window, cx);
                        }),
                    ),
                );
                let unlink_tip = tip.clone();
                card = card.child(
                    tip_text_button("wiki-tip-unlink", "Unlink", false, &self.options).on_click(
                        cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            let literal = tip::unlink_literal(&unlink_tip.inner);
                            this.replace_wiki_link(&literal, cx);
                        }),
                    ),
                );
            }
        }
        Some(card.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Ordinary `[text](url)` tip (the original's `anchorTip`) and the heading anchor editor
    // -------------------------------------------------------------------------------------

    /// The ordinary-link tip: the URL plus Open / Edit / Unlink, hanging under the link exactly as
    /// the wiki tip hangs under its chip.
    fn build_url_tip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tip = self.url_tip.clone()?;
        let width = url_tip_width(window, &tip.href);
        let height = tip::TIP_ACTIONS_HEIGHT;
        let placement = tip::place_tip(
            TipAnchor {
                x: tip.x,
                top: tip.top,
                bottom: tip.bottom,
            },
            (width, height),
            self.doc_viewport(),
        );
        let (layer_left, layer_top) = self.layer_point(placement.left, placement.top);
        self.url_tip_rect_local = Some((
            layer_left,
            layer_top,
            layer_left + width,
            layer_top + placement.max_height,
        ));
        let mut card = div()
            .id("url-tip")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(width))
            .max_h(px(placement.max_height))
            .flex()
            .items_center()
            .gap(px(tip::TIP_ROW_GAP))
            .p(px(tip::TIP_PADDING))
            .overflow_y_scroll()
            .rounded(px(12.0))
            .border_1()
            .border_color(self.options.line)
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .text_color(self.options.text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(tip::TIP_FONT_SIZE))
            .line_height(px(tip::TIP_LINE_HEIGHT))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        // `.link-tip-href`: the URL itself, capped and ellipsised (a full URL is a tooltip's job
        // in the browser; here the row has to stay one line).
        card = card.child(
            div()
                .flex_none()
                .max_w(px(URL_TIP_HREF_MAX))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .px(px(8.0))
                .py(px(tip::TIP_BUTTON_PAD_Y))
                .text_color(self.options.text_2)
                .child(SharedString::from(tip.href.clone())),
        );
        card = card.child(
            tip_text_button("url-tip-open", "Open", false, &self.options).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.open_url_tip_link(cx);
                },
            )),
        );
        card = card.child(
            tip_text_button("url-tip-edit", "Edit", false, &self.options).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.edit_url_tip_link(window, cx);
                },
            )),
        );
        card = card.child(
            tip_text_button("url-tip-unlink", "Unlink", false, &self.options).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.remove_url_tip_link(cx);
                }),
            ),
        );
        Some(card.into_any_element())
    }

    /// The heading anchor editor (`AnchorEditor.tsx`): a `#` prefix and a 220px field in the
    /// original's small floating card. Enter saves (through `anchorSuffix`), Escape discards, a
    /// click elsewhere saves.
    fn build_anchor_editor(&mut self, window: &mut Window) -> Option<AnyElement> {
        let state = self.anchor_edit.as_ref()?;
        let input = state.input.clone();
        let anchor = state.anchor;
        let width = anchor_editor_width(window);
        let placement = tip::place_tip(anchor, (width, ANCHOR_EDITOR_HEIGHT), self.doc_viewport());
        let (layer_left, layer_top) = self.layer_point(placement.left, placement.top);
        self.anchor_rect_local = Some((
            layer_left,
            layer_top,
            layer_left + width,
            layer_top + ANCHOR_EDITOR_HEIGHT,
        ));
        let hash_color = self.options.text_4;
        let card = div()
            .id("anchor-editor")
            .absolute()
            .left(px(layer_left))
            .top(px(layer_top))
            .w(px(width))
            .h(px(ANCHOR_EDITOR_HEIGHT))
            .flex()
            .items_center()
            .px(px(ANCHOR_EDITOR_PAD_X))
            .py(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(self.options.line)
            .bg(self.options.bg_paper)
            .shadow(self.options.shadow_3.clone())
            .text_color(self.options.text_1)
            .font_family(crate::theme::UI_FONT)
            .text_size(px(13.0))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .text_color(hash_color)
                    .text_size(px(14.0))
                    .child("#"),
            )
            .child(
                div()
                    .w(px(ANCHOR_EDITOR_INPUT_WIDTH))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .child(input),
            );
        Some(card.into_any_element())
    }

    // -------------------------------------------------------------------------------------
    // Transient feedback toast (`.toast`; `onCopyCode`'s "Copied")
    // -------------------------------------------------------------------------------------

    fn build_toast(&self) -> Option<AnyElement> {
        let toast = self.toast.as_ref()?;
        let shadow = gpui::BoxShadow {
            color: rgba(0x0f0f0f2e).into(),
            offset: gpui::point(px(0.0), px(4.0)),
            blur_radius: px(12.0),
            spread_radius: px(0.0),
        };
        Some(
            div()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(24.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb(0x37352f))
                        .text_color(white())
                        .text_size(px(13.0))
                        .line_height(px(17.0))
                        .font_family(crate::theme::UI_FONT)
                        .shadow(vec![shadow])
                        .child(toast.message.clone()),
                )
                .into_any_element(),
        )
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
        // The resize grip (`.image-resize`): a 10px strip on the right edge, 20% down, 60% tall,
        // poking 3px past the frame. It is invisible until the frame is hovered — which is exactly
        // when this layer is built — and the drag is tracked by the editor's own mouse handlers, so
        // the strip only has to paint and give the pointer its shape.
        let grip_left =
            f32::from(image.right()) - (styles::IMAGE_RESIZE_WIDTH - styles::IMAGE_RESIZE_OFFSET);
        let grip_top =
            f32::from(image.top()) + f32::from(image.size.height) * styles::IMAGE_RESIZE_TOP;
        let grip_height = f32::from(image.size.height) * styles::IMAGE_RESIZE_HEIGHT;
        let (grip_left, grip_top) = self.layer_point(grip_left, grip_top);
        let ink = self.options.text_1;
        let mut controls = div().absolute().inset_0();
        controls = controls.child(row);
        controls = controls.child(
            div()
                .id("image-resize")
                .absolute()
                .left(px(grip_left))
                .top(px(grip_top))
                .w(px(styles::IMAGE_RESIZE_WIDTH))
                .h(px(grip_height))
                .rounded(px(styles::IMAGE_RESIZE_RADIUS))
                .bg(gpui::hsla(ink.h, ink.s, ink.l, styles::IMAGE_RESIZE_ALPHA))
                .cursor(CursorStyle::ResizeLeftRight),
        );
        Some(controls.into_any_element())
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
        window: &mut Window,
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
            BlockMenuAction::EditAnchor => self.open_anchor_editor_for_action(window, cx),
        }
    }

    /// The block menu's "Add anchor…"/"Edit anchor…" row: open the `{#id}` editor anchored to the
    /// heading's control (or to its words when the heading is not anchored yet), like
    /// `BlockMenu.tsx`'s `querySelector('.heading-anchor, .content')` rect.
    fn open_anchor_editor_for_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.block_menu_ids();
        self.block_menu = None;
        let Some(block_id) = ids.first().cloned() else {
            cx.notify();
            return;
        };
        let Some(index) = self.document.block_index(&block_id) else {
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
        let rect = layout.heading_anchor_rect(block).or_else(|| {
            let origin = block.text_origin(&layout);
            Some(Bounds::new(
                point(origin.x, block.top),
                size(px(160.0), block.height),
            ))
        });
        let Some(rect) = rect else {
            cx.notify();
            return;
        };
        let anchor = tip::TipAnchor {
            x: f32::from(rect.left()),
            top: f32::from(rect.top()),
            bottom: f32::from(rect.bottom()),
        };
        self.open_anchor_editor(index, anchor, window, cx);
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

// ---------------------------------------------------------------------------------------------
// Small element builders shared by the code toolbar and the wiki tip
// ---------------------------------------------------------------------------------------------

/// The measured width of one line of UI text (the toolbars size themselves from their labels, like
/// the browser would).
fn ui_text_width(window: &mut Window, text: &str, font_size: f32, family: &SharedString) -> f32 {
    let run = TextRun {
        len: text.len(),
        font: gpui::font(family.clone()),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
        letter_spacing: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(
                SharedString::from(text.to_string()),
                px(font_size),
                &[run],
                None,
            )
            .width,
    )
}

/// One quiet text button of the code toolbar (`.code-lang`, `.code-copy`): 2px 6px padding, 3px
/// radius, 12px text at the lighter ink, hover wash + body ink.
fn toolbar_text_button(
    id: &'static str,
    label: String,
    font_size: f32,
    line_height: f32,
    color: Hsla,
    hover_color: Hsla,
    hover_bg: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(code::TOOLBAR_BUTTON_PAD_X))
        .py(px(code::TOOLBAR_BUTTON_PAD_Y))
        .rounded(px(code::TOOLBAR_BUTTON_RADIUS))
        .text_size(px(font_size))
        .line_height(px(line_height))
        .text_color(color)
        .cursor_pointer()
        .hover(move |this| this.bg(hover_bg).text_color(hover_color))
        .child(label)
}

/// One row of the language picker (`.menu-item`): 32px, 7px radius, 10px inset, label left, tick on
/// the current language.
fn language_row(
    index: usize,
    label: &'static str,
    current: bool,
    active: bool,
    hover_bg: Hsla,
    text_1: Hsla,
    text_3: Hsla,
) -> Stateful<Div> {
    let mut row = div()
        .id(("language-row", index))
        .flex_none()
        .h(px(code::PICKER_ROW_HEIGHT))
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(11.0))
        .rounded(px(7.0))
        // `.gn-block-editor .menu-item` — the language picker's rows are menu items too.
        .letter_spacing(crate::theme::track(
            crate::theme::TRACK_CHROME,
            crate::theme::FS_MENU,
        ))
        .cursor_pointer()
        .text_color(text_1)
        .hover(move |this| this.bg(hover_bg));
    if active {
        row = row.bg(hover_bg);
    }
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(label),
    );
    if current {
        row = row.child(div().flex_none().child(glyph("TickIcon", 16.0, text_3)));
    }
    row
}

/// The wiki tip's action button (`.wiki-tip-btn`): 3px 8px padding, 4px radius, 13px body ink,
/// hover wash.
fn tip_text_button(
    id: &'static str,
    label: &'static str,
    _active: bool,
    options: &BlockEditorOptions,
) -> Stateful<Div> {
    let hover_bg = options.bg_hover;
    div()
        .id(id)
        .px(px(tip::TIP_BUTTON_PAD_X))
        .py(px(tip::TIP_BUTTON_PAD_Y))
        .rounded(px(tip::TIP_BUTTON_RADIUS))
        .text_size(px(tip::TIP_FONT_SIZE))
        .line_height(px(tip::TIP_LINE_HEIGHT))
        .text_color(options.text_1)
        .cursor_pointer()
        .whitespace_nowrap()
        .hover(move |this| this.bg(hover_bg))
        .child(label)
}

/// The tip's text field shell (`.wiki-tip-input`): 26px tall, 1px accent border, 6px radius, paper
/// fill, 8px horizontal inset around the real `TextInput`.
fn tip_field(
    width: f32,
    input: gpui::Entity<crate::widgets::text_input::TextInput>,
    options: &BlockEditorOptions,
) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(tip::TIP_FIELD_HEIGHT))
        .px(px(tip::TIP_FIELD_PAD_X))
        .flex()
        .items_center()
        .rounded(px(tip::TIP_FIELD_RADIUS))
        .border_1()
        .border_color(options.accent)
        .bg(options.bg_paper)
        .child(div().flex_1().min_w_0().child(input))
}

/// The actions row's natural width: the buttons' labels + their padding, the 2px gaps, the 4px
/// wrapper padding (`WikiLinkTip`'s content-driven row).
fn tip_actions_width(window: &mut Window) -> f32 {
    let labels = ["Open", "Change note", "Edit text", "Unlink"];
    let family = SharedString::new_static(crate::theme::UI_FONT);
    let buttons: f32 = labels
        .iter()
        .map(|label| {
            ui_text_width(window, label, tip::TIP_FONT_SIZE, &family) + 2.0 * tip::TIP_BUTTON_PAD_X
        })
        .sum();
    2.0 * tip::TIP_PADDING + buttons + 3.0 * tip::TIP_ROW_GAP
}
