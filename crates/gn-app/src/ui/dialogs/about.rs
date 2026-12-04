//! About sheet — `AboutDialog.tsx` / `AboutDialog.css`.
//!
//! A small centred card with no title row: the orb IS the heading, and an "About" line above the
//! app's name would say the same thing twice. Version comes from the crate; links are styled as
//! `theme.link` (opening the browser is not wired yet).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};

use super::chrome;

pub const VERSION: &str = "0.14.0 (Rust rewrite)";

const GITHUB_URL: &str = "https://github.com/resure/gravity-notes";
const GRAVITY_URL: &str = "https://gravity-ui.com";

const BLURB: &str = "A local-first note-taking app with the Sol look. One box: type, and you are \
reading the nearest note or writing a new one. Your notes are plain Markdown files in a folder you \
own — compact, warm, quiet, and yours.";

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let card = div().flex().flex_col().child(card_content(&theme));
    chrome::frame(&theme, chrome::W_ABOUT, card, viewport, cx)
}

fn card_content(theme: &Theme) -> impl IntoElement {
    let orb = div()
        .flex_none()
        .w(px(56.0))
        .h(px(56.0))
        .mb(px(12.0))
        .rounded_full()
        .bg(theme.accent);

    div()
        .flex()
        .flex_col()
        .justify_center()
        .items_center()
        .gap(px(4.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .px(px(22.0))
        .text_center()
        .child(orb)
        .child(
            div()
                .text_size(px(17.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                // `.about__name { letter-spacing: -0.008em }` at 17px (-0.136px).
                .letter_spacing(tokens::track(tokens::TRACK_HEADING, 17.0))
                .text_color(theme.text_1)
                .child("Gravity Notes"),
        )
        .child(
            div()
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .text_color(theme.text_3)
                .child(format!("Version {VERSION}")),
        )
        .child(
            div()
                .mt(px(10.0))
                .max_w(px(260.0))
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .text_color(theme.text_2)
                .child(BLURB),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .mt(px(12.0))
                .child(link(theme, "Project on GitHub", GITHUB_URL))
                .child(link(theme, "Powered by GravityUI", GRAVITY_URL)),
        )
}

fn link(theme: &Theme, text: &'static str, _url: &'static str) -> impl IntoElement {
    let hover = theme.link_hover;
    div()
        .text_size(px(tokens::FS_MENU))
        .line_height(px(18.0))
        .text_color(theme.link)
        .cursor_pointer()
        .hover(move |this| this.text_color(hover))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_reports_the_original_version_and_both_links() {
        assert_eq!(VERSION, "0.14.0 (Rust rewrite)");
        assert!(GITHUB_URL.contains("gravity-notes"));
        assert!(GRAVITY_URL.contains("gravity-ui.com"));
        assert!(BLURB.starts_with("A local-first"));
    }
}
