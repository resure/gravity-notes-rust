//! Attachments manager — `AttachmentsDialog.tsx` / `AttachmentsDialog.css`.
//!
//! Lists every stored `Attachments/…` file with its size and how many notes (live + trashed)
//! reference it; orphaned files can be bulk-deleted, and single deletes warn while the file is
//! still referenced. Image thumbnails are not rendered yet (the port has no attachment image
//! loader); each row wears a paperclip tile instead. The list loads on open; deletes confirm inline.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{AnyElement, App, AsyncApp, Context, WeakEntity, Window, div, prelude::*, px};

use gn_core::note_text::{attachment_refs_in, format_crumb};
use gn_core::storage::StoreError;
use gn_core::types::AttachmentMeta;

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::ui::images;
use crate::widgets::button::ButtonVariant;

use super::chrome::{self, Segment};
use super::{AttachmentRow, AttachmentsPending, AttachmentsSort, AttachmentsState};

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    ensure_loaded(state, cx);
    let (loading, mut rows, usage, sort, pending) = super::session_mut(cx, |session| {
        (
            session.attachments.loading,
            session.attachments.rows.clone(),
            session.attachments.usage.clone(),
            session.attachments.sort,
            session.attachments.pending.clone(),
        )
    });
    sort_rows(&mut rows, sort);
    if let Some(pending) = pending {
        return confirm(&theme, pending, viewport, cx);
    }
    let orphans: Vec<String> = rows
        .iter()
        .filter(|row| row.used_by == 0)
        .map(|row| row.ref_.clone())
        .collect();
    let store = state.active.as_ref().map(|active| active.store.clone());
    card(
        &theme,
        loading,
        rows,
        &usage,
        sort,
        orphans,
        viewport,
        store.as_ref(),
        cx,
    )
}

fn card(
    theme: &Theme,
    loading: bool,
    rows: Vec<AttachmentRow>,
    _usage: &BTreeMap<String, usize>,
    sort: AttachmentsSort,
    orphans: Vec<String>,
    viewport: gpui::Size<gpui::Pixels>,
    store: Option<&crate::storage::Store>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let app = cx.entity();
    let body = if loading {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children((0..4).map(|_| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(6.0))
                    .child(
                        chrome::skeleton(theme, 40.0)
                            .h(px(40.0))
                            .rounded(px(tokens::R_XS)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(chrome::skeleton(theme, 180.0))
                            .child(chrome::skeleton(theme, 110.0)),
                    )
            }))
            .into_any_element()
    } else if rows.is_empty() {
        chrome::empty_state(
            theme,
            "paperclip",
            "No attachments yet",
            "Drop or paste an image into a note to add one.",
        )
        .into_any_element()
    } else {
        let count = rows.len();
        let plural = if count == 1 { "" } else { "s" };
        let sort_select = {
            let app = app.clone();
            move |index: usize, _window: &mut Window, cx: &mut App| {
                let _ = app.update(cx, move |_this, cx| {
                    super::session_mut(cx, |session| {
                        session.attachments.sort = AttachmentsSort::from_index(index);
                    });
                    cx.notify();
                });
            }
        };
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .mb(px(6.0))
            .child(
                div()
                    .text_size(px(tokens::FS_PREVIEW))
                    .line_height(px(tokens::LH_PREVIEW))
                    .text_color(theme.text_3)
                    .child(format!("{count} file{plural}")),
            )
            .child(chrome::segmented(
                theme,
                "seg-attachments-sort",
                vec![
                    Segment::new("Recent"),
                    Segment::new("Largest"),
                    Segment::new("Name"),
                ],
                sort.index(),
                sort_select,
            ));
        let mut list = div()
            .id("attachments-list")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .max_h(px(360.0))
            .overflow_y_scroll();
        for row in rows {
            list = list.child(attachment_row(theme, &app, row, store, cx));
        }
        div()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(list)
            .into_any_element()
    };

    let app = cx.entity();
    let close = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let mut footer = Vec::new();
    if !orphans.is_empty() {
        let app = app.clone();
        let refs = orphans.clone();
        let apply = move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let app = app.clone();
            let refs = refs.clone();
            let _ = app.update(cx, move |_this, cx| {
                super::session_mut(cx, |session| {
                    session.attachments.pending = Some(AttachmentsPending {
                        refs: refs.clone(),
                        used_by: 0,
                        label: String::new(),
                        bulk: true,
                    });
                });
                cx.notify();
            });
        };
        let count = orphans.len();
        let mut button = chrome::footer_button(
            theme,
            "attachments-delete-unused",
            format!("Delete unused ({count})"),
            ButtonVariant::OutlinedDanger,
        );
        button = button.on_click(apply);
        footer.push(button);
    }
    let mut close_button =
        chrome::footer_button(theme, "attachments-close", "Close", ButtonVariant::Outlined);
    close_button = close_button.on_click(close);
    footer.push(close_button);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Attachments"))
        .child(chrome::body(theme, body))
        .child(chrome::footer(footer));
    chrome::frame(theme, chrome::W_ATTACHMENTS, card, viewport, cx)
}

fn attachment_row(
    theme: &Theme,
    app: &gpui::Entity<GravityNotes>,
    row: AttachmentRow,
    store: Option<&crate::storage::Store>,
    cx: &mut gpui::App,
) -> impl IntoElement {
    let app = (*app).clone();
    let mut sub = chrome::row_sub(theme).child(format_bytes(row.size));
    if row.used_by == 0 {
        sub = sub.child(chrome::danger_chip(theme, "Unused"));
    } else {
        let plural = if row.used_by == 1 { "" } else { "s" };
        sub = sub.child(format!("\u{b7} Used by {} note{plural}", row.used_by));
    }

    let reveal = {
        let app = app.clone();
        let ref_ = row.ref_.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let reference = ref_.clone();
            let _ = app.update(cx, move |this, cx| reveal(this, cx, reference.clone()));
        }
    };
    let delete = {
        let app = app.clone();
        let ref_ = row.ref_.clone();
        let name = row.name.clone();
        let used_by = row.used_by;
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let reference = ref_.clone();
            let label = name.clone();
            let _ = app.update(cx, move |_this, cx| {
                super::session_mut(cx, |session| {
                    session.attachments.pending = Some(AttachmentsPending {
                        refs: vec![reference.clone()],
                        used_by,
                        label: label.clone(),
                        bulk: false,
                    });
                });
                cx.notify();
            });
        }
    };

    let t = theme.clone();
    div()
        .id(gpui::ElementId::Name(
            format!("attachment-row-{}", row.ref_).into(),
        ))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .py(px(6.0))
        .pl(px(4.0))
        .pr(px(6.0))
        .rounded(px(tokens::R_MD))
        .hover(move |this| this.bg(t.bg_hover))
        .child(match store {
            Some(store) if images::extension_format(&row.name).is_some() => {
                images::render_thumbnail(theme, store, &row.ref_, &row.name, 40.0, cx)
            }
            _ => div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(40.0))
                .h(px(40.0))
                .rounded(px(tokens::R_XS))
                .bg(theme.bg_selected)
                .child(glyph("paperclip", 16.0, theme.text_3))
                .into_any_element(),
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(chrome::row_title(theme, row.name.clone()))
                .child(sub),
        )
        .child(
            chrome::flat_icon_button(theme, "attachment-reveal", "folder-open", None)
                .on_click(reveal),
        )
        .child(chrome::flat_icon_button(theme, "attachment-delete", "trash", None).on_click(delete))
}

fn confirm(
    theme: &Theme,
    pending: AttachmentsPending,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let app = cx.entity();
    let message = confirm_message(&pending);
    let cancel = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |_this, cx| {
                super::session_mut(cx, |session| session.attachments.pending = None);
                cx.notify();
            });
        }
    };
    let apply = {
        let app = app.clone();
        let refs = pending.refs.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let refs = refs.clone();
            let _ = app.update(cx, move |this, cx| {
                super::session_mut(cx, |session| session.attachments.pending = None);
                delete_refs(this, cx, refs.clone());
            });
        }
    };
    let mut cancel_button = chrome::footer_button(
        theme,
        "attachment-confirm-cancel",
        "Cancel",
        ButtonVariant::Outlined,
    );
    cancel_button = cancel_button.on_click(cancel);
    let mut apply_button = chrome::footer_button(
        theme,
        "attachment-confirm-apply",
        "Delete",
        ButtonVariant::OutlinedDanger,
    );
    apply_button = apply_button.on_click(apply);
    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Delete attachment"))
        .child(chrome::body(
            theme,
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(19.0))
                .text_color(theme.text_2)
                .child(message),
        ))
        .child(chrome::footer([apply_button, cancel_button]));
    chrome::frame(theme, chrome::W_CONFIRM, card, viewport, cx)
}

fn confirm_message(pending: &AttachmentsPending) -> String {
    if pending.bulk {
        let count = pending.refs.len();
        let plural = if count == 1 { "" } else { "s" };
        return format!(
            "Delete {count} unused file{plural}? No note (including trashed ones) references them."
        );
    }
    if pending.used_by > 0 {
        let count = pending.used_by;
        let plural = if count == 1 { "" } else { "s" };
        return format!(
            "\u{201c}{}\u{201d} is used by {count} note{plural}. Deleting it will leave broken image links there.",
            display_label(&pending.label)
        );
    }
    format!(
        "Delete \u{201c}{}\u{201d}? No note (including trashed ones) references it.",
        display_label(&pending.label)
    )
}

fn display_label(label: &str) -> &str {
    if label.is_empty() { "this file" } else { label }
}

// ── Loading + actions ───────────────────────────────────────────────────────────────────────

fn ensure_loaded(state: &GravityNotes, cx: &mut Context<GravityNotes>) {
    let needed = super::session_mut(cx, |session| {
        !session.attachments.loaded && !session.attachments.loading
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
            session.attachments.loading = false;
            session.attachments.loaded = true;
        });
        return;
    };
    let generation = super::session_mut(cx, |session| {
        session.attachments.loading = true;
        session.generation
    });
    let this = cx.entity().downgrade();
    let task = cx.background_executor().spawn(async move {
        let attachments: Vec<AttachmentMeta> = store.list_attachments()?;
        let notes = store.get_all()?;
        let trashed = store.list_trash().unwrap_or_default();
        let mut usage: BTreeMap<String, usize> = BTreeMap::new();
        for note in &notes {
            for reference in attachment_refs_in(&note.content) {
                *usage.entry(reference).or_insert(0) += 1;
            }
        }
        // Trashed notes still reference their attachments — counting them keeps a still-needed file
        // out of "Unused", so restoring a trashed note never finds its image already purged.
        for meta in &trashed {
            if let Ok(note) = store.get(&meta.id) {
                for reference in attachment_refs_in(&note.content) {
                    *usage.entry(reference).or_insert(0) += 1;
                }
            }
        }
        Ok::<_, StoreError>((attachments, usage))
    });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if super::session_mut(cx, |session| session.generation) != generation {
                    return;
                }
                match result {
                    Ok((attachments, usage)) => {
                        let rows: Vec<AttachmentRow> = attachments
                            .into_iter()
                            .map(|meta| AttachmentRow {
                                used_by: usage.get(&meta.ref_).copied().unwrap_or(0),
                                ref_: meta.ref_,
                                name: meta.name,
                                size: meta.size,
                                updated_at: meta.updated_at,
                            })
                            .collect();
                        super::session_mut(cx, |session| {
                            session.attachments.loading = false;
                            session.attachments.loaded = true;
                            session.attachments.rows = rows;
                            session.attachments.usage = usage;
                        });
                    }
                    Err(error) => {
                        super::session_mut(cx, |session| {
                            session.attachments.loading = false;
                            session.attachments.loaded = true;
                        });
                        this.toast(format!("Failed to load attachments: {error}"), cx);
                    }
                }
                cx.notify();
            });
        },
    );
    task.detach();
}

fn delete_refs(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, refs: Vec<String>) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let background_refs = refs.clone();
    let task = cx.background_executor().spawn(async move {
        let mut first_error: Option<StoreError> = None;
        for reference in &background_refs {
            if let Err(error) = store.remove_attachment(reference) {
                first_error.get_or_insert(error);
            }
        }
        first_error
    });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let error = task.await;
            let _ = this.update(cx, move |this, cx| {
                let removed: std::collections::HashSet<String> = refs.into_iter().collect();
                super::session_mut(cx, |session| {
                    session
                        .attachments
                        .rows
                        .retain(|row| !removed.contains(&row.ref_));
                    session
                        .attachments
                        .usage
                        .retain(|reference, _| !removed.contains(reference));
                });
                if let Some(error) = error {
                    this.toast(format!("Failed to delete attachment: {error}"), cx);
                }
                cx.notify();
            });
        },
    );
    task.detach();
}

fn reveal(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, reference: String) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let task = cx
        .background_executor()
        .spawn(async move { store.reveal(&reference) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.toast(format!("Failed to reveal in Finder: {error}"), cx);
                }
            });
        },
    );
    task.detach();
}

// ── Helpers ─────────────────────────────────────────────────────────────────────────────────

fn sort_rows(rows: &mut [AttachmentRow], sort: AttachmentsSort) {
    match sort {
        AttachmentsSort::Recent => rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at)),
        AttachmentsSort::Size => rows.sort_by(|a, b| b.size.cmp(&a.size)),
        AttachmentsSort::Name => rows.sort_by(|a, b| a.name.cmp(&b.name)),
    }
}

/// `formatBytes` from the original: `n B` / `x.y KB` / `x.y MB`.
pub fn format_bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    if n < 1024 * 1024 {
        let kb = n as f64 / 1024.0;
        return if n < 10 * 1024 {
            format!("{kb:.1} KB")
        } else {
            format!("{kb:.0} KB")
        };
    }
    format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
}

/// The original's trash-folder crumb helper is shared; re-exported here for the attachment sub-line
/// when a reference carries a folder (it never does today — attachments are flat).
#[allow(dead_code)]
fn attachment_crumb(reference: &str) -> String {
    format_crumb(reference.trim_start_matches("Attachments/"))
}

/// There is no attachment state left to read here; the type is re-exported for the session fields.
#[allow(dead_code)]
type _State = AttachmentsState;

#[cfg(test)]
mod tests {
    use super::super::AttachmentsPending;
    use super::*;

    #[test]
    fn format_bytes_matches_the_original() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(20 * 1024), "20 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 + 512 * 1024), "3.5 MB");
    }

    #[test]
    fn confirm_messages_explain_usage_and_bulk_deletes() {
        let single = AttachmentsPending {
            refs: vec!["Attachments/a.png".into()],
            used_by: 2,
            label: "a.png".into(),
            bulk: false,
        };
        assert_eq!(
            confirm_message(&single),
            "\u{201c}a.png\u{201d} is used by 2 notes. Deleting it will leave broken image links there."
        );
        let orphan = AttachmentsPending {
            refs: vec!["Attachments/a.png".into()],
            used_by: 0,
            label: "a.png".into(),
            bulk: false,
        };
        assert_eq!(
            confirm_message(&orphan),
            "Delete \u{201c}a.png\u{201d}? No note (including trashed ones) references it."
        );
        let bulk = AttachmentsPending {
            refs: vec!["Attachments/a.png".into(), "Attachments/b.png".into()],
            used_by: 0,
            label: String::new(),
            bulk: true,
        };
        assert_eq!(
            confirm_message(&bulk),
            "Delete 2 unused files? No note (including trashed ones) references them."
        );
    }

    #[test]
    fn sorting_orders_by_the_selected_key() {
        let row = |name: &str, size: u64, updated: i64| AttachmentRow {
            ref_: format!("Attachments/{name}"),
            name: name.to_string(),
            size,
            updated_at: Some(updated),
            used_by: 0,
        };
        let mut rows = vec![
            row("b.png", 5, 1),
            row("a.png", 900, 3),
            row("c.png", 50, 2),
        ];
        sort_rows(&mut rows, AttachmentsSort::Recent);
        assert_eq!(rows[0].name, "a.png");
        sort_rows(&mut rows, AttachmentsSort::Size);
        assert_eq!(rows[0].name, "a.png");
        sort_rows(&mut rows, AttachmentsSort::Name);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            vec!["a.png", "b.png", "c.png"]
        );
    }
}
