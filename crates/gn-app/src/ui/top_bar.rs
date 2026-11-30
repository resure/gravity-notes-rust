//! `.topbar` — the 40px title bar: panel toggles at the left, the search field centred on the
//! window with the orb beside it, and the open note's `⋯` at the right.
//!
//! Ported from `TopBar.css` / `TopBar.tsx`. In the desktop app the OS draws the traffic lights (the
//! title bar is transparent), so the row reserves 92px at its left edge.

use gpui::{Context, Hsla, IntoElement, Pixels, Size, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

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
) -> gpui::AnyElement {
    let theme = state.theme.clone();
    let width = f32::from(viewport.width);
    if width <= crate::app::MOBILE_MAX_WIDTH {
        return narrow_bar(state, &theme, width, cx);
    }
    let search_width = SEARCH_MAX_WIDTH.min(width - 2.0 * 190.0);
    let center = width / 2.0;
    let search_left = center - search_width / 2.0;
    let orb_left = search_left - 34.0;

    let toggle = pane_toggle(&theme, !state.sidebar_collapsed, cx);
    let orb = orb(&theme, orb_left, cx);
    let search = search_field(state, &theme, search_left, search_width, cx);
    let actions = note_actions(&theme, state.session.is_some(), cx);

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
        .border_color(theme.line)
        .bg(theme.bg_panel)
        .text_color(theme.text_1)
        .font_family(tokens::UI_FONT)
        .child(toggle)
        .child(div().flex_1().min_w_0())
        .child(actions)
        .child(search)
        .child(orb)
        .into_any_element()
}

fn pane_toggle(
    theme: &Theme,
    panel_open: bool,
    cx: &mut Context<GravityNotes>,
) -> gpui::AnyElement {
    let t = theme.clone();
    div()
        .id("pane-toggle")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .ml(px(2.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .when(panel_open, |this| this.bg(t.bg_selected))
        .hover(move |this| this.bg(t.bg_hover))
        .on_click(cx.listener(|this, _, _window, cx| this.toggle_sidebar(cx)))
        .child(glyph("pane-left", 15.0, t.text_2))
        .into_any_element()
}

fn orb(
    theme: &Theme,
    left: f32,
    cx: &mut Context<GravityNotes>,
) -> gpui::AnyElement {
    let t = theme.clone();
    let halo = Hsla {
        a: if t.is_dark() { 0.5 } else { 0.55 },
        ..t.accent
    };
    let disc = div().w(px(ORB_DISC)).h(px(ORB_DISC)).rounded_full().bg(t.accent).shadow(vec![
        gpui::BoxShadow {
            color: halo,
            offset: gpui::point(px(0.0), px(0.0)),
            blur_radius: px(12.0),
            spread_radius: px(-1.0),
        },
    ]);
    div()
        .id("orb")
        .absolute()
        .left(px(left))
        .top(px((TOPBAR_HEIGHT - ORB_TARGET) / 2.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(ORB_TARGET))
        .h(px(ORB_TARGET))
        .rounded_full()
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _window, cx| this.toggle_orb_menu(cx)))
        .child(disc)
        .into_any_element()
}

fn search_field(
    state: &GravityNotes,
    theme: &Theme,
    left: f32,
    width: f32,
    _cx: &mut Context<GravityNotes>,
) -> gpui::AnyElement {
    let t = theme.clone();
    let empty = state.search.is_empty();
    let field = div()
        .absolute()
        .left(px(left))
        .top(px((TOPBAR_HEIGHT - SEARCH_HEIGHT) / 2.0))
        .key_context("SearchBox")
        .w(px(width))
        .h(px(SEARCH_HEIGHT))
        .flex()
        .items_center()
        .gap(px(7.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(t.line)
        .bg(t.bg_paper)
        .child(
            div()
                .flex_none()
                .text_color(t.text_3)
                .child(glyph("search", 12.0, t.text_3)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(state.search_input.clone()),
        )
        .child(kbd_hint(&t, "L"));
    let _ = empty;
    field.into_any_element()
}

fn kbd_hint(theme: &Theme, key: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(1.0))
        .h(px(16.0))
        .px(px(4.0))
        .py(px(1.0))
        .rounded(px(tokens::R_XS))
        .border_1()
        .border_color(theme.line.opacity(0.9))
        .bg(theme.bg_panel)
        .text_size(px(11.0))
        .line_height(px(14.0))
        .text_color(theme.text_4)
        .child("\u{2318}")
        .child(key)
}

fn note_actions(
    theme: &Theme,
    has_note: bool,
    cx: &mut Context<GravityNotes>,
) -> gpui::AnyElement {
    let t = theme.clone();
    div()
        .id("note-actions")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .mr(px(10.0))
        .rounded(px(tokens::R_SM))
        .when(has_note, |this| {
            this.cursor_pointer().on_click(cx.listener(
                |this, _, _window, cx| {
                    this.toggle_menu(crate::app::MenuKind::NoteActions, cx)
                },
            ))
        })
        .hover(move |this| this.bg(t.bg_hover))
        .child(glyph("dots", 16.0, t.text_2))
        .into_any_element()
}


/// The narrow (single-pane push) top bar: Back · orb · search · note ⋯, all in flow.
fn narrow_bar(
    state: &GravityNotes,
    theme: &Theme,
    width: f32,
    cx: &mut Context<GravityNotes>,
) -> gpui::AnyElement {
    let t = theme.clone();
    let editor_pane = state.mobile_pane == crate::app::MobilePane::Editor;
    let back = div()
        .id("mobile-back")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover({
            let hover = t.bg_hover;
            move |this| this.bg(hover)
        })
        .on_click(cx.listener(|this, _, _window, cx| this.mobile_back(cx)))
        .child(glyph("chevron-left", 15.0, t.text_2));
    let orb = div()
        .id("mobile-orb")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _window, cx| this.toggle_orb_menu(cx)))
        .child(div().w(px(18.0)).h(px(18.0)).rounded_full().bg(t.accent));
    let search_width = (width - 2.0 * 12.0 - 26.0 - 26.0 - 26.0 - 3.0 * 8.0).max(80.0);
    let search = div()
        .id("mobile-search")
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(7.0))
        .h(px(27.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(t.line)
        .bg(t.bg_paper)
        .child(glyph("search", 12.0, t.text_3))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(state.search_input.clone()),
        );
    let actions = div()
        .id("mobile-note-actions")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(tokens::R_SM))
        .when(editor_pane, |this| {
            this.cursor_pointer()
                .hover({
                    let hover = t.bg_hover;
                    move |this| this.bg(hover)
                })
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.toggle_menu(crate::app::MenuKind::NoteActions, cx)
                }))
        })
        .child(glyph("dots", 16.0, t.text_2));
    let _ = search_width;
    div()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .py(px(6.0))
        .pr(px(12.0))
        .pl(px(96.0))
        .border_b_1()
        .border_color(t.line)
        .bg(t.bg_panel)
        .text_color(t.text_1)
        .font_family(tokens::UI_FONT)
        .when(editor_pane, |this| this.child(back))
        .child(orb)
        .child(search)
        .child(actions)
        .into_any_element()
}
