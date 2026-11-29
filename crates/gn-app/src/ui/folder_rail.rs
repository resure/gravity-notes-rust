//! `.folder-rail` — folders only; a folder's notes live in the middle pane.
//!
//! Ported from `FolderRail.css` / `FolderRail.tsx`: 236px wide, `bg-panel`, 28px rows inset 8px,
//! group labels at `--fs-label`, and Trash at the foot.

use gpui::{Context, IntoElement, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme as tokens;

pub const RAIL_DEFAULT_WIDTH: f32 = 236.0;
const ROW_HEIGHT: f32 = 28.0;

pub fn render(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> impl IntoElement {
    let t = &state.theme;

    let mut items = div()
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(1.0))
        .min_h_0()
        .py(px(6.0))
        .overflow_hidden();

    items = items.child(group_label("Library", false));
    items = items.child(row(
        t,
        "all-notes",
        "All Notes",
        state.selected_folder.is_none(),
        true,
        None,
    ));
    items = items.child(group_label("Folders", true));
    for folder in ["Home", "Ideas", "Recipes", "Travel", "Work"] {
        items = items.child(row(t, folder, folder, false, false, None));
    }

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(RAIL_DEFAULT_WIDTH))
        .h_full()
        .border_r_1()
        .border_color(t.line)
        .bg(t.bg_panel)
        .text_color(t.text_2)
        .font_family(tokens::UI_FONT)
        .child(items)
        .child(
            div()
                .flex_none()
                .pb(px(8.0))
                .child(row(t, "trash", "Trash", false, false, None)),
        )
}

fn group_label(label: &'static str, spaced: bool) -> impl IntoElement {
    let _ = spaced;
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(24.0))
        .mx(px(8.0))
        .px(px(10.0))
        .text_size(px(tokens::FS_LABEL))
        .line_height(px(tokens::LH_LABEL))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(label)
}

fn row(
    theme: &crate::theme::Theme,
    id: &'static str,
    label: &'static str,
    selected: bool,
    is_all_notes: bool,
    count: Option<usize>,
) -> impl IntoElement {
    let t = theme.clone();
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.0))
        .w(px(RAIL_DEFAULT_WIDTH - 16.0))
        .h(px(ROW_HEIGHT))
        .mx(px(8.0))
        .px(px(8.0))
        .rounded(px(tokens::R_SM))
        .cursor_pointer()
        .when(selected, move |this| this.bg(t.bg_selected))
        .hover({
            let hover = t.bg_hover;
            move |this| this.bg(hover)
        })
        .child(
            div()
                .flex_none()
                .w(px(15.0))
                .h(px(15.0))
                .rounded(px(2.0))
                .border_1()
                .border_color(if selected { t.text_1 } else { t.text_3 }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .font_weight(if selected {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if selected { t.text_1 } else { t.text_2 })
                .child(label),
        )
        .when_some(count, |this, count| {
            this.child(
                div()
                    .flex_none()
                    .text_size(px(tokens::FS_META))
                    .text_color(t.text_3)
                    .child(count.to_string()),
            )
        })
        .map(|this| if is_all_notes { this } else { this })
}
