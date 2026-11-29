//! `.workspace__body` — the panel row: folder rail, note list, editor (plus the panel dividers).

use gpui::{Context, IntoElement, Size, div, prelude::*};

use crate::app::GravityNotes;
use super::{editor_pane, folder_rail, note_list};

/// Default pane widths, mirrored from `Workspace.tsx` (`RAIL_DEFAULT_WIDTH` / `SIDEBAR_DEFAULT_WIDTH`).
pub const RAIL_DEFAULT_WIDTH: f32 = 236.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 324.0;

pub fn render(
    state: &GravityNotes,
    _viewport: Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let theme = state.theme.clone();
    let mut body = div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_row()
        .relative()
        .overflow_hidden();

    if !state.sidebar_collapsed {
        let mut sidebar = div().flex().flex_row().flex_shrink_0().h_full().min_h_0();
        if state.rail_open {
            sidebar = sidebar.child(folder_rail::render(state, cx));
        }
        sidebar = sidebar.child(note_list::render(state, cx));
        body = body.child(sidebar);
    }

    body.child(
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.bg_paper)
            .child(editor_pane::render(state, cx)),
    )
}


