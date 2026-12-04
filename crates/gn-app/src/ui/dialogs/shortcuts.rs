//! Keyboard shortcuts sheet — `ShortcutsDialog.tsx` / `ShortcutsDialog.css`.
//!
//! A read-only help sheet derived from `gn_core::shortcuts::SHORTCUTS`: a filter field over the
//! app's 47 rows, grouped Navigation / Editing / General. Keys render as `⌘⇧N` caps on the right;
//! the desktop-only rows stay listed because this is the native desktop build.

use gpui::{AnyElement, Context, Pixels, Size, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};

use super::chrome;

pub fn render(
    state: &GravityNotes,
    viewport: Size<Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let input = chrome::ensure_filter(
        cx,
        &theme,
        "Filter by action or keys — “link”, “cmd+k”, “⌘⇧;”",
        |_window: &mut gpui::Window, _cx: &mut gpui::App| {},
    );
    let query = chrome::query(cx);
    // A fixed height keeps the centred sheet from jumping as the filter narrows the list.
    let list_height = 520.0_f32.min(f32::from(viewport.height) * 0.64);

    let groups = build_groups(&query);
    let mut list = div()
        .id("shortcuts-list")
        .flex()
        .flex_col()
        .gap(px(18.0))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pr(px(10.0));
    if groups.is_empty() {
        list = list.child(
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(theme.text_3)
                .child("No shortcut matches."),
        );
    }
    for (group, rows) in &groups {
        list = list.child(group_section(&theme, group, rows));
    }

    let content = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .h(px(list_height))
        .child(chrome::filter_field(&theme, &input))
        .child(list);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Keyboard shortcuts"))
        .child(chrome::body(&theme, content));
    chrome::frame(&theme, chrome::W_SHORTCUTS, card, viewport, cx)
}

/// The visible groups + their filtered rows, in table order.
fn build_groups(
    query: &str,
) -> Vec<(
    &'static str,
    Vec<&'static gn_core::shortcuts::ShortcutDescriptor>,
)> {
    let mut groups = Vec::new();
    for group in gn_core::shortcuts::SHORTCUT_GROUPS {
        let rows: Vec<&'static gn_core::shortcuts::ShortcutDescriptor> =
            gn_core::shortcuts::SHORTCUTS
                .iter()
                .filter(|shortcut| shortcut.group == group && shortcut.matches(query))
                .collect();
        if !rows.is_empty() {
            groups.push((group.as_str(), rows));
        }
    }
    groups
}

fn group_section(
    theme: &Theme,
    group: &'static str,
    rows: &[&'static gn_core::shortcuts::ShortcutDescriptor],
) -> impl IntoElement {
    let mut section = div().flex().flex_col().child(
        div()
            .mb(px(6.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(theme.line)
            .text_size(px(tokens::FS_LABEL))
            .line_height(px(tokens::LH_LABEL))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            // `.shortcuts__group-label { letter-spacing: 0.005em }` at 11px.
            .letter_spacing(tokens::track(tokens::TRACK_LABEL, tokens::FS_LABEL))
            .text_color(theme.text_3)
            .child(group),
    );
    for shortcut in rows {
        let mut keys = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .flex_none();
        for chord in shortcut.chords() {
            keys = keys.child(chrome::kbd_cap(theme, &chord));
        }
        section = section.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(24.0))
                .min_h(px(28.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(tokens::FS_MENU))
                        .line_height(px(18.0))
                        .text_color(theme.text_1)
                        .child(shortcut.description),
                )
                .child(keys),
        );
    }
    section
}
