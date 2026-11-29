//! `.editor-pane` — the note's title, body and backlink footer live here.
//!
//! Ported from `EditorPane.css` / `EditorPane.tsx`. The pane itself scrolls; the title row and the
//! body column share a 36px gutter and the `--gn-text-width` cap so their left edges line up.

use gpui::{Context, IntoElement, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme as tokens;

pub const EDITOR_GUTTER: f32 = 36.0;

pub fn render(state: &GravityNotes, _cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let t = &state.theme;
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(t.text_3)
        .child("Select a note, or create a new one to start writing.")
}
