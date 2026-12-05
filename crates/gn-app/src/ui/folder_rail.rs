//! `.folder-rail` — folders only; a folder's notes live in the middle pane.
//!
//! Ported from `FolderRail.css` / `FolderRail.tsx`: 236px wide, `bg-panel`, 28px rows inset 8px and
//! rounded 6, 12px caret slot, 15px folder glyphs, a "Library" group label, subfolder indents drawn
//! as 8px hairline guide columns, counts right-aligned in tabular figures, and Trash at the foot.
//!
//! This module also owns the rail's half of the original's HTML5 drag-and-drop (`FolderRail.tsx`):
//! folder rows are drop targets for a dragged note (`NOTE_MIME` → `store.move_note`) and for a
//! dragged folder (`FOLDER_MIME` → re-parent with `store.move_folder`, forbidden into itself or a
//! descendant). The dragged source row dims and the hovered target row wears the original's
//! `--accent-soft` wash + inset accent ring (`.folder-rail__row_drop-target`). gpui's native drag
//! system supplies the slop, the click-after-drag suppression and the drop dispatch; the small
//! [`DndState`] global mirrors its payload so the *source* row can dim and debug captures can
//! synthesise a drag (`GN_DEBUG=dragnote:Work`).

use std::collections::HashSet;
use std::sync::Arc;

use gn_core::metadata::with_reprefixed;
use gn_core::note_text::{basename, join_path};
use gpui::{
    App, AsyncApp, Context, DragMoveEvent, Hsla, IntoElement, ListAlignment, Render, WeakEntity,
    Window, div, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

pub const RAIL_DEFAULT_WIDTH: f32 = 236.0;
const ROW_HEIGHT: f32 = 28.0;
const GUIDE_WIDTH: f32 = 8.0;
const GUIDE_GAP: f32 = 4.0;
const CARET_WIDTH: f32 = 12.0;

// ── Drag and drop: the original's dataTransfer types + drop-target model ────────────────────────

/// `FolderRail.tsx`'s `NOTE_MIME`: the payload a note drag carries so a folder drop can tell it
/// from arbitrary text. The port carries typed values instead of MIME strings, but keeps the
/// original's gating rule: only a [`DraggedNote`] may move a note (never arbitrary text).
#[allow(dead_code)] // documents the original's dataTransfer type; the port uses typed payloads.
pub const NOTE_MIME: &str = "application/x-gravity-note";
/// `FolderRail.tsx`'s `FOLDER_MIME` — the folder drag payload.
#[allow(dead_code)] // documents the original's dataTransfer type; the port uses typed payloads.
pub const FOLDER_MIME: &str = "application/x-gravity-folder";

/// A note row being dragged (its id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedNote {
    pub id: String,
}

/// A folder row being dragged (its path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedFolder {
    pub path: String,
}

/// The type-erased drag payload the rail tracks for dimming / debug captures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraggedItem {
    Note(String),
    Folder(String),
}

/// A row that can receive a drop; `AllNotes` is the special root row (`onRowDrop(e, '')`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget {
    AllNotes,
    Folder(String),
}

impl DropTarget {
    /// The destination folder a drop here means (`""` = the vault root) — the `target` argument of
    /// the original's `onRowDragOver` / `onRowDrop`.
    pub fn folder_path(&self) -> &str {
        match self {
            DropTarget::AllNotes => "",
            DropTarget::Folder(path) => path,
        }
    }
}

/// The in-flight drag's payload + hovered target. The native gpui drag owns the actual interaction;
/// this mirror exists because `App::active_drag` is crate-private, so a view can't inspect the
/// payload to dim its source row, and because the `GN_DEBUG` harness needs a way to synthesise the
/// visual state without real pointer input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DndState {
    pub dragging: Option<DraggedItem>,
    pub hover: Option<DropTarget>,
    /// Set by the `GN_DEBUG` harness: render as if a drag were live even though the native
    /// `App::active_drag` is empty (synthetic input is blocked in unattended capture sessions).
    pub synthetic: bool,
}

impl gpui::Global for DndState {}

/// The drag payload the views should render, or `None` when no drag of ours is live. The native
/// drag clearing itself (mouse up anywhere, Escape) leaves a stale [`DndState`] behind; gating on
/// `App::has_active_drag` (or the synthetic debug flag) makes that invisible.
pub fn active_drag(cx: &App) -> Option<DraggedItem> {
    let state = cx.try_global::<DndState>()?;
    if !state.synthetic && !cx.has_active_drag() {
        return None;
    }
    state.dragging.clone()
}

/// The row a live drag is hovering, if any.
pub fn hovered_target(cx: &App) -> Option<DropTarget> {
    let state = cx.try_global::<DndState>()?;
    if !state.synthetic && !cx.has_active_drag() {
        return None;
    }
    state.hover.clone()
}

/// Whether `target` should paint the original's `.folder-rail__row_drop-target` treatment: a live
/// drag hovers it and the drop would be accepted (a folder can't be dropped into itself or a
/// descendant, nor into its current parent — both are guaranteed no-ops in `FolderRail.tsx`).
pub fn is_drop_highlighted(cx: &App, target: &DropTarget) -> bool {
    if hovered_target(cx).as_ref() != Some(target) {
        return false;
    }
    match active_drag(cx) {
        Some(DraggedItem::Note(_)) => true,
        Some(DraggedItem::Folder(path)) => {
            folder_drop_destination(target.folder_path(), &path).is_some()
        }
        None => false,
    }
}

/// Whether the row for `item` is the drag source and should dim.
pub fn is_drag_source(cx: &App, item: &DraggedItem) -> bool {
    active_drag(cx).as_ref() == Some(item)
}

/// Clear the mirror after a completed / cancelled drop.
pub fn clear_dnd(cx: &mut App) {
    if cx.try_global::<DndState>().is_some() {
        cx.set_global(DndState::default());
    }
}

/// Record the drag start (called from the native `on_drag` constructor).
pub fn begin_drag(cx: &mut App, item: DraggedItem) {
    cx.set_global(DndState {
        dragging: Some(item),
        hover: None,
        synthetic: false,
    });
}

/// The zero-size view gpui renders under the cursor while a row is dragged. The original shows the
/// browser's drag ghost; the port instead dims the source row, so the avatar itself is invisible.
pub struct DragAvatar;

impl Render for DragAvatar {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// `FolderRail.tsx`'s `isInvalidFolderDrop`: a folder may not be dropped onto itself or into its
/// own subtree (the re-parent would move the directory into itself).
pub fn is_invalid_folder_drop(target: &str, dragged: &str) -> bool {
    if dragged.is_empty() {
        return true;
    }
    target == dragged
        || target
            .strip_prefix(dragged)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Resolve a folder drag onto `target` (`""` = root) to its destination path. `None` when the move
/// is forbidden (self/descendant) or a guaranteed no-op (dropping onto the current parent — the
/// original deliberately doesn't even light the row up for that).
pub fn folder_drop_destination(target: &str, dragged: &str) -> Option<String> {
    if is_invalid_folder_drop(target, dragged) {
        return None;
    }
    let destination = join_path(target, basename(dragged));
    if destination == dragged {
        return None;
    }
    Some(destination)
}

/// Re-prefix a note/folder path that sits at or under `from` so it sits under `to` instead. Used to
/// keep the open session, rail selection and expanded set consistent across a folder re-parent.
pub fn reprefixed_path(path: &str, from: &str, to: &str) -> String {
    if from.is_empty() || path == from {
        return if path == from {
            to.to_string()
        } else {
            path.to_string()
        };
    }
    let prefix = format!("{from}/");
    match path.strip_prefix(&prefix) {
        Some(rest) => format!("{to}/{rest}"),
        None => path.to_string(),
    }
}

// ── Rendering ──────────────────────────────────────────────────────────────────────────────────

pub fn render(
    state: &GravityNotes,
    width: f32,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let theme = state.theme.clone();
    let rows = state.folder_rows();
    let selected = state.selected_folder.clone();
    let expanded: HashSet<String> = state.expanded_folders.iter().cloned().collect();
    let all_count = state.active.as_ref().map(|a| a.notes.len()).unwrap_or(0);
    let folder_edit = state.folder_edit.clone();
    let rename_input = state.rename_input.clone();

    let mut items = div()
        .id("rail-scroll")
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(1.0))
        .min_h_0()
        .py(px(6.0))
        .overflow_y_scroll()
        .child(group_label(&theme, "Library", false))
        .child(all_notes_row(
            &theme,
            width,
            selected.is_none(),
            all_count,
            cx,
        ));

    if !rows.is_empty() {
        items = items.child(group_label(&theme, "Folders", true));
    }
    for row in rows {
        let row_theme = theme.clone();
        let path = row.path.clone();
        let selected_here = selected.as_deref() == Some(row.path.as_str());
        let collapsed = !expanded.contains(&row.path);
        let has_children = row.has_children;
        let depth = row.depth;
        let name = row.name.clone();
        let count = row.note_count + row.file_count;
        let editing = folder_edit.as_ref().is_some_and(|edit| match edit {
            crate::app::FolderEdit::Rename(path) => path == &row.path,
            crate::app::FolderEdit::New(_) => false,
        });
        let drop_target = DropTarget::Folder(row.path.clone());
        let drop_highlighted = is_drop_highlighted(cx, &drop_target);
        let drag_source = is_drag_source(cx, &DraggedItem::Folder(row.path.clone()));
        let app = cx.entity();
        let mut el = div()
            .id(gpui::ElementId::Name(
                format!("rail-row:{}", row.path).into(),
            ))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .w(px(width - 16.0))
            .h(px(ROW_HEIGHT))
            .mx(px(8.0))
            .px(px(8.0))
            .rounded(px(tokens::R_SM))
            .cursor_pointer()
            .when(selected_here, |this| this.bg(row_theme.bg_selected))
            .hover({
                let hover = row_theme.bg_hover;
                let selected = selected_here;
                move |this| {
                    if selected { this } else { this.bg(hover) }
                }
            })
            // `.folder-rail__row_drop-target` — accent-soft wash + inset 1px accent ring.
            .when(drop_highlighted, |this| this.bg(row_theme.accent_soft))
            .when(drop_highlighted, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(tokens::R_SM))
                        .border_1()
                        .border_color(row_theme.accent),
                )
            })
            // Dim the row being dragged (the port's stand-in for the browser's drag ghost).
            .when(drag_source, |this| this.opacity(0.5))
            .when(!editing, |this| {
                this.on_click(cx.listener(move |this, _, _window, cx| {
                    this.select_folder(Some(path.clone()), cx);
                }))
            });
        // A folder being inline-renamed is not draggable (like the original's editor row, which
        // replaces the draggable treeitem while renaming).
        if !editing {
            el = el.on_drag(
                DraggedFolder {
                    path: row.path.clone(),
                },
                |value, _offset, _window, cx| {
                    begin_drag(cx, DraggedItem::Folder(value.path.clone()));
                    cx.new(|_| DragAvatar)
                },
            );
        }
        let drop_target_for_note = drop_target.clone();
        let drop_target_for_folder = drop_target.clone();
        let folder_path_for_hover = row.path.clone();
        el = el
            .can_drop({
                let parent = row.path.clone();
                move |dragged, _window, _cx| can_drop_on_folder(&parent, dragged)
            })
            .on_drop::<DraggedNote>({
                let app = app.clone();
                let dest = row.path.clone();
                move |dragged, _window, cx| {
                    let app = app.clone();
                    let id = dragged.id.clone();
                    let dest = dest.clone();
                    let _ = app.update(cx, move |this, cx| {
                        clear_dnd(cx);
                        crate::ui::dialogs::move_to::move_note(this, cx, id, dest);
                    });
                }
            })
            .on_drop::<DraggedFolder>({
                let app = app.clone();
                let parent = row.path.clone();
                move |dragged, _window, cx| {
                    let app = app.clone();
                    let from = dragged.path.clone();
                    let parent = parent.clone();
                    let _ = app.update(cx, move |this, cx| {
                        clear_dnd(cx);
                        move_folder_to(this, cx, from, parent);
                    });
                }
            })
            .on_drag_move::<DraggedNote>(drop_hover_listener(drop_target_for_note, |_| true))
            .on_drag_move::<DraggedFolder>(drop_hover_listener(
                drop_target_for_folder,
                move |folder: &DraggedFolder| {
                    // The same gating the original's onRowDragOver does: forbidden moves (self /
                    // descendant) and the guaranteed no-op re-parent onto the current parent never
                    // light the row up.
                    folder_drop_destination(&folder_path_for_hover, &folder.path).is_some()
                },
            ));
        let path_for_menu = row.path.clone();
        el = el.on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(move |this, _, _window, cx| {
                this.open_menu(crate::app::MenuKind::RailRow(path_for_menu.clone()), cx);
            }),
        );
        for _ in 0..depth {
            el = el.child(
                div()
                    .flex_none()
                    .w(px(GUIDE_WIDTH))
                    .ml(px(GUIDE_GAP))
                    .h_full()
                    .border_l_1()
                    .border_color(row_theme.line),
            );
        }
        if has_children {
            let toggle_path = row.path.clone();
            el = el.child(
                div()
                    .id(gpui::ElementId::Name(
                        format!("rail-caret:{}", row.path).into(),
                    ))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(CARET_WIDTH))
                    .h(px(CARET_WIDTH))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        cx.stop_propagation();
                        this.toggle_folder_expanded(toggle_path.clone(), cx);
                    }))
                    .child(glyph(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        12.0,
                        row_theme.text_4,
                    )),
            );
        } else {
            el = el.child(div().flex_none().w(px(CARET_WIDTH)).h(px(CARET_WIDTH)));
        }
        el = el
            .child(glyph(
                "folder",
                15.0,
                if selected_here {
                    row_theme.text_3
                } else {
                    row_theme.text_4
                },
            ))
            .child(if editing {
                div()
                    .flex_1()
                    .min_w_0()
                    .child(rename_input.clone())
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(tokens::FS_UI))
                    .line_height(px(tokens::LH_UI))
                    // `.folder-rail__name { letter-spacing: -0.003em }` at 13.5px.
                    .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
                    .text_color(if selected_here {
                        row_theme.text_1
                    } else {
                        row_theme.text_2
                    })
                    .child(name)
                    .into_any_element()
            });
        if count > 0 {
            el = el.child(
                div()
                    .flex_none()
                    .text_size(px(tokens::FS_UI_SM))
                    .line_height(px(tokens::LH_UI_SM))
                    .text_color(row_theme.text_4)
                    .child(count.to_string()),
            );
        }
        let new_under_here = matches!(
            folder_edit.as_ref(),
            Some(crate::app::FolderEdit::New(parent)) if parent == &row.path
        );
        let depth_for_new = depth + 1;
        items = items.child(el);
        if new_under_here {
            let mut row = div()
                .id("rail-new-subfolder")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .w(px(width - 16.0))
                .h(px(ROW_HEIGHT))
                .mx(px(8.0))
                .px(px(8.0))
                .rounded(px(tokens::R_SM));
            for _ in 0..depth_for_new {
                row = row.child(
                    div()
                        .flex_none()
                        .w(px(GUIDE_WIDTH))
                        .ml(px(GUIDE_GAP))
                        .h_full()
                        .border_l_1()
                        .border_color(theme.line),
                );
            }
            row = row.child(div().flex_none().w(px(CARET_WIDTH)).h(px(CARET_WIDTH)));
            row = row
                .child(glyph("folder", 15.0, theme.text_4))
                .child(div().flex_1().min_w_0().child(rename_input.clone()));
            items = items.child(row);
        }
    }
    // Root-level "new folder" row: the parent path is empty.
    if matches!(
        folder_edit.as_ref(),
        Some(crate::app::FolderEdit::New(parent)) if parent.is_empty()
    ) {
        let mut row = div()
            .id("rail-new-folder-root")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .w(px(width - 16.0))
            .h(px(ROW_HEIGHT))
            .mx(px(8.0))
            .px(px(8.0))
            .rounded(px(tokens::R_SM));
        row = row
            .child(div().flex_none().w(px(CARET_WIDTH)).h(px(CARET_WIDTH)))
            .child(glyph("folder", 15.0, theme.text_4))
            .child(div().flex_1().min_w_0().child(rename_input.clone()));
        items = items.child(row);
    }

    let _ = ListAlignment::Top;
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .border_r_1()
        .border_color(theme.line)
        .bg(theme.bg_panel)
        .text_color(theme.text_2)
        .font_family(tokens::UI_FONT)
        .child(items)
        .child(trash_row(&theme, width))
}

/// The unified `can_drop` predicate for a rail row: any note may land in any folder (dropping it
/// into the folder it already lives in is a store no-op, as in the original); a folder may only
/// re-parent to a valid destination (`FolderRail.tsx` `onRowDragOver`).
fn can_drop_on_folder(target: &str, dragged: &dyn std::any::Any) -> bool {
    if dragged.is::<DraggedNote>() {
        return true;
    }
    dragged
        .downcast_ref::<DraggedFolder>()
        .is_some_and(|folder| folder_drop_destination(target, &folder.path).is_some())
}

/// Keep `DndState.hover` in step with the pointer for one row. Every `on_drag_move` listener fires
/// for every pointer move during a drag (with its own row bounds), so a row clears the highlight
/// when the pointer has left it and the row currently highlighted.
fn track_hover(cx: &mut App, target: &DropTarget, inside: bool) {
    let state = cx.default_global::<DndState>();
    if inside {
        if state.hover.as_ref() != Some(target) {
            state.hover = Some(target.clone());
        }
    } else if state.hover.as_ref() == Some(target) {
        state.hover = None;
    }
}

/// One row's `on_drag_move` listener: highlights the row while `valid` and the pointer is inside.
fn drop_hover_listener<T: 'static>(
    target: DropTarget,
    valid: impl Fn(&T) -> bool + 'static,
) -> impl Fn(&DragMoveEvent<T>, &mut Window, &mut App) + 'static {
    move |event, _window, cx| {
        let inside = event.bounds.contains(&event.event.position);
        track_hover(cx, &target, inside && valid(event.drag(cx)));
    }
}

fn group_label(theme: &Theme, text: &'static str, spaced: bool) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(24.0))
        .mx(px(8.0))
        .px(px(10.0))
        .when(spaced, |this| this.mt(px(8.0)))
        .text_size(px(tokens::FS_LABEL))
        .line_height(px(tokens::LH_LABEL))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        // `.folder-rail__group-label { letter-spacing: 0.005em }` — the one positive label token.
        .letter_spacing(tokens::track(tokens::TRACK_LABEL, tokens::FS_LABEL))
        .text_color(theme.text_3)
        .child(text)
}

fn all_notes_row(
    theme: &Theme,
    width: f32,
    selected: bool,
    count: usize,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let t = theme.clone();
    let target = DropTarget::AllNotes;
    let drop_highlighted = is_drop_highlighted(cx, &target);
    let app = cx.entity();
    div()
        .id("rail-all-notes")
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .w(px(width - 16.0))
        .h(px(ROW_HEIGHT))
        .mx(px(8.0))
        .px(px(8.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .when(selected, |this| this.bg(t.bg_selected))
        .hover({
            let hover = t.bg_hover;
            move |this| if selected { this } else { this.bg(hover) }
        })
        // Dropping a note (or a folder) on "All Notes" moves it to the vault root, exactly like the
        // original's `onRowDrop(e, '')`.
        .when(drop_highlighted, |this| this.bg(t.accent_soft))
        .when(drop_highlighted, |this| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(tokens::R_SM))
                    .border_1()
                    .border_color(t.accent),
            )
        })
        .on_click(cx.listener(|this, _, _window, cx| this.select_folder(None, cx)))
        .can_drop(|dragged, _window, _cx| can_drop_on_folder("", dragged))
        .on_drop::<DraggedNote>({
            let app = app.clone();
            move |dragged, _window, cx| {
                let app = app.clone();
                let id = dragged.id.clone();
                let _ = app.update(cx, move |this, cx| {
                    clear_dnd(cx);
                    crate::ui::dialogs::move_to::move_note(this, cx, id, String::new());
                });
            }
        })
        .on_drop::<DraggedFolder>({
            let app = app.clone();
            move |dragged, _window, cx| {
                let app = app.clone();
                let from = dragged.path.clone();
                let _ = app.update(cx, move |this, cx| {
                    clear_dnd(cx);
                    move_folder_to(this, cx, from, String::new());
                });
            }
        })
        .on_drag_move::<DraggedNote>(drop_hover_listener(target.clone(), |_| true))
        .on_drag_move::<DraggedFolder>(drop_hover_listener(target, |folder: &DraggedFolder| {
            folder_drop_destination("", &folder.path).is_some()
        }))
        .child(div().flex_none().w(px(CARET_WIDTH)).h(px(CARET_WIDTH)))
        .child(glyph("layers", 15.0, t.text_4))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(tokens::FS_UI))
                .line_height(px(tokens::LH_UI))
                // "All Notes" uses `.folder-rail__name` in FolderRail.tsx, tracking included.
                .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
                .text_color(if selected { t.text_1 } else { t.text_2 })
                .child("All Notes"),
        )
        .when(count > 0, |this| {
            this.child(
                div()
                    .flex_none()
                    .text_size(px(tokens::FS_UI_SM))
                    .line_height(px(tokens::LH_UI_SM))
                    .text_color(t.text_4)
                    .child(count.to_string()),
            )
        })
}

fn trash_row(theme: &Theme, width: f32) -> impl IntoElement {
    let t = theme.clone();
    div().flex_none().pb(px(8.0)).child(
        div()
            .id("rail-trash")
            .flex()
            .items_center()
            .gap(px(6.0))
            .w(px(width - 16.0))
            .h(px(ROW_HEIGHT))
            .mx(px(8.0))
            .px(px(8.0))
            .rounded(px(tokens::R_SM))
            .cursor_pointer()
            .hover(move |this| this.bg(t.bg_hover))
            .child(div().flex_none().w(px(CARET_WIDTH)).h(px(CARET_WIDTH)))
            .child(glyph("trash", 15.0, t.text_4))
            .child(
                div()
                    .flex_1()
                    .text_size(px(tokens::FS_UI))
                    .line_height(px(tokens::LH_UI))
                    // `.folder-rail__footer` / `.folder-rail__name` — -0.003em at 13.5px.
                    .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
                    .text_color(t.text_2)
                    .child("Trash"),
            ),
    )
}

// ── Moving a folder (FolderRail.tsx `onRowDrop` → `onMoveFolder`) ──────────────────────────────

/// Re-parent (or rename) a folder by dropping it on another rail row. Mirrors the original's
/// `moveFolder`: store move, metadata prefix remap (pins / icons / appearances / created / active /
/// trash origins), and keeping the open session + rail selection pointing at the moved subtree.
pub fn move_folder_to(
    state: &mut GravityNotes,
    cx: &mut Context<GravityNotes>,
    from: String,
    dest_parent: String,
) {
    if from.is_empty() {
        return;
    }
    if is_invalid_folder_drop(&dest_parent, &from) {
        state.toast("Cannot move a folder into itself.", cx);
        return;
    }
    let to = join_path(&dest_parent, basename(&from));
    if to == from {
        return;
    }
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let (from_task, to_task) = (from.clone(), to.clone());
    let task = cx
        .background_executor()
        .spawn(async move { store.move_folder(&from_task, &to_task) });
    cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    if let Some(active) = this.active.as_mut() {
                        active.metadata = with_reprefixed(&active.metadata, &from, &to);
                        let store = Arc::clone(&active.store);
                        let metadata = active.metadata.clone();
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    // Keep the open note (and the rail selection / disclosure) on the same folder
                    // after the subtree re-keys — the original's `withReprefixed` + `repointOpenNote`.
                    if let Some(session) = &mut this.session {
                        session.meta.id = reprefixed_path(&session.meta.id, &from, &to);
                    }
                    if let Some(selected) = &this.selected_folder {
                        let remapped = reprefixed_path(selected, &from, &to);
                        if &remapped != selected {
                            this.selected_folder = Some(remapped);
                        }
                    }
                    this.expanded_folders = this
                        .expanded_folders
                        .iter()
                        .map(|path| reprefixed_path(path, &from, &to))
                        .collect();
                    this.load_snapshot_with_window(cx);
                    cx.notify();
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    )
    .detach();
}

fn _unused(_h: Hsla) {}

// ── GN_DEBUG harness: synthetic drag states for screenshots ────────────────────────────────────

#[cfg(debug_assertions)]
pub mod debug {
    //! Synthetic DnD states for `scripts/debug-shot.sh` captures (real pointer input is blocked in
    //! unattended sessions). Commands ride the app's `GN_DEBUG` script:
    //!
    //! * `dragnote:<folder|root>` — show a note drag hovering that rail row (dimmed source row +
    //!   drop highlight). A `>` splits an explicit pair: `dragnote:Welcome.md>Work`.
    //! * `dragfolder:<folder|root>` — same for a folder drag; the first folder a re-parent into
    //!   that target would be valid for is the dragged one. `dragfolder:Recipes>Work` is explicit.
    //! * `dropnote:<folder|root>` / `dropfolder:<folder|root>` — actually perform the drop (the
    //!   same code path a real drop runs) ~0.9s after the workspace loads, so a capture or an
    //!   on-disk check can verify `store.move_note` / `store.move_folder` + the metadata remap.
    //!
    //! A visual command leaves [`super::DndState`] in synthetic mode until the process exits, so
    //! the capture shows the drag state on whatever frame the screenshot lands on.

    use std::sync::OnceLock;
    use std::time::Duration;

    use gn_core::note_text::basename;
    use gpui::{AsyncApp, Context, WeakEntity};

    use super::{
        DndState, DraggedItem, DropTarget, clear_dnd, folder_drop_destination,
        is_invalid_folder_drop, move_folder_to,
    };
    use crate::app::GravityNotes;

    /// The `GN_DEBUG` script, parsed once (it can't change during a run).
    fn commands() -> &'static [String] {
        static COMMANDS: OnceLock<Vec<String>> = OnceLock::new();
        COMMANDS.get_or_init(|| {
            std::env::var("GN_DEBUG")
                .map(|script| {
                    script
                        .split(',')
                        .map(|command| command.trim().to_string())
                        .filter(|command| !command.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    fn argument<'a>(commands: &'a [String], verb: &str) -> Option<&'a str> {
        let prefix = format!("{verb}:");
        commands
            .iter()
            .find_map(|command| command.strip_prefix(&prefix))
            .map(str::trim)
            .filter(|argument| !argument.is_empty())
    }

    /// A drop-target argument: `root` / `all` / `""` = the All Notes row, else a folder path or a
    /// folder leaf name (so captures can say `Work` for `Work/Projects`' parent).
    fn target(state: &GravityNotes, argument: &str) -> Option<DropTarget> {
        let argument = argument.trim();
        if argument.is_empty()
            || argument.eq_ignore_ascii_case("root")
            || argument.eq_ignore_ascii_case("all")
        {
            return Some(DropTarget::AllNotes);
        }
        let rows = state.folder_rows();
        rows.iter()
            .find(|row| row.path == argument)
            .or_else(|| rows.iter().find(|row| row.name == argument))
            .map(|row| DropTarget::Folder(row.path.clone()))
    }

    /// `Some((dragged, target))` — a `a>b` argument names both, else the first sensible pair.
    fn drag_pair(
        state: &GravityNotes,
        verb: &str,
        pick_note: bool,
    ) -> Option<(DraggedItem, DropTarget)> {
        let commands = commands();
        let argument = argument(commands, verb)?;
        let (explicit, target_arg) = match argument.split_once('>') {
            Some((dragged, target)) => (Some(dragged.trim().to_string()), target.trim()),
            None => (None, argument),
        };
        let target = target(state, target_arg)?;
        if pick_note {
            let id = explicit.filter(|id| !id.is_empty()).or_else(|| {
                state
                    .session
                    .as_ref()
                    .map(|session| session.meta.id.clone())
            })?;
            return Some((DraggedItem::Note(id), target));
        }
        let from = match explicit.filter(|path| !path.is_empty()) {
            Some(path) => path,
            None => pick_folder_for_drop(state, &target)?,
        };
        Some((DraggedItem::Folder(from), target))
    }

    /// The first visible folder whose re-parent into `target` would be accepted (and isn't a
    /// no-op), so a capture can say just `dragfolder:Work`.
    fn pick_folder_for_drop(state: &GravityNotes, target: &DropTarget) -> Option<String> {
        let target_path = target.folder_path();
        state
            .folder_rows()
            .into_iter()
            .map(|row| row.path)
            .find(|path| folder_drop_destination(target_path, path).is_some())
    }

    /// Resolve the first requested synthetic drag, if its inputs are ready yet.
    fn visual_state(state: &GravityNotes) -> Option<DndState> {
        let (dragging, hover) = if argument(commands(), "dragnote").is_some() {
            drag_pair(state, "dragnote", true)?
        } else if argument(commands(), "dragfolder").is_some() {
            drag_pair(state, "dragfolder", false)?
        } else {
            return None;
        };
        Some(DndState {
            dragging: Some(dragging),
            hover: Some(hover),
            synthetic: true,
        })
    }

    /// The synthetic drop a capture asked to execute, resolved against the loaded workspace.
    pub enum DebugDrop {
        Note { id: String, folder: String },
        Folder { from: String, parent: String },
    }

    fn drop_request(state: &GravityNotes) -> Option<DebugDrop> {
        if argument(commands(), "dropnote").is_some() {
            let (dragged, target) = drag_pair(state, "dropnote", true)?;
            let DraggedItem::Note(id) = dragged else {
                return None;
            };
            return Some(DebugDrop::Note {
                id,
                folder: target.folder_path().to_string(),
            });
        }
        if argument(commands(), "dropfolder").is_some() {
            let (dragged, target) = drag_pair(state, "dropfolder", false)?;
            let DraggedItem::Folder(from) = dragged else {
                return None;
            };
            return Some(DebugDrop::Folder {
                from,
                parent: target.folder_path().to_string(),
            });
        }
        None
    }

    /// One-shot guard so the synthetic drop runs exactly once.
    struct DropScheduled;
    impl gpui::Global for DropScheduled {}

    fn schedule_drop(cx: &mut Context<GravityNotes>, request: DebugDrop) {
        let this = cx.entity().downgrade();
        cx.spawn(
            async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
                // Let the workspace snapshot + note session settle first (the session is what a
                // `dropnote` capture is checking follows the move).
                let timer = cx.background_executor().timer(Duration::from_millis(900));
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    clear_dnd(cx);
                    match request {
                        DebugDrop::Note { id, folder } => {
                            crate::ui::dialogs::move_to::move_note(this, cx, id, folder)
                        }
                        DebugDrop::Folder { from, parent } => {
                            move_folder_to(this, cx, from, parent)
                        }
                    }
                });
            },
        )
        .detach();
    }

    /// Apply the `GN_DEBUG` DnD harness, if this build/capture asked for it. Idempotent: the
    /// visual state is (re)applied until its inputs resolve; the synthetic drop is scheduled once.
    pub fn apply(state: &GravityNotes, cx: &mut Context<GravityNotes>) {
        if commands().is_empty() {
            return;
        }
        if let Some(next) = visual_state(state) {
            let current = cx.try_global::<DndState>();
            if current != Some(&next) {
                cx.set_global(next);
            }
        }
        if cx.try_global::<DropScheduled>().is_some() {
            return;
        }
        if let Some(request) = drop_request(state) {
            cx.set_global(DropScheduled);
            schedule_drop(cx, request);
        }
    }

    /// A folder's leaf for capture-ready error messages (`Work/Projects` → `Projects`).
    #[allow(dead_code)]
    pub fn leaf(path: &str) -> &str {
        basename(path)
    }

    /// Whether a path is a valid re-parent source for a capture (exposed for the tests).
    #[allow(dead_code)]
    pub fn valid_source(target: &str, path: &str) -> bool {
        !is_invalid_folder_drop(target, path) && folder_drop_destination(target, path).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_folder_drops_are_self_and_descendants() {
        assert!(is_invalid_folder_drop("Work", "Work"));
        assert!(is_invalid_folder_drop("Work/Projects", "Work"));
        assert!(is_invalid_folder_drop("Work/Projects/Deep", "Work"));
        // A sibling whose name merely starts with the dragged name is fine.
        assert!(!is_invalid_folder_drop("Workshop", "Work"));
        // Into its own parent / an unrelated folder is allowed.
        assert!(!is_invalid_folder_drop("", "Work"));
        assert!(!is_invalid_folder_drop("Archive", "Work"));
    }

    #[test]
    fn folder_drop_destination_rejects_self_descendant_and_no_ops() {
        assert_eq!(
            folder_drop_destination("Archive", "Work").as_deref(),
            Some("Archive/Work")
        );
        // Dropping a *nested* folder on All Notes moves it to the top level.
        assert_eq!(
            folder_drop_destination("", "Work/Sub").as_deref(),
            Some("Sub")
        );
        // Into itself / a descendant: forbidden (`move_folder` would reject it too).
        assert_eq!(folder_drop_destination("Work", "Work"), None);
        assert_eq!(folder_drop_destination("Work/Sub", "Work"), None);
        // Already in that parent: a guaranteed no-op, never highlighted.
        assert_eq!(folder_drop_destination("Archive", "Archive/Work"), None);
        // Already at the root: the All Notes drop is a no-op.
        assert_eq!(folder_drop_destination("", "Work"), None);
    }

    #[test]
    fn reprefixed_path_moves_the_subtree_only() {
        assert_eq!(
            reprefixed_path("Work/A.md", "Work", "Archive"),
            "Archive/A.md"
        );
        assert_eq!(
            reprefixed_path("Work/Sub/B.md", "Work", "Travel/Work"),
            "Travel/Work/Sub/B.md"
        );
        assert_eq!(reprefixed_path("Work", "Work", "Archive"), "Archive");
        // Siblings that merely share a prefix are untouched.
        assert_eq!(
            reprefixed_path("Workshop/A.md", "Work", "Archive"),
            "Workshop/A.md"
        );
        assert_eq!(
            reprefixed_path("Other/A.md", "Work", "Archive"),
            "Other/A.md"
        );
    }

    #[test]
    fn drop_target_folder_path() {
        assert_eq!(DropTarget::AllNotes.folder_path(), "");
        assert_eq!(DropTarget::Folder("Work".into()).folder_path(), "Work");
    }

    #[test]
    fn can_drop_accepts_notes_anywhere_and_valid_folder_reparents() {
        let note = DraggedNote { id: "A.md".into() };
        assert!(can_drop_on_folder("Work", &note));
        assert!(can_drop_on_folder("", &note));

        let folder = DraggedFolder {
            path: "Recipes".into(),
        };
        assert!(can_drop_on_folder("Work", &folder));
        // A root-level folder on All Notes is a no-op, so it isn't a drop target there.
        assert!(!can_drop_on_folder("", &folder));
        assert!(!can_drop_on_folder("Recipes", &folder));
        assert!(!can_drop_on_folder("Recipes/Sub", &folder));
        let nested = DraggedFolder {
            path: "Work/Projects".into(),
        };
        assert!(can_drop_on_folder("", &nested));

        // Foreign drag types (e.g. arbitrary text) are rejected, like the original's NOTE_MIME gate.
        assert!(!can_drop_on_folder("Work", &"A.md"));
    }
}
