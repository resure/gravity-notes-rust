//! Popup menus (the orb, the note list's sort picker, the note `⋯`, rail/row context menus).
//!
//! Rendered as a deferred overlay at the window root: a transparent full-window layer that closes
//! the menu on outside click, with the floating card positioned under its anchor. Positions are
//! derived from the same layout constants the panes use (see [`crate::ui`] modules), so a menu stays
//! attached while the window resizes.
//!
//! STATUS: the menu model + card styling exist in [`crate::widgets::menu`]; the per-anchor content
//! and actions are being ported next (they mirror `TopBar.tsx`'s `orbMenu`, `NoteList.tsx`'s sort
//! picker and `TopBar.tsx`'s note menu).

use gpui::{AnyElement, Context, Pixels, Size};

use crate::app::GravityNotes;

/// Render the open popup menu, if any, as a full-window deferred overlay.
pub fn render(
    _state: &GravityNotes,
    _viewport: Size<Pixels>,
    _cx: &mut Context<GravityNotes>,
) -> Option<AnyElement> {
    None
}
