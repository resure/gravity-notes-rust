//! Shared chrome for the modal sheets: the scrim/card shell that closes on a scrim click, the
//! settings `section` / `setting_row` recipes, the segmented control and switch from
//! `gravity.css`, the filter field the keyboard-navigable pickers share, and the footer buttons.
//!
//! Each sheet's own file only describes its content; everything structural lives here so the
//! dialogs stay visually identical to the original's Gravity UI recipes.

use std::rc::Rc;

use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, Entity, FontWeight, Hsla, IntoElement,
    SharedString, Stateful, Window, div, point, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::{ButtonSize, ButtonVariant, button};
use crate::widgets::dialog;
use crate::widgets::text_input::{InputStyle, TextInput};
use gpui::Focusable as _;

// ── Card widths (`--g-dialog-width` in each sheet's CSS) ────────────────────────────────────

pub const W_SETTINGS: f32 = 520.0;
pub const W_SHORTCUTS: f32 = 460.0;
pub const W_ABOUT: f32 = 340.0;
pub const W_TRASH: f32 = 520.0;
pub const W_CONFIRM: f32 = 400.0;
pub const W_ATTACHMENTS: f32 = 560.0;
pub const W_MOVE_TO: f32 = 420.0;
pub const W_ICON_PICKER: f32 = 300.0;
pub const W_WORKSPACES: f32 = 440.0;

/// The full-window overlay: scrim (a click on it closes the sheet) + the centred card. The card
/// swallows clicks so a click inside never reaches the scrim's close handler.
pub fn frame(
    theme: &Theme,
    width: f32,
    card: impl IntoElement,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let close = cx.listener(|this, _: &ClickEvent, _window, cx| this.close_dialog(cx));
    let swallow = cx.listener(|_this, _: &ClickEvent, _window, cx| cx.stop_propagation());
    let focus = super::session_mut(cx, |session| session.focus.clone());
    let mut guard = div()
        .id("dialog-card-guard")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .on_click(swallow);
    if let Some(focus) = focus {
        guard = guard.track_focus(&focus);
    }
    // Gravity reserves a 20px margin on every side of the modal; the shared layer only caps the card
    // at 100% of the window, so clamp the content here to reproduce the gutter (the body scrolls).
    let max_h = (f32::from(viewport.height) - 2.0 * 20.0).max(180.0);
    guard = guard.max_h(px(max_h));
    div()
        .id("dialog-scrim")
        .absolute()
        .inset_0()
        .on_click(close)
        .child(dialog::layer(theme, width, guard.child(card)))
        .into_any_element()
}

// ── Settings recipes (`SettingsDialog.css` + `appearanceControls.css`) ──────────────────────

/// A `.settings` section: a 15/24 600 heading over a hairline, then its rows. Sections after the
/// first get the original's 28px gap.
pub fn section(
    theme: &Theme,
    first: bool,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    content: impl IntoElement,
) -> Div {
    let mut section = div()
        .flex()
        .flex_col()
        .when(!first, |this| this.mt(px(28.0)))
        .child(section_header(theme, title));
    if let Some(description) = description {
        section = section.child(section_description(theme, description));
    }
    section.child(content)
}

pub fn section_header(theme: &Theme, title: impl Into<SharedString>) -> Div {
    div()
        .mb(px(8.0))
        .pb(px(9.0))
        .border_b_1()
        .border_color(theme.line)
        .text_size(px(tokens::FS_BODY))
        .line_height(px(tokens::LH_BODY))
        .font_weight(FontWeight::SEMIBOLD)
        // `.settings__section-label { letter-spacing: -0.003em }` at 15px → -0.045px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_BODY))
        .text_color(theme.text_1)
        .child(title.into())
}

pub fn section_description(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .mt(px(4.0))
        .mb(px(2.0))
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .text_color(theme.text_3)
        .child(text.into())
}

/// `.settings__description` / `.settings__note`: quiet 12/16 explanatory copy under a row.
pub fn hint(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .mt(px(6.0))
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .text_color(theme.text_3)
        .child(text.into())
}

/// A setting row: label on the left, control on the right, 40px min height.
pub fn setting_row(label: impl IntoElement, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .min_h(px(40.0))
        .py(px(4.0))
        .child(div().flex_1().min_w_0().child(label))
        .child(div().flex_none().child(control))
}

/// `.settings__label`: 13.5/18 text-1, inline with optional badge.
pub fn label(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(tokens::FS_UI))
        .line_height(px(tokens::LH_UI))
        // `.settings__label` (and `appearance-choice__label` in its row layout):
        // `letter-spacing: -0.003em` at 13.5px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        .text_color(theme.text_1)
        .child(text.into())
}

/// `.appearance-choice__tag` — the quiet "Experimental" chip beside a setting label.
pub fn tag(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(tokens::R_XS))
        .bg(theme.bg_selected)
        .text_size(px(tokens::FS_META))
        .line_height(px(tokens::LH_META))
        .text_color(theme.text_3)
        .child(text.into())
}

/// A label that may carry a tag: `label_with_tag(theme, "Show note icons", Some("Experimental"))`.
pub fn label_with_tag(
    theme: &Theme,
    text: impl Into<SharedString>,
    badge: Option<SharedString>,
) -> Div {
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(label(theme, text));
    if let Some(badge) = badge {
        row = row.child(tag(theme, badge));
    }
    row
}

// ── Segmented control (`--g-segmented-radio-group`) ─────────────────────────────────────────

/// One option of a [`segmented`] control: plain text, or a coloured dot + text (accent picks).
#[derive(Clone, Debug)]
pub struct Segment {
    pub label: SharedString,
    pub dot: Option<Hsla>,
}

impl Segment {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            dot: None,
        }
    }

    pub fn dotted(label: impl Into<SharedString>, color: Hsla) -> Self {
        Self {
            label: label.into(),
            dot: Some(color),
        }
    }
}

/// The Sol segmented control: a neutral track with 2px padding, 24px equal-height options and a
/// raised paper pill on the chosen one (light: paper + soft shadow, dark: white 10%).
pub fn segmented(
    theme: &Theme,
    id: &'static str,
    segments: Vec<Segment>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    segmented_impl(theme, id, segments, selected, on_select, false)
}

/// [`segmented`] stretched to fill its row (Gravity's `width="max"` variant, used by the icon
/// picker's All / Icons / Emoji strip).
pub fn segmented_fill(
    theme: &Theme,
    id: &'static str,
    segments: Vec<Segment>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    segmented_impl(theme, id, segments, selected, on_select, true)
}

fn segmented_impl(
    theme: &Theme,
    id: &'static str,
    segments: Vec<Segment>,
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    fill: bool,
) -> Stateful<Div> {
    let t = theme.clone();
    let on_select: Rc<dyn Fn(usize, &mut Window, &mut App)> = Rc::new(on_select);
    let mut track = div()
        .id(id)
        .flex()
        .flex_row()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(tokens::R_MD))
        .bg(t.bg_selected);
    track = if fill {
        track.w_full()
    } else {
        track.flex_none()
    };
    for (index, segment) in segments.into_iter().enumerate() {
        let active = index == selected;
        let mut option = div()
            .id((id, index))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .h(px(24.0))
            .min_w(px(if fill { 0.0 } else { 64.0 }))
            .px(px(10.0))
            .rounded(px(tokens::R_SM))
            .text_size(px(tokens::FS_UI_SM))
            .line_height(px(tokens::LH_UI_SM))
            .cursor_pointer()
            .text_color(if active { t.text_1 } else { t.text_2 });
        if fill {
            option = option.flex_1().min_w_0();
        }
        if active {
            option = option
                .font_weight(FontWeight(500.0))
                .bg(if t.is_dark() {
                    Hsla::from(gpui::rgba(0xffffff1a))
                } else {
                    t.bg_paper
                })
                .shadow(pill_shadow(&t));
        } else {
            let hover_text = t.text_1;
            option = option.hover(move |this| this.text_color(hover_text));
        }
        if let Some(dot) = segment.dot {
            option = option.child(
                div()
                    .flex_none()
                    .w(px(9.0))
                    .h(px(9.0))
                    .rounded_full()
                    .bg(dot),
            );
        }
        option = option.child(segment.label);
        let on_select = on_select.clone();
        option = option.on_click(move |_, window, cx| on_select(index, window, cx));
        track = track.child(option);
    }
    track
}

fn pill_shadow(theme: &Theme) -> Vec<BoxShadow> {
    if theme.is_dark() {
        vec![
            BoxShadow {
                color: Hsla::from(gpui::rgba(0x00000059)),
                offset: point(px(0.0), px(0.5)),
                blur_radius: px(1.0),
                spread_radius: px(0.0),
            },
            BoxShadow {
                color: Hsla::from(gpui::rgba(0xffffff14)),
                offset: point(px(0.0), px(0.5)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
            },
        ]
    } else {
        vec![BoxShadow {
            color: Hsla::from(gpui::rgba(0x342c2012)),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
        }]
    }
}

// ── Switch (`--g-switch`) ───────────────────────────────────────────────────────────────────

/// The Sol switch: a 30×18 track (accent when on, Gravity's neutral 15%/25% wash when off) with a
/// 14px white thumb carrying shadow-1, slid to the right when on.
pub fn switch(
    theme: &Theme,
    id: &'static str,
    on: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = theme.clone();
    let track_color = if on {
        t.accent
    } else if t.is_dark() {
        Hsla::from(gpui::rgba(0xffffff40))
    } else {
        Hsla::from(gpui::rgba(0x00000026))
    };
    let mut track = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .w(px(30.0))
        .h(px(18.0))
        .p(px(2.0))
        .rounded(px(9.0))
        .bg(track_color)
        .cursor_pointer();
    track = if on {
        track.justify_end()
    } else {
        track.justify_start()
    };
    track
        .on_click(move |_, window, cx| on_toggle(!on, window, cx))
        .child(
            div()
                .flex_none()
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .bg(gpui::white())
                .shadow(t.shadow_1.clone()),
        )
}

// ── Filter field (the keyboard-navigable pickers share one) ────────────────────────────────

pub fn filter_style(theme: &Theme) -> InputStyle {
    InputStyle {
        font_family: tokens::UI_FONT.into(),
        font_weight: FontWeight::NORMAL,
        font_size: 12.5,
        line_height: 18.0,
        text_color: theme.text_1,
        placeholder_color: theme.text_3,
        selection_color: theme.text_selection(),
        caret_color: theme.text_1,
        // `.g-text-input__control { letter-spacing: -0.003em }` at 12.5px → -0.0375px.
        letter_spacing: Some(tokens::track(tokens::TRACK_CHROME, 12.5)),
    }
}

/// A bordered 28px field around a [`TextInput`] entity (the dialog sheets' search boxes).
pub fn filter_field(theme: &Theme, input: &Entity<TextInput>) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(theme.line)
        .bg(theme.bg_paper)
        .child(div().flex_1().min_w_0().child(input.clone()))
}

/// Create the filter input of the currently-open sheet. `on_submit` runs on Enter.
pub fn new_filter(
    cx: &mut Context<GravityNotes>,
    theme: &Theme,
    placeholder: &'static str,
    on_submit: impl Fn(&mut Window, &mut App) + 'static,
) -> Entity<TextInput> {
    let style = filter_style(theme);
    let app = cx.entity();
    let change_app = app.clone();
    let escape_app = app.clone();
    cx.new(|cx| {
        TextInput::new(style, cx)
            .placeholder(placeholder)
            .on_change(move |text, cx| {
                let text = text.to_string();
                let _ = change_app.update(cx, |_this, cx| {
                    super::session_mut(cx, |session| session.query = text);
                    cx.notify();
                });
            })
            .on_escape(move |_window, cx| {
                let _ = escape_app.update(cx, |this, cx| this.close_dialog(cx));
            })
            .on_submit(on_submit)
    })
}

/// The filter input of the open sheet, created on first render (every open starts with an empty
/// query — see [`super::render`]'s session reset).
pub fn ensure_filter(
    cx: &mut Context<GravityNotes>,
    theme: &Theme,
    placeholder: &'static str,
    on_submit: impl Fn(&mut Window, &mut App) + 'static,
) -> Entity<TextInput> {
    let existing = super::session_mut(cx, |session| session.filter.clone());
    if let Some(input) = existing {
        return input;
    }
    let input = new_filter(cx, theme, placeholder, on_submit);
    super::session_mut(cx, |session| {
        session.filter = Some(input.clone());
        session.query.clear();
    });
    focus(cx, &input);
    input
}

/// Focus the open sheet's card after the current frame (see [`super::DialogSession::focus`]).
pub fn focus_layer(cx: &mut Context<GravityNotes>) {
    let Some(handle) = super::session_mut(cx, |session| session.focus.clone()) else {
        return;
    };
    let Some(window) = cx.active_window() else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_view, window, _cx| window.focus(&handle));
    });
}

/// Hand keyboard focus to `input` after the current frame. The dialogs render without a `Window`
/// argument, so focus is applied through the active window's deferred callback.
pub fn focus(cx: &mut Context<GravityNotes>, input: &Entity<TextInput>) {
    let handle = input.read(cx).focus_handle(cx);
    let Some(window) = cx.active_window() else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_view, window, _cx| window.focus(&handle));
    });
}

/// The filter text of the open sheet.
pub fn query(cx: &mut Context<GravityNotes>) -> String {
    super::session_mut(cx, |session| session.query.trim().to_string())
}

// ── Footer buttons (`--g-dialog-footer`) ────────────────────────────────────────────────────

/// A dialog footer button: Gravity's `size="l"` (30px / 13px) with the footer's 76px minimum.
pub fn footer_button(
    theme: &Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    variant: ButtonVariant,
) -> Stateful<Div> {
    let mut button = button(theme, id, variant, ButtonSize::L, false)
        .flex_none()
        .child(label.into());
    if variant != ButtonVariant::Flat {
        button = button.min_w(px(dialog::FOOTER_BUTTON_MIN_WIDTH));
    }
    button
}

/// A flat icon-only button (trash/restore/reveal row actions): 26px square, quiet stroke glyph.
pub fn flat_icon_button(
    theme: &Theme,
    id: impl Into<gpui::ElementId>,
    icon: &'static str,
    color: Option<Hsla>,
) -> Stateful<Div> {
    let color = color.unwrap_or(theme.text_2);
    button(theme, id, ButtonVariant::Flat, ButtonSize::S, false)
        .w(px(26.0))
        .h(px(26.0))
        .px(px(0.0))
        .justify_center()
        .child(glyph(icon, 15.0, color))
}

// ── Shared row / list / empty-state recipes ─────────────────────────────────────────────────

/// §09 empty state: one oversized quiet glyph, a line, and a hint, centred in the body.
pub fn empty_state(
    theme: &Theme,
    icon: &'static str,
    line: impl Into<SharedString>,
    hint: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .min_h(px(160.0))
        .text_center()
        .child(
            div()
                .mb(px(8.0))
                .text_color(theme.text_4)
                .opacity(0.7)
                .child(glyph(icon, 26.0, theme.text_4)),
        )
        .child(
            div()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(theme.text_2)
                .child(line.into()),
        )
        .child(
            div()
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .text_color(theme.text_4)
                .child(hint.into()),
        )
}

/// A loading skeleton bar (0.7em tall, 3px radius, neutral wash).
pub fn skeleton(theme: &Theme, width: f32) -> Div {
    div()
        .w(px(width))
        .h(px(10.0))
        .rounded(px(3.0))
        .bg(theme.bg_selected)
}

/// The quiet chip an unused attachment row wears (`.attachments__unused`).
pub fn danger_chip(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(18.0))
        .px(px(5.0))
        .rounded(px(tokens::R_XS))
        .bg(theme.bg_selected)
        .text_size(px(tokens::FS_META))
        .line_height(px(tokens::LH_META))
        .text_color(theme.danger)
        .child(text.into())
}

/// The larger title of a list row (trash note name, attachment name).
pub fn row_title(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(tokens::FS_UI))
        .line_height(px(tokens::LH_UI))
        .font_weight(FontWeight(500.0))
        // The sheet row titles (`trash__name`, `attachments__name`, `ws-switch__name`) all declare
        // `letter-spacing: -0.003em` at 13.5px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        .text_color(theme.text_1)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(text.into())
}

/// A single-line, ellipsized text run at an arbitrary size/colour (the `row_title` shape,
/// parametrized for the workspace switcher's path sub-line).
pub fn ellipsized_line(
    text: impl Into<SharedString>,
    size: f32,
    line_height: f32,
    color: Hsla,
) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(line_height))
        .text_color(color)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(text.into())
}

/// The quiet second line of a list row.
pub fn row_sub(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .mt(px(1.0))
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .text_color(theme.text_3)
}

/// One key cap of the shortcuts sheet (`kbd.shortcuts__kbd`): 11/14, hairline, 4px radius.
pub fn kbd_cap(theme: &Theme, keys: &[String]) -> Div {
    let mut cap = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(1.0))
        .px(px(4.0))
        .py(px(1.0))
        .rounded(px(tokens::R_XS))
        .border_1()
        .border_color(theme.line.opacity(0.9))
        .bg(theme.bg_panel.blend(theme.bg_paper.opacity(0.5)))
        .text_size(px(11.0))
        .line_height(px(14.0))
        .whitespace_nowrap()
        .text_color(theme.text_4);
    for key in keys {
        cap = cap.child(key.clone());
    }
    cap
}

// ── Callbacks ───────────────────────────────────────────────────────────────────────────────

// Re-export the dialog primitives the sheets use, so each file needs one import.
pub use crate::widgets::dialog::{body, footer, header};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_recipes_carry_the_css_tracking() {
        let theme = Theme::default();
        // `.settings__section-label` 15px -0.003em.
        let mut section = section_header(&theme, "Editor");
        assert_eq!(
            gpui::Styled::text_style(&mut section)
                .as_ref()
                .and_then(|text| text.letter_spacing),
            Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_BODY))
        );
        // `.settings__label` 13.5px -0.003em.
        let mut label = label(&theme, "Editor font");
        assert_eq!(
            gpui::Styled::text_style(&mut label)
                .as_ref()
                .and_then(|text| text.letter_spacing),
            Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        );
        // `.trash__name` / `.attachments__name` / `.ws-switch__name` 13.5px -0.003em.
        let mut title = row_title(&theme, "A note");
        assert_eq!(
            gpui::Styled::text_style(&mut title)
                .as_ref()
                .and_then(|text| text.letter_spacing),
            Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        );
        // `.g-text-input__control` 12.5px -0.003em on the picker filters.
        assert_eq!(
            filter_style(&theme).letter_spacing,
            Some(tokens::track(tokens::TRACK_CHROME, 12.5))
        );
    }

    #[test]
    fn untracked_recipes_stay_untracked() {
        // `.kbd` / `.appearance-choice__tag` / sheet body copy declare no letter-spacing.
        let theme = Theme::default();
        let mut cap = kbd_cap(&theme, &["⌘".to_string(), "S".to_string()]);
        assert!(
            gpui::Styled::text_style(&mut cap)
                .as_ref()
                .and_then(|text| text.letter_spacing)
                .is_none()
        );
        let mut tag = tag(&theme, "Experimental");
        assert!(
            gpui::Styled::text_style(&mut tag)
                .as_ref()
                .and_then(|text| text.letter_spacing)
                .is_none()
        );
    }
}
