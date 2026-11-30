//! Modal dialogs — one module per sheet in the original (`SettingsDialog.tsx`,
//! `ShortcutsDialog.tsx`, `TrashDialog.tsx`, `AttachmentsDialog.tsx`, `MoveToDialog.tsx`,
//! `IconPicker.tsx`, `WorkspaceSwitcherDialog.tsx`, `AboutDialog.tsx`, …).
//!
//! Chrome comes from [`crate::widgets::dialog`] (12px radius card, hairline, shadow-4, scrim).
//! Each dialog is a pure function of the app state; actions dispatch through `GravityNotes`
//! methods. A dialog closes on Escape, on a click on the scrim, or from its own buttons.
//!
//! STATUS: shells + state wiring land here; the settings/shortcuts/trash/about content is being
//! ported next.

use gpui::{AnyElement, Context, Pixels, Size};

use crate::app::GravityNotes;

/// Render the open dialog, if any, as a full-window deferred overlay.
pub fn render(
    _state: &GravityNotes,
    _viewport: Size<Pixels>,
    _cx: &mut Context<GravityNotes>,
) -> Option<AnyElement> {
    None
}
