//! Workspace switcher — `WorkspaceSwitcherDialog.tsx` / `WorkspaceSwitcherDialog.css`.
//!
//! `⌃R`: a filter field over the remembered workspaces, most-recently-used first. Other workspaces
//! are listed above the current one (which is badged, not pickable), and a pinned "Open Folder…"
//! action sits below them, outside the filter. Removing an entry only drops it from recents; the
//! notes on disk are untouched. This is a single-window port, so there is no "open in new window".
//!
//! Keyboard model: the shared [`super::move_to::listbox`] (the original's `useListboxNav`) owns
//! ↑/↓ stepping (clamped, skipping the badged current workspace), ↵ opens the highlighted row,
//! ⌘↵ opens it in a new window, ⌘⌫ drops it from recents and Esc closes. The first selectable row
//! is pre-highlighted on open, so `⌃R ↵` hops straight to the most recent other workspace.

use std::sync::Arc;

use gpui::{
    AnyElement, App, AsyncApp, Context, FontWeight, KeyDownEvent, MouseMoveEvent, WeakEntity,
    Window, div, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::storage::{WorkspaceEntry, remove_workspace};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::ButtonVariant;

use super::chrome;
use super::move_to::{highlighted_name, listbox};

/// One row of the switcher: a workspace, or the pinned "Open Folder…" action.
#[derive(Clone, Debug)]
struct Row {
    id: String,
    name: String,
    path: Option<String>,
    disabled: bool,
    open_folder: bool,
}

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let app = cx.entity();
    let submit = {
        let app = app.clone();
        move |_window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| submit_active(this, cx));
        }
    };
    let input = chrome::ensure_filter(cx, &theme, "Filter workspaces\u{2026}", submit);
    super::move_to::debug_apply_query(cx, &input, "workspaces");
    let query = chrome::query(cx);
    let rows = build_rows(state, &query);
    let disabled: Vec<bool> = rows.iter().map(|row| row.disabled).collect();
    // The original pre-highlights the first selectable row on open and on every query change.
    let seed = seed_index(&rows);
    let active = listbox::sync(cx, &query, &disabled, seed);
    let scroll = listbox::scroll_handle(cx);
    if active >= 0 {
        scroll.scroll_to_item(active as usize);
    }

    let current_id = state.active.as_ref().map(|active| active.entry.id.clone());
    let mut list = div()
        .id("ws-switch-list")
        .flex()
        .flex_col()
        .mt(px(10.0))
        .p(px(4.0))
        .max_h(px(320.0))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .border_1()
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2);
    let matches = rows.iter().any(|row| !row.open_folder);
    if !query.is_empty() && !matches {
        list = list.child(
            div()
                .py(px(18.0))
                .px(px(8.0))
                .text_center()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(theme.text_3)
                .child(format!("No workspaces match \u{201c}{query}\u{201d}")),
        );
    }
    for (index, row) in rows.iter().enumerate() {
        list = list.child(row_element(
            &theme,
            &app,
            row,
            index,
            active == index as isize,
            &query,
            current_id.as_deref(),
        ));
    }

    let body = div()
        .flex()
        .flex_col()
        .child(chrome::filter_field(&theme, &input))
        .child(list)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
            handle_filter_key(this, event, cx)
        }));

    let close = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let mut cancel = chrome::footer_button(
        &theme,
        "ws-switch-cancel",
        "Cancel",
        ButtonVariant::Outlined,
    );
    cancel = cancel.on_click(close);
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .text_color(theme.text_4)
                .child("\u{21b5} open \u{b7} \u{2318}\u{21b5} new window \u{b7} \u{2318}\u{232b} remove"),
        )
        .child(cancel);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Switch workspace"))
        .child(chrome::body(&theme, body))
        .child(chrome::footer([footer]));
    chrome::frame(&theme, chrome::W_WORKSPACES, card, viewport, cx)
}

fn build_rows(state: &GravityNotes, query: &str) -> Vec<Row> {
    let current = state.active.as_ref().map(|active| active.entry.id.clone());
    let q = query.trim().to_lowercase();
    let to_row = |entry: &WorkspaceEntry| Row {
        id: entry.id.clone(),
        name: entry.label.clone(),
        path: Some(entry.path.clone()),
        disabled: current.as_deref() == Some(entry.id.as_str()),
        open_folder: false,
    };
    let mut rows: Vec<Row> = Vec::new();
    // Other workspaces first, most recently opened first — so the top row is the ↵ target.
    for entry in state.workspaces.iter() {
        if current.as_deref() == Some(entry.id.as_str()) {
            continue;
        }
        rows.push(to_row(entry));
    }
    // The current workspace last, for orientation.
    for entry in state.workspaces.iter() {
        if current.as_deref() == Some(entry.id.as_str()) {
            rows.push(to_row(entry));
        }
    }
    let mut rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| row_matches(row, &q))
        .collect();
    // A pinned action row, deliberately OUTSIDE the filter: a new folder is always one ↓/↵ away.
    rows.push(Row {
        id: "open-folder".to_string(),
        name: "Open Folder\u{2026}".to_string(),
        path: None,
        disabled: false,
        open_folder: true,
    });
    rows
}

/// Whether a workspace row survives the filter (name or path contains the query).
fn row_matches(row: &Row, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    row.name.to_lowercase().contains(query)
        || row
            .path
            .as_deref()
            .is_some_and(|path| path.to_lowercase().contains(query))
}

/// The pre-highlighted row: the first selectable one (the most recent OTHER workspace, or the
/// "Open Folder…" action when there is nothing else).
fn seed_index(rows: &[Row]) -> isize {
    rows.iter()
        .position(|row| !row.disabled)
        .map_or(-1, |index| index as isize)
}

/// ↑/↓ step the shared highlight; ⌘↵ opens the highlighted row in a new window and ⌘⌫ drops it
/// from recents (`useListboxNav`'s `onEnter`/`onRemove`). Unmodified Enter reaches
/// [`submit_active`] through the filter field's submit callback.
fn handle_filter_key(
    state: &mut GravityNotes,
    event: &KeyDownEvent,
    cx: &mut Context<GravityNotes>,
) {
    let keystroke = &event.keystroke;
    if !keystroke.modifiers.modified() {
        let delta = match keystroke.key.as_str() {
            "down" => 1,
            "up" => -1,
            _ => return,
        };
        let disabled = disabled_flags(state, cx);
        listbox::step(cx, &disabled, delta);
        listbox::reveal(cx);
        cx.notify();
        return;
    }
    if !keystroke.modifiers.platform {
        return;
    }
    match keystroke.key.as_str() {
        "enter" => commit_active(state, cx, true),
        // ⌘⌫ drops the highlighted workspace from recents (never the action row).
        "backspace" | "delete" => {
            let active = listbox::active(cx);
            if active < 0 {
                return;
            }
            let query = chrome::query(cx);
            let rows = build_rows(state, &query);
            let Some(row) = rows.get(active as usize) else {
                return;
            };
            if row.disabled || row.open_folder {
                return;
            }
            let id = row.id.clone();
            remove_from_recents(state, &id, cx);
        }
        _ => {}
    }
}

fn disabled_flags(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> Vec<bool> {
    let query = chrome::query(cx);
    build_rows(state, &query)
        .into_iter()
        .map(|row| row.disabled)
        .collect()
}

/// Drop `id` from the remembered workspaces (the original's `onRemove`; the notes stay on disk).
fn remove_from_recents(state: &mut GravityNotes, id: &str, cx: &mut Context<GravityNotes>) {
    remove_workspace(&mut state.workspaces, id);
    state.persisted.workspaces.remove(id);
    state.persisted.save();
    cx.notify();
}

fn row_element(
    theme: &Theme,
    app: &gpui::Entity<GravityNotes>,
    row: &Row,
    index: usize,
    active: bool,
    query: &str,
    current_id: Option<&str>,
) -> impl IntoElement {
    let app = (*app).clone();
    let id = row.id.clone();
    let mut element = div()
        .id(gpui::ElementId::Name(format!("ws-switch-row-{id}").into()))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(38.0))
        .py(px(3.0))
        .pl(px(12.0))
        .pr(px(10.0))
        .rounded(px(tokens::R_SM))
        .text_color(if row.disabled {
            theme.text_4
        } else {
            theme.text_1
        });
    if row.open_folder {
        element = element.mt(px(4.0)).border_t_1().border_color(theme.line);
    }
    if active {
        element = element.bg(theme.bg_selected_strong);
    }
    if !row.disabled {
        let hover_bg = theme.bg_hover;
        element = element
            .cursor_pointer()
            .hover(move |this| this.bg(hover_bg));
    }
    // Mouse motion tracks the keyboard highlight (the original's `onMouseMove`); disabled rows
    // never take it.
    {
        let app = app.clone();
        let disabled = row.disabled;
        element = element.on_mouse_move(move |_event: &MouseMoveEvent, _window, cx: &mut App| {
            if disabled || listbox::active(cx) == index as isize {
                return;
            }
            listbox::set_active(cx, index as isize);
            let app = app.clone();
            let _ = app.update(cx, |_this, cx| cx.notify());
        });
    }
    element = element.child(glyph(
        if row.open_folder {
            "folder-plus"
        } else {
            "folder"
        },
        15.0,
        theme.text_4,
    ));
    let mut text = div().flex().flex_col().flex_1().min_w_0().child(
        // `.ws-switch__name` (via `row_title`): 13.5/18, 500, -0.003em, with the first filter
        // match washed in the accent 30% token (`highlightMatch` + `.ws-switch__match`).
        div()
            .text_size(px(tokens::FS_UI))
            .line_height(px(tokens::LH_UI))
            .font_weight(FontWeight(500.0))
            .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
            .text_color(if row.disabled {
                theme.text_4
            } else {
                theme.text_1
            })
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(highlighted_name(
                &row.name,
                query,
                if row.disabled {
                    theme.text_4
                } else {
                    theme.text_1
                },
                theme.accent_selection,
                FontWeight(500.0),
                tokens::track(tokens::TRACK_CHROME, tokens::FS_UI),
            )),
    );
    if let Some(path) = &row.path {
        text = text.child(chrome::ellipsized_line(
            path.clone(),
            tokens::FS_PREVIEW,
            tokens::LH_PREVIEW,
            theme.text_4,
        ));
    }
    element = element.child(text);
    if row.disabled {
        element = element.child(
            div()
                .flex_none()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .text_color(theme.text_4)
                .child("current"),
        );
    }
    if !row.disabled && !row.open_folder {
        // "Open in new window" — the original's multi-window affordance for workspaces.
        let new_window_id = row.id.clone();
        let new_window_app = app.clone();
        let new_window_theme = theme.clone();
        element = element.child(
            div()
                .id(("ws-switch-new-window", index))
                .flex()
                .items_center()
                .justify_center()
                .w(px(22.0))
                .h(px(22.0))
                .flex_none()
                .rounded(px(tokens::R_SM))
                .cursor_pointer()
                .text_color(theme.text_3)
                .hover(move |this| {
                    this.bg(new_window_theme.bg_selected_strong)
                        .text_color(new_window_theme.text_1)
                })
                .child(glyph("new-window", 14.0, theme.text_3))
                .on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
                    cx.stop_propagation();
                    let app = new_window_app.clone();
                    let id = new_window_id.clone();
                    let _ = app.update(cx, move |this, cx| {
                        this.open_workspace_in_new_window(id, cx);
                        this.close_dialog(cx);
                    });
                }),
        );
        let remove_id = row.id.clone();
        let remove_app = app.clone();
        let hover_theme = theme.clone();
        element = element.child(
            div()
                .id(("ws-switch-remove", index))
                .flex()
                .items_center()
                .justify_center()
                .w(px(22.0))
                .h(px(22.0))
                .flex_none()
                .rounded(px(tokens::R_SM))
                .cursor_pointer()
                .text_color(theme.text_3)
                .hover(move |this| {
                    this.bg(hover_theme.bg_selected_strong)
                        .text_color(hover_theme.text_1)
                })
                .child(glyph("xmark", 12.0, theme.text_3))
                .on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
                    cx.stop_propagation();
                    let remove_app = remove_app.clone();
                    let remove_id = remove_id.clone();
                    let _ = remove_app.update(cx, move |this, cx| {
                        remove_from_recents(this, &remove_id, cx);
                    });
                }),
        );
    }
    // Open the row (or the folder picker) on click; disabled rows are inert.
    if !row.disabled {
        let open_row = row.clone();
        let open_app = app.clone();
        let current_id = current_id.map(str::to_string);
        element = element.on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
            let app = open_app.clone();
            let row = open_row.clone();
            let current_id = current_id.clone();
            let _ = app.update(cx, move |this, cx| {
                if current_id.as_deref() == Some(row.id.as_str()) {
                    return;
                }
                commit(this, cx, &row, false);
            });
        });
    }
    element
}

// ── Commit paths ─────────────────────────────────────────────────────────────────────────────

/// Enter: commit the keyboard-highlighted row (the original's pre-highlighted ↵ target).
pub fn submit_active(state: &mut GravityNotes, cx: &mut Context<GravityNotes>) {
    commit_active(state, cx, false);
}

fn commit_active(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, new_window: bool) {
    let active = listbox::active(cx);
    if active < 0 {
        return;
    }
    let query = chrome::query(cx);
    let rows = build_rows(state, &query);
    let Some(row) = rows.get(active as usize).cloned() else {
        return;
    };
    commit(state, cx, &row, new_window);
}

/// Commit one row: open a workspace in place / in a new window, or pick a folder for the pinned
/// action row.
fn commit(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, row: &Row, new_window: bool) {
    if row.disabled {
        return;
    }
    if row.open_folder {
        state.close_dialog(cx);
        // Original desktop can open a freshly picked folder in its own window
        // (`onOpenFolderInNewWindow`); the port's picker only opens in place, so ⌘↵ falls back.
        state.pick_folder(cx);
        return;
    }
    if let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.id == row.id)
        .cloned()
    {
        state.close_dialog(cx);
        if new_window {
            state.open_workspace_in_new_window(row.id.clone(), cx);
        } else {
            state.open_entry(entry, cx);
        }
    }
}

// ── Shell-level folder delete confirmation (`DialogKind::ConfirmDeleteFolder`) ─────────────

pub fn render_confirm_delete_folder(
    state: &GravityNotes,
    path: String,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let app = cx.entity();
    let message = format!(
        "Delete the empty folder \u{201c}{}\u{201d}? This can\u{2019}t be undone.",
        gn_core::note_text::format_crumb(&path)
    );
    let cancel = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let apply = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let app = app.clone();
            let path = path.clone();
            let _ = app.update(cx, move |this, cx| {
                this.close_dialog(cx);
                delete_folder(this, cx, path.clone());
            });
        }
    };
    let mut cancel_button = chrome::footer_button(
        &theme,
        "folder-delete-cancel",
        "Cancel",
        ButtonVariant::Outlined,
    );
    cancel_button = cancel_button.on_click(cancel);
    let mut apply_button = chrome::footer_button(
        &theme,
        "folder-delete-apply",
        "Delete Folder",
        ButtonVariant::OutlinedDanger,
    );
    apply_button = apply_button.on_click(apply);
    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Delete folder"))
        .child(chrome::body(
            &theme,
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(19.0))
                .text_color(theme.text_2)
                .child(message),
        ))
        .child(chrome::footer([apply_button, cancel_button]));
    chrome::frame(&theme, chrome::W_CONFIRM, card, viewport, cx)
}

fn delete_folder(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, path: String) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let background_path = path.clone();
    let task = cx
        .background_executor()
        .spawn(async move { store.remove_folder(&background_path) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    if let Some(active) = this.active.as_mut() {
                        active.metadata.pinned.retain(|pin| pin != &path);
                        active
                            .metadata
                            .created
                            .retain(|id, _| gn_core::note_text::dirname(id) != path);
                        let store = Arc::clone(&active.store);
                        let metadata = active.metadata.clone();
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    this.load_snapshot_with_window(cx);
                    this.toast("Folder deleted", cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    );
    task.detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, path: Option<&str>) -> Row {
        Row {
            id: name.into(),
            name: name.into(),
            path: path.map(str::to_string),
            disabled: false,
            open_folder: false,
        }
    }

    #[test]
    fn workspace_filter_matches_name_or_path_case_insensitively() {
        assert!(row_matches(&row("Notes", Some("/Users/me/Notes")), ""));
        assert!(row_matches(&row("Notes", Some("/Users/me/Notes")), "note"));
        assert!(row_matches(
            &row("Notes", Some("/Users/me/Notes")),
            "users/me"
        ));
        assert!(!row_matches(&row("Notes", Some("/Users/me/Notes")), "zzz"));
        assert!(!row_matches(&row("Notes", None), "users"));
    }

    #[test]
    fn seed_highlight_is_the_first_selectable_row() {
        // Others first, current workspace disabled, pinned action last.
        let rows = vec![row("Work", Some("/Work")), row("Open Folder…", None)];
        assert_eq!(seed_index(&rows), 0);
        let rows = vec![Row {
            disabled: true,
            ..row("Current", Some("/Current"))
        }];
        assert_eq!(seed_index(&rows), -1);
        let mut rows = vec![
            Row {
                disabled: true,
                ..row("Current", Some("/Current"))
            },
            Row {
                open_folder: true,
                ..row("Open Folder…", None)
            },
        ];
        assert_eq!(seed_index(&rows), 1);
        // The action row matched by the filter keeps the same rule.
        rows[0].disabled = false;
        assert_eq!(seed_index(&rows), 0);
    }

    #[test]
    fn highlighted_names_use_the_first_match_only() {
        use super::super::move_to::first_match;
        // `.ws-switch__match` marks the first case-insensitive occurrence, exactly like
        // `highlightMatch`; the shared helper is unit-tested in `move_to::tests`.
        assert_eq!(first_match("Monthly Notes", "not"), Some(8..11));
        assert_eq!(first_match("Monthly Notes", ""), None);
        assert_eq!(first_match("Monthly Notes", "zzz"), None);
    }
}
