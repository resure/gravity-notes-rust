//! "Move to…" picker — `MoveToDialog.tsx` / `MoveToDialog.css`.
//!
//! A filter field over an indented, collapsible folder tree rebuilt from
//! [`gn_core::tree::build_move_targets`]. The note's current folder is shown but disabled; the
//! Root row filters uniformly with the rest. Collapse state belongs to the picker (opening it must
//! not touch the rail's).

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{AnyElement, App, AsyncApp, Context, WeakEntity, Window, div, prelude::*, px};

use gn_core::metadata::with_renamed;
use gn_core::note_text::dirname;
use gn_core::tree::{MoveTargetRow, build_move_targets};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

use super::chrome;
use super::session_mut;

/// One keyboard/click target: the special Root row, then the filtered folder tree.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub collapsed: bool,
    pub disabled: bool,
    pub matched: bool,
    pub is_root: bool,
}

pub fn render(
    state: &GravityNotes,
    note_id: String,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let app = cx.entity();
    let submit = {
        let app = app.clone();
        move |_window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| submit_first(this, cx));
        }
    };
    let input = chrome::ensure_filter(cx, &theme, "Filter folders\u{2026}", submit);
    let query = chrome::query(cx);
    let (collapsed, note_id) = {
        let collapsed = session_mut(cx, |session| session.move_to.collapsed.clone());
        (collapsed, note_id)
    };
    let entries = build_entries(state, &note_id, &collapsed, &query);
    let title = note_title(state, &note_id);

    let mut list = div()
        .id("move-to-list")
        .flex()
        .flex_col()
        .mt(px(10.0))
        .p(px(4.0))
        .max_h(px(320.0))
        .overflow_y_scroll()
        .border_1()
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2);
    if entries.is_empty() {
        list = list.child(
            div()
                .py(px(18.0))
                .px(px(8.0))
                .text_center()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(theme.text_3)
                .child(format!("No folders match \u{201c}{query}\u{201d}")),
        );
    }
    let active_index = if query.is_empty() {
        None
    } else {
        entries
            .iter()
            .position(|entry| entry.matched && !entry.disabled)
    };
    for (index, entry) in entries.iter().enumerate() {
        list = list.child(entry_row(
            &theme,
            &app,
            &note_id,
            entry,
            index,
            active_index == Some(index),
        ));
    }

    let body = div()
        .flex()
        .flex_col()
        .child(chrome::filter_field(&theme, &input))
        .child(list);

    let close = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let mut cancel = chrome::footer_button(
        &theme,
        "move-to-cancel",
        "Cancel",
        crate::widgets::button::ButtonVariant::Outlined,
    );
    cancel = cancel.on_click(close);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header(format!(
            "Move \u{201c}{title}\u{201d} to\u{2026}"
        )))
        .child(chrome::body(&theme, body))
        .child(chrome::footer([cancel]));
    chrome::frame(&theme, chrome::W_MOVE_TO, card, viewport, cx)
}

fn note_title(state: &GravityNotes, note_id: &str) -> String {
    if let Some(session) = &state.session {
        if session.meta.id == note_id {
            return session.meta.title.clone();
        }
    }
    state
        .active
        .as_ref()
        .and_then(|active| active.notes.iter().find(|note| note.id == note_id))
        .map(|note| note.title.clone())
        .unwrap_or_else(|| "note".to_string())
}

/// The rows the picker shows: Root first (unless filtered out), then the move targets.
pub fn build_entries(
    state: &GravityNotes,
    note_id: &str,
    collapsed: &HashSet<String>,
    query: &str,
) -> Vec<Entry> {
    let Some(active) = &state.active else {
        return Vec::new();
    };
    let current_folder = dirname(note_id);
    let q = query.trim().to_lowercase();
    let root_shown = q.is_empty() || "root".contains(&q);
    let rows: Vec<MoveTargetRow> = build_move_targets(
        &active.folders,
        &active.notes,
        &active.metadata,
        current_folder,
        collapsed,
        query,
    );
    let mut entries: Vec<Entry> = Vec::new();
    if root_shown {
        entries.push(root_entry(current_folder, &q));
    }
    entries.extend(rows.into_iter().map(|row| Entry {
        path: row.path,
        name: row.name,
        depth: row.depth,
        has_children: row.has_children,
        collapsed: row.collapsed,
        disabled: row.disabled,
        matched: row.matched,
        is_root: false,
    }));
    entries
}

/// The special Root destination: filtered like any row (empty query, or one matching "root") and
/// disabled when the note already lives at the root.
pub fn root_entry(current_folder: &str, query: &str) -> Entry {
    Entry {
        path: String::new(),
        name: "Root".to_string(),
        depth: 0,
        has_children: false,
        collapsed: false,
        disabled: current_folder.is_empty(),
        matched: !query.is_empty() && "root".contains(query),
        is_root: true,
    }
}

fn entry_row(
    theme: &Theme,
    app: &gpui::Entity<GravityNotes>,
    note_id: &str,
    entry: &Entry,
    index: usize,
    active: bool,
) -> impl IntoElement {
    let app = (*app).clone();
    let indent = 12.0 + entry.depth as f32 * 16.0;
    let mut row = div()
        .id(gpui::ElementId::Name(
            format!("move-to-row-{}", entry.path).into(),
        ))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .pl(px(indent))
        .pr(px(10.0))
        .rounded(px(tokens::R_SM))
        .text_size(px(tokens::FS_UI))
        .line_height(px(tokens::LH_UI))
        .font_weight(gpui::FontWeight(500.0))
        // `.move-to__row { letter-spacing: -0.003em }` at 13.5px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        .text_color(if entry.disabled {
            theme.text_4
        } else {
            theme.text_1
        });
    if active {
        row = row.bg(theme.bg_selected_strong);
    }
    if entry.disabled {
        row = row.cursor_default();
    } else {
        let hover_bg = theme.bg_hover;
        row = row.cursor_pointer().hover(move |this| this.bg(hover_bg));
    }

    // Caret slot: a disclosure toggle when the folder has children, else a fixed empty slot.
    if entry.has_children && !entry.is_root {
        let path = entry.path.clone();
        let collapsed = entry.collapsed;
        let toggle = {
            let app = app.clone();
            move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let path = path.clone();
                let _ = app.update(cx, move |_this, cx| {
                    session_mut(cx, |session| {
                        if !session.move_to.collapsed.remove(&path) {
                            session.move_to.collapsed.insert(path.clone());
                        }
                    });
                    cx.notify();
                });
            }
        };
        row = row.child(
            div()
                .id(("move-to-caret", index))
                .flex()
                .items_center()
                .justify_center()
                .w(px(16.0))
                .flex_none()
                .cursor_pointer()
                .text_color(theme.text_4)
                .child(glyph(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    12.0,
                    theme.text_4,
                ))
                .on_click(toggle),
        );
    } else {
        row = row.child(div().w(px(16.0)).flex_none());
    }

    row = row.child(glyph(
        if entry.is_root { "house" } else { "folder" },
        15.0,
        theme.text_4,
    ));
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(entry.name.clone()),
    );
    if entry.disabled {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .text_color(theme.text_4)
                .child("current"),
        );
    }
    if !entry.disabled {
        let path = entry.path.clone();
        let note_id = note_id.to_string();
        row = row.on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
            let app = app.clone();
            let path = path.clone();
            let note_id = note_id.clone();
            let _ = app.update(cx, move |this, cx| {
                move_note(this, cx, note_id.clone(), path.clone());
            });
        });
    }
    row
}

/// Enter in the filter: move to the first matching, enabled row. With an empty filter nothing is
/// picked (opening the picker and hitting Enter must not silently yank the note to the root).
pub fn submit_first(state: &mut GravityNotes, cx: &mut Context<GravityNotes>) {
    let query = chrome::query(cx);
    if query.is_empty() {
        return;
    }
    let collapsed = session_mut(cx, |session| session.move_to.collapsed.clone());
    let note_id = match &state.open_dialog {
        Some(crate::app::DialogKind::MoveTo { note_id }) => note_id.clone(),
        _ => return,
    };
    let entries = build_entries(state, &note_id, &collapsed, &query);
    let Some(entry) = entries
        .into_iter()
        .find(|entry| entry.matched && !entry.disabled && !entry.is_root)
    else {
        return;
    };
    move_note(state, cx, note_id, entry.path);
}

/// Move the note into `dest_folder` (`""` = root), then refresh the workspace + open session.
pub fn move_note(
    state: &mut GravityNotes,
    cx: &mut Context<GravityNotes>,
    note_id: String,
    dest_folder: String,
) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let moving = note_id.clone();
    let task = cx
        .background_executor()
        .spawn(async move { store.move_note(&moving, &dest_folder) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, move |this, cx| match result {
                Ok(meta) => {
                    let old_id = note_id.clone();
                    let new_id = meta.id.clone();
                    if let Some(active) = this.active.as_mut() {
                        active.metadata = with_renamed(&active.metadata, &old_id, &new_id);
                        let store = Arc::clone(&active.store);
                        let metadata = active.metadata.clone();
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    if let Some(session) = &mut this.session {
                        if session.meta.id == old_id {
                            session.meta = meta.clone();
                        }
                    }
                    this.load_snapshot_with_window(cx);
                    this.close_dialog(cx);
                    this.toast(format!("Moved \u{201c}{}\u{201d}", meta.title), cx);
                    cx.notify();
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

    #[test]
    fn root_row_filters_and_disables_itself() {
        let root = root_entry("Work", "");
        assert!(!root.disabled);
        assert!(!root.matched);
        // A note already at the root can't move there again.
        assert!(root_entry("", "").disabled);
        // The root matches "root" (and partials) but not other queries.
        assert!(root_entry("", "roo").matched);
        assert!(root_entry("Work", "root").matched);
        assert!(!root_entry("Work", "xyz").matched);
        assert!(!root_entry("Work", "root").disabled);
    }
}
