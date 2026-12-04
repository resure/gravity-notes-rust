//! Trash sheet — `TrashDialog.tsx` / `TrashDialog.css`.
//!
//! Lists the soft-deleted notes (`store.list_trash()` joined with the sidecar's `trashed` registry
//! for the original folder + deletion time) and restores or permanently deletes them. Both delete
//! paths are confirmed; restoring is safe and immediate. The list loads on open and refreshes the
//! workspace listing after every mutation.

use std::sync::Arc;

use gpui::{AnyElement, App, AsyncApp, Context, WeakEntity, Window, div, prelude::*, px};

use gn_core::metadata::{
    with_created_stamp, with_icon, with_note_appearance, with_trash_emptied, without_trash_entry,
};
use gn_core::note_text::format_crumb;
use gn_core::storage::StoreError;
use gn_core::types::NotesMetadata;

use crate::app::GravityNotes;
use crate::storage::{Store, now_ms};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::{ButtonSize, ButtonVariant, button, button_label};

use super::chrome;
use super::{TrashPending, TrashRow};

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    ensure_loaded(state, cx);
    let (loading, rows, pending) = super::session_mut(cx, |session| {
        (
            session.trash.loading,
            session.trash.rows.clone(),
            session.trash.pending.clone(),
        )
    });
    if let Some(pending) = pending {
        return confirm(&theme, &rows, pending, viewport, cx);
    }
    card(&theme, loading, rows, viewport, cx)
}

fn card(
    theme: &Theme,
    loading: bool,
    rows: Vec<TrashRow>,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let app = cx.entity();
    let body = if loading {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children((0..3).map(|_| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .py(px(7.0))
                    .px(px(10.0))
                    .child(chrome::skeleton(theme, 160.0))
                    .child(chrome::skeleton(theme, 96.0))
            }))
            .into_any_element()
    } else if rows.is_empty() {
        chrome::empty_state(
            theme,
            "trash",
            "Trash is empty",
            "Deleted notes land here, ready to restore.",
        )
        .into_any_element()
    } else {
        let count = rows.len();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(360.0))
            .id("trash-list");
        list = list.overflow_y_scroll();
        for row in rows {
            list = list.child(trash_row(theme, &app, row));
        }
        let plural = if count == 1 { "" } else { "s" };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(8.0))
                    .text_size(px(tokens::FS_PREVIEW))
                    .line_height(px(tokens::LH_PREVIEW))
                    .text_color(theme.text_3)
                    .child(format!(
                        "{count} note{plural} \u{b7} restore to recover, or delete permanently"
                    )),
            )
            .child(list)
            .into_any_element()
    };

    let cancel = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let empty = {
        let count = count_of(cx);
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            if count == 0 {
                return;
            }
            let _ = app.update(cx, |_this, cx| {
                super::session_mut(cx, |session| {
                    session.trash.pending = Some(TrashPending::Empty);
                });
                cx.notify();
            });
        }
    };

    let mut footer = Vec::new();
    if count_of(cx) > 0 {
        let mut apply = chrome::footer_button(
            theme,
            "trash-empty",
            format!("Empty Trash ({})", count_of(cx)),
            ButtonVariant::OutlinedDanger,
        );
        apply = apply.on_click(empty);
        footer.push(apply);
    }
    let mut cancel_button =
        chrome::footer_button(theme, "trash-close", "Close", ButtonVariant::Outlined);
    cancel_button = cancel_button.on_click(cancel);
    footer.push(cancel_button);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Trash"))
        .child(chrome::body(theme, body))
        .child(chrome::footer(footer));
    chrome::frame(theme, chrome::W_TRASH, card, viewport, cx)
}

fn count_of(cx: &mut Context<GravityNotes>) -> usize {
    super::session_mut(cx, |session| session.trash.rows.len())
}

fn trash_row(theme: &Theme, app: &gpui::Entity<GravityNotes>, row: TrashRow) -> impl IntoElement {
    let crumb = format_crumb(&row.original_path);
    let mut sub = chrome::row_sub(theme);
    if !crumb.is_empty() {
        sub = sub
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(theme.text_3)
                    .child(glyph("folder", 12.0, theme.text_3))
                    .child(crumb),
            )
            .child("\u{b7}");
    }
    sub = sub.child(format!("deleted {}", format_ago(row.trashed_at)));

    let restore = {
        let app = app.clone();
        let row = row.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let row = row.clone();
            let _ = app.update(cx, move |this, cx| restore(this, cx, row.clone()));
        }
    };
    let purge = {
        let app = app.clone();
        let id = row.id.clone();
        let title = row.title.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let id = id.clone();
            let title = title.clone();
            let _ = app.update(cx, move |_this, cx| {
                super::session_mut(cx, |session| {
                    session.trash.pending = Some(TrashPending::Purge {
                        id: id.clone(),
                        title: title.clone(),
                    });
                });
                cx.notify();
            });
        }
    };

    let restore_button = button(
        theme,
        "trash-restore",
        ButtonVariant::Flat,
        ButtonSize::M,
        false,
    )
    .gap(px(6.0))
    .child(glyph("refresh", 15.0, theme.text_2))
    .child(button_label("Restore", ButtonSize::M))
    .on_click(restore);
    let purge_button =
        chrome::flat_icon_button(theme, "trash-purge", "trash", None).on_click(purge);

    let t = theme.clone();
    div()
        .id(gpui::ElementId::Name(
            format!("trash-row-{}", row.id).into(),
        ))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .py(px(7.0))
        .pl(px(12.0))
        .pr(px(10.0))
        .rounded(px(tokens::R_MD))
        .hover(move |this| this.bg(t.bg_hover))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(chrome::row_title(theme, row.title.clone()))
                .child(sub),
        )
        .child(restore_button)
        .child(purge_button)
}

fn confirm(
    theme: &Theme,
    rows: &[TrashRow],
    pending: TrashPending,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let (title, message) = match &pending {
        TrashPending::Empty => {
            let count = rows.len();
            let plural = if count == 1 { "" } else { "s" };
            (
                "Empty Trash",
                format!(
                    "Permanently delete all {count} note{plural} in the Trash? This can\u{2019}t be undone."
                ),
            )
        }
        TrashPending::Purge { title, .. } => {
            let shown = if title.is_empty() {
                "Untitled"
            } else {
                title.as_str()
            };
            (
                "Delete permanently",
                format!("Permanently delete \u{201c}{shown}\u{201d}? This can\u{2019}t be undone."),
            )
        }
    };
    let app = cx.entity();
    let close_pending = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |_this, cx| {
                super::session_mut(cx, |session| session.trash.pending = None);
                cx.notify();
            });
        }
    };
    let confirm_action = {
        let app = app.clone();
        let pending = pending.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let pending = pending.clone();
            let _ = app.update(cx, move |this, cx| {
                super::session_mut(cx, |session| session.trash.pending = None);
                match pending {
                    TrashPending::Purge { id, .. } => purge(this, cx, id),
                    TrashPending::Empty => empty(this, cx),
                }
            });
        }
    };
    let mut cancel = chrome::footer_button(
        theme,
        "trash-confirm-cancel",
        "Cancel",
        ButtonVariant::Outlined,
    );
    cancel = cancel.on_click(close_pending);
    let mut apply = chrome::footer_button(
        theme,
        "trash-confirm-apply",
        "Delete",
        ButtonVariant::OutlinedDanger,
    );
    apply = apply.on_click(confirm_action);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header(title))
        .child(chrome::body(
            theme,
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(19.0))
                .text_color(theme.text_2)
                .child(message),
        ))
        .child(chrome::footer([apply, cancel]));
    chrome::frame(theme, chrome::W_CONFIRM, card, viewport, cx)
}

// ── Loading + actions ───────────────────────────────────────────────────────────────────────

fn ensure_loaded(state: &GravityNotes, cx: &mut Context<GravityNotes>) {
    let needed = super::session_mut(cx, |session| {
        !session.trash.loaded && !session.trash.loading
    });
    if !needed {
        return;
    }
    let Some(store) = state
        .active
        .as_ref()
        .map(|active| Arc::clone(&active.store))
    else {
        super::session_mut(cx, |session| {
            session.trash.loading = false;
            session.trash.loaded = true;
        });
        return;
    };
    let generation = super::session_mut(cx, |session| {
        session.trash.loading = true;
        session.generation
    });
    let this = cx.entity().downgrade();
    let task = cx
        .background_executor()
        .spawn(async move { store.list_trash() });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                // The user switched sheets while this read was in flight.
                if super::session_mut(cx, |session| session.generation) != generation {
                    return;
                }
                match result {
                    Ok(metas) => {
                        let registry = this
                            .active
                            .as_ref()
                            .map(|active| active.metadata.clone())
                            .unwrap_or_default();
                        let rows = metas
                            .into_iter()
                            .map(|meta| {
                                let entry =
                                    registry.trashed.iter().find(|entry| entry.id == meta.id);
                                TrashRow {
                                    id: meta.id.clone(),
                                    title: if meta.title.is_empty() {
                                        "Untitled".to_string()
                                    } else {
                                        meta.title.clone()
                                    },
                                    original_path: entry
                                        .map(|entry| entry.original_path.clone())
                                        .unwrap_or_default(),
                                    trashed_at: entry.map(|entry| entry.trashed_at).unwrap_or(0),
                                }
                            })
                            .collect();
                        super::session_mut(cx, |session| {
                            session.trash.loading = false;
                            session.trash.loaded = true;
                            session.trash.rows = rows;
                        });
                    }
                    Err(error) => {
                        super::session_mut(cx, |session| {
                            session.trash.loading = false;
                            session.trash.loaded = true;
                        });
                        this.toast(error.to_string(), cx);
                    }
                }
                cx.notify();
            });
        },
    );
    // The task only lives for the request; detaching keeps it running while the sheet is open.
    task.detach();
}

fn restore(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, row: TrashRow) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let entry = active
        .metadata
        .trashed
        .iter()
        .find(|entry| entry.id == row.id)
        .cloned();
    let dest = entry
        .as_ref()
        .map(|entry| entry.original_path.clone())
        .unwrap_or_else(|| row.original_path.clone());
    let trash_id = row.id.clone();
    let this = cx.entity().downgrade();
    let task = cx
        .background_executor()
        .spawn(async move { store.restore(&trash_id, &dest) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, move |this, cx| match result {
                Ok(meta) => {
                    if let Some(active) = this.active.as_mut() {
                        let mut next = without_trash_entry(&active.metadata, &row.id);
                        if let Some(entry) = &entry {
                            let created = entry
                                .created
                                .filter(|stamp| *stamp > 0)
                                .or(meta.updated_at)
                                .unwrap_or_else(now_ms);
                            next = with_created_stamp(&next, &meta.id, created);
                            if let Some(icon) = &entry.icon {
                                next = with_icon(&next, &meta.id, icon);
                            }
                            if let Some(appearance) = &entry.appearance {
                                next = with_note_appearance(&next, &meta.id, appearance);
                            }
                        }
                        active.metadata = next;
                        persist_metadata(Arc::clone(&active.store), active.metadata.clone(), cx);
                    }
                    super::session_mut(cx, |session| {
                        session.trash.rows.retain(|existing| existing.id != row.id);
                    });
                    let title = meta.title.clone();
                    this.load_snapshot_with_window(cx);
                    this.toast(format!("Restored \u{201c}{title}\u{201d}"), cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    );
    task.detach();
}

fn purge(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, trash_id: String) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let id = trash_id.clone();
    let task = cx
        .background_executor()
        .spawn(async move { store.purge(&id) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result: Result<(), StoreError> = task.await;
            let _ = this.update(cx, move |this, cx| match result {
                Ok(()) => {
                    if let Some(active) = this.active.as_mut() {
                        active.metadata = without_trash_entry(&active.metadata, &trash_id);
                        persist_metadata(Arc::clone(&active.store), active.metadata.clone(), cx);
                    }
                    super::session_mut(cx, |session| {
                        session.trash.rows.retain(|row| row.id != trash_id);
                    });
                    this.load_snapshot_with_window(cx);
                    this.toast("Deleted permanently", cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    );
    task.detach();
}

fn empty(state: &mut GravityNotes, cx: &mut Context<GravityNotes>) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let task = cx
        .background_executor()
        .spawn(async move { store.empty_trash() });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result: Result<(), StoreError> = task.await;
            let _ = this.update(cx, move |this, cx| match result {
                Ok(()) => {
                    if let Some(active) = this.active.as_mut() {
                        active.metadata = with_trash_emptied(&active.metadata);
                        persist_metadata(Arc::clone(&active.store), active.metadata.clone(), cx);
                    }
                    super::session_mut(cx, |session| session.trash.rows.clear());
                    this.load_snapshot_with_window(cx);
                    this.toast("Trash emptied", cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    );
    task.detach();
}

fn persist_metadata(store: Store, metadata: NotesMetadata, cx: &mut Context<GravityNotes>) {
    cx.background_executor()
        .spawn(async move {
            let _ = store.write_metadata(&metadata);
        })
        .detach();
}

/// Compact "deleted X ago" relative time. A non-positive/unknown stamp (orphan, no recorded time)
/// reads as "recently" rather than the bogus ~56-years-ago epoch 0 would otherwise produce.
pub fn format_ago(ts: i64) -> String {
    if ts <= 0 {
        return "recently".to_string();
    }
    let now = now_ms();
    let diff = (now - ts).max(0);
    let min = diff / 60_000;
    if min < 1 {
        return "just now".to_string();
    }
    if min < 60 {
        return format!("{min} min ago");
    }
    let hr = min / 60;
    if hr < 24 {
        return format!("{hr} hour{} ago", plural(hr));
    }
    let day = hr / 24;
    if day < 30 {
        return format!("{day} day{} ago", plural(day));
    }
    let mo = day / 30;
    if mo < 12 {
        return format!("{mo} month{} ago", plural(mo));
    }
    let yr = mo / 12;
    format!("{yr} year{} ago", plural(yr))
}

fn plural(n: i64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_ago_uses_the_original_buckets() {
        assert_eq!(format_ago(0), "recently");
        assert_eq!(format_ago(-5), "recently");
        let now = now_ms();
        assert_eq!(format_ago(now - 1_000), "just now");
        assert_eq!(format_ago(now - 30 * 60_000), "30 min ago");
        assert_eq!(format_ago(now - 61 * 60_000), "1 hour ago");
        assert_eq!(format_ago(now - 5 * 3_600_000), "5 hours ago");
        assert_eq!(format_ago(now - 26 * 3_600_000), "1 day ago");
        assert_eq!(format_ago(now - 3 * 86_400_000), "3 days ago");
        assert_eq!(format_ago(now - 35 * 86_400_000), "1 month ago");
        assert_eq!(format_ago(now - 400 * 86_400_000), "1 year ago");
    }
}
