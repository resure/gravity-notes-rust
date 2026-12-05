//! `.workspace__body` — the panel row: folder rail, note list, editor (plus the panel dividers).
//!
//! The body is also where two app-wide interaction seams are serviced, because it renders on every
//! frame of an open workspace ahead of the overlays:
//! * the `GN_DEBUG` drag-and-drop harness (`dragnote:` / `dragfolder:` / `dropnote:` /
//!   `dropfolder:` — see [`super::folder_rail::debug`]); and
//! * focus save/restore around the two filter dialogs (the original's `Modal` hands focus back to
//!   whatever was focused before it opened — `useListboxNav`'s "pending focus after close").

use gpui::{Context, IntoElement, Size, div, prelude::*};

use crate::app::GravityNotes;
use crate::theme as tokens;

use super::{editor_pane, folder_rail, note_list, panel_resizer};

/// The window focus when one of the two filter dialogs opened, restored when it closes.
#[derive(Default)]
struct DialogFocus {
    /// Whether the previous frame had one of the filter dialogs open.
    was_open: bool,
    /// The focused element at the moment the dialog opened.
    previous: Option<gpui::FocusHandle>,
}

impl gpui::Global for DialogFocus {}

/// Keep focus continuity across the filter dialogs: capture the focused surface when one opens and
/// hand focus back when it closes. Runs before the dialog layer's own deferred `focus_layer` call,
/// so the capture sees the pre-dialog surface and the restore lands after the close.
fn sync_dialog_focus(state: &GravityNotes, cx: &mut Context<GravityNotes>) {
    let mine = matches!(
        state.open_dialog,
        Some(crate::app::DialogKind::MoveTo { .. } | crate::app::DialogKind::WorkspaceSwitcher)
    );
    let was_open = cx.default_global::<DialogFocus>().was_open;
    if mine == was_open {
        return;
    }
    cx.default_global::<DialogFocus>().was_open = mine;
    if mine {
        let Some(window) = cx.active_window() else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_view, window, cx| {
                let focused = window.focused(cx);
                cx.default_global::<DialogFocus>().previous = focused;
            });
        });
    } else {
        let previous = cx.default_global::<DialogFocus>().previous.take();
        let (Some(handle), Some(window)) = (previous, cx.active_window()) else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_view, window, _cx| window.focus(&handle));
        });
    }
}

pub fn render(
    state: &GravityNotes,
    viewport: Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    #[cfg(debug_assertions)]
    folder_rail::debug::apply(state, cx);
    sync_dialog_focus(state, cx);

    let theme = state.theme.clone();
    let viewport_width = f32::from(viewport.width);
    // Narrow windows use the original's single-pane push layout (`useIsNarrow`): the list and the
    // editor each take the whole body width and exactly one is shown.
    let narrow = viewport_width <= crate::app::MOBILE_MAX_WIDTH;
    if narrow {
        let editor = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.bg_paper)
            .font_family(tokens::UI_FONT)
            .child(editor_pane::render(state, cx));
        let pane: gpui::AnyElement = if state.mobile_pane == crate::app::MobilePane::List {
            note_list::render(state, viewport_width, cx).into_any_element()
        } else {
            editor.into_any_element()
        };
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .relative()
            .overflow_hidden()
            .child(pane);
        if state.mobile_rail_open {
            let drawer_width = state.rail_width.min(viewport_width * 0.82);
            let scrim = div()
                .id("mobile-rail-scrim")
                .absolute()
                .inset_0()
                .bg(gpui::hsla(0.0, 0.0, 0.0, 0.28))
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.mobile_rail_open = false;
                    cx.notify();
                }));
            let drawer = div()
                .id("mobile-rail-drawer")
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(gpui::px(drawer_width))
                .child(folder_rail::render(state, drawer_width, cx));
            body = body.child(scrim).child(drawer);
        }
        return body;
    }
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
            sidebar = sidebar
                .child(folder_rail::render(state, state.rail_width, cx))
                .child(panel_resizer::render(
                    state,
                    panel_resizer::PanelSide::Rail,
                    viewport_width,
                    cx,
                ));
        }
        sidebar = sidebar
            .child(note_list::render(state, state.sidebar_width, cx))
            .child(panel_resizer::render(
                state,
                panel_resizer::PanelSide::List,
                viewport_width,
                cx,
            ));
        body = body.child(sidebar);
    }

    body = body.child(
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.bg_paper)
            .font_family(tokens::UI_FONT)
            .child(editor_pane::render(state, cx)),
    );

    // `⌘’` peek: with the panel collapsed the list slides over the editor and a second press or
    // Escape dismisses it (the original's transient overlay).
    if state.peeking_sidebar && state.sidebar_collapsed {
        let peek_width = state.sidebar_width.min(viewport_width * 0.8);
        let scrim = div()
            .id("peek-scrim")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.24))
            .on_click(cx.listener(|this, _, _window, cx| {
                this.peeking_sidebar = false;
                cx.notify();
            }));
        let list = div()
            .id("peek-list")
            .absolute()
            .top_0()
            .left_0()
            .h_full()
            .w(gpui::px(peek_width))
            .child(note_list::render(state, peek_width, cx));
        body = body.child(scrim).child(list);
    }
    body
}
