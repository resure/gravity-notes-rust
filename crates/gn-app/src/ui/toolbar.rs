//! `.editor-toolbar` — the optional formatting strip above the note body.
//!
//! Ported from `../gravity-notes/src/components/EditorToolbar.{tsx,css}`. Shown only when the app
//! preference `Settings › Show editor toolbar` is on and the note is in **Blocks** mode (the
//! original renders it inside `BlockEditorBody` and skips it in preview; source mode returns before
//! it too). It is one horizontally scrolling row in the editor's text column:
//!
//! ```text
//! undo redo | [text style ▾] | B I U S H <> A link | • list 1. list ☑ todo | ❝ quote 💡 callout ▸ toggle | </> code ▦ table — divider
//! ```
//!
//! The marks are letterforms in the toolbar's own face, not glyphs (the original's `MARKS` table);
//! the block-type buttons are the block editor's own stroke icons (`MENU_ITEMS` in
//! `blockEditor/blockConfig.ts`). Geometry comes from `EditorToolbar.css`:
//!
//! * row: `gap: 1px; padding: 6px gutter 6px calc(gutter - 5px)` — the `-5px` puts the first
//!   icon's ink on the text edge, and the row is capped to `--gn-text-width` and centred.
//! * flat Gravity button size `m`: 26px tall, `--r-sm` radius, 12/16 text, 510 weight, text-2 →
//!   text-1 + `bg-hover` on hover; `min-width: 26px; padding: 5px` here.
//! * selected flat button: `bg-selected` fill, text-1, `bg-selected-strong` on hover.
//! * divider: 1×14px rule, 5px either side.
//! * style picker: a fixed 104px flat button (so the marks after it never shift as the caret moves
//!   between text and headings) with a 12px chevron.
//!
//! ## What the buttons can do today
//!
//! Pass 1 of the block editor has no public command surface (undo/redo, inline marks and
//! block-type changes live in its private `EditorDocument`), so [`render`] is a pure renderer: it
//! reports a [`ToolbarAction`] and the app decides what happens. [`GravityNotes::toolbar_action`]
//! is the temporary app-side handler — it toasts which command is still to land instead of
//! silently swallowing the click. The `ToolbarAction` variants marked TODO map onto
//! `EditorHandle::{undo, redo, format, setBlockType, color, link}` once that API exists:
//!
//! * `Undo` / `Redo` → `EditorHandle::undo` / `redo` (pass 2).
//! * `ToggleMark(mark)` → `EditorHandle::format` (pass 2; the ⌘-key shortcuts already work).
//! * `SetBlockType(type)` → `EditorHandle::setBlockType` (pass 2); the row and the style menu use it.
//! * `OpenTextStyleMenu` → opens a popup menu of [`text_style_types`] (pass 2, uses the menu kit).
//! * `OpenColorPalette` → the block editor's 19-colour palette (pass 2).
//! * `Link` → the ⌘K link flow (pass 2).
//!
//! Deviations from the original, deliberate: no tooltips (`title=`/`aria-label`) because gpui
//! 0.2.2 has no hover-tooltip primitive (the labels still live on [`ToolbarMark`] /
//! [`block_type_label`] for a pass-2 tooltip layer); a **Highlight** mark button is included in the
//! row (the original's toolbar has no highlight button — the mark is only reachable by typing
//! `==words==` — but the port's task lists it); the text-style menu lists Text/H1–H6 and is a TODO
//! button until the popup is wired.

#![allow(dead_code)] // wired into the editor pane by the app owner as the port lands.

use std::rc::Rc;

use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, FontWeight, IntoElement,
    Stateful, Window, div, point, prelude::*, px,
};

use gn_core::block_model::{Block, BlockType};

use crate::app::GravityNotes;
use crate::icons::{self, Icon};
use crate::theme::{self as tokens, Theme};
use crate::ui::block_editor::BlockEditor;
use crate::ui::block_editor::document::Selection;
use crate::ui::editor_pane::EDITOR_GUTTER;
use crate::ui::inline::{InlineDoc, Marks as InlineMarks};

// ── Geometry (EditorToolbar.css) ───────────────────────────────────────────────────────────────

/// A flat Gravity `g-button` size `m`: 26px tall.
pub const BUTTON_HEIGHT: f32 = 26.0;
/// `.editor-toolbar__button.g-button { min-width: 26px; --g-button-padding: 5px }`.
pub const BUTTON_MIN_WIDTH: f32 = 26.0;
pub const BUTTON_PADDING_X: f32 = 5.0;
/// `.editor-toolbar__row { padding: 6px … }`.
pub const ROW_PADDING_Y: f32 = 6.0;
/// The strip's height: the 26px button plus the row's 6px top/bottom padding.
pub const TOOLBAR_HEIGHT: f32 = BUTTON_HEIGHT + ROW_PADDING_Y * 2.0;
/// `.editor-toolbar__divider { width: 1px; height: 14px; margin: 0 5px }`.
pub const DIVIDER_WIDTH: f32 = 1.0;
pub const DIVIDER_HEIGHT: f32 = 14.0;
pub const DIVIDER_MARGIN: f32 = 5.0;
/// `.editor-toolbar__style { width: 104px }`.
pub const STYLE_BUTTON_WIDTH: f32 = 104.0;
/// `.editor-toolbar__letter { font-size: 12.5px; font-weight: 600; line-height: 1 }`.
pub const MARK_LETTER_SIZE: f32 = 12.5;

// ── The toolbar's tables (blockConfig.ts / EditorToolbar.tsx) ───────────────────────────────────

/// `EditorToolbar.tsx`'s `TEXT_STYLES`: what the style picker offers (the style menu's items).
pub const TEXT_STYLES: [BlockType; 7] = [
    BlockType::Text,
    BlockType::Heading1,
    BlockType::Heading2,
    BlockType::Heading3,
    BlockType::Heading4,
    BlockType::Heading5,
    BlockType::Heading6,
];

/// `EditorToolbar.tsx`'s `BLOCK_GROUPS`: the rows of block-type buttons after the marks.
pub const BLOCK_GROUPS: [&[BlockType]; 3] = [
    &[BlockType::Bulleted, BlockType::Numbered, BlockType::Todo],
    &[BlockType::Quote, BlockType::Callout, BlockType::Toggle],
    &[BlockType::Code, BlockType::Table, BlockType::Divider],
];

/// The style picker's items, in menu order.
pub fn text_style_types() -> &'static [BlockType] {
    &TEXT_STYLES
}

/// The label `blockConfig.ts`'s `MENU_ITEMS` gives a block type (also the style picker's caption).
pub fn block_type_label(block_type: BlockType) -> &'static str {
    match block_type {
        BlockType::Text => "Text",
        BlockType::Heading1 => "Heading 1",
        BlockType::Heading2 => "Heading 2",
        BlockType::Heading3 => "Heading 3",
        BlockType::Heading4 => "Heading 4",
        BlockType::Heading5 => "Heading 5",
        BlockType::Heading6 => "Heading 6",
        BlockType::Todo => "To-do list",
        BlockType::Bulleted => "Bulleted list",
        BlockType::Numbered => "Numbered list",
        BlockType::Toggle => "Toggle list",
        BlockType::Table => "Table",
        BlockType::Quote => "Quote",
        BlockType::Callout => "Callout",
        BlockType::Divider => "Divider",
        BlockType::Code => "Code",
        BlockType::Image => "Image",
    }
}

/// The block editor's stroke glyph for a block type (`blockEditor/icons.tsx`).
pub fn block_type_icon(block_type: BlockType) -> Icon {
    match block_type {
        BlockType::Text => Icon::TextIcon,
        BlockType::Heading1 => Icon::H1Icon,
        BlockType::Heading2 => Icon::H2Icon,
        BlockType::Heading3 => Icon::H3Icon,
        BlockType::Heading4 => Icon::H4Icon,
        BlockType::Heading5 => Icon::H5Icon,
        BlockType::Heading6 => Icon::H6Icon,
        BlockType::Todo => Icon::TodoIcon,
        BlockType::Bulleted => Icon::BulletedIcon,
        BlockType::Numbered => Icon::NumberedIcon,
        BlockType::Toggle => Icon::ToggleIcon,
        BlockType::Table => Icon::TableIcon,
        BlockType::Quote => Icon::QuoteIcon,
        BlockType::Divider => Icon::DividerIcon,
        BlockType::Callout => Icon::CalloutIcon,
        BlockType::Code => Icon::CodeIcon,
        BlockType::Image => Icon::ImageIcon,
    }
}

// ── State and actions ──────────────────────────────────────────────────────────────────────────

/// The inline marks the toolbar can toggle. `EditorToolbar.tsx`'s `MARKS` table is five of these
/// (bold/italic/underline/strike/code); `Highlight` is the port's extra button for the
/// `==words==` mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarMark {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
    Code,
}

impl ToolbarMark {
    /// The five original marks, in toolbar order, then the port's extra highlight.
    pub const ALL: [ToolbarMark; 6] = [
        ToolbarMark::Bold,
        ToolbarMark::Italic,
        ToolbarMark::Underline,
        ToolbarMark::Strike,
        ToolbarMark::Highlight,
        ToolbarMark::Code,
    ];

    /// The original `title`/`aria-label` (the chord is display-only in the port for now).
    pub fn label(self) -> &'static str {
        match self {
            ToolbarMark::Bold => "Bold (⌘B)",
            ToolbarMark::Italic => "Italic (⌘I)",
            ToolbarMark::Underline => "Underline (⌘U)",
            ToolbarMark::Strike => "Strikethrough (⌘⇧S)",
            ToolbarMark::Highlight => "Highlight",
            ToolbarMark::Code => "Code (⌘E)",
        }
    }
}

/// Which inline marks are active at the editor's selection (the original's `state.marks` set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolbarMarks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub highlight: bool,
    pub code: bool,
}

impl ToolbarMarks {
    /// The toolbar state for one [`crate::ui::inline::Marks`] set.
    pub fn from_inline(marks: &InlineMarks) -> Self {
        Self {
            bold: marks.bold,
            italic: marks.italic,
            underline: marks.underline,
            strike: marks.strike,
            highlight: marks.mark,
            code: marks.code,
        }
    }

    pub fn is_set(self, mark: ToolbarMark) -> bool {
        match mark {
            ToolbarMark::Bold => self.bold,
            ToolbarMark::Italic => self.italic,
            ToolbarMark::Underline => self.underline,
            ToolbarMark::Strike => self.strike,
            ToolbarMark::Highlight => self.highlight,
            ToolbarMark::Code => self.code,
        }
    }
}

/// What the toolbar's live appearance is derived from: the focus block's type, the inline marks at
/// the caret, and whether a link action applies. The original reads the same three from the DOM
/// (`EditorToolbar.tsx`'s `readState`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolbarState {
    /// The block type at the caret; `None` when no editable block is focused (the original's EMPTY
    /// state, which disables the marks).
    pub block_type: Option<BlockType>,
    /// Marks active at the selection.
    pub marks: ToolbarMarks,
    /// A selection exists, or the caret sits inside a link: the link button can act.
    pub linkable: bool,
    /// The pane's text-column cap (`TextWidth::column()`); the row centres inside it.
    pub text_width: Option<f32>,
    /// The note has scrolled under the bar (`EditorToolbar.css`'s `_scrolled` hairline).
    pub scrolled: bool,
}

impl ToolbarState {
    /// The inert state the original shows before any block is focused: no block type, no marks.
    pub fn unfocused(text_width: Option<f32>) -> Self {
        Self {
            text_width,
            ..Self::default()
        }
    }

    /// Derive the live toolbar state from the block editor (block type + marks at the caret).
    ///
    /// Only meaningful while `editor.is_focused(window)` — otherwise pass
    /// [`ToolbarState::unfocused`], which is what the original's `readState` returns when focus is
    /// outside the editor root.
    pub fn from_block_editor(editor: &BlockEditor, text_width: Option<f32>) -> Self {
        Self::at_blocks(editor.blocks(), editor.selection(), text_width)
    }

    /// The pure form of [`ToolbarState::from_block_editor`], testable without a window.
    pub fn at_blocks(blocks: &[Block], selection: Selection, text_width: Option<f32>) -> Self {
        let Some(block) = blocks.get(selection.focus.block) else {
            return Self::unfocused(text_width);
        };
        let doc = InlineDoc::parse(&block.html);
        let text_len: usize = doc.runs.iter().map(|run| run.text.len()).sum();
        let marks = doc.marks_at(selection.focus.offset.min(text_len));
        Self {
            block_type: Some(block.block_type),
            marks: ToolbarMarks::from_inline(&marks),
            linkable: !selection.is_empty() || marks.link.is_some(),
            text_width,
            scrolled: false,
        }
    }

    /// The original's `canFormat`: marks need a caret in text, and a code block is literal.
    pub fn can_format(&self) -> bool {
        self.block_type
            .is_some_and(|block_type| block_type != BlockType::Code)
    }
}

/// One toolbar button press. The app maps these onto the block editor's commands (pass 2 — see the
/// module docs); the renderer never touches the document itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarAction {
    Undo,
    Redo,
    /// Open the text-style menu (items: [`text_style_types`]). TODO pass 2.
    OpenTextStyleMenu,
    /// Toggle one inline mark on the selection. TODO pass 2 (⌘-shortcuts already exist).
    ToggleMark(ToolbarMark),
    /// Open the block-editor colour palette. TODO pass 2.
    OpenColorPalette,
    /// Open the link picker (⌘K). TODO pass 2.
    Link,
    /// Turn the selection (or the caret's block) into this block type. TODO pass 2.
    SetBlockType(BlockType),
}

// ── Rendering ─────────────────────────────────────────────────────────────────────────────────

/// Render the strip. `on_action` fires with the pressed button; a `cx.listener` plugs straight in
/// (its event is `ToolbarAction`):
///
/// ```ignore
/// .child(crate::ui::toolbar::render(
///     &theme,
///     state,
///     cx.listener(|this, action: &ToolbarAction, _window, cx| this.toolbar_action(*action, cx)),
/// ))
/// ```
pub fn render(
    theme: &Theme,
    state: ToolbarState,
    on_action: impl Fn(&ToolbarAction, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = theme.clone();
    let dispatch: Rc<dyn Fn(&ToolbarAction, &mut Window, &mut App)> = Rc::new(on_action);
    let on_action = dispatch;

    // One flat toolbar button; the caller supplies the (icon/letter) content.
    let flat_button = |id: &'static str,
                       action: ToolbarAction,
                       selected: bool,
                       disabled: bool,
                       content: AnyElement|
     -> AnyElement {
        let callback = on_action.clone();
        let button = toolbar_button(&t, id, selected, disabled).on_click(
            move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                callback(&action, window, cx)
            },
        );
        button.child(content).into_any_element()
    };

    let mut children: Vec<AnyElement> = Vec::new();

    // Undo / redo.
    children.push(flat_button(
        "toolbar-undo",
        ToolbarAction::Undo,
        false,
        false,
        icons::icon(Icon::Undo, 15.0, t.text_2).into_any_element(),
    ));
    children.push(flat_button(
        "toolbar-redo",
        ToolbarAction::Redo,
        false,
        false,
        icons::icon(Icon::Redo, 15.0, t.text_2).into_any_element(),
    ));

    children.push(divider(&t));

    // The text-style picker (fixed 104px). Its label is the focused block's type, so the row does
    // not shuffle as the caret moves between a paragraph and a heading.
    let style_label = block_type_label(state.block_type.unwrap_or(BlockType::Text));
    let style_button = {
        let callback = on_action.clone();
        toolbar_button(&t, "toolbar-style", false, false)
            .w(px(STYLE_BUTTON_WIDTH))
            .justify_start()
            .on_click(
                move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                    callback(&ToolbarAction::OpenTextStyleMenu, window, cx)
                },
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(tokens::FS_UI_SM))
                            .line_height(px(tokens::LH_UI_SM))
                            .font_weight(FontWeight(510.0))
                            .child(style_label),
                    )
                    .child(icons::icon(Icon::ChevronDown, 12.0, t.text_3)),
            )
            .into_any_element()
    };
    children.push(style_button);

    children.push(divider(&t));

    // Inline marks, as letterforms in the toolbar's own face.
    for mark in ToolbarMark::ALL {
        children.push(flat_button(
            mark_id(mark),
            ToolbarAction::ToggleMark(mark),
            state.marks.is_set(mark),
            !state.can_format(),
            mark_letter(&t, mark).into_any_element(),
        ));
    }

    // The colour button: an `A` underlined in the accent (`.editor-toolbar__letter_color`).
    children.push(flat_button(
        "toolbar-color",
        ToolbarAction::OpenColorPalette,
        false,
        !state.can_format(),
        color_letter(&t).into_any_element(),
    ));

    // Link: needs a selection (or a caret inside an existing link).
    children.push(flat_button(
        "toolbar-link",
        ToolbarAction::Link,
        false,
        !state.can_format() || !state.linkable,
        icons::icon(Icon::Link, 15.0, t.text_2).into_any_element(),
    ));

    // Block-type buttons, in the original's three groups.
    for group in BLOCK_GROUPS {
        children.push(divider(&t));
        for block_type in group {
            let selected = state.block_type == Some(*block_type);
            let color = if selected { t.text_1 } else { t.text_2 };
            children.push(flat_button(
                block_type_element_id(*block_type),
                ToolbarAction::SetBlockType(*block_type),
                selected,
                false,
                icons::icon(block_type_icon(*block_type), 15.0, color).into_any_element(),
            ));
        }
    }

    let mut row = div()
        .id("editor-toolbar-row")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(1.0))
        .w_full()
        .pt(px(ROW_PADDING_Y))
        .pb(px(ROW_PADDING_Y))
        .pl(px(EDITOR_GUTTER - 5.0))
        .pr(px(EDITOR_GUTTER))
        .overflow_x_scroll()
        .scrollbar_width(px(0.0));
    if let Some(max_width) = state.text_width {
        row = row.max_w(px(max_width)).mx_auto();
    }

    let mut strip = div()
        .flex()
        .flex_none()
        .flex_col()
        .w_full()
        .bg(t.bg_paper)
        .font_family(tokens::UI_FONT)
        .child(row.children(children));
    if state.scrolled {
        strip = strip.shadow(vec![BoxShadow {
            color: t.line,
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
        }]);
    }
    strip.into_any_element()
}

/// A flat Gravity toolbar button: 26px tall, `--r-sm`, 12/16 510, text-2, hover text-1 + bg-hover;
/// selected = `bg-selected` with `bg-selected-strong` on hover (`.editor-toolbar__button`'s
/// `g-button` overrides).
fn toolbar_button(
    theme: &Theme,
    id: impl Into<ElementId>,
    selected: bool,
    disabled: bool,
) -> Stateful<Div> {
    let t = theme.clone();
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(BUTTON_MIN_WIDTH))
        .h(px(BUTTON_HEIGHT))
        .px(px(BUTTON_PADDING_X))
        .rounded(px(tokens::R_SM))
        .text_size(px(tokens::FS_UI_SM))
        .line_height(px(tokens::LH_UI_SM))
        .font_weight(FontWeight(510.0));
    let base = if selected {
        base.bg(t.bg_selected).text_color(t.text_1)
    } else {
        base.text_color(t.text_2)
    };
    if disabled {
        return base.opacity(0.45).cursor_default();
    }
    let hover_bg = if selected {
        t.bg_selected_strong
    } else {
        t.bg_hover
    };
    let hover_text = t.text_1;
    base.cursor_pointer()
        .hover(move |this| this.bg(hover_bg).text_color(hover_text))
}

/// `.editor-toolbar__divider`: 1×14, 5px either side.
fn divider(theme: &Theme) -> AnyElement {
    div()
        .flex_none()
        .w(px(DIVIDER_WIDTH))
        .h(px(DIVIDER_HEIGHT))
        .mx(px(DIVIDER_MARGIN))
        .bg(theme.line)
        .into_any_element()
}

/// The toolbar's letterform for a mark (`<b>B</b>`, `<i>I</i>`, …; the letters render at the
/// toolbar's 600 weight — the CSS deliberately resets `<b>`'s extra weight to inherit).
fn mark_letter(theme: &Theme, mark: ToolbarMark) -> Div {
    let letter = div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(MARK_LETTER_SIZE))
        .line_height(px(MARK_LETTER_SIZE))
        .font_weight(FontWeight(600.0));
    match mark {
        ToolbarMark::Bold => letter.child("B"),
        ToolbarMark::Italic => letter.italic().child("I"),
        ToolbarMark::Underline => letter.underline().child("U"),
        ToolbarMark::Strike => letter.line_through().child("S"),
        ToolbarMark::Code => letter.child("<>"),
        ToolbarMark::Highlight => letter.child(
            div()
                .rounded(px(2.0))
                .px(px(2.0))
                .bg(theme.accent_selection)
                .child("H"),
        ),
    }
}

/// The colour button: an `A` with the accent underline
/// (`.editor-toolbar__letter_color { text-decoration: underline 2px var(--accent) }`). The
/// `text-underline-offset: 2px` has no gpui counterpart (reported as a delta).
fn color_letter(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(MARK_LETTER_SIZE))
        .line_height(px(MARK_LETTER_SIZE))
        .font_weight(FontWeight(600.0))
        .underline()
        .text_decoration_2()
        .text_decoration_color(theme.accent)
        .child("A")
}

fn mark_id(mark: ToolbarMark) -> &'static str {
    match mark {
        ToolbarMark::Bold => "toolbar-mark-bold",
        ToolbarMark::Italic => "toolbar-mark-italic",
        ToolbarMark::Underline => "toolbar-mark-underline",
        ToolbarMark::Strike => "toolbar-mark-strike",
        ToolbarMark::Highlight => "toolbar-mark-highlight",
        ToolbarMark::Code => "toolbar-mark-code",
    }
}

fn block_type_element_id(block_type: BlockType) -> &'static str {
    match block_type {
        BlockType::Text => "toolbar-block-text",
        BlockType::Heading1 => "toolbar-block-heading1",
        BlockType::Heading2 => "toolbar-block-heading2",
        BlockType::Heading3 => "toolbar-block-heading3",
        BlockType::Heading4 => "toolbar-block-heading4",
        BlockType::Heading5 => "toolbar-block-heading5",
        BlockType::Heading6 => "toolbar-block-heading6",
        BlockType::Todo => "toolbar-block-todo",
        BlockType::Bulleted => "toolbar-block-bulleted",
        BlockType::Numbered => "toolbar-block-numbered",
        BlockType::Toggle => "toolbar-block-toggle",
        BlockType::Table => "toolbar-block-table",
        BlockType::Quote => "toolbar-block-quote",
        BlockType::Callout => "toolbar-block-callout",
        BlockType::Divider => "toolbar-block-divider",
        BlockType::Code => "toolbar-block-code",
        BlockType::Image => "toolbar-block-image",
    }
}

// ── App-side dispatch (temporary until the block editor's command API lands) ────────────────────

impl GravityNotes {
    /// Handle a toolbar press.
    ///
    /// TODO(block-editor pass 2): map the actions onto the editor's commands —
    /// `ToolbarAction::Undo/Redo` → `EditorHandle::undo/redo`, `ToggleMark` → `format`,
    /// `SetBlockType`/`TextStyleMenu` → `setBlockType`, `OpenColorPalette` → `color`, `Link` →
    /// the ⌘K flow. Until that API exists, acknowledge the press with a toast so a click on the
    /// visible toolbar does not read as broken.
    pub fn toolbar_action(
        &mut self,
        action: ToolbarAction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::block_editor::Mark;
        let Some(editor) = self.block_editor.clone() else {
            return;
        };
        match action {
            ToolbarAction::Undo => {
                let _ = editor.update(cx, |editor, cx| editor.undo_command(cx));
            }
            ToolbarAction::Redo => {
                let _ = editor.update(cx, |editor, cx| editor.redo_command(cx));
            }
            ToolbarAction::ToggleMark(mark) => {
                let mapped = match mark {
                    ToolbarMark::Bold => Some(Mark::Bold),
                    ToolbarMark::Italic => Some(Mark::Italic),
                    ToolbarMark::Underline => Some(Mark::Underline),
                    ToolbarMark::Strike => Some(Mark::Strike),
                    ToolbarMark::Highlight => Some(Mark::Highlight),
                    ToolbarMark::Code => Some(Mark::Code),
                };
                if let Some(mark) = mapped {
                    let _ = editor.update(cx, |editor, cx| editor.toggle_mark_command(mark, cx));
                }
            }
            ToolbarAction::Link => {
                let _ = editor.update(cx, |editor, cx| {
                    editor.open_link_card_command(window, cx);
                });
            }
            ToolbarAction::SetBlockType(block_type) => {
                let _ = editor.update(cx, |editor, cx| {
                    editor.set_block_type_command(block_type, cx)
                });
            }
            ToolbarAction::OpenTextStyleMenu | ToolbarAction::OpenColorPalette => {
                self.toast(
                    "Use the block gutter menu for styles and colours for now.",
                    cx,
                );
            }
        }
        // Pressing the toolbar must not steal the caret from the editor.
        if action != ToolbarAction::Link {
            let focus = gpui::Focusable::focus_handle(&*editor.read(cx), cx);
            window.focus(&focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gn_core::block_model::BlockType;
    use gn_core::block_model::new_block;

    use crate::ui::block_editor::document::Cursor;

    fn block(block_type: BlockType, html: &str) -> Block {
        new_block(block_type, html)
    }

    #[test]
    fn block_type_labels_match_the_original_menu() {
        assert_eq!(block_type_label(BlockType::Text), "Text");
        assert_eq!(block_type_label(BlockType::Heading1), "Heading 1");
        assert_eq!(block_type_label(BlockType::Heading6), "Heading 6");
        assert_eq!(block_type_label(BlockType::Todo), "To-do list");
        assert_eq!(block_type_label(BlockType::Bulleted), "Bulleted list");
        assert_eq!(block_type_label(BlockType::Numbered), "Numbered list");
        assert_eq!(block_type_label(BlockType::Toggle), "Toggle list");
        assert_eq!(block_type_label(BlockType::Table), "Table");
        assert_eq!(block_type_label(BlockType::Quote), "Quote");
        assert_eq!(block_type_label(BlockType::Callout), "Callout");
        assert_eq!(block_type_label(BlockType::Divider), "Divider");
        assert_eq!(block_type_label(BlockType::Code), "Code");
        assert_eq!(block_type_label(BlockType::Image), "Image");
    }

    #[test]
    fn every_block_type_has_its_own_icon() {
        let icons: std::collections::HashSet<Icon> =
            BlockType::ALL.into_iter().map(block_type_icon).collect();
        assert_eq!(icons.len(), BlockType::ALL.len());
        assert_eq!(block_type_icon(BlockType::Text), Icon::TextIcon);
        assert_eq!(block_type_icon(BlockType::Heading3), Icon::H3Icon);
        assert_eq!(block_type_icon(BlockType::Code), Icon::CodeIcon);
        assert_eq!(block_type_icon(BlockType::Divider), Icon::DividerIcon);
    }

    #[test]
    fn text_style_types_are_text_and_the_six_headings() {
        assert_eq!(
            text_style_types(),
            &[
                BlockType::Text,
                BlockType::Heading1,
                BlockType::Heading2,
                BlockType::Heading3,
                BlockType::Heading4,
                BlockType::Heading5,
                BlockType::Heading6,
            ]
        );
    }

    #[test]
    fn block_groups_match_the_original_rows() {
        let flattened: Vec<BlockType> = BLOCK_GROUPS
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        assert_eq!(
            flattened,
            [
                BlockType::Bulleted,
                BlockType::Numbered,
                BlockType::Todo,
                BlockType::Quote,
                BlockType::Callout,
                BlockType::Toggle,
                BlockType::Code,
                BlockType::Table,
                BlockType::Divider,
            ]
        );
        // Images are inserted from a file, not turned into: not in Turn into / the toolbar.
        assert!(!flattened.contains(&BlockType::Image));
    }

    #[test]
    fn toolbar_marks_cover_the_original_marks_plus_highlight() {
        assert_eq!(ToolbarMark::ALL.len(), 6);
        for mark in [
            ToolbarMark::Bold,
            ToolbarMark::Italic,
            ToolbarMark::Underline,
            ToolbarMark::Strike,
            ToolbarMark::Code,
        ] {
            assert!(ToolbarMark::ALL.contains(&mark));
            assert!(!mark.label().is_empty());
        }
        assert!(ToolbarMark::ALL.contains(&ToolbarMark::Highlight));
        assert_eq!(ToolbarMark::Bold.label(), "Bold (⌘B)");
    }

    #[test]
    fn toolbar_marks_read_the_inline_marks_at_the_caret() {
        let doc = InlineDoc::parse("plain <strong>bold <em>both</em></strong> <code>code</code>");
        let text = doc.text();
        let plain = ToolbarMarks::from_inline(&doc.marks_at(0));
        assert!(!plain.bold && !plain.code);
        // `marks_at` reports the run covering an offset; a run boundary belongs to the left run
        // (typing at the start of a bold word types plain text), so probe one byte inside.
        let bold_at = text.find("bold").unwrap();
        let bold = ToolbarMarks::from_inline(&doc.marks_at(bold_at + 1));
        assert!(bold.bold && !bold.italic);
        let both_at = text.find("both").unwrap();
        let both = ToolbarMarks::from_inline(&doc.marks_at(both_at + 1));
        assert!(both.bold && both.italic);
        let code_at = text.find("code").unwrap();
        let code = ToolbarMarks::from_inline(&doc.marks_at(code_at + 1));
        assert!(code.code);
    }

    #[test]
    fn state_at_blocks_reports_type_and_marks() {
        let blocks = vec![
            block(BlockType::Text, "hello <strong>world</strong>"),
            block(BlockType::Heading2, "title"),
        ];
        let caret = Selection::collapsed(Cursor::new(0, 9));
        let state = ToolbarState::at_blocks(&blocks, caret, Some(752.0));
        assert_eq!(state.block_type, Some(BlockType::Text));
        assert!(state.marks.bold);
        assert!(!state.linkable);
        assert_eq!(state.text_width, Some(752.0));

        let caret = Selection::collapsed(Cursor::new(1, 0));
        let state = ToolbarState::at_blocks(&blocks, caret, None);
        assert_eq!(state.block_type, Some(BlockType::Heading2));
        assert!(state.can_format());
    }

    #[test]
    fn state_at_blocks_reports_linkable_selections_and_links() {
        let blocks = vec![block(
            BlockType::Text,
            "read <a href=\"https://example.com\">this</a> and that",
        )];
        // A caret inside the anchor makes the link button actionable.
        let inside_link = Selection::collapsed(Cursor::new(0, 7));
        let state = ToolbarState::at_blocks(&blocks, inside_link, None);
        assert!(state.linkable);
        // A plain caret outside it does not.
        let plain = Selection::collapsed(Cursor::new(0, 0));
        assert!(!ToolbarState::at_blocks(&blocks, plain, None).linkable);
        // A non-empty selection is always linkable.
        let selection = Selection {
            anchor: Cursor::new(0, 0),
            focus: Cursor::new(0, 4),
        };
        assert!(ToolbarState::at_blocks(&blocks, selection, None).linkable);
    }

    #[test]
    fn can_format_is_false_without_a_block_and_in_code() {
        assert!(!ToolbarState::unfocused(None).can_format());
        let code = ToolbarState {
            block_type: Some(BlockType::Code),
            ..ToolbarState::default()
        };
        assert!(!code.can_format());
        let text = ToolbarState {
            block_type: Some(BlockType::Text),
            ..ToolbarState::default()
        };
        assert!(text.can_format());
    }

    #[test]
    fn marks_are_disabled_on_a_code_block_but_not_on_a_heading() {
        // The renderer's rule, exercised through the state it reads.
        let heading = ToolbarState {
            block_type: Some(BlockType::Heading1),
            ..ToolbarState::default()
        };
        assert!(heading.can_format());
        let code = ToolbarState {
            block_type: Some(BlockType::Code),
            ..ToolbarState::default()
        };
        assert!(!code.can_format());
    }
}
