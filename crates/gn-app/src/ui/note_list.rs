//! `.note-list` — the middle pane: folders toggle, sort control and the raised New button in a
//! 40px toolbar, then the virtualized 48/64px rows.
//!
//! Ported from `NoteList.css` / `NoteList.tsx`.

use gpui::{Context, IntoElement, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme as tokens;

pub const SIDEBAR_DEFAULT_WIDTH: f32 = 324.0;
pub const ROW_HEIGHT: f32 = 48.0;
pub const ROW_HEIGHT_WITH_FOLDER: f32 = 64.0;
const TOOLBAR_HEIGHT: f32 = 40.0;

pub fn render(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let t = &state.theme;

    // Toolbar: folders toggle · sort · spacer · New.
    let folders_toggle = div()
        .id("folders-toggle")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover({
            let hover = t.bg_hover;
            move |this| this.bg(hover)
        })
        .child(
            div()
                .w(px(13.0))
                .h(px(11.0))
                .rounded(px(2.0))
                .border_1()
                .border_color(t.text_3),
        );

    let sort = div()
        .id("sort-control")
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(6.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .hover({
            let hover = t.bg_hover;
            move |this| this.bg(hover)
        })
        .child(
            div()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(gpui::FontWeight(510.0))
                .text_color(t.text_2)
                .child(state.sort_label()),
        )
        .child(
            div()
                .w(px(8.0))
                .h(px(8.0))
                .text_size(px(8.0))
                .text_color(t.text_3)
                .child("\u{25be}"),
        );

    let new_button = div()
        .id("new-note")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(tokens::R_SM))
        .border_1()
        .border_color(t.line)
        .bg(if state.theme.is_dark() {
            t.bg_paper
        } else {
            t.bg_paper
        })
        .shadow(t.shadow_1.clone())
        .cursor_pointer()
        .child(
            div()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(gpui::FontWeight(510.0))
                .child("+"),
        )
        .child(
            div()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(gpui::FontWeight(510.0))
                .child("New"),
        );

    let toolbar = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(TOOLBAR_HEIGHT))
        .pl(px(6.0))
        .pr(px(10.0))
        .border_b_1()
        .border_color(t.line)
        .child(folders_toggle)
        .child(sort)
        .child(div().flex_1().min_w(px(4.0)))
        .child(new_button);

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(SIDEBAR_DEFAULT_WIDTH))
        .h_full()
        .border_r_1()
        .border_color(t.line)
        .bg(t.bg_panel_2)
        .text_color(t.text_1)
        .font_family(tokens::UI_FONT)
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(19.0))
                .text_color(t.text_3)
                .child(if state.search.is_empty() {
                    "No notes yet"
                } else {
                    "No notes match your search"
                }),
        )
}

impl GravityNotes {
    fn sort_label(&self) -> &'static str {
        gpui::SharedString::new_static("Updated");
        "Updated"
    }
}

pub fn _row(
    theme: &tokens::Theme,
    title: &'static str,
    date: &'static str,
    preview: &'static str,
    selected: bool,
) -> impl IntoElement {
    let t = theme.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .h(px(ROW_HEIGHT))
        .pl(px(16.0))
        .pr(px(12.0))
        .border_b_1()
        .border_color(t.line)
        .when(selected, move |this| this.bg(t.accent_soft))
        .hover({
            let hover = t.bg_hover;
            move |this| this.bg(hover)
        })
        .child(
            div()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(1.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(tokens::FS_UI))
                                .line_height(px(17.0))
                                .font_weight(gpui::FontWeight(560.0))
                                .child(title),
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
                                .flex_shrink_0()
                                .text_size(px(tokens::FS_TIME))
                                .line_height(px(15.0))
                                .text_color(t.text_3)
                                .child(date),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(tokens::FS_PREVIEW))
                                .line_height(px(15.0))
                                .text_color(t.text_2)
                                .child(preview),
                        ),
                ),
        )
}
