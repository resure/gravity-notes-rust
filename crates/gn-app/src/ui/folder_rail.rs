//! `.folder-rail` — folders only; a folder's notes live in the middle pane.
//!
//! Ported from `FolderRail.css` / `FolderRail.tsx`: 236px wide, `bg-panel`, 28px rows inset 8px and
//! rounded 6, 12px caret slot, 15px folder glyphs, a "Library" group label, subfolder indents drawn
//! as 8px hairline guide columns, counts right-aligned in tabular figures, and Trash at the foot.

use std::collections::HashSet;

use gpui::{Context, Hsla, IntoElement, ListAlignment, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

pub const RAIL_DEFAULT_WIDTH: f32 = 236.0;
const ROW_HEIGHT: f32 = 28.0;
const GUIDE_WIDTH: f32 = 8.0;
const GUIDE_GAP: f32 = 4.0;
const CARET_WIDTH: f32 = 12.0;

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
        let mut el = div()
            .id(gpui::ElementId::Name(
                format!("rail-row:{}", row.path).into(),
            ))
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
            .when(!editing, |this| {
                this.on_click(cx.listener(move |this, _, _window, cx| {
                    this.select_folder(Some(path.clone()), cx);
                }))
            });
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
    div()
        .id("rail-all-notes")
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
        .on_click(cx.listener(|this, _, _window, cx| this.select_folder(None, cx)))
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

fn _unused(_h: Hsla) {}
