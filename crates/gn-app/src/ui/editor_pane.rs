//! `.editor-pane` — the note's title, body and backlink footer.
//!
//! Ported from `EditorPane.css` / `NoteTitle.css`. The pane itself is the scroller; the title row
//! and the body column share a 28px gutter and the `--gn-text-width` cap so their left edges align.
//! The body swaps between the block editor (Markdown), the raw source view (⌘⇧;) and the read-only
//! preview (⌘⇧P).

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use crate::app::{ConflictKind, EditorMode, GravityNotes};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::{ButtonSize, ButtonVariant, button, button_label};

pub const EDITOR_GUTTER: f32 = 28.0;

pub fn render(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> AnyElement {
    let theme = state.theme.clone();
    let Some(session) = &state.session else {
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .text_size(px(tokens::FS_MENU))
            .line_height(px(19.0))
            .text_color(theme.text_3)
            .child("Select a note, or create a new one to start writing.")
            .into_any_element();
    };

    let font = state.editor_font();
    let width = state.text_width();
    let column = width.column();
    let content = session.content.clone();
    let mode = session.mode;
    let conflict = session.conflict.clone();
    let is_markdown = gn_core::note_text::is_markdown_file(&session.meta.id);

    let mut column_div = div().flex().flex_col().w_full().mx_auto();
    if let Some(max) = column {
        column_div = column_div.max_w(px(max));
    }
    column_div = column_div.child(title_row(state, &theme, cx));
    if let Some(kind) = &conflict {
        column_div = column_div.child(
            div()
                .pt(px(12.0))
                .px(px(12.0))
                .child(conflict_banner(&theme, kind, cx)),
        );
    }
    column_div = column_div
        .child(body(&theme, &content, font, mode, is_markdown))
        .child(backlinks_footer(&theme));

    div()
        .relative()
        .flex()
        .flex_1()
        .min_h_0()
        .flex_col()
        .child(
            div()
                .id("editor-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(column_div),
        )
        .when(mode == EditorMode::Preview, |this| {
            this.child(
                div()
                    .absolute()
                    .top(px(10.0))
                    .right(px(18.0))
                    .h(px(18.0))
                    .px(px(5.0))
                    .rounded(px(tokens::R_XS))
                    .bg(theme.bg_selected)
                    .text_size(px(tokens::FS_META))
                    .line_height(px(tokens::LH_META))
                    .text_color(theme.text_3)
                    .child("Preview"),
            )
        })
        .into_any_element()
}

/// The editable note title (a borderless heading-styled input that renames the file on blur).
fn title_row(
    state: &GravityNotes,
    theme: &Theme,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_none()
        .pt(px(30.0))
        .pb(px(4.0))
        .px(px(EDITOR_GUTTER))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .pl(px(4.0))
                .child(state.title_input.clone()),
        )
        .when(!state.theme.is_dark(), |this| this)
        .when(state.theme.is_dark(), |this| this)
}

fn body(
    theme: &Theme,
    content: &str,
    font: tokens::EditorFont,
    mode: EditorMode,
    is_markdown: bool,
) -> impl IntoElement {
    let size = font.size();
    let line_height = size * font.line_height();
    let text = content.trim_end_matches('\n').to_string();
    let mut body = div()
        .flex()
        .flex_col()
        .flex_grow()
        .px(px(EDITOR_GUTTER));
    if is_markdown && mode == EditorMode::Source {
        // Raw Markdown mode: a monospace surface inset like the block editor (the CodeMirror port
        // swaps in here; this is the text-only fallback until then).
        body = body.child(
            div()
                .pl(px(4.0))
                .py(px(4.0))
                .font_family(tokens::MONO_FONT)
                .text_size(px(14.0))
                .line_height(px(22.4))
                .text_color(theme.text_1)
                .whitespace_normal()
                .child(text),
        );
    } else {
        body = body.child(
            div()
                .pl(px(4.0))
                .text_size(px(size))
                .line_height(px(line_height))
                .font_family(font.family())
                .text_color(theme.text_1)
                .whitespace_normal()
                .child(text),
        );
    }
    body.pb(px(160.0))
}

fn conflict_banner(
    theme: &Theme,
    kind: &ConflictKind,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let (title, body_text) = match kind {
        ConflictKind::ChangedOnDisk => (
            "Changed on disk",
            "This note was modified outside the app. Reload the disk version, keep yours \
             (overwrite), or save yours as a copy.",
        ),
        ConflictKind::Deleted => (
            "Deleted on disk",
            "This note was deleted outside the app. Save your version as a copy, or discard it.",
        ),
    };
    let mut actions = div().flex().flex_wrap().items_center().justify_end().gap(px(6.0));
    let mut buttons: Vec<AnyElement> = Vec::new();
    match kind {
        ConflictKind::ChangedOnDisk => {
            buttons.push(
                button(theme, "conflict-reload", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.reload_note_from_disk(cx)))
                    .child(button_label("Reload", ButtonSize::M))
                    .into_any_element(),
            );
            buttons.push(
                button(theme, "conflict-keep", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.keep_mine(cx)))
                    .child(button_label("Keep mine", ButtonSize::M))
                    .into_any_element(),
            );
            buttons.push(
                button(theme, "conflict-copy", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.save_as_copy(cx)))
                    .child(button_label("Save as copy", ButtonSize::M))
                    .into_any_element(),
            );
        }
        ConflictKind::Deleted => {
            buttons.push(
                button(theme, "conflict-copy", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.save_as_copy(cx)))
                    .child(button_label("Save as copy", ButtonSize::M))
                    .into_any_element(),
            );
            buttons.push(
                button(theme, "conflict-discard", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.discard_conflicted_note(cx)))
                    .child(button_label("Discard", ButtonSize::M))
                    .into_any_element(),
            );
        }
    }
    actions = actions.children(buttons);
    div()
        .flex()
        .items_center()
        .gap(px(14.0))
        .p(px(10.0))
        .pl(px(14.0))
        .border_1()
        .border_l(px(3.0))
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(tokens::FS_MENU))
                        .line_height(px(18.0))
                        .font_weight(gpui::FontWeight(550.0))
                        .text_color(theme.text_1)
                        .child(title),
                )
                .child(
                    div()
                        .mt(px(2.0))
                        .text_size(px(12.5))
                        .line_height(px(17.0))
                        .text_color(theme.text_2)
                        .child(body_text),
                ),
        )
        .child(actions)
}

fn backlinks_footer(theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .mt(px(18.0))
        .px(px(EDITOR_GUTTER + 4.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(theme.line)
        .cursor_pointer()
        .hover({
            let hover = theme.bg_hover;
            move |this| this.bg(hover)
        })
        .child(glyph("chevron-right", 12.0, theme.text_3))
        .child(
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(tokens::LH_MENU))
                .font_weight(gpui::FontWeight(560.0))
                .text_color(theme.text_2)
                .child("0 linked references"),
        )
}
