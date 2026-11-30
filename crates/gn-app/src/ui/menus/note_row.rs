//! A note-list row's `⋯` / right-click menu — `NoteList.tsx`'s shared dropdown.
//!
//! The list mounts one menu state (`MenuKind::NoteRow(id)`) rather than a popup per row; its card
//! is anchored under the row's trailing `⋯` slot (the row's right padding + the 16px dots glyph).

use gpui::{Context, IntoElement, prelude::*};

use crate::app::{DialogKind, GravityNotes};
use crate::widgets::menu::MenuItemData;

use super::{
    ANCHOR_GAP, BuiltMenu, Geometry, LIST_TOOLBAR_HEIGHT, MenuItems, TOPBAR_HEIGHT, action, card,
    group_list, groups_height, hint, todo,
};

/// `.note-list__item { padding-right: 12px }` plus the 16px `⋯` glyph.
const ROW_TRAILING_INSET: f32 = 12.0 + 16.0;
const ROW_HEIGHT: f32 = 48.0;
const ROW_HEIGHT_WITH_FOLDER: f32 = 64.0;

pub fn build(
    state: &GravityNotes,
    layout: &Geometry,
    note_id: &str,
    cx: &mut Context<GravityNotes>,
) -> BuiltMenu {
    let theme = state.theme.clone();
    let view = cx.entity().downgrade();
    let Some(active) = state.active.as_ref() else {
        return BuiltMenu::empty();
    };
    let Some(note) = active.notes.iter().find(|note| note.id == note_id) else {
        return BuiltMenu::empty();
    };
    let id = note.id.clone();

    // The virtualized list owns its scroll offset, so the anchor is the row's un-scrolled slot.
    let visible = state.visible_notes();
    let Some(index) = visible.iter().position(|visible| visible.id == id) else {
        return BuiltMenu::empty();
    };
    let show_folder = state.selected_folder.is_none() || !state.search.is_empty();
    let row_height = if show_folder {
        ROW_HEIGHT_WITH_FOLDER
    } else {
        ROW_HEIGHT
    };

    let pinned = active.metadata.pinned.iter().any(|pinned| pinned == &id);
    let mut groups = Vec::new();
    groups.push(
        MenuItems::new()
            .item(
                MenuItemData::new("Open in New Window")
                    .icon("new-window")
                    .hint(hint("mod+enter")),
                {
                    let target = id.clone();
                    action(move |this, _window, cx| {
                        this.open_note_in_new_window(target.clone(), cx);
                    })
                },
            )
            .item(
                MenuItemData::new(if pinned { "Unpin" } else { "Pin to top" }).icon(if pinned {
                    "pin-slash"
                } else {
                    "pin"
                }),
                {
                    let target = id.clone();
                    action(move |this, _, cx| this.toggle_pinned(&target, cx))
                },
            )
            .item(
                MenuItemData::new("Rename").icon("pencil").hint(hint("f2")),
                {
                    let target = id.clone();
                    action(move |this, window, cx| {
                        this.begin_rename_note(target.clone(), window, cx);
                    })
                },
            )
            .item(
                MenuItemData::new("Move to…")
                    .icon("arrow-right")
                    .hint(hint("mod+shift+m")),
                {
                    let target = id.clone();
                    action(move |this, _, cx| {
                        this.open_dialog(
                            DialogKind::MoveTo {
                                note_id: target.clone(),
                            },
                            cx,
                        )
                    })
                },
            )
            .item(
                MenuItemData::new("Duplicate")
                    .icon("copy")
                    .hint(hint("mod+d")),
                {
                    let target = id.clone();
                    action(move |this, _, cx| this.duplicate_note_by_id(target.clone(), cx))
                },
            )
            .item(MenuItemData::new("Reveal in Finder").icon("folder-open"), {
                let target = id.clone();
                action(move |this, _, cx| this.reveal_path(target.clone(), cx))
            }),
    );
    groups.push(
        MenuItems::new().item(MenuItemData::new("Copy link to note").icon("link"), {
            let target = id.clone();
            action(move |this, _, cx| super::copy_note_link(&target, this, cx))
        }),
    );
    groups.push(
        MenuItems::new().item(
            MenuItemData::new("Delete")
                .icon("trash")
                .hint(hint("mod+shift+backspace"))
                .danger(),
            {
                let target = id.clone();
                action(move |this, _, cx| this.trash_note_by_id(target.clone(), cx))
            },
        ),
    );

    let row_top = TOPBAR_HEIGHT + LIST_TOOLBAR_HEIGHT + index as f32 * row_height;
    // Gravity anchors `bottom-start` to the row's 24px `⋯` button, which overhangs the 17px title
    // line: the popup opens under the button (7.5px + title line + 4px offset into the row).
    let dots_bottom = row_top + 7.5 + 17.0;
    let mut top = dots_bottom + ANCHOR_GAP;
    let height = groups_height(&groups);
    if top + height > layout.height - 8.0 {
        // Flip above the anchor when there is no room below (Gravity's popup would do the same).
        top = (dots_bottom - height - ANCHOR_GAP).max(8.0);
    }
    let left = layout.sidebar_left + layout.sidebar_width - ROW_TRAILING_INSET;
    let max_height = layout.max_card_height(top);
    let card_div =
        card(&theme, None, left, top, max_height).child(group_list(&theme, &groups, &view));
    BuiltMenu {
        cards: vec![card_div.into_any_element()],
    }
}
