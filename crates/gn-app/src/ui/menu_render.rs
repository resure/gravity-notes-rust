//! Popup menus (the orb, the note list's sort picker, the note `⋯`, rail/row context menus).
//!
//! Rendered as a deferred overlay at the window root: a transparent full-window layer that closes
//! the menu on an outside click, with the floating card positioned under its anchor. Positions are
//! derived from the same layout constants the panes use (see [`crate::ui`] modules), so a menu stays
//! attached while the window resizes.
//!
//! Escape: the focused field maps Esc to its own action and would eat the keystroke before the
//! root view's `actions::Escape` handler, so [`menus::install_escape_handler`] installs a keystroke
//! interceptor while a menu is up (interceptors run before key bindings). The layer also carries a
//! plain `on_key_down` for the case where focus is already inside the overlay.

// The per-anchor menu modules live in `ui/menus/`; `ui/mod.rs` is owned by the chrome ports, so the
// module is wired from here with an explicit path instead.
#[path = "menus/mod.rs"]
mod menus;

use gpui::{AnyElement, Context, MouseButton, Pixels, Size, div, prelude::*};

use crate::app::{GravityNotes, MenuKind};

/// Render the open popup menu, if any, as a full-window deferred overlay.
pub fn render(
    state: &GravityNotes,
    viewport: Size<Pixels>,
    cx: &mut Context<GravityNotes>,
) -> Option<AnyElement> {
    let Some(kind) = state.open_menu.clone() else {
        // Nothing open: make sure a transient submenu can't leak into the next open.
        menus::reset_transient_state(cx);
        return None;
    };

    menus::install_escape_handler(cx);
    let layout = menus::Geometry::new(state, viewport);
    let submenu_open = menus::theme_submenu_open(cx);
    let built = match &kind {
        MenuKind::Orb => menus::orb::build(state, &layout, submenu_open, cx),
        MenuKind::Sort => menus::sort::build(state, &layout, cx),
        MenuKind::NoteActions => menus::note_actions::build(state, &layout, cx),
        MenuKind::RailRow(path) => menus::rail_row::build(state, &layout, path, cx),
        MenuKind::NoteRow(id) => menus::note_row::build(state, &layout, id, cx),
    };

    let menu_layer = div()
        .id("menu-overlay")
        .absolute()
        .inset_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                menus::reset_transient_state(cx);
                this.close_menu(cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                menus::reset_transient_state(cx);
                this.close_menu(cx);
            }),
        )
        .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                menus::reset_transient_state(cx);
                this.close_menu(cx);
            }
        }))
        .children(built.cards);

    Some(menu_layer.into_any_element())
}
