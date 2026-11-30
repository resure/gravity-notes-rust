//! `.note-list` — the middle pane: folders toggle, sort control and the raised New button in a
//! 40px toolbar, then the virtualized 48px (or 64px with the folder line) rows.
//!
//! Ported from `NoteList.css` / `NoteList.tsx`.

use gpui::{Context, IntoElement, div, prelude::*, px, uniform_list};

use crate::app::{GravityNotes, format};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 324.0;
pub const ROW_HEIGHT: f32 = 48.0;
pub const ROW_HEIGHT_WITH_FOLDER: f32 = 64.0;
const TOOLBAR_HEIGHT: f32 = 40.0;

pub fn render(
    state: &GravityNotes,
    width: f32,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let theme = state.theme.clone();
    let notes = state.visible_notes();
    // The folder line only shows where a row's folder is not implied by the rail selection:
    // All Notes, or a search across folders.
    let show_folder = state.selected_folder.is_none() || !state.search.is_empty();
    let row_height = if show_folder {
        ROW_HEIGHT_WITH_FOLDER
    } else {
        ROW_HEIGHT
    };
    let open_id = state
        .session
        .as_ref()
        .map(|session| session.meta.id.clone());
    let pinned: std::collections::HashSet<String> = state
        .active
        .as_ref()
        .map(|active| active.metadata.pinned.iter().cloned().collect())
        .unwrap_or_default();
    let sort_label = state.sort_mode().label();
    let empty = notes.is_empty();

    let toolbar = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(TOOLBAR_HEIGHT))
        .pl(px(6.0))
        .pr(px(10.0))
        .border_b_1()
        .border_color(theme.line)
        .child(folders_toggle(&theme, state.rail_open, cx))
        .child(sort_button(&theme, sort_label, cx))
        .child(div().flex_1().min_w(px(4.0)))
        .child(new_button(&theme, cx));

    let list_theme = theme.clone();
    let list_entity = cx.entity();
    let pinned_for_rows = pinned.clone();
    let hovered = state.hovered_note.clone();
    let menu_note = match &state.open_menu {
        Some(crate::app::MenuKind::NoteRow(id)) => Some(id.clone()),
        _ => None,
    };
    let list = uniform_list(
        "note-list-rows",
        notes.len(),
        move |range, _window, cx| {
            let mut rows = Vec::new();
            for index in range {
                let Some(note) = notes.get(index) else {
                    continue;
                };
                let selected = open_id.as_deref() == Some(note.id.as_str());
                let is_pinned = pinned_for_rows.contains(&note.id);
                let show_actions = hovered.as_deref() == Some(note.id.as_str())
                    || menu_note.as_deref() == Some(note.id.as_str());
                let row = row(
                    &list_theme,
                    note,
                    selected,
                    is_pinned,
                    show_actions,
                    show_folder,
                    row_height,
                );
                let id = note.id.clone();
                let entity = list_entity.clone();
                let entity_for_menu = list_entity.clone();
                let id_for_menu = note.id.clone();
                rows.push(
                    row.on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| this.open_note(id.clone(), cx));
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        move |_, _window, cx| {
                            entity_for_menu.update(cx, |this, cx| {
                                this.open_menu(
                                    crate::app::MenuKind::NoteRow(id_for_menu.clone()),
                                    cx,
                                );
                            });
                        },
                    )
                    .on_hover({
                        let hover_entity = list_entity.clone();
                        let hover_id = note.id.clone();
                        move |hovered: &bool, _window, cx| {
                            let hovered = *hovered;
                            hover_entity.update(cx, |this, cx| {
                                let changed = if hovered {
                                    this.hovered_note = Some(hover_id.clone());
                                    true
                                } else if this.hovered_note.as_deref() == Some(hover_id.as_str()) {
                                    this.hovered_note = None;
                                    true
                                } else {
                                    false
                                };
                                if changed {
                                    cx.notify();
                                }
                            });
                        }
                    }),
                );
            }
            rows
        },
    )
    .flex_1()
    .h_full();

    div()
        .key_context("NoteList")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .border_r_1()
        .border_color(theme.line)
        .bg(theme.bg_panel_2)
        .text_color(theme.text_1)
        .font_family(tokens::UI_FONT)
        .child(toolbar)
        .when(empty, |this| {
            this.child(empty_state(&theme, state.selected_folder.as_deref(), &state.search))
        })
        .when(!empty, |this| this.child(list))
}

fn folders_toggle(
    theme: &Theme,
    rail_open: bool,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let t = theme.clone();
    let selected = !rail_open;
    div()
        .id("folders-toggle")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .when(selected, |this| this.bg(t.bg_selected))
        .hover(move |this| this.bg(t.bg_hover))
        .on_click(cx.listener(|this, _, _window, cx| this.toggle_rail(cx)))
        .child(glyph("pane-left", 15.0, t.text_3))
}

fn sort_button(
    theme: &Theme,
    label: &'static str,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let t = theme.clone();
    div()
        .id("sort-button")
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(6.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover(move |this| this.bg(t.bg_hover))
        .child(
            div()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(gpui::FontWeight(510.0))
                .text_color(t.text_2)
                .child(label),
        )
        .child(glyph("chevron-down", 12.0, t.text_3))
        .on_click(cx.listener(|this, _, _window, cx| {
            this.toggle_menu(crate::app::MenuKind::Sort, cx);
        }))
}

fn new_button(theme: &Theme, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let t = theme.clone();
    div()
        .id("new-note")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(tokens::R_SM))
        .border_1()
        .border_color(if t.is_dark() { t.line } else { t.line })
        .bg(t.bg_paper)
        .shadow(t.shadow_1.clone())
        .cursor_pointer()
        .hover(move |this| this.bg(t.bg_hover))
        .on_click(cx.listener(|this, _, _window, cx| this.new_note(cx)))
        .child(glyph("plus", 12.0, t.text_2))
        .child(
            div()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(gpui::FontWeight(510.0))
                .child("New"),
        )
}

fn row(
    theme: &Theme,
    note: &gn_core::types::NoteMeta,
    selected: bool,
    pinned: bool,
    show_actions: bool,
    show_folder: bool,
    row_height: f32,
) -> gpui::Stateful<gpui::Div> {
    let t = theme.clone();
    let date = format::list_time(note.updated_at);
    let preview = note.preview.clone().unwrap_or_default();
    let folder = gn_core::note_text::dirname(&note.id).to_string();

    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .justify_center()
        .gap(px(1.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .when(pinned, |this| {
                    this.child(glyph("pin", 12.0, t.accent))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(tokens::FS_UI))
                        .line_height(px(17.0))
                        .font_weight(gpui::FontWeight(560.0))
                        .text_color(t.text_1)
                        .child(note.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .opacity(if show_actions { 1.0 } else { 0.0 })
                        .child(glyph("dots", 16.0, t.text_2)),
                ),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(tokens::FS_TIME))
                        .line_height(px(15.0))
                        .text_color(t.text_3)
                        .child(date),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(tokens::FS_PREVIEW))
                        .line_height(px(15.0))
                        .text_color(t.text_2)
                        .child(preview),
                ),
        );

    if show_folder && !folder.is_empty() {
        text = text.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_w_0()
                .child(glyph("folder", 12.0, t.text_3))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(tokens::FS_UI_SM))
                        .line_height(px(15.0))
                        .text_color(t.text_3)
                        .child(gn_core::note_text::format_crumb(&folder)),
                ),
        );
    }

    div()
        .id(gpui::ElementId::Name(format!("note-row:{}", note.id).into()))
        .flex()
        .items_center()
        .gap(px(10.0))
        .h(px(row_height))
        .pl(px(16.0))
        .pr(px(12.0))
        .border_b_1()
        .border_color(t.line.opacity(0.65))
        .cursor_pointer()
        .when(selected, |this| this.bg(t.accent_soft))
        .hover({
            let hover = t.bg_hover;
            let accent = t.accent_soft;
            move |this| if selected { this.bg(accent) } else { this.bg(hover) }
        })
        .child(text)
}

fn empty_state(
    theme: &Theme,
    folder: Option<&str>,
    search: &str,
) -> impl IntoElement {
    let t = theme.clone();
    let line = if !search.is_empty() {
        "No notes match your search".to_string()
    } else if let Some(folder) = folder {
        format!("No notes in \u{201c}{}\u{201d}", gn_core::note_text::basename(folder))
    } else {
        "No notes yet".to_string()
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .p(px(24.0))
        .text_align(gpui::TextAlign::Center)
        .child(
            div()
                .mb(px(6.0))
                .opacity(0.7)
                .child(glyph("folder", 26.0, t.text_4)),
        )
        .child(
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(t.text_3)
                .child(line),
        )
        .child(
            div()
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .text_color(t.text_4)
                .child("Type to create a note"),
        )
}
