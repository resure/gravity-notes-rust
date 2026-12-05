//! `.note-list` — the middle pane: folders toggle, sort control and the raised New button in a
//! 40px toolbar, then the virtualized 48px (or 64px with the folder line) rows.
//!
//! Ported from `NoteList.css` / `NoteList.tsx`.

use gpui::{
    Context, IntoElement, Pixels, SharedString, TextRun, Window, div, prelude::*, px, uniform_list,
};

use crate::app::{GravityNotes, format};
use crate::theme::{self as tokens, Theme};
use crate::ui::folder_rail::{self, DraggedItem, DraggedNote};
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
    let renaming_note = state.renaming_note.clone();
    let rename_input = state.rename_input.clone();
    let show_icons = state.prefs.show_note_icons;
    let icons: std::collections::HashMap<String, String> = state
        .active
        .as_ref()
        .map(|active| active.metadata.icons.clone().into_iter().collect())
        .unwrap_or_default();
    let list_entity = cx.entity();
    let pinned_for_rows = pinned.clone();
    // The virtualised list measures its first item at min-content width, so each row states its
    // own width; without this the truncating text columns measure at their full unwrapped width
    // and the row clips at the pane edge instead of ellipsising.
    let row_width = (width - 1.0).max(0.0);
    let hovered = state.hovered_note.clone();
    let menu_note = match &state.open_menu {
        Some(crate::app::MenuKind::NoteRow(id)) => Some(id.clone()),
        _ => None,
    };
    // The note row being dragged (native gpui drag, or a `GN_DEBUG` synthetic one) dims as the
    // port's stand-in for the browser's drag ghost (`NoteList.tsx` `draggable={!editing}`).
    let dragging_note = match folder_rail::active_drag(cx) {
        Some(DraggedItem::Note(id)) => Some(id),
        _ => None,
    };
    let list = uniform_list("note-list-rows", notes.len(), move |range, window, _cx| {
        let mut rows = Vec::new();
        for index in range {
            let Some(note) = notes.get(index) else {
                continue;
            };
            let selected = open_id.as_deref() == Some(note.id.as_str());
            let is_pinned = pinned_for_rows.contains(&note.id);
            let icon = icons.get(&note.id).cloned();
            let show_actions = hovered.as_deref() == Some(note.id.as_str())
                || menu_note.as_deref() == Some(note.id.as_str());
            let renaming = renaming_note.as_deref() == Some(note.id.as_str());
            let dragging = dragging_note.as_deref() == Some(note.id.as_str());
            let row = row(
                &list_theme,
                window,
                note,
                selected,
                is_pinned,
                show_actions,
                show_folder,
                row_height,
                row_width,
                show_icons,
                icon.as_deref(),
                renaming,
                dragging,
                &rename_input,
            );
            let id = note.id.clone();
            let entity = list_entity.clone();
            let entity_for_menu = list_entity.clone();
            let id_for_menu = note.id.clone();
            let mut element = row
                .on_click(move |_, _window, cx| {
                    entity.update(cx, |this, cx| this.open_note(id.clone(), cx));
                })
                .on_mouse_down(gpui::MouseButton::Right, move |_, _window, cx| {
                    entity_for_menu.update(cx, |this, cx| {
                        this.open_menu(crate::app::MenuKind::NoteRow(id_for_menu.clone()), cx);
                    });
                })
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
                });
            // The original's `draggable={!editing}`: an inline rename must keep the pointer for
            // text selection instead of starting a drag. Dragging is armed only after gpui's 2px
            // slop, so a plain click still opens the note (the click handler above).
            if !renaming {
                let drag_id = note.id.clone();
                element = element.on_drag(
                    DraggedNote { id: drag_id },
                    |value, _offset, _window, cx| {
                        folder_rail::begin_drag(cx, DraggedItem::Note(value.id.clone()));
                        cx.new(|_| folder_rail::DragAvatar)
                    },
                );
            }
            rows.push(element);
        }
        rows
    })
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
            this.child(empty_state(
                &theme,
                state.selected_folder.as_deref(),
                &state.search,
            ))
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
                // `.note-list__sort .g-select-control__button { letter-spacing: -0.003em }` (12px).
                .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI_SM))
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
                // The toolbar's "New" is a `.g-button` in the original: -0.003em at 12px.
                .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI_SM))
                .child("New"),
        )
}

fn row(
    theme: &Theme,
    window: &mut Window,
    note: &gn_core::types::NoteMeta,
    selected: bool,
    pinned: bool,
    show_actions: bool,
    show_folder: bool,
    row_height: f32,
    row_width: f32,
    show_icons: bool,
    icon: Option<&str>,
    renaming: bool,
    dragging: bool,
    rename_input: &gpui::Entity<crate::widgets::text_input::TextInput>,
) -> gpui::Stateful<gpui::Div> {
    let t = theme.clone();
    let date = format::list_time(note.updated_at);
    let preview = note.preview.clone().unwrap_or_default();
    let folder = gn_core::note_text::dirname(&note.id).to_string();

    // gpui's div-level text ellipsis is unreliable inside the virtualised list (the list measures
    // its first item at min-content width), and the reference app ellipsises every truncated line.
    // So fit the strings to the space we actually have, with a real "…" measured in the same font.
    let icon_slot = if show_icons { 32.0 + 10.0 } else { 0.0 };
    let inner = (row_width - 16.0 - 12.0 - icon_slot).max(0.0);
    let date_width = measure_text(
        window,
        &date,
        tokens::UI_FONT,
        tokens::FS_TIME,
        gpui::FontWeight::NORMAL,
        None,
    );
    let preview_max = (inner - date_width - 8.0).max(12.0);
    let preview = fit_text(
        window,
        &preview,
        tokens::UI_FONT,
        tokens::FS_PREVIEW,
        gpui::FontWeight::NORMAL,
        None,
        preview_max,
    );
    let pin_slot = if pinned { 12.0 + 6.0 } else { 0.0 };
    let dots_slot = 16.0 + 6.0;
    let title_max = (inner - pin_slot - dots_slot).max(12.0);
    let title = fit_text(
        window,
        &note.title,
        tokens::UI_FONT,
        tokens::FS_UI,
        gpui::FontWeight(560.0),
        // Fitting must measure with the same tracking the row paints (`.note-list__title`,
        // -0.003em at 13.5px); otherwise the ellipsis lands a fraction of a pixel early.
        Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI)),
        title_max,
    );
    let folder_text = fit_text(
        window,
        &gn_core::note_text::format_crumb(&folder),
        tokens::UI_FONT,
        tokens::FS_UI_SM,
        gpui::FontWeight::NORMAL,
        None,
        (inner - 12.0 - 4.0).max(12.0),
    );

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
                .when(pinned, |this| this.child(glyph("pin", 12.0, t.accent)))
                .child(if renaming {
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
                        .line_height(px(17.0))
                        .font_weight(gpui::FontWeight(560.0))
                        // `.note-list__title { letter-spacing: -0.003em }` at 13.5px.
                        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
                        .text_color(t.text_1)
                        .child(title.clone())
                        .into_any_element()
                })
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
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .overflow_hidden()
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
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(tokens::FS_PREVIEW))
                        .line_height(px(15.0))
                        .text_color(t.text_2)
                        .child(preview.clone()),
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
                        .child(folder_text.clone()),
                ),
        );
    }

    div()
        .id(gpui::ElementId::Name(
            format!("note-row:{}", note.id).into(),
        ))
        .flex()
        .w(px(row_width))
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
            move |this| {
                if selected {
                    this.bg(accent)
                } else {
                    this.bg(hover)
                }
            }
        })
        // The port's stand-in for the browser's drag ghost: fade the source row in place.
        .when(dragging, |this| this.opacity(0.5))
        .when(show_icons, |this| {
            this.child(crate::ui::panels::icon_tile_with(&t, icon))
        })
        .child(text)
}

fn empty_state(theme: &Theme, folder: Option<&str>, search: &str) -> impl IntoElement {
    let t = theme.clone();
    let line = if !search.is_empty() {
        "No notes match your search".to_string()
    } else if let Some(folder) = folder {
        format!(
            "No notes in \u{201c}{}\u{201d}",
            gn_core::note_text::basename(folder)
        )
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

/// Shape one line of text and return its width — the measuring half of the manual ellipsis.
fn measure_text(
    window: &mut Window,
    text: &str,
    family: &'static str,
    size: f32,
    weight: gpui::FontWeight,
    letter_spacing: Option<Pixels>,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut font = gpui::font(family);
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
        letter_spacing,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(size),
        &[run],
        None,
    );
    f32::from(line.width)
}

/// Fit `text` into `max_width`, appending "…" when it does not fit. The cut is found by binary
/// search over char boundaries and measured in the real font, so the result is exact.
fn fit_text(
    window: &mut Window,
    text: &str,
    family: &'static str,
    size: f32,
    weight: gpui::FontWeight,
    letter_spacing: Option<Pixels>,
    max_width: f32,
) -> String {
    if text.is_empty()
        || measure_text(window, text, family, size, weight, letter_spacing) <= max_width
    {
        return text.to_string();
    }
    let ellipsis = "\u{2026}";
    let ellipsis_width = measure_text(window, ellipsis, family, size, weight, letter_spacing);
    let budget = (max_width - ellipsis_width).max(0.0);
    let chars: Vec<char> = text.chars().collect();
    let mut low = 0usize;
    let mut high = chars.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect();
        if measure_text(window, &candidate, family, size, weight, letter_spacing) <= budget {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut out: String = chars[..low].iter().collect();
    out.push_str(ellipsis);
    out.trim_end().to_string()
}
