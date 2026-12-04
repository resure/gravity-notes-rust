//! `.folder-gate` — the first-run screen and the only empty state allowed to fill the window.
//!
//! Ported from `FolderGate.css` / `FolderGate.tsx`. No card: a bordered box floating on the desk
//! would imply there is something behind it. Sizes: panel max-width 420, glyph 26, title PT Serif
//! 20/27, body 13/19, action stack with 8px gaps, recents as 32px rows.

use gpui::{Context, Hsla, IntoElement, SharedString, div, prelude::*, px, relative};

use crate::app::{GateState, GravityNotes};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::{ButtonSize, ButtonVariant, button, button_label};

const MAX_PANEL_WIDTH: f32 = 420.0;
const MAX_BODY_WIDTH: f32 = 340.0;

pub fn render(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let theme = state.theme.clone();
    let mut panel = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .w_full()
        .max_w(px(MAX_PANEL_WIDTH))
        .text_align(gpui::TextAlign::Center)
        .child(
            div()
                .flex_none()
                .mb(px(10.0))
                .child(glyph("folder", 26.0, theme.text_4)),
        );

    match &state.gate {
        GateState::Loading => {
            // The original shows nothing at all for the first 300ms, then a 120px sweep bar.
            panel = panel.child(sweep_bar(&theme));
        }
        GateState::NeedsPermission(label) => {
            panel = panel
                .child(title("Reopen your notes"))
                .child(body(
                    &theme,
                    format!(
                        "Grant access to \u{201c}{label}\u{201d} to continue editing your notes."
                    ),
                ))
                .child(actions_panel(cx))
                .child(flat_action("Choose different storage"));
        }
        GateState::Choosing | GateState::Error(_) => {
            panel = panel
                .child(title("Choose a notes folder"))
                .child(body(
                    &theme,
                    "Notes are plain Markdown files. Pick any folder \u{2014} an iCloud Drive \
                     folder syncs across your devices.",
                ))
                .child(actions_panel(cx));
            if let GateState::Error(message) = &state.gate {
                panel = panel.child(error_text(&theme, message.clone()));
            }
        }
    }

    if !state.workspaces.is_empty() && !matches!(state.gate, GateState::Loading) {
        panel = panel.child(recents(state, cx));
    }

    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .bg(theme.bg_desk)
        .font_family(tokens::UI_FONT)
        .child(panel)
}

fn title(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_size(px(tokens::FS_H2))
        .line_height(px(tokens::LH_H2))
        .font_family(tokens::SERIF_FONT)
        .font_weight(gpui::FontWeight::NORMAL)
        // `.folder-gate__title { font-size: var(--fs-h2); letter-spacing: -0.005em }` (-0.1px).
        .letter_spacing(tokens::track(tokens::TRACK_H1, tokens::FS_H2))
        .child(text.into())
}

fn body(theme: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .max_w(px(MAX_BODY_WIDTH))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.text_2)
        .child(text.into())
}

fn error_text(theme: &Theme, message: String) -> impl IntoElement {
    div()
        .mt(px(10.0))
        .max_w(px(MAX_BODY_WIDTH))
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .text_color(theme.danger)
        .child(message)
}

fn actions_panel(cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let theme = theme_from(cx);
    div().flex().flex_col().gap(px(8.0)).mt(px(14.0)).child(
        button(
            &theme,
            "gate-open-folder",
            ButtonVariant::Action,
            ButtonSize::L,
            false,
        )
        .on_click(cx.listener(|this, _, _window, cx| this.pick_folder(cx)))
        .child(button_label("Open Folder\u{2026}", ButtonSize::L)),
    )
}

fn flat_action(label: &'static str) -> impl IntoElement {
    div()
        .h(px(30.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .text_size(px(tokens::FS_MENU))
        // A flat `.g-button` in the original: -0.003em at 13px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU))
        .text_color(Hsla {
            a: 0.0,
            ..gpui::black()
        })
        .child(label)
}

fn recents(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let theme = state.theme.clone();
    let mut rows = div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .w_full()
        .mt(px(20.0))
        .pt(px(14.0))
        .border_t_1()
        .border_color(theme.line)
        .child(
            div()
                .mb(px(4.0))
                .text_align(gpui::TextAlign::Left)
                .text_size(px(tokens::FS_LABEL))
                .line_height(px(tokens::LH_LABEL))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                // `.folder-gate__recents-label { letter-spacing: 0.005em }` at 11px.
                .letter_spacing(tokens::track(tokens::TRACK_LABEL, tokens::FS_LABEL))
                .text_color(theme.text_3)
                .child("Recent"),
        );
    for entry in state.workspaces.iter().take(5).cloned() {
        let id = entry.id.clone();
        let row_theme = theme.clone();
        rows = rows.child(
            div()
                .id(gpui::ElementId::Name(format!("recent:{id}").into()))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .text_align(gpui::TextAlign::Left)
                .text_size(px(tokens::FS_UI))
                .line_height(px(tokens::LH_UI))
                .font_weight(gpui::FontWeight(500.0))
                // `.folder-gate__recent { letter-spacing: -0.003em }` at 13.5px.
                .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
                .text_color(theme.text_1)
                .hover(move |this| this.bg(row_theme.bg_hover))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.open_workspace_by_id(&id, cx);
                }))
                .child(glyph("folder", 15.0, theme.text_4))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(entry.label.clone()),
                ),
        );
    }
    rows
}

fn sweep_bar(theme: &Theme) -> impl IntoElement {
    div()
        .mt(px(6.0))
        .w(px(120.0))
        .h(px(4.0))
        .rounded(px(999.0))
        .bg(theme.bg_selected)
        .child(
            div()
                .w(relative(0.4))
                .h_full()
                .rounded(px(999.0))
                .bg(theme.accent),
        )
}

/// The gate renders before a window-scoped theme helper exists; borrow the app's current theme
/// through the Context's global.
fn theme_from(cx: &mut Context<GravityNotes>) -> Theme {
    cx.global::<crate::theme::ThemeGlobal>().0.as_ref().clone()
}
