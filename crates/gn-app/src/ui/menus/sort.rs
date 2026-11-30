//! The note list's sort picker — `NoteList.tsx`'s `SORT_OPTIONS`.
//!
//! A Gravity `Select` in the list toolbar; here the picker is the shared menu card anchored under
//! the sort button (its left edge is `pl 6 + folders toggle 24 + gap 6` into the pane). The current
//! order carries a check mark, and picking one writes the workspace sidecar's sort mode.

use gpui::{Context, IntoElement, prelude::*};

use crate::app::GravityNotes;
use crate::widgets::menu::MenuItemData;

use super::{
    ANCHOR_GAP, BuiltMenu, Geometry, LIST_TOOLBAR_HEIGHT, MenuItems, TOPBAR_HEIGHT, action, card,
    item_list,
};

/// The list toolbar's `pl(6) + folders-toggle(24) + gap(6)`.
const SORT_BUTTON_LEFT: f32 = 6.0 + 24.0 + 6.0;
/// The sort control is 24px tall, centred in the 40px toolbar.
const SORT_BUTTON_HEIGHT: f32 = 24.0;

pub fn build(
    state: &GravityNotes,
    layout: &Geometry,
    cx: &mut Context<GravityNotes>,
) -> BuiltMenu {
    let theme = state.theme.clone();
    let view = cx.entity().downgrade();
    let left = layout.sidebar_left + SORT_BUTTON_LEFT;
    let top = TOPBAR_HEIGHT
        + (LIST_TOOLBAR_HEIGHT - SORT_BUTTON_HEIGHT) / 2.0
        + SORT_BUTTON_HEIGHT
        + ANCHOR_GAP;
    let max_height = layout.max_card_height(top);
    let current = state.sort_mode();

    let mut items = MenuItems::new();
    for mode in gn_core::types::SortMode::ALL {
        items = items.item(
            MenuItemData::new(mode.label()).checked(mode == current),
            action(move |this, _, cx| this.set_sort_mode(mode, cx)),
        );
    }
    let card_div = card(&theme, None, left, top, max_height).child(item_list(&theme, &items, &view));
    BuiltMenu {
        cards: vec![card_div.into_any_element()],
    }
}
