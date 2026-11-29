//! Icon shim: delegates to the generated stroke-glyph set in `crate::icons`.
//!
//! The set is produced by `scripts/gen_icons.py` from the original's drawings
//! (`../gravity-notes/src/icons/icons.tsx` and `components/blockEditor/icons.tsx`); names here are
//! the original component names, kebab-cased for the chrome (`pane-left`, `dots`, …).

use gpui::{Hsla, IntoElement};

use crate::icons::{self, Icon};

/// Paint one glyph at `size` px in `color`.
pub fn glyph(name: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    icons::icon(Icon::from_name(name).unwrap_or(Icon::Folder), size, color)
}
