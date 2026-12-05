//! The orb's app-wide menu — `TopBar.tsx`'s `orbMenu`.
//!
//! Group 1 is the save-state failure row (only when it needs attention), then the workspace recents
//! (each with its 7px status dot; the open one marked in the accent). Then the folder/library
//! actions, the view actions, and About — groups separated by gravity.css's one inset hairline.

use gpui::{Context, IntoElement, SharedString, div, prelude::*};

use crate::app::{DialogKind, GravityNotes, SaveState};
use crate::prefs::ThemePref;
use crate::ui::glyph::glyph;
use crate::widgets::menu::MenuItemData;

use super::{
    ANCHOR_GAP, BuiltMenu, DotKind, Geometry, MenuItems, ORB_BOTTOM, ORB_MENU_WIDTH, action, card,
    dot, hairline, hint, item_list, leading_icon, row, set_theme_submenu, theme_submenu_open,
};

/// How many workspaces the orb lists inline; the switcher dialog lists them all.
const MAX_RECENT_MENU: usize = 6;

const STATUS_ERROR: &str = "Save failed — changes aren't on disk";
const STATUS_CONFLICT: &str = "This note changed on disk";

pub fn build(
    state: &GravityNotes,
    layout: &Geometry,
    submenu_open: bool,
    cx: &mut Context<GravityNotes>,
) -> BuiltMenu {
    let theme = state.theme.clone();
    let view = cx.entity().downgrade();
    let left = layout.orb_left;
    let top = ORB_BOTTOM + ANCHOR_GAP;
    let max_height = layout.max_card_height(top);
    let mut card_div = card(&theme, Some(ORB_MENU_WIDTH), left, top, max_height);

    // ── Save-state failure row ──────────────────────────────────────────────────────────────
    let attention = match &state.save_state {
        SaveState::Error(_) => Some(STATUS_ERROR),
        SaveState::Conflict => Some(STATUS_CONFLICT),
        SaveState::Saving | SaveState::Saved => None,
    };
    let mut cursor_y = 4.0;
    if let Some(text) = attention {
        card_div = card_div.child(row(
            &theme,
            "orb-status",
            dot(&theme, DotKind::Danger).into_any_element(),
            SharedString::from(text),
            None,
            true,
            true,
        ));
        cursor_y += 28.0;
        card_div = card_div.child(hairline(&theme));
        cursor_y += 9.0;
    }

    // ── Workspaces + Open Folder… / Workspaces… ─────────────────────────────────────────────
    let active_workspace = state.active.as_ref().map(|active| active.entry.id.clone());
    for (index, workspace) in state.workspaces.iter().take(MAX_RECENT_MENU).enumerate() {
        let is_active = active_workspace.as_deref() == Some(workspace.id.as_str());
        let kind = if is_active {
            DotKind::Active
        } else {
            DotKind::Neutral
        };
        let workspace_row = row(
            &theme,
            ("orb-workspace", index),
            dot(&theme, kind).into_any_element(),
            SharedString::from(workspace.label.clone()),
            None,
            false,
            false,
        );
        let id = workspace.id.clone();
        let workspace_row = super::attach_action(
            workspace_row,
            &view,
            action(move |this, _, cx| {
                // Selecting the already-open workspace is a no-op in the original.
                if this.active.as_ref().map(|active| active.entry.id.as_str()) == Some(id.as_str())
                {
                    return;
                }
                this.open_workspace_by_id(&id, cx);
            }),
            true,
        );
        card_div = card_div.child(workspace_row);
        cursor_y += 28.0;
    }

    let open_group = MenuItems::new()
        .item(
            MenuItemData::new("Open Folder…").icon("folder-open"),
            action(|this, _, cx| this.pick_folder(cx)),
        )
        .item(
            MenuItemData::new("Workspaces…")
                .icon("new-window")
                .hint(hint("ctrl+r")),
            action(|this, _, cx| this.open_dialog(DialogKind::WorkspaceSwitcher, cx)),
        );
    card_div = card_div.child(item_list(&theme, &open_group, &view));
    cursor_y += 2.0 * 28.0;
    card_div = card_div.child(hairline(&theme));
    cursor_y += 9.0;

    // ── Library: export / import / attachments / trash / reload ─────────────────────────────
    let trash_count = state
        .active
        .as_ref()
        .map(|active| active.metadata.trashed.len())
        .unwrap_or(0);
    let mut trash_item = MenuItemData::new("Trash").icon("trash");
    if trash_count > 0 {
        trash_item = trash_item.hint(trash_count.to_string());
    }
    let library = MenuItems::new()
        .item(
            MenuItemData::new("Export all notes…").icon("export"),
            action(|this, _, cx| this.export_notes(cx)),
        )
        .item(
            MenuItemData::new("Import text files…").icon("import"),
            action(|this, _, cx| this.import_notes(cx)),
        )
        .item(
            MenuItemData::new("Manage attachments…").icon("paperclip"),
            action(|this, _, cx| this.open_dialog(DialogKind::Attachments, cx)),
        )
        .item(
            trash_item,
            action(|this, _, cx| this.open_dialog(DialogKind::Trash, cx)),
        )
        .item(
            MenuItemData::new("Reload notes").icon("refresh"),
            action(|this, _, cx| this.load_snapshot(cx)),
        );
    card_div = card_div.child(item_list(&theme, &library, &view));
    cursor_y += 5.0 * 28.0;
    card_div = card_div.child(hairline(&theme));
    cursor_y += 9.0;

    // ── View: panel toggles, Theme submenu, Settings, Shortcuts ─────────────────────────────
    let view_toggles = MenuItems::new()
        .item(
            MenuItemData::new("Show / hide left panel")
                .icon("pane-left")
                .hint(hint("mod+\\")),
            action(|this, _, cx| this.toggle_sidebar(cx)),
        )
        .item(
            MenuItemData::new("Show / hide folders")
                .icon("folder")
                .hint(hint("mod+shift+\\")),
            action(|this, _, cx| this.toggle_rail(cx)),
        );
    card_div = card_div.child(item_list(&theme, &view_toggles, &view));
    cursor_y += 2.0 * 28.0;

    // The Theme row expands a nested card instead of acting directly.
    let theme_row_y = cursor_y;
    let theme_row = row(
        &theme,
        "orb-theme",
        leading_icon("contrast", theme.text_3),
        SharedString::from("Theme"),
        Some(SharedString::from(theme_pref_label(state.prefs.theme))),
        false,
        false,
    )
    .when(submenu_open, |this| this.bg(theme.bg_hover))
    .child(div().flex_none().text_color(theme.text_3).child(glyph(
        "chevron-right",
        12.0,
        theme.text_3,
    )));
    let toggle_submenu = {
        let view = view.clone();
        theme_row.on_click(move |_, _, cx| {
            let Some(view) = view.upgrade() else {
                return;
            };
            let _ = view.update(cx, |_, cx| {
                set_theme_submenu(!theme_submenu_open(cx), cx);
                cx.notify();
            });
        })
    };
    card_div = card_div.child(toggle_submenu);
    cursor_y += 28.0;

    let rest = MenuItems::new()
        .item(
            MenuItemData::new("Settings…")
                .icon("gear")
                .hint(hint("mod+,")),
            action(|this, _, cx| this.open_dialog(DialogKind::Settings, cx)),
        )
        .item(
            MenuItemData::new("Keyboard shortcuts")
                .icon("keyboard")
                .hint(hint("mod+/")),
            action(|this, _, cx| this.open_dialog(DialogKind::Shortcuts, cx)),
        );
    card_div = card_div.child(item_list(&theme, &rest, &view));
    cursor_y += 2.0 * 28.0;
    card_div = card_div.child(hairline(&theme));
    cursor_y += 9.0;

    let about = MenuItems::new()
        .item(
            MenuItemData::new("Check for Updates\u{2026}").icon("refresh"),
            action(|this, _, cx| this.open_update_dialog(cx)),
        )
        .item(
            MenuItemData::new("About Gravity Notes").icon("house"),
            action(|this, _, cx| this.open_dialog(DialogKind::About, cx)),
        );
    card_div = card_div.child(item_list(&theme, &about, &view));
    let _ = cursor_y;

    let mut cards = vec![card_div.into_any_element()];

    // ── Theme submenu: Light / Dark / System, check marks ──────────────────────────────────
    if submenu_open {
        let submenu_left = left + ORB_MENU_WIDTH;
        let submenu_top = top + theme_row_y - 4.0;
        let submenu_max = layout.max_card_height(submenu_top);
        let mut entries = MenuItems::new();
        for pref in [ThemePref::Light, ThemePref::Dark, ThemePref::System] {
            let mut data = MenuItemData::new(theme_pref_label(pref));
            if state.prefs.theme == pref {
                data = data.icon("check");
            }
            entries = entries.item(
                data,
                action(move |this, _, cx| {
                    this.set_theme_pref(pref, cx);
                }),
            );
        }
        let submenu = card(&theme, None, submenu_left, submenu_top, submenu_max)
            .child(item_list(&theme, &entries, &view));
        cards.push(submenu.into_any_element());
    }

    BuiltMenu { cards }
}

fn theme_pref_label(pref: ThemePref) -> &'static str {
    match pref {
        ThemePref::System => "System",
        ThemePref::Light => "Light",
        ThemePref::Dark => "Dark",
    }
}
