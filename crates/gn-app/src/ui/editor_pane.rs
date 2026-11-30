//! `.editor-pane` — the note's title, body and backlink footer.
//!
//! Ported from `EditorPane.css` / `NoteTitle.css`. The title row and the body share a 28px gutter
//! and the `--gn-text-width` cap so their left edges align. The body swaps between the block
//! editor (Markdown), the raw source view (⌘⇧;) and the read-only preview (⌘⇧P). Source mode gives
//! the editor its own bounded slot (the editor scrolls inside itself); preview and block mode scroll
//! the whole column, title included.

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use crate::app::{ConflictKind, EditorMode, GravityNotes};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::ui::panels;
use crate::ui::toolbar;
use crate::widgets::button::{ButtonSize, ButtonVariant, button, button_label};

pub const EDITOR_GUTTER: f32 = 28.0;

pub fn render(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> AnyElement {
    let theme = state.theme.clone();
    let Some(session) = &state.session else {
        return placeholder(&theme);
    };
    let mode = session.mode;
    let conflict = session.conflict.clone();

    let mut pane = div().relative().flex().flex_1().min_h_0().flex_col();
    if mode == EditorMode::Source || mode == EditorMode::Blocks {
        // These editors scroll inside themselves, so they take the height left under the title.
        let editor: AnyElement = if mode == EditorMode::Source {
            state
                .source_editor
                .clone()
                .map(|editor| editor.into_any_element())
                .unwrap_or_else(|| div().into_any_element())
        } else {
            state
                .block_editor
                .clone()
                .map(|editor| editor.into_any_element())
                .unwrap_or_else(|| div().into_any_element())
        };
        // The editors centre their own text column; the title row must live in the same column
        // so the title and the first body line share a left edge.
        let mut title_column = div().flex().flex_col().w_full().mx_auto();
        if let Some(max) = state.text_width().column() {
            title_column = title_column.max_w(px(max));
        }
        pane = pane.child(title_column.child(title_row(state, cx)));
        if state.prefs.show_toolbar && mode == EditorMode::Blocks {
            let toolbar_state = state
                .block_editor
                .as_ref()
                .map(|editor| {
                    toolbar::ToolbarState::from_block_editor(
                        editor.read(cx),
                        state.text_width().column(),
                    )
                })
                .unwrap_or_else(|| toolbar::ToolbarState::unfocused(state.text_width().column()));
            pane = pane.child(toolbar::render(
                &theme,
                toolbar_state,
                cx.listener(|this, action: &toolbar::ToolbarAction, _window, cx| {
                    this.toolbar_action(*action, cx)
                }),
            ));
        }
        if session.forced_source {
            pane = pane.child(
                div()
                    .flex_none()
                    .pt(px(8.0))
                    .px(px(EDITOR_GUTTER))
                    .text_size(px(tokens::FS_PREVIEW))
                    .line_height(px(16.8))
                    .text_color(theme.text_3)
                    .child(
                        "This note contains Markdown the block editor can\u{2019}t represent \u{2014} \
                         editing as source, so nothing else in the file is rewritten.",
                    ),
            );
        }
        pane = pane
            .when_some(conflict.clone(), |this, kind| {
                this.child(conflict_banner(&theme, &kind, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(editor),
            )
            .child(backlinks_panel(state, &theme, cx));
    } else {
        let column = state.text_width().column();
        let mut column_div = div().flex().flex_col().w_full().mx_auto();
        if let Some(max) = column {
            column_div = column_div.max_w(px(max));
        }
        let preview_mode = if state.note_opens_as_markdown(&session.meta.id) {
            crate::ui::preview::PreviewMode::Full
        } else {
            crate::ui::preview::PreviewMode::PlainText
        };
        let mode = match mode {
            EditorMode::Preview => preview_mode,
            EditorMode::Blocks => preview_mode,
            EditorMode::Source => unreachable!(),
        };
        let store = state.active.as_ref().map(|active| &active.store);
        let preview = crate::ui::preview::render(&theme, &session.content, mode, store, cx);
        column_div = column_div
            .child(title_row(state, cx))
            .when_some(conflict.clone(), |this, kind| {
                this.child(conflict_banner(&theme, &kind, cx))
            })
            .child(preview);
        pane = pane
            .child(
                div()
                    .id("editor-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(column_div),
            )
            .child(backlinks_panel(state, &theme, cx));
    }

    pane.when(mode == EditorMode::Preview, |this| {
        this.child(preview_badge(&theme))
    })
    .into_any_element()
}

fn placeholder(theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.text_3)
        .child("Select a note, or create a new one to start writing.")
        .into_any_element()
}

/// The read-only-preview chip floating over the pane's top-right corner.
fn preview_badge(theme: &Theme) -> impl IntoElement {
    div()
        .absolute()
        .top(px(10.0))
        .right(px(18.0))
        .h(px(18.0))
        .px(px(5.0))
        .rounded(px(tokens::R_XS))
        .bg(theme.bg_selected)
        .text_size(px(tokens::FS_META))
        .line_height(px(tokens::LH_META))
        .text_color(theme.text_3)
        .child("Preview")
}

/// The backlinks footer/panel under the note body.
fn backlinks_panel(
    state: &GravityNotes,
    theme: &Theme,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let backlinks = match (&state.active, &state.corpus, &state.session) {
        (Some(active), Some(corpus), Some(session)) => {
            panels::backlinks_for(&active.notes, &corpus.content, &session.meta.id)
        }
        _ => Vec::new(),
    };
    let highlight = state
        .session
        .as_ref()
        .map(|session| session.meta.title.clone())
        .unwrap_or_default();
    let weak = cx.entity().downgrade();
    let row_theme = theme.clone();
    let _ = row_theme;
    panels::render(
        theme,
        &backlinks,
        panels::is_expanded(cx),
        &highlight,
        cx.listener(|_, _: &gpui::ClickEvent, _, cx| panels::toggle_expanded(cx)),
        move |id: &String, _window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |this, cx| this.open_note(id.clone(), cx));
        },
    )
}

/// The editable note title (a borderless heading-styled input that renames the file on blur).
fn title_row(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let _ = cx;
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_none()
        .pt(px(30.0))
        .pb(px(4.0))
        .px(px(EDITOR_GUTTER))
        .when(state.prefs.show_note_icons, |this| {
            let icon = state
                .active
                .as_ref()
                .zip(state.session.as_ref())
                .and_then(|(active, session)| {
                    active.metadata.icons.get(&session.meta.id).cloned()
                });
            this.child(panels::note_icon(
                &state.theme,
                icon.as_deref(),
                panels::NOTE_ICON_TITLE_SIZE,
            ))
        })
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .pl(px(4.0))
                .child(state.title_input.clone()),
        )
}

fn conflict_banner(
    theme: &Theme,
    kind: &ConflictKind,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let (title, body_text) = match kind {
        ConflictKind::ChangedOnDisk => (
            "Changed on disk",
            "This note was modified outside the app. Reload the disk version, keep yours \
             (overwrite), or save yours as a copy.",
        ),
        ConflictKind::Deleted => (
            "Deleted on disk",
            "This note was deleted outside the app. Save your version as a copy, or discard it.",
        ),
    };
    let mut buttons: Vec<AnyElement> = Vec::new();
    match kind {
        ConflictKind::ChangedOnDisk => {
            buttons.push(
                button(theme, "conflict-reload", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.reload_note_from_disk(cx)))
                    .child(button_label("Reload", ButtonSize::M))
                    .into_any_element(),
            );
            buttons.push(
                button(theme, "conflict-keep", ButtonVariant::Flat, ButtonSize::M, false)
                    .on_click(cx.listener(|this, _, _window, cx| this.keep_mine(cx)))
                    .child(button_label("Keep mine", ButtonSize::M))
                    .into_any_element(),
            );
        }
        ConflictKind::Deleted => {}
    }
    buttons.push(
        button(theme, "conflict-copy", ButtonVariant::Flat, ButtonSize::M, false)
            .on_click(cx.listener(|this, _, _window, cx| this.save_as_copy(cx)))
            .child(button_label("Save as copy", ButtonSize::M))
            .into_any_element(),
    );
    if *kind == ConflictKind::Deleted {
        buttons.push(
            button(theme, "conflict-discard", ButtonVariant::Flat, ButtonSize::M, false)
                .on_click(cx.listener(|this, _, _window, cx| this.discard_conflicted_note(cx)))
                .child(button_label("Discard", ButtonSize::M))
                .into_any_element(),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(px(14.0))
        .m(px(12.0))
        .mr(px(12.0))
        .p(px(10.0))
        .pl(px(14.0))
        .border_1()
        .border_l(px(3.0))
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(tokens::FS_MENU))
                        .line_height(px(18.0))
                        .font_weight(gpui::FontWeight(550.0))
                        .text_color(theme.text_1)
                        .child(title),
                )
                .child(
                    div()
                        .mt(px(2.0))
                        .text_size(px(12.5))
                        .line_height(px(17.0))
                        .text_color(theme.text_2)
                        .child(body_text),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .children(buttons),
        )
}

fn backlinks_footer(theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .mx(px(EDITOR_GUTTER))
        .my(px(10.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(theme.line)
        .cursor_pointer()
        .hover({
            let hover = theme.bg_hover;
            move |this| this.bg(hover)
        })
        .child(glyph("chevron-right", 12.0, theme.text_3))
        .child(
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(tokens::LH_MENU))
                .font_weight(gpui::FontWeight(560.0))
                .text_color(theme.text_2)
                .child("0 linked references"),
        )
}
