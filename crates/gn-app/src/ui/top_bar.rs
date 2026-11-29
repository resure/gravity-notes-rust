//! `.topbar` — the 40px title bar: panel toggles at the left, the search field centred on the
//! window with the orb beside it, and the open note's `⋯` at the right.
//!
//! Ported from `TopBar.css` / `TopBar.tsx`. In the desktop app the OS draws the traffic lights
//! (the title bar is transparent), so the row reserves 92px at its left edge instead of insetting
//! a custom-drawn control.

use gpui::{
    Context, IntoElement, Pixels, Size, div, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::theme::self as tokens;

const TOPBAR_HEIGHT: f32 = 40.0;
const TRAFFIC_LIGHT_INSET: f32 = 92.0;
const SEARCH_MAX_WIDTH: f32 = 404.0;
const SEARCH_HEIGHT: f32 = 27.0;
const ORB_TARGET: f32 = 26.0;
const ORB_DISC: f32 = 18.0;

pub fn render(
    state: &GravityNotes,
    viewport: Size<Pixels>,
    cx: &mut Context<GravityNotes>,
) -> impl IntoElement {
    let t = &state.theme;
    let width = f32::from(viewport.width);
    let search_width = SEARCH_MAX_WIDTH.min(width - 2.0 * 190.0);
    let center = width / 2.0;
    let search_left = center - search_width / 2.0;
    let orb_left = search_left - 34.0;

    let toggle = div()
        .id("pane-toggle")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(t.bg_hover))
        .child(rectangle_glyph(t.text_2, t.text_2));

    let search_field = div()
        .id("search-field")
        .absolute()
        .left(px(search_left))
        .top(px((TOPBAR_HEIGHT - SEARCH_HEIGHT) / 2.0))
        .w(px(search_width))
        .h(px(SEARCH_HEIGHT))
        .flex()
        .items_center()
        .gap(px(7.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(t.line)
        .bg(t.bg_paper)
        .child(search_glyph(t.text_3))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.5))
                .text_color(if state.search.is_empty() {
                    t.text_3
                } else {
                    t.text_1
                })
                .child(if state.search.is_empty() {
                    "Search or create a note\u{2026}".to_string()
                } else {
                    state.search.clone()
                }),
        );

    let orb_disc = div()
        .w(px(ORB_DISC))
        .h(px(ORB_DISC))
        .rounded_full()
        .bg(t.accent)
        .shadow(vec![gpui::BoxShadow {
            color: t.accent.opacity(0.55),
            offset: gpui::point(px(0.0), px(0.0)),
            blur_radius: px(12.0),
            spread_radius: px(-1.0),
        }]);

    let orb = div()
        .id("orb")
        .absolute()
        .left(px(orb_left))
        .top(px((TOPBAR_HEIGHT - ORB_TARGET) / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .w(px(ORB_TARGET))
        .h(px(ORB_TARGET))
        .rounded_full()
        .cursor_pointer()
        .child(orb_disc);

    let note_actions = div()
        .id("note-actions")
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover(move |s| s.bg(t.bg_hover))
        .child(ellipsis_glyph(t.text_2));

    div()
        .relative()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .h(px(TOPBAR_HEIGHT))
        .pl(px(TRAFFIC_LIGHT_INSET))
        .pr(px(10.0))
        .border_b_1()
        .border_color(t.line)
        .bg(t.bg_panel)
        .text_color(t.text_1)
        .font_family(tokens::UI_FONT)
        .child(toggle)
        .child(div().flex_1().min_w_0())
        .child(note_actions)
        .child(search_field)
        .child(orb)
}

/// Placeholder panel-toggle glyph until the generated SVG icon set lands.
fn rectangle_glyph(color: gpui::Hsla, _unused: gpui::Hsla) -> impl IntoElement {
    div()
        .w(px(13.0))
        .h(px(11.0))
        .rounded(px(2.0))
        .border_1()
        .border_color(color)
}

fn search_glyph(color: gpui::Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(12.0))
        .h(px(12.0))
        .rounded_full()
        .border_1()
        .border_color(color)
}

fn ellipsis_glyph(color: gpui::Hsla) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .gap(px(2.5))
        .children((0..3).map(move |_| {
            div()
                .w(px(2.6))
                .h(px(2.6))
                .rounded_full()
                .bg(color)
        }))
}
