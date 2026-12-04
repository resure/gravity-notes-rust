//! Dialog chrome — `.g-modal__content` / `.g-dialog-header|body|footer` from gravity.css.
//!
//! Radius 12, one hairline, shadow-4, over a shallow scrim. Sizes in px so they match the original
//! exactly: header 17/22 600 with 18px top and 22px side padding, body 13/19 text-2 with 14/18
//! vertical and 22 side, footer 22 side 18 bottom, 8px button gap and 76px minimum button width.

use gpui::{Div, Hsla, div, prelude::*, px, rgba};

use crate::theme::{self as tokens, Theme};

pub const DIALOG_RADIUS: f32 = 12.0;
pub const HEADER_PT: f32 = 18.0;
pub const SIDE_PADDING: f32 = 22.0;
pub const BODY_PT: f32 = 14.0;
pub const BODY_PB: f32 = 18.0;
pub const FOOTER_PB: f32 = 18.0;
pub const FOOTER_BUTTON_MIN_WIDTH: f32 = 76.0;

/// The shallow scrim the whole window dims with (Gravity's `--g-color-sfx-veil`).
pub fn veil(theme: &Theme) -> Hsla {
    if theme.is_dark() {
        Hsla::from(rgba(0x0000006b))
    } else {
        Hsla::from(rgba(0x1c181238))
    }
}

/// The full-window layer: scrim + a centred card of `width`; render it with `deferred()` at the
/// window root so it paints above every pane.
pub fn layer(theme: &Theme, width: f32, card: impl IntoElement) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(veil(theme))
        .child(
            div()
                .w(px(width))
                .max_w(gpui::relative(1.0))
                .max_h(gpui::relative(1.0))
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(DIALOG_RADIUS))
                .border_1()
                .border_color(theme.line)
                .bg(theme.bg_paper)
                .shadow(theme.shadow_4.clone())
                .text_color(theme.text_1)
                .font_family(tokens::UI_FONT)
                .child(card),
        )
}

pub fn header(title: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex_none()
        .pt(px(HEADER_PT))
        .px(px(SIDE_PADDING))
        .text_size(px(17.0))
        .line_height(px(22.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        // `.g-root .g-dialog-header { font-size: 17px; letter-spacing: -0.008em }` (-0.136px).
        .letter_spacing(tokens::track(tokens::TRACK_HEADING, 17.0))
        .child(title.into())
}

pub fn body(theme: &Theme, child: impl IntoElement) -> gpui::Stateful<Div> {
    div()
        .id("dialog-body-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pt(px(BODY_PT))
        .pb(px(BODY_PB))
        .px(px(SIDE_PADDING))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(19.0))
        .text_color(theme.text_2)
        .child(child)
}

pub fn footer(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(8.0))
        .px(px(SIDE_PADDING))
        .pb(px(FOOTER_PB))
        .children(children)
}
