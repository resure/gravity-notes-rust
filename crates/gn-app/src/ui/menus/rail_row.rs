//! A folder-rail row's context menu — `FolderRail.tsx`'s shared `folderMenuItems`.
//!
//! The rail mounts one menu state (`MenuKind::RailRow(path)`) for the row that was right-clicked;
//! its card hangs under the row, aligned with the rows' 8px inset. Delete is disabled rather than
//! hidden unless the folder is truly empty (no notes, no files, no subfolders), like the original.

use gpui::{Context, IntoElement, prelude::*};

use crate::app::{DialogKind, GravityNotes};
use crate::widgets::menu::MenuItemData;

use super::{
    ANCHOR_GAP, BuiltMenu, Geometry, MenuItems, TOPBAR_HEIGHT, action, card, group_list,
    groups_height, hint, todo,
};

// Mirrors of `ui::folder_rail`'s row layout constants (that module keeps them private).
const RAIL_PADDING_Y: f32 = 6.0;
const RAIL_GROUP_LABEL_HEIGHT: f32 = 24.0;
const RAIL_ROW_HEIGHT: f32 = 28.0;
const RAIL_GAP: f32 = 1.0;
const RAIL_FOLDERS_LABEL_TOP: f32 = 8.0;
const RAIL_ROW_INSET: f32 = 8.0;

/// The row list starts after `Library` (24), All Notes (28) and the `Folders` label (8 + 24), with
/// 1px gaps between all of them.
const RAIL_ROWS_TOP: f32 = TOPBAR_HEIGHT
    + RAIL_PADDING_Y
    + RAIL_GROUP_LABEL_HEIGHT
    + RAIL_GAP
    + RAIL_ROW_HEIGHT
    + RAIL_GAP
    + RAIL_FOLDERS_LABEL_TOP
    + RAIL_GROUP_LABEL_HEIGHT
    + RAIL_GAP;

pub fn build(
    state: &GravityNotes,
    layout: &Geometry,
    path: &str,
    cx: &mut Context<GravityNotes>,
) -> BuiltMenu {
    let theme = state.theme.clone();
    let view = cx.entity().downgrade();
    if state.active.is_none() {
        return BuiltMenu::empty();
    }
    let rows = state.folder_rows();
    let Some(index) = rows.iter().position(|row| row.path == path) else {
        return BuiltMenu::empty();
    };
    let folder = rows[index].clone();
    let deletable = folder.note_count == 0 && folder.file_count == 0 && !folder.has_children;
    let pinned = folder.pinned;
    let path_owned = path.to_string();

    // FolderRail.tsx's `folderMenuItems`: one group of row actions (with the cursor's "New note"
    // convenience on top) and Delete in its own group so the menu draws one hairline above it.
    let groups =
        vec![
            MenuItems::new()
                .item(MenuItemData::new("New note").icon("plus"), {
                    let target = path_owned.clone();
                    action(move |this, _, cx| {
                        this.select_folder(Some(target.clone()), cx);
                        this.new_note(cx);
                    })
                })
                .item(
                    MenuItemData::new(if pinned { "Unpin" } else { "Pin to top" })
                        .icon(if pinned { "pin-slash" } else { "pin" }),
                    {
                        let target = path_owned.clone();
                        action(move |this, _, cx| this.toggle_pinned(&target, cx))
                    },
                )
                .item(
                    MenuItemData::new("Rename").icon("pencil").hint(hint("f2")),
                    {
                        let target = path_owned.clone();
                        action(move |this, window, cx| {
                            this.begin_rename_folder(target.clone(), window, cx);
                        })
                    },
                )
                .item(
                    MenuItemData::new("New subfolder")
                        .icon("folder-plus")
                        .hint(hint("n")),
                    {
                        let target = path_owned.clone();
                        action(move |this, window, cx| {
                            this.begin_new_subfolder(target.clone(), window, cx);
                        })
                    },
                )
                .item(MenuItemData::new("Reveal in Finder").icon("folder-open"), {
                    let target = path_owned.clone();
                    action(move |this, _, cx| this.reveal_path(target.clone(), cx))
                }),
            MenuItems::new().item(
                MenuItemData::new("Delete folder")
                    .icon("trash")
                    .danger()
                    .disabled(!deletable),
                {
                    let target = path_owned.clone();
                    action(move |this, _, cx| {
                        this.open_dialog(
                            DialogKind::ConfirmDeleteFolder {
                                path: target.clone(),
                            },
                            cx,
                        )
                    })
                },
            ),
        ];

    let row_top = RAIL_ROWS_TOP + index as f32 * (RAIL_ROW_HEIGHT + RAIL_GAP);
    let row_bottom = row_top + RAIL_ROW_HEIGHT;
    let mut top = row_bottom + ANCHOR_GAP;
    let height = groups_height(&groups);
    if top + height > layout.height - 8.0 {
        top = (row_top - height - ANCHOR_GAP).max(8.0);
    }
    let left = RAIL_ROW_INSET;
    let max_height = layout.max_card_height(top);
    let card_div =
        card(&theme, None, left, top, max_height).child(group_list(&theme, &groups, &view));
    BuiltMenu {
        cards: vec![card_div.into_any_element()],
    }
}
