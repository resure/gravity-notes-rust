//! Port of `UpdateDialog.tsx` / `UpdateDialog.css` — the subset a native shell can do without the
//! Tauri updater's signed-bundle swap.
//!
//! The original checks the update manifest
//! (`https://github.com/resure/gravity-notes/releases/latest/download/latest.json`), then downloads
//! and installs the signed bundle in place. This port implements the check + presentation: it fetches
//! the same manifest, compares versions, renders the release notes, and offers a Download button that
//! opens the release page. Swapping the running bundle in place is deliberately not automated — that
//! needs the release signing keys, and silently replacing the binary is the one place where
//! approximating the original would be the wrong call.

use gpui::{IntoElement, SharedString, div, prelude::*, px};

use crate::app::{GravityNotes, UpdateStatus};
use crate::theme::{self as tokens, Theme};
use crate::widgets::button::ButtonVariant;

use super::chrome;

/// `.update-dialog-modal { --g-dialog-width: min(480px, calc(100vw - 40px)) }`.
const W_UPDATE: f32 = 480.0;

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut gpui::Context<GravityNotes>,
) -> gpui::AnyElement {
    let theme = state.theme.clone();
    let status = state.update.clone();
    let caption = match &status {
        UpdateStatus::Available { .. } => "Update available",
        UpdateStatus::Error(_) => "Check for updates",
        _ => "Software update",
    };

    let mut body = div().flex().flex_col().gap(px(10.0));
    match &status {
        UpdateStatus::Idle | UpdateStatus::Checking => {
            body = body.child(waiting(&theme, "Checking for updates\u{2026}"));
        }
        UpdateStatus::UpToDate => {
            body = body.child(line(
                &theme,
                format!("You\u{2019}re up to date (v{}).", env!("CARGO_PKG_VERSION")),
            ));
        }
        UpdateStatus::Available { version, notes, .. } => {
            body = body
                .child(version_title(&theme, format!("Gravity Notes v{version}")))
                .child(sub(
                    &theme,
                    format!("You have v{}.", env!("CARGO_PKG_VERSION")),
                ));
            if let Some(notes) = notes.clone().filter(|notes| !notes.trim().is_empty()) {
                body = body.child(notes_box(&theme, notes));
            }
        }
        UpdateStatus::Error(error) => {
            body = body.child(error_line(&theme, error.clone()));
        }
    }

    let mut footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.0));
    if matches!(status, UpdateStatus::Available { .. }) {
        footer = footer.child(
            chrome::footer_button(&theme, "update-download", "Download", ButtonVariant::Action)
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    if let UpdateStatus::Available { url, .. } = this.update.clone() {
                        cx.open_url(&url);
                    }
                    this.close_dialog(cx);
                })),
        );
    }
    let retry_label = if matches!(status, UpdateStatus::Error(_)) {
        "Try again"
    } else {
        "Check for Updates"
    };
    footer = footer
        .child(
            chrome::footer_button(&theme, "update-check", retry_label, ButtonVariant::Outlined)
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.check_for_updates(cx)
                })),
        )
        .child(
            chrome::footer_button(&theme, "update-close", "Close", ButtonVariant::Outlined)
                .on_click(
                    cx.listener(|this, _: &gpui::ClickEvent, _window, cx| this.close_dialog(cx)),
                ),
        );

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header(caption))
        .child(chrome::body(&theme, body))
        .child(chrome::footer([footer]));
    chrome::frame(&theme, W_UPDATE, card, viewport, cx)
}

/// `.update-dialog__line`: 13/19 body ink.
fn line(theme: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.text_1)
        .child(text.into())
}

/// `.update-dialog__version`: 13.5/18 600, tracked.
fn version_title(theme: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(tokens::FS_UI))
        .line_height(px(tokens::LH_UI))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        .text_color(theme.text_1)
        .child(text.into())
}

/// `.update-dialog__sub`: 12/16 tertiary.
fn sub(theme: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .text_color(theme.text_3)
        .child(text.into())
}

/// `.update-dialog__error`: 13/19 danger ink.
fn error_line(theme: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.danger)
        .child(text.into())
}

/// An indeterminate wait: the original draws a sweeping `Progress` bar over the label; a quiet rule
/// stands in for the bar (gpui has no progress primitive), with the same caption.
fn waiting(theme: &Theme, label: &str) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(div().h(px(2.0)).w_full().rounded(px(1.0)).bg(theme.line))
        .child(sub(theme, label.to_string()))
}

/// `.update-dialog__notes`: the manifest's changelog in the panel-2 box, pre-wrapped (the original
/// runs it through the YFM Markdown renderer; the changelog text is small).
fn notes_box(theme: &Theme, notes: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id("update-notes")
        .flex()
        .flex_col()
        .max_h(px(240.0))
        .overflow_y_scroll()
        .p(px(12.0))
        .border_1()
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2)
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.text_1)
        .child(notes)
}
