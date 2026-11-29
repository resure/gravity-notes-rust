//! `.editor-pane` — the note's title, body and backlink footer.
//!
//! Ported from `EditorPane.css` / `NoteTitle.css`. The pane itself is the scroller; the title row
//! and the body column share a 28px gutter and the `--gn-text-width` cap so their left edges align.
//! The block editor / source view / preview surfaces replace the placeholder body as they land.

use gpui::{Context, IntoElement, div, prelude::*, px};

use crate::app::{EditorMode, GravityNotes};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

pub const EDITOR_GUTTER: f32 = 28.0;

pub fn render(state: &GravityNotes, _cx: &mut Context<GravityNotes>) -> gpui::AnyElement {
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
    let title = session.meta.title.clone();
    let content = session.content.clone();
    let mode = session.mode;

    let mut pane = div()
        .id("editor-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(title_row(&theme, &title, font))
        .child(body(&theme, &content, font, mode))
        .child(backlinks_footer(&theme));

    if let Some(max) = column {
        pane = pane.child(div().h(px(0.0)));
        let _ = max;
    }
    pane.into_any_element()
}

fn title_row(theme: &Theme, title: &str, font: tokens::EditorFont) -> impl IntoElement {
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
                .text_size(px(tokens::FS_H1))
                .line_height(px(tokens::LH_H1))
                .font_family(font.family())
                .font_weight(if font == tokens::EditorFont::Serif {
                    gpui::FontWeight::NORMAL
                } else {
                    gpui::FontWeight::SEMIBOLD
                })
                .text_color(theme.text_1)
                .child(title.to_string()),
        )
}

fn body(
    theme: &Theme,
    content: &str,
    font: tokens::EditorFont,
    mode: EditorMode,
) -> impl IntoElement {
    let _ = mode;
    let size = font.size();
    let line_height = size * font.line_height();
    let text = content.trim_end_matches('\n').to_string();
    div()
        .flex()
        .flex_col()
        .flex_grow()
        .px(px(EDITOR_GUTTER))
        .pb(px(160.0))
        .child(
            div()
                .pl(px(4.0))
                .text_size(px(size))
                .line_height(px(line_height))
                .font_family(font.family())
                .text_color(theme.text_1)
                .whitespace_normal()
                .child(text),
        )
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
